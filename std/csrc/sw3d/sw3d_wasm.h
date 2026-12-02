/*
 * Force-included into every sw3d unit by the rs-lazarus build (`-include sw3d_wasm.h`).
 *
 * sw3d prints diagnostics when environment variables ask for them. In the browser there is no
 * environment and no stderr, so these calls are compiled away rather than pulling WASI stdio
 * imports into sw3d.wasm. The headers come first so their declarations are not macro-expanded.
 */

#ifndef SW3D_WASM_H
#define SW3D_WASM_H

#include <stdio.h>
#include <stdlib.h>
#include <math.h>

#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif

#undef getenv
#define getenv(name) ((char *) 0)
#undef fopen
#define fopen(path, mode) ((FILE *) 0)
#undef fprintf
#define fprintf(...) ((int) 0)
#undef fflush
#define fflush(stream) ((int) 0)

#endif
