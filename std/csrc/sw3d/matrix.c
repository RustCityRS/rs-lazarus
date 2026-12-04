/*
 * Matrices.
 *
 * Four rows of four floats. The first three rows are what x, y and z are each multiplied by, and
 * the fourth is added, so projecting a point is three multiplies and three adds of whole rows:
 *
 *     result = x * row[0] + y * row[1] + z * row[2] + row[3]
 *
 * The answer is handed back as integers rounded to nearest, not truncated. The toolkit this
 * replaces converts four floats at once with an instruction that rounds, and a point landing
 * halfway between two pixels therefore goes to the nearer one rather than always downwards.
 *
 * Angles are in sixteen thousand three hundred and eighty four steps of a circle, and the sine
 * of one is taken from a table of floats built with single precision, which is what the toolkit
 * does and what its models were built against.
 */

#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "sw3d.h"

enum {
    TURN = 16384,
    ROWS = 4
};

/**
 * One step of the circle in radians, held at the precision the table is built at rather than at
 * the precision the constant deserves.
 */
static const float STEP = (float) (2.0 * M_PI / TURN);

typedef Sw3dMatrix Matrix;

/** 742 JNI Matrix_c arguments are copies of Matrix4f.elements in Java array order. */
void readSw3dMatrix(JNIEnv *env, jfloatArray array, Sw3dMatrix *into) {
    (*env)->GetFloatArrayRegion(env, array, 0, 16, &into->row[0][0]);
}

static float sineTable[TURN];
static float cosineTable[TURN];
static int tablesBuilt;

static void buildTables(void) {
    if (tablesBuilt) {
        return;
    }

    /* Revision 647 sw3d.dll exact trig polynomial matching Windows CRT sin/cos bits. */
    for (unsigned int i = 0; i < TURN; i++) {
        float magnitude = (float) i * STEP;
        double x = (double) magnitude;
        int quadrant = 0;
        if (x > M_PI / 4.0) {
            quadrant = x <= (3.0 * M_PI) / 4.0 ? 1
                : (x <= (5.0 * M_PI) / 4.0 ? 2 : (x <= (7.0 * M_PI) / 4.0 ? 3 : 4));
            x -= (double) quadrant * 1.5707963267341256;
            double tail = (double) quadrant * 6.077100506506192e-11;
            if (floor(log2((double) magnitude)) - floor(log2(fabs(x))) > 15.0) {
                double previous = x;
                double high = (double) quadrant * 6.077100506303966e-11;
                x -= high;
                tail = (double) quadrant * 2.0222662487959506e-21 - (previous - x - high);
            }
            x -= tail;
        }
        double square = x * x;
        double s, c;
        if (quadrant == 0 && x < (1.0 / 128.0)) {
            s = x - square * x * (1.0 / 6.0);
            c = 1.0 - 0.5 * square;
        } else {
            double sp = ((square * 2.725000151455841e-6 - 0.0001984008743595277) * square
                + 0.008333331876330863) * square - 0.16666666663860844;
            double cp = ((2.480060087811244e-5 - square * 2.730101334317983e-7) * square
                - 0.0013888887673175665) * square + 0.041666666664325176;
            s = sp * (square * x) + x;
            c = cp * (square * square) + (1.0 - 0.5 * square);
        }
        double sine = (quadrant & 1) == 0 ? s : c;
        if ((quadrant & 2) != 0) {
            sine = -sine;
        }
        double cosine = (quadrant & 1) == 0 ? c : s;
        if (((quadrant + 1) & 2) != 0) {
            cosine = -cosine;
        }
        sineTable[i] = (float) sine;
        cosineTable[i] = (float) cosine;
    }

    tablesBuilt = 1;
}

float sineOf(int angle) {
    buildTables();
    return sineTable[(unsigned int) angle & (TURN - 1)];
}

float cosineOf(int angle) {
    buildTables();
    return cosineTable[(unsigned int) angle & (TURN - 1)];
}

static Matrix *matrixOf(jlong handle) {
    return (Matrix *) (intptr_t) handle;
}

static void setIdentity(Matrix *matrix) {
    memset(matrix, 0, sizeof(Matrix));
    matrix->row[0][0] = 1.0f;
    matrix->row[1][1] = 1.0f;
    matrix->row[2][2] = 1.0f;
    matrix->row[3][3] = 1.0f;
}

/**
 * Turns a transform into the one that undoes it, for the rotation part only.
 */
static void transpose(Matrix *matrix) {
    for (int row = 0; row < 3; row++) {
        for (int column = row + 1; column < 3; column++) {
            float held = matrix->row[row][column];
            matrix->row[row][column] = matrix->row[column][row];
            matrix->row[column][row] = held;
        }
    }
}

