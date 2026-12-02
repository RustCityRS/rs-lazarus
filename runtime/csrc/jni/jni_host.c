/*
 * JNIEnv for native libraries compiled to WebAssembly, backed by `runtime/src/jvm/jni.ts`.
 *
 * Every jobject is a handle the host hands out (0 is null). Field and method IDs come from the
 * host too, which resolves them by their JVM name and descriptor against the decompiled classes.
 * Arrays are copied: the Get...Elements and critical calls hand back a malloc'd copy that the
 * matching Release call writes back, which JNI allows (isCopy is set to JNI_TRUE).
 */

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "jni.h"

#define HOST(name) __attribute__((import_module("lazarus_jni"), import_name(#name)))

HOST(find_class) extern int32_t host_find_class(const char *name);
HOST(throw_new) extern int32_t host_throw_new(int32_t clazz, const char *msg);
HOST(new_global_ref) extern int32_t host_new_global_ref(int32_t obj);
HOST(delete_global_ref) extern void host_delete_global_ref(int32_t ref);
HOST(delete_local_ref) extern void host_delete_local_ref(int32_t ref);
HOST(get_object_class) extern int32_t host_get_object_class(int32_t obj);
HOST(get_method_id) extern int32_t host_get_method_id(int32_t clazz, const char *name, const char *sig);
/* `args` holds one jvalue per parameter of the method's descriptor. */
HOST(call_method_i32) extern int32_t host_call_method_i32(int32_t obj, int32_t method, const jvalue *args);
HOST(get_field_id) extern int32_t host_get_field_id(int32_t clazz, const char *name, const char *sig);
HOST(get_field_object) extern int32_t host_get_field_object(int32_t obj, int32_t field);
HOST(get_field_i32) extern int32_t host_get_field_i32(int32_t obj, int32_t field);
HOST(set_field_i32) extern void host_set_field_i32(int32_t obj, int32_t field, int32_t value);
HOST(get_field_i64) extern int64_t host_get_field_i64(int32_t obj, int32_t field);
HOST(set_field_i64) extern void host_set_field_i64(int32_t obj, int32_t field, int64_t value);
HOST(array_length) extern int32_t host_array_length(int32_t array);
HOST(array_element_size) extern int32_t host_array_element_size(int32_t array);
HOST(new_object_array) extern int32_t host_new_object_array(int32_t length, int32_t init);
HOST(get_object_array_element) extern int32_t host_get_object_array_element(int32_t array, int32_t index);
HOST(set_object_array_element) extern void host_set_object_array_element(int32_t array, int32_t index, int32_t value);
/* `type` is the descriptor letter of the element type, e.g. 'I'. */
HOST(new_array) extern int32_t host_new_array(int32_t type, int32_t length);
HOST(get_array_region) extern void host_get_array_region(int32_t array, int32_t start, int32_t length, void *buf);
HOST(set_array_region) extern void host_set_array_region(int32_t array, int32_t start, int32_t length, const void *buf);
/* All of the array into `buf` when it has at most `capacity` elements; returns its length. */
HOST(copy_array) extern int32_t host_copy_array(int32_t array, void *buf, int32_t capacity);
/* The low 32 bits of long field `name` of `obj`, and setting it to a 32-bit pointer. */
HOST(get_pointer_field) extern int32_t host_get_pointer_field(int32_t obj, const char *name);
HOST(set_pointer_field) extern void host_set_pointer_field(int32_t obj, const char *name, int32_t value);

static int32_t h(const void *ref) {
    return (int32_t) (intptr_t) ref;
}

static jobject ref(int32_t handle) {
    return (jobject) (intptr_t) handle;
}

/* Parameter descriptors by method ID, kept so the varargs Call...Method functions know what to
 * pull off the argument list. */
static char **methodSigs;
static int32_t methodSigCap;

