#ifndef SW3D_RECIPROCAL_H
#define SW3D_RECIPROCAL_H

#include <stdint.h>
#include <string.h>

extern const uint16_t RECIPROCAL_MANTISSAS_4096[4096];
extern const uint16_t INVERSE_ROOT_8192[8192];

static inline uint32_t reciprocalBitsOf(float value) {
    uint32_t held;
    memcpy(&held, &value, sizeof held);
    return held;
}

static inline float reciprocalFloatOf(uint32_t held) {
    float value;
    memcpy(&value, &held, sizeof value);
    return value;
}

/**
 * Revision 647 x86_64 RCPPS approximation (12-bit mantissa index, 4096 bins).
 */
static inline float approximateReciprocal(float value) {
    uint32_t bits = reciprocalBitsOf(value);
    uint32_t exponent = (bits >> 23) & 255u;
    uint32_t sign = bits & 0x80000000u;

    if (exponent == 0u) {
        return reciprocalFloatOf(sign | 0x7F800000u);
    }
    if (exponent == 255u && (bits & 0x7FFFFFu) != 0u) {
        return reciprocalFloatOf(bits | 0x00400000u);
    }
    if (exponent >= 253u) {
        return reciprocalFloatOf(sign);
    }
    return reciprocalFloatOf(
        sign | ((253u - exponent) << 23) | ((uint32_t) RECIPROCAL_MANTISSAS_4096[(bits >> 11) & 4095u] << 11)
    );
}

/**
 * Revision 647 x86_64 RSQRTSS approximation (even/odd exponent x 12-bit mantissa, 8192 bins).
 */
static inline float approximateInverseRoot(float value) {
    uint32_t bits = reciprocalBitsOf(value);
    uint32_t exponent = (bits >> 23) & 255u;

    if (exponent == 0u) {
        return reciprocalFloatOf((bits & 0x80000000u) | 0x7F800000u);
    }
    if ((bits & 0x80000000u) != 0u || (exponent == 255u && (bits & 0x7FFFFFu) != 0u)) {
        return reciprocalFloatOf(0xFFC00000u);
    }
    if (exponent == 255u) {
        return 0.0f;
    }
    int32_t e = (int32_t) exponent - 127;
    uint32_t index = (((uint32_t) e & 1u) << 12) | ((bits >> 11) & 4095u);
    uint32_t outExp = (uint32_t) (126 - (e >> 1));
    uint32_t mantissa = ((uint32_t) INVERSE_ROOT_8192[index] << 11) & 0x7FFFFFu;
    return reciprocalFloatOf((outExp << 23) | mantissa);
}

#endif