/**
 * Puts one transform after another, which is the only place in here that combines two matrices.
 */
static void compose(Matrix *matrix, const Matrix *after) {
    Matrix result;

    for (int row = 0; row < ROWS; row++) {
        for (int column = 0; column < ROWS; column++) {
            float even = matrix->row[row][0] * after->row[0][column]
                + matrix->row[row][2] * after->row[2][column];
            float odd = matrix->row[row][1] * after->row[1][column]
                + matrix->row[row][3] * after->row[3][column];
            result.row[row][column] = even + odd;
        }
    }

    *matrix = result;
}

static void rotationX(Matrix *matrix, int angle) {
    float sine = sineOf(angle);
    float cosine = cosineOf(angle);

    setIdentity(matrix);
    matrix->row[1][1] = cosine;
    matrix->row[1][2] = sine;
    matrix->row[2][1] = -sine;
    matrix->row[2][2] = cosine;
}

static void rotationY(Matrix *matrix, int angle) {
    float sine = sineOf(angle);
    float cosine = cosineOf(angle);

    setIdentity(matrix);
    matrix->row[0][0] = cosine;
    matrix->row[0][2] = -sine;
    matrix->row[2][0] = sine;
    matrix->row[2][2] = cosine;
}

static void rotationZ(Matrix *matrix, int angle) {
    float sine = sineOf(angle);
    float cosine = cosineOf(angle);

    setIdentity(matrix);
    matrix->row[0][0] = cosine;
    matrix->row[0][1] = sine;
    matrix->row[1][0] = -sine;
    matrix->row[1][1] = cosine;
}

static jint cvtss2si(float value) {
    if (!(value >= -2147483648.0f && value < 2147483648.0f)) {
        return (jint) 0x80000000u;
    }
    return (jint) lrintf(value);
}

static void writePoint(JNIEnv *env, jintArray destination, const float *point) {
    if (destination == NULL) {
        return;
    }

    jint written[3] = {
        cvtss2si(point[0]),
        cvtss2si(point[1]),
        cvtss2si(point[2])
    };

    (*env)->SetIntArrayRegion(env, destination, 0, 3, written);
}

/**
 * Takes the move off a point and then turns it back, which is the matrix transposed.
 *
 * Only three of the four numbers take part. The fourth row and column are read and then never
 * added in, so whatever a fourth number held does not reach the answer.
 */
static void relative(const Matrix *matrix, const float *point, float *into) {
    float moved[3];
    for (int lane = 0; lane < 3; lane++) {
        moved[lane] = point[lane] - matrix->row[3][lane];
    }

    for (int lane = 0; lane < 3; lane++) {
        into[lane] = moved[0] * matrix->row[lane][0]
            + moved[1] * matrix->row[lane][1]
            + moved[2] * matrix->row[lane][2];
    }
}

static void transform(const Matrix *matrix, float x, float y, float z, float *into) {
    for (int lane = 0; lane < ROWS; lane++) {
        into[lane] = x * matrix->row[0][lane]
            + y * matrix->row[1][lane]
            + z * matrix->row[2][lane]
            + matrix->row[3][lane];
    }
}

void matrixTransform(const void *handle, float x, float y, float z, float *into) {
    transform((const Matrix *) handle, x, y, z, into);
}

void matrixCompose(const void *first, const void *second, void *into) {
    Matrix result = *(const Matrix *) first;
    compose(&result, (const Matrix *) second);
    *(Matrix *) into = result;
}

size_t matrixSize(void) {
    return sizeof(Matrix);
}