static void rememberSig(int32_t id, const char *sig) {
    if (id <= 0) {
        return;
    }
    if (id >= methodSigCap) {
        int32_t cap = methodSigCap == 0 ? 64 : methodSigCap;
        while (cap <= id) {
            cap *= 2;
        }
        char **grown = (char **) realloc(methodSigs, (size_t) cap * sizeof(char *));
        if (grown == NULL) {
            return;
        }
        memset(grown + methodSigCap, 0, (size_t) (cap - methodSigCap) * sizeof(char *));
        methodSigs = grown;
        methodSigCap = cap;
    }
    if (methodSigs[id] == NULL) {
        size_t len = strlen(sig);
        char *copy = (char *) malloc(len + 1);
        if (copy != NULL) {
            memcpy(copy, sig, len + 1);
            methodSigs[id] = copy;
        }
    }
}

/* Reads the arguments of the method's descriptor off `ap` into `out` (at most `max`). */
static void collectArgs(int32_t id, va_list ap, jvalue *out, int max) {
    const char *sig = id > 0 && id < methodSigCap ? methodSigs[id] : NULL;
    if (sig == NULL || *sig != '(') {
        return;
    }
    int n = 0;
    for (const char *p = sig + 1; *p != ')' && *p != '\0' && n < max; n++) {
        memset(&out[n], 0, sizeof(jvalue));
        switch (*p) {
            case 'Z': out[n].z = (jboolean) va_arg(ap, int); p++; break;
            case 'B': out[n].b = (jbyte) va_arg(ap, int); p++; break;
            case 'C': out[n].c = (jchar) va_arg(ap, int); p++; break;
            case 'S': out[n].s = (jshort) va_arg(ap, int); p++; break;
            case 'I': out[n].i = va_arg(ap, jint); p++; break;
            case 'J': out[n].j = va_arg(ap, jlong); p++; break;
            case 'F': out[n].f = (jfloat) va_arg(ap, double); p++; break;
            case 'D': out[n].d = va_arg(ap, double); p++; break;
            default: {
                out[n].l = va_arg(ap, jobject);
                while (*p == '[') {
                    p++;
                }
                if (*p == 'L') {
                    while (*p != ';' && *p != '\0') {
                        p++;
                    }
                }
                if (*p != '\0') {
                    p++;
                }
                break;
            }
        }
    }
}

enum { MAX_ARGS = 32 };

static jclass jni_FindClass(JNIEnv *env, const char *name) {
    (void) env;
    return ref(host_find_class(name));
}

static jint jni_ThrowNew(JNIEnv *env, jclass clazz, const char *msg) {
    (void) env;
    return host_throw_new(h(clazz), msg);
}

static jobject jni_NewGlobalRef(JNIEnv *env, jobject lobj) {
    (void) env;
    return ref(host_new_global_ref(h(lobj)));
}

static void jni_DeleteGlobalRef(JNIEnv *env, jobject gref) {
    (void) env;
    host_delete_global_ref(h(gref));
}

static void jni_DeleteLocalRef(JNIEnv *env, jobject obj) {
    (void) env;
    host_delete_local_ref(h(obj));
}

static jclass jni_GetObjectClass(JNIEnv *env, jobject obj) {
    (void) env;
    return ref(host_get_object_class(h(obj)));
}

static jmethodID jni_GetMethodID(JNIEnv *env, jclass clazz, const char *name, const char *sig) {
    (void) env;
    int32_t id = host_get_method_id(h(clazz), name, sig);
    rememberSig(id, sig);
    return (jmethodID) (intptr_t) id;
}

static jobject jni_CallObjectMethod(JNIEnv *env, jobject obj, jmethodID methodID, ...) {
    (void) env;
    jvalue args[MAX_ARGS];
    va_list ap;
    va_start(ap, methodID);
    collectArgs(h(methodID), ap, args, MAX_ARGS);
    va_end(ap);
    return ref(host_call_method_i32(h(obj), h(methodID), args));
}

