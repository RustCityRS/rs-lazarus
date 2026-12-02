/*
 * JNI for native libraries compiled to WebAssembly and driven by the rs-lazarus runtime.
 *
 * Only the part of JNI the vendored libraries call is declared. `jni_host.c` implements it by
 * calling into `runtime/src/jvm/jni.ts`, where every `jobject` is a handle to a JavaScript object,
 * so a library sees the decompiled client's real objects, fields and methods. Add a member here
 * and in `jni_host.c` (and its host import in jni.ts) when a library needs more of JNI.
 */

#ifndef LAZARUS_JNI_H
#define LAZARUS_JNI_H

#include <stddef.h>
#include <stdint.h>

typedef uint8_t jboolean;
typedef int8_t jbyte;
typedef uint16_t jchar;
typedef int16_t jshort;
typedef int32_t jint;
typedef int64_t jlong;
typedef float jfloat;
typedef double jdouble;
typedef jint jsize;

typedef void *jobject;
typedef jobject jclass;
typedef jobject jstring;
typedef jobject jarray;
typedef jarray jobjectArray;
typedef jarray jbooleanArray;
typedef jarray jbyteArray;
typedef jarray jcharArray;
typedef jarray jshortArray;
typedef jarray jintArray;
typedef jarray jlongArray;
typedef jarray jfloatArray;
typedef jarray jdoubleArray;

typedef void *jfieldID;
typedef void *jmethodID;

typedef union jvalue {
    jboolean z;
    jbyte b;
    jchar c;
    jshort s;
    jint i;
    jlong j;
    jfloat f;
    jdouble d;
    jobject l;
} jvalue;

#define JNI_FALSE 0
#define JNI_TRUE 1

#define JNI_OK 0
#define JNI_ERR (-1)

#define JNI_COMMIT 1
#define JNI_ABORT 2

#define JNI_VERSION_1_1 0x00010001

#define JNIEXPORT __attribute__((visibility("default")))
#define JNICALL

struct JNINativeInterface_;
struct JNIInvokeInterface_;

typedef const struct JNINativeInterface_ *JNIEnv;
typedef const struct JNIInvokeInterface_ *JavaVM;

struct JNINativeInterface_ {
    jclass (*FindClass)(JNIEnv *env, const char *name);
    jint (*ThrowNew)(JNIEnv *env, jclass clazz, const char *msg);

    jobject (*NewGlobalRef)(JNIEnv *env, jobject lobj);
    void (*DeleteGlobalRef)(JNIEnv *env, jobject gref);
    void (*DeleteLocalRef)(JNIEnv *env, jobject obj);

    jclass (*GetObjectClass)(JNIEnv *env, jobject obj);
    jmethodID (*GetMethodID)(JNIEnv *env, jclass clazz, const char *name, const char *sig);
    jobject (*CallObjectMethod)(JNIEnv *env, jobject obj, jmethodID methodID, ...);
    jboolean (*CallBooleanMethod)(JNIEnv *env, jobject obj, jmethodID methodID, ...);

    jfieldID (*GetFieldID)(JNIEnv *env, jclass clazz, const char *name, const char *sig);
    jobject (*GetObjectField)(JNIEnv *env, jobject obj, jfieldID fieldID);
    jint (*GetIntField)(JNIEnv *env, jobject obj, jfieldID fieldID);
    void (*SetByteField)(JNIEnv *env, jobject obj, jfieldID fieldID, jbyte val);
    void (*SetIntField)(JNIEnv *env, jobject obj, jfieldID fieldID, jint val);
    jlong (*GetLongField)(JNIEnv *env, jobject obj, jfieldID fieldID);
    void (*SetLongField)(JNIEnv *env, jobject obj, jfieldID fieldID, jlong val);

    jsize (*GetArrayLength)(JNIEnv *env, jarray array);
    jobjectArray (*NewObjectArray)(JNIEnv *env, jsize len, jclass clazz, jobject init);
    jobject (*GetObjectArrayElement)(JNIEnv *env, jobjectArray array, jsize index);
    void (*SetObjectArrayElement)(JNIEnv *env, jobjectArray array, jsize index, jobject val);
    jbyteArray (*NewByteArray)(JNIEnv *env, jsize len);
    jintArray (*NewIntArray)(JNIEnv *env, jsize len);
    jfloatArray (*NewFloatArray)(JNIEnv *env, jsize len);

    jboolean *(*GetBooleanArrayElements)(JNIEnv *env, jbooleanArray array, jboolean *isCopy);
    jint *(*GetIntArrayElements)(JNIEnv *env, jintArray array, jboolean *isCopy);
    jfloat *(*GetFloatArrayElements)(JNIEnv *env, jfloatArray array, jboolean *isCopy);

    void (*ReleaseBooleanArrayElements)(JNIEnv *env, jbooleanArray array, jboolean *elems, jint mode);
    void (*ReleaseIntArrayElements)(JNIEnv *env, jintArray array, jint *elems, jint mode);
    void (*ReleaseFloatArrayElements)(JNIEnv *env, jfloatArray array, jfloat *elems, jint mode);

    void (*GetByteArrayRegion)(JNIEnv *env, jbyteArray array, jsize start, jsize len, jbyte *buf);
    void (*GetShortArrayRegion)(JNIEnv *env, jshortArray array, jsize start, jsize len, jshort *buf);
    void (*GetIntArrayRegion)(JNIEnv *env, jintArray array, jsize start, jsize len, jint *buf);
    void (*GetFloatArrayRegion)(JNIEnv *env, jfloatArray array, jsize start, jsize len, jfloat *buf);
    void (*SetByteArrayRegion)(JNIEnv *env, jbyteArray array, jsize start, jsize len, const jbyte *buf);
    void (*SetIntArrayRegion)(JNIEnv *env, jintArray array, jsize start, jsize len, const jint *buf);
    void (*SetFloatArrayRegion)(JNIEnv *env, jfloatArray array, jsize start, jsize len, const jfloat *buf);

    jint (*GetJavaVM)(JNIEnv *env, JavaVM **vm);

    void *(*GetPrimitiveArrayCritical)(JNIEnv *env, jarray array, jboolean *isCopy);
    void (*ReleasePrimitiveArrayCritical)(JNIEnv *env, jarray array, void *carray, jint mode);

    /* Not JNI: copies all of a primitive array into `buf` when it holds at most `capacity`
     * elements, and returns its length either way (one host call where GetArrayLength and
     * Get<Type>ArrayRegion take two). */
    jsize (*GetArrayCopy)(JNIEnv *env, jarray array, void *buf, jsize capacity);

    /* Not JNI: the native pointer a library keeps in `obj`'s long field `name` (a string literal), read
     * or written in one host call, with no class or field ID and no 64-bit value crossing over (wasm
     * pointers are 32 bits). Natives that find their state this way on every call use these. */
    void *(*GetPointerField)(JNIEnv *env, jobject obj, const char *name);
    void (*SetPointerField)(JNIEnv *env, jobject obj, const char *name, void *value);
};

struct JNIInvokeInterface_ {
    jint (*AttachCurrentThread)(JavaVM *vm, void **penv, void *args);
    jint (*GetEnv)(JavaVM *vm, void **penv, jint version);
};

#endif
