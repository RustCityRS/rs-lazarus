/*
 * How a colour meets what is already on the buffer.
 *
 * The client chooses between these per call and passes the alpha in the top byte of the colour,
 * so a fill asked for in the blending mode with no alpha set draws nothing at all.
 */

#include "sw3d.h"

uint32_t blend(uint32_t destination, uint32_t colour, int mode) {
    if (mode == BLEND_OPAQUE) {
        return colour;
    }

    if (mode == BLEND_ADD) {
        /* Revision 647 sw3d.dll SWAR additive blend: saturates R/G/B, wraps A. */
        uint32_t sum = destination + colour;
        uint32_t rb = (colour & 0x00FF00FFu) + (destination & 0x00FF00FFu);
        uint32_t carry = (rb & 0x01000100u) + ((sum - rb) & 0x00010000u);
        return (sum - carry) | (carry - (carry >> 8));
    }

    uint32_t alpha = (colour >> 24) & 0xFF;

    /*
     * Fully opaque is answered without blending. Taken through the sum below it would come back
     * one short of the colour asked for.
     */
    if (alpha == 255) {
        return colour;
    }

    /*
     * Each side is shifted down before they are added, rather than the sum being shifted once.
     * Both lose their fraction, so the result is up to one lower than a single shift would give,
     * and it is lower often enough to see wherever one shape is drawn over another.
     */
    uint32_t inverse = 256 - alpha;
    uint32_t red = ((((colour >> 16) & 0xFF) * alpha) >> 8)
        + ((((destination >> 16) & 0xFF) * inverse) >> 8);
    uint32_t green = ((((colour >> 8) & 0xFF) * alpha) >> 8)
        + ((((destination >> 8) & 0xFF) * inverse) >> 8);
    uint32_t blue = (((colour & 0xFF) * alpha) >> 8)
        + (((destination & 0xFF) * inverse) >> 8);

    return (alpha << 24) | (red << 16) | (green << 8) | blue;
}