static jboolean jni_CallBooleanMethod(JNIEnv *env, jobject obj, jmethodID methodID, ...) {
    (void) env;
    jvalue args[MAX_ARGS];
    va_list ap;
    va_start(ap, methodID);
    collectArgs(h(methodID), ap, args, MAX_ARGS);
    va_end(ap);
    return host_call_method_i32(h(obj), h(methodID), args) != 0 ? JNI_TRUE : JNI_FALSE;
}

static jfieldID jni_GetFieldID(JNIEnv *env, jclass clazz, const char *name, const char *sig) {
    (void) env;
    return (jfieldID) (intptr_t) host_get_field_id(h(clazz), name, sig);
}

static jobject jni_GetObjectField(JNIEnv *env, jobject obj, jfieldID fieldID) {
    (void) env;
    return ref(host_get_field_object(h(obj), h(fieldID)));
}

static jint jni_GetIntField(JNIEnv *env, jobject obj, jfieldID fieldID) {
    (void) env;
    return host_get_field_i32(h(obj), h(fieldID));
}

/* The host stores the value as the field's type (a boolean for Z). */
static void jni_SetByteField(JNIEnv *env, jobject obj, jfieldID fieldID, jbyte val) {
    (void) env;
    host_set_field_i32(h(obj), h(fieldID), val);
}

static void jni_SetIntField(JNIEnv *env, jobject obj, jfieldID fieldID, jint val) {
    (void) env;
    host_set_field_i32(h(obj), h(fieldID), val);
}

static jlong jni_GetLongField(JNIEnv *env, jobject obj, jfieldID fieldID) {
    (void) env;
    return host_get_field_i64(h(obj), h(fieldID));
}

static void jni_SetLongField(JNIEnv *env, jobject obj, jfieldID fieldID, jlong val) {
    (void) env;
    host_set_field_i64(h(obj), h(fieldID), val);
}

static jsize jni_GetArrayLength(JNIEnv *env, jarray array) {
    (void) env;
    return host_array_length(h(array));
}

/* The element class is not kept: an object array is a plain array of its elements. */
static jobjectArray jni_NewObjectArray(JNIEnv *env, jsize len, jclass clazz, jobject init) {
    (void) env;
    (void) clazz;
    return ref(host_new_object_array(len, h(init)));
}

static jobject jni_GetObjectArrayElement(JNIEnv *env, jobjectArray array, jsize index) {
    (void) env;
    return ref(host_get_object_array_element(h(array), index));
}

static void jni_SetObjectArrayElement(JNIEnv *env, jobjectArray array, jsize index, jobject val) {
    (void) env;
    host_set_object_array_element(h(array), index, h(val));
}

static jbyteArray jni_NewByteArray(JNIEnv *env, jsize len) {
    (void) env;
    return ref(host_new_array('B', len));
}

static jintArray jni_NewIntArray(JNIEnv *env, jsize len) {
    (void) env;
    return ref(host_new_array('I', len));
}

static jfloatArray jni_NewFloatArray(JNIEnv *env, jsize len) {
    (void) env;
    return ref(host_new_array('F', len));
}

static void *copyOut(jarray array, size_t elemSize, jboolean *isCopy) {
    if (isCopy != NULL) {
        *isCopy = JNI_TRUE;
    }
    if (array == NULL) {
        return NULL;
    }
    int32_t len = host_array_length(h(array));
    void *buf = malloc(len > 0 ? (size_t) len * elemSize : 1);
    if (buf != NULL && len > 0) {
        host_get_array_region(h(array), 0, len, buf);
    }
    return buf;
}

static void copyBack(jarray array, void *elems, jint mode) {
    if (array == NULL || elems == NULL) {
        return;
    }
    if (mode != JNI_ABORT) {
        int32_t len = host_array_length(h(array));
        if (len > 0) {
            host_set_array_region(h(array), 0, len, elems);
        }
    }
    if (mode != JNI_COMMIT) {
        free(elems);
    }
}

