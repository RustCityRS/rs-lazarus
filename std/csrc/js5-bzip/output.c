/* Full BZip2 decoder + output-stage accelerator for 647 js5-bzip.wasm, built from
 * upstream libbzip2 1.0.8 (Julian Seward; see LICENSE in this directory).
 *
 * Adaptations to match stock 647 qe (BZip2Decompressor) 1:1:
 *  1. No BZh1 stream header: Jagex strips the 4-byte "BZh1" header and hardcodes
 *     blockSize100k = 1. decompress_stream initializes DState directly at
 *     BZ_X_BLKHDR_1 with blockSize100k = 1 and a static 100,000-entry tt table.
 *  2. No stream or block CRC verification: stock qe reads and discards the 4 block
 *     CRC bytes and never verifies CRCs. BZ_UPDATE_CRC is defined as a no-op and
 *     decompress_stream drives BZ2_decompress + unRLE_obuf_to_output_FAST directly
 *     without CRC comparison.
 *  3. Immediate stop on 0x17 end-of-stream marker: stock qe.c returns immediately
 *     upon reading byte 23 (0x17) at the start of a block, without requiring the
 *     trailing 5 end-of-stream magic bytes (0x7245385090) or 4-byte combined CRC.
 *     decompress_stream peeks the next 8 bits before entering BZ_X_BLKHDR_1 and
 *     returns immediately when the byte is 0x17.
 *  4. Immediate stop when output fills mid-block: matching qe.c, decompress_stream
 *     loops to another block only when (nblock_used == save_nblock + 1 &&
 *     state_out_len == 0). Otherwise it returns dst_len immediately.
 *  5. Exact fallback on malformed/unusual streams: if BZ2_decompress fails, if
 *     blockRandomised is set, if save_nSelectors >= BZ_MAX_SELECTORS, if input
 *     is truncated before 0x17, or if the BWT chain is damaged (tPos >= readable
 *     or tPos > 0x7fffff), decompress_stream returns -1 without writing to JS dest.
 *     BZip2Decompressor.DecompressBZip2 then runs the 1:1 JS qe.c loop so damaged
 *     or truncated inputs retain stock Java's exact first failure and partial writes.
 */
#include "bzlib_private.h"
#undef BZ_UPDATE_CRC
#define BZ_UPDATE_CRC(crc,ch) ((void)0)

/* The scratch copy contains the decoded prefix. A damaged chain can legally
 * reach an older Java table tail in write_output. Retry that case on the JS table. */
static UInt32 readable;
#undef BZ_GET_FAST_C
#define BZ_GET_FAST_C(ch) do {                \
    if (c_tPos >= readable) return True;      \
    c_tPos = c_tt[c_tPos];                    \
    ch = (UChar)(c_tPos & 0xff);              \
    c_tPos >>= 8;                             \
} while (0)

void bz_internal_error(int errcode) {
    (void)errcode;
    __builtin_trap();
}

#include "randtable.c"
#include "huffman.c"
#include "decompress.c"
#include "bzlib.c"

static unsigned words[6];
static UInt32 full_tt[100000];
static DState full_state;
extern unsigned char __heap_base;
unsigned char *staging(void) { return &__heap_base; }
unsigned *output_state(void) { return words; }

int write_output(UInt32 *table, char *out, unsigned space, int previous, int repeat,
                 int used, int first, unsigned position, int block_length) {
    static DState s;
    static bz_stream stream;
    s.blockRandomised = False;
    s.blockSize100k = 1;
    readable = (unsigned)block_length;
    s.tt = table;
    s.tPos = position;
    s.k0 = (UChar)first;
    s.nblock_used = used;
    s.save_nblock = block_length;
    s.state_out_len = repeat;
    s.state_out_ch = (UChar)previous;
    s.strm = &stream;
    stream.next_out = out;
    stream.avail_out = space;
    if (unRLE_obuf_to_output_FAST(&s)) return 0;
    /* Java's signed right shift would retain the sign of a damaged table word. */
    if (s.tPos > 0x7fffffU) return 0;
    words[0] = s.state_out_ch;
    words[1] = s.state_out_len;
    words[2] = s.nblock_used;
    words[3] = s.k0;
    words[4] = s.tPos;
    words[5] = space - stream.avail_out;
    return 1;
}

int decompress_stream(char *src, unsigned src_len, char *dst, unsigned dst_len) {
    bz_stream stream;
    DState *s = &full_state;

    stream.next_in = src;
    stream.avail_in = src_len;
    stream.total_in_lo32 = 0;
    stream.total_in_hi32 = 0;
    stream.next_out = dst;
    stream.avail_out = dst_len;
    stream.total_out_lo32 = 0;
    stream.total_out_hi32 = 0;
    stream.state = s;
    stream.bzalloc = NULL;
    stream.bzfree = NULL;
    stream.opaque = NULL;

    s->strm = &stream;
    s->state = BZ_X_BLKHDR_1;
    s->state_out_ch = 0;
    s->state_out_len = 0;
    s->blockRandomised = False;
    s->bsBuff = 0;
    s->bsLive = 0;
    s->blockSize100k = 1;
    s->smallDecompress = False;
    s->currBlockNo = 0;
    s->verbosity = 0;
    s->tt = full_tt;
    s->ll16 = NULL;
    s->ll4 = NULL;

    s->save_i = 0;
    s->save_j = 0;
    s->save_t = 0;
    s->save_alphaSize = 0;
    s->save_nGroups = 0;
    s->save_nSelectors = 0;
    s->save_EOB = 0;
    s->save_groupNo = 0;
    s->save_groupPos = 0;
    s->save_nextSym = 0;
    s->save_nblockMAX = 0;
    s->save_nblock = 0;
    s->save_es = 0;
    s->save_N = 0;
    s->save_curr = 0;
    s->save_zt = 0;
    s->save_zn = 0;
    s->save_zvec = 0;
    s->save_zj = 0;
    s->save_gSel = 0;
    s->save_gMinlen = 0;
    s->save_gLimit = NULL;
    s->save_gBase = NULL;
    s->save_gPerm = NULL;

    while (1) {
        /* Peek next 8 bits at BZ_X_BLKHDR_1 to match qe.c returning immediately on 0x17. */
        if (s->bsLive < 8) {
            if (stream.avail_in == 0) return -1;
            s->bsBuff = (s->bsBuff << 8) | ((UInt32)(*((UChar *)(stream.next_in))));
            s->bsLive += 8;
            stream.next_in++;
            stream.avail_in--;
            stream.total_in_lo32++;
        }
        UInt32 next_byte = (s->bsBuff >> (s->bsLive - 8)) & 0xffU;
        if (next_byte == 0x17U) {
            s->bsLive -= 8;
            return (int)(dst_len - stream.avail_out);
        }

        Int32 r = BZ2_decompress(s);
        if (r != BZ_OK || s->state != BZ_X_OUTPUT) return -1;
        if (s->blockRandomised) return -1;
        if (s->save_nSelectors >= BZ_MAX_SELECTORS) return -1;
        if (s->save_nblock < 0 || s->save_nblock > 100000) return -1;

        readable = (UInt32)s->save_nblock;
        if (unRLE_obuf_to_output_FAST(s)) return -1;
        if (s->tPos > 0x7fffffU) return -1;

        if (s->nblock_used == s->save_nblock + 1 && s->state_out_len == 0) {
            s->state = BZ_X_BLKHDR_1;
        } else {
            return (int)(dst_len - stream.avail_out);
        }
    }
}
