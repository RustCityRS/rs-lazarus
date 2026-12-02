/* NESSIE Whirlpool 3.0, as shipped by rs-crypto. */
#include "whirlpool.c"

static struct NESSIEstruct state;
static unsigned char input[16384];
static unsigned char digest[DIGESTBYTES];

unsigned char *begin(void) {
    NESSIEinit(&state);
    return input;
}

void update(unsigned int length) {
    NESSIEadd(input, length * 8, &state);
}

unsigned char *finish(void) {
    NESSIEfinalize(&state, digest);
    return digest;
}