static jboolean *jni_GetBooleanArrayElements(JNIEnv *env, jbooleanArray array, jboolean *isCopy) {
    (void) env;
    return (jboolean *) copyOut(array, sizeof(jboolean), isCopy);
}

static jint *jni_GetIntArrayElements(JNIEnv *env, jintArray array, jboolean *isCopy) {
    (void) env;
    return (jint *) copyOut(array, sizeof(jint), isCopy);
}

static jfloat *jni_GetFloatArrayElements(JNIEnv *env, jfloatArray array, jboolean *isCopy) {
    (void) env;
    return (jfloat *) copyOut(array, sizeof(jfloat), isCopy);
}

static void jni_ReleaseBooleanArrayElements(JNIEnv *env, jbooleanArray array, jboolean *elems, jint mode) {
    (void) env;
    copyBack(array, elems, mode);
}

static void jni_ReleaseIntArrayElements(JNIEnv *env, jintArray array, jint *elems, jint mode) {
    (void) env;
    copyBack(array, elems, mode);
}

static void jni_ReleaseFloatArrayElements(JNIEnv *env, jfloatArray array, jfloat *elems, jint mode) {
    (void) env;
    copyBack(array, elems, mode);
}

static void jni_GetByteArrayRegion(JNIEnv *env, jbyteArray array, jsize start, jsize len, jbyte *buf) {
    (void) env;
    host_get_array_region(h(array), start, len, buf);
}

static void jni_GetShortArrayRegion(JNIEnv *env, jshortArray array, jsize start, jsize len, jshort *buf) {
    (void) env;
    host_get_array_region(h(array), start, len, buf);
}

static void jni_GetIntArrayRegion(JNIEnv *env, jintArray array, jsize start, jsize len, jint *buf) {
    (void) env;
    host_get_array_region(h(array), start, len, buf);
}

static void jni_GetFloatArrayRegion(JNIEnv *env, jfloatArray array, jsize start, jsize len, jfloat *buf) {
    (void) env;
    host_get_array_region(h(array), start, len, buf);
}

static void jni_SetByteArrayRegion(JNIEnv *env, jbyteArray array, jsize start, jsize len, const jbyte *buf) {
    (void) env;
    host_set_array_region(h(array), start, len, buf);
}

static void jni_SetIntArrayRegion(JNIEnv *env, jintArray array, jsize start, jsize len, const jint *buf) {
    (void) env;
    host_set_array_region(h(array), start, len, buf);
}

static void jni_SetFloatArrayRegion(JNIEnv *env, jfloatArray array, jsize start, jsize len, const jfloat *buf) {
    (void) env;
    host_set_array_region(h(array), start, len, buf);
}

static void *jni_GetPrimitiveArrayCritical(JNIEnv *env, jarray array, jboolean *isCopy) {
    (void) env;
    if (array == NULL) {
        if (isCopy != NULL) {
            *isCopy = JNI_TRUE;
        }
        return NULL;
    }
    return copyOut(array, (size_t) host_array_element_size(h(array)), isCopy);
}

static void jni_ReleasePrimitiveArrayCritical(JNIEnv *env, jarray array, void *carray, jint mode) {
    (void) env;
    copyBack(array, carray, mode);
}

static jsize jni_GetArrayCopy(JNIEnv *env, jarray array, void *buf, jsize capacity) {
    (void) env;
    return host_copy_array(h(array), buf, capacity);
}

static void *jni_GetPointerField(JNIEnv *env, jobject obj, const char *name) {
    (void) env;
    return (void *) (uintptr_t) (uint32_t) host_get_pointer_field(h(obj), name);
}

static void jni_SetPointerField(JNIEnv *env, jobject obj, const char *name, void *value) {
    (void) env;
    host_set_pointer_field(h(obj), name, (int32_t) (uintptr_t) value);
}