const float *matrixRows(const void *handle) {
    return &((const Matrix *) handle)->row[0][0];
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_create(JNIEnv *env, jobject self) {
    Matrix *matrix = calloc(1, sizeof(Matrix));
    if (matrix != NULL) {
        setIdentity(matrix);
    }

    setNativeId(env, self, (jlong) (intptr_t) matrix);
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_dispose(JNIEnv *env, jobject self, jlong handle, jboolean immediate) {
    (void) env;
    (void) self;
    (void) immediate;

    free(matrixOf(handle));
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_setIdentity(JNIEnv *env, jobject self, jlong handle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        setIdentity(matrix);
    }
}

/**
 * Replaces the matrix with a move and nothing else.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_setTranslation(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL) {
        return;
    }

    setIdentity(matrix);
    matrix->row[3][0] = (float) x;
    matrix->row[3][1] = (float) y;
    matrix->row[3][2] = (float) z;
    matrix->row[3][3] = 1.0f;
}

/**
 * Moves whatever the matrix already held.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_translate(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL) {
        return;
    }

    matrix->row[3][0] += (float) x;
    matrix->row[3][1] += (float) y;
    matrix->row[3][2] += (float) z;
}

/**
 * Replaces the matrix with a single turn. The client uses these to start a transform.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationX(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        rotationX(matrix, angle);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationZ(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        rotationZ(matrix, angle);
    }
}

/**
 * Turns whatever the matrix already held, so that turns can be chained. The turn goes after what
 * is already there rather than before it.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateX(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        Matrix rotation;
        rotationX(&rotation, angle);
        compose(matrix, &rotation);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateY(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        Matrix rotation;
        rotationY(&rotation, angle);
        compose(matrix, &rotation);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateZ(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        Matrix rotation;
        rotationZ(&rotation, angle);
        compose(matrix, &rotation);
    }
}

/**
 * Turns about the upright axis, which is what the client means when it asks a matrix to rotate
 * without saying about what. This one replaces the matrix, where turning about a named axis
 * chains onto it.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationY(JNIEnv *env, jobject self, jlong handle, jint angle) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix != NULL) {
        rotationY(matrix, angle);
    }
}

/**
 * Takes the other matrix over wholesale.
 *
 * Nothing is combined here despite the name: the matrix is replaced by the one it was given. The
 * client copies a matrix by making an empty one and applying the original to it, which only works
 * because of that.
 */
/**
 * Builds a camera: the world moved so the camera sits at the origin, then turned to face where
 * the camera faces.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_setCamera(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z,
                                  jint aboutX, jint aboutY, jint aboutZ) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL) {
        return;
    }

    setIdentity(matrix);
    matrix->row[3][0] = -(float) x;
    matrix->row[3][1] = -(float) y;
    matrix->row[3][2] = -(float) z;

    /*
     * A camera undoes what it sees rather than doing it, so each turn goes the other way than the
     * same turn would on a model, and they are applied upright first and leaning last.
     */
    Matrix rotation;

    rotationZ(&rotation, aboutZ);
    transpose(&rotation);
    compose(matrix, &rotation);

    rotationY(&rotation, aboutY);
    transpose(&rotation);
    compose(matrix, &rotation);

    rotationX(&rotation, aboutX);
    transpose(&rotation);
    compose(matrix, &rotation);
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_copyFrom(JNIEnv *env, jobject self, jlong handle, jlong other) {
    (void) env;
    (void) self;

    Matrix *matrix = matrixOf(handle);
    Matrix *applied = matrixOf(other);

    if (matrix != NULL && applied != NULL) {
        *matrix = *applied;
    }
}

JNIEXPORT void JNICALL Java_sw3d_Matrix_transformPoint(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z,
                                  jintArray destination) {
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL) {
        return;
    }

    float point[ROWS];
    transform(matrix, (float) x, (float) y, (float) z, point);
    writePoint(env, destination, point);
}

/**
 * Undoes the matrix on the point the array already holds, in place.
 *
 * The fourth number in the array takes part, unlike the three argument form which supplies its
 * own.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_untransformInPlace(JNIEnv *env, jobject self, jlong handle, jintArray destination) {
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL || destination == NULL) {
        return;
    }

    jint held[3];
    (*env)->GetIntArrayRegion(env, destination, 0, 3, held);

    float point[3];
    float moved[3] = {(float) held[0], (float) held[1], (float) held[2]};

    relative(matrix, moved, point);
    writePoint(env, destination, point);
}

/**
 * Undoes the matrix. The move is taken off first and then the turn, which is the matrix
 * transposed, so the fourth row and column take part even though only three numbers come back.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_untransformPoint(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z,
                                   jintArray destination) {
    (void) self;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL) {
        return;
    }

    float moved[3] = {(float) x, (float) y, (float) z};
    float point[3];
    relative(matrix, moved, point);
    writePoint(env, destination, point);
}

/**
 * Turns whatever the array already holds, without moving it.
 *
 * The point handed in is not used. The toolkit reads the three numbers out of the array it was
 * given, transforms those, and writes them back, so a caller that passes a point and an empty
 * array gets nothing it asked for. This is how it behaves and the client was written against it.
 */
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateInPlace(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z,
                                   jintArray destination) {
    (void) self;
    (void) x;
    (void) y;
    (void) z;

    Matrix *matrix = matrixOf(handle);
    if (matrix == NULL || destination == NULL) {
        return;
    }

    jint held[3];
    (*env)->GetIntArrayRegion(env, destination, 0, 3, held);

    float point[ROWS];
    for (int lane = 0; lane < ROWS; lane++) {
        point[lane] = (float) held[0] * matrix->row[0][lane]
            + (float) held[1] * matrix->row[1][lane]
            + (float) held[2] * matrix->row[2][lane];
    }

    writePoint(env, destination, point);
}