static const struct JNINativeInterface_ g_functions;
static JNIEnv g_env = &g_functions;
static const struct JNIInvokeInterface_ g_vm_functions;
static JavaVM g_vm = &g_vm_functions;

static jint vm_AttachCurrentThread(JavaVM *vm, void **penv, void *args) {
    (void) vm;
    (void) args;
    if (penv != NULL) {
        *penv = (void *) &g_env;
    }
    return JNI_OK;
}

static jint vm_GetEnv(JavaVM *vm, void **penv, jint version) {
    (void) vm;
    (void) version;
    if (penv != NULL) {
        *penv = (void *) &g_env;
    }
    return JNI_OK;
}

static const struct JNIInvokeInterface_ g_vm_functions = {
    vm_AttachCurrentThread,
    vm_GetEnv,
};

static jint jni_GetJavaVM(JNIEnv *env, JavaVM **vm) {
    (void) env;
    if (vm != NULL) {
        *vm = &g_vm;
    }
    return JNI_OK;
}

static const struct JNINativeInterface_ g_functions = {
    .FindClass = jni_FindClass,
    .ThrowNew = jni_ThrowNew,
    .NewGlobalRef = jni_NewGlobalRef,
    .DeleteGlobalRef = jni_DeleteGlobalRef,
    .DeleteLocalRef = jni_DeleteLocalRef,
    .GetObjectClass = jni_GetObjectClass,
    .GetMethodID = jni_GetMethodID,
    .CallObjectMethod = jni_CallObjectMethod,
    .CallBooleanMethod = jni_CallBooleanMethod,
    .GetFieldID = jni_GetFieldID,
    .GetObjectField = jni_GetObjectField,
    .GetIntField = jni_GetIntField,
    .SetByteField = jni_SetByteField,
    .SetIntField = jni_SetIntField,
    .GetLongField = jni_GetLongField,
    .SetLongField = jni_SetLongField,
    .GetArrayLength = jni_GetArrayLength,
    .NewObjectArray = jni_NewObjectArray,
    .GetObjectArrayElement = jni_GetObjectArrayElement,
    .SetObjectArrayElement = jni_SetObjectArrayElement,
    .NewByteArray = jni_NewByteArray,
    .NewIntArray = jni_NewIntArray,
    .NewFloatArray = jni_NewFloatArray,
    .GetBooleanArrayElements = jni_GetBooleanArrayElements,
    .GetIntArrayElements = jni_GetIntArrayElements,
    .GetFloatArrayElements = jni_GetFloatArrayElements,
    .ReleaseBooleanArrayElements = jni_ReleaseBooleanArrayElements,
    .ReleaseIntArrayElements = jni_ReleaseIntArrayElements,
    .ReleaseFloatArrayElements = jni_ReleaseFloatArrayElements,
    .GetByteArrayRegion = jni_GetByteArrayRegion,
    .GetShortArrayRegion = jni_GetShortArrayRegion,
    .GetIntArrayRegion = jni_GetIntArrayRegion,
    .GetFloatArrayRegion = jni_GetFloatArrayRegion,
    .SetByteArrayRegion = jni_SetByteArrayRegion,
    .SetIntArrayRegion = jni_SetIntArrayRegion,
    .SetFloatArrayRegion = jni_SetFloatArrayRegion,
    .GetJavaVM = jni_GetJavaVM,
    .GetPrimitiveArrayCritical = jni_GetPrimitiveArrayCritical,
    .ReleasePrimitiveArrayCritical = jni_ReleasePrimitiveArrayCritical,
    .GetArrayCopy = jni_GetArrayCopy,
    .GetPointerField = jni_GetPointerField,
    .SetPointerField = jni_SetPointerField,
};

/* The JNIEnv * passed as the first argument of every Java_* function. */
__attribute__((export_name("lazarus_jni_env"))) JNIEnv *lazarus_jni_env(void) {
    return &g_env;
}
