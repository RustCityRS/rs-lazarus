/* PNG and JPEG decoding for javax.imageio.ImageIO.read and java.awt.Toolkit.createImage
 * (std/src/natives/image.ts). Synchronous, so a decompiled caller needs no await.
 *
 * PNG: the rules of std/src/javax/imageio/png.ts, over zlib (std/csrc/js5-inflate/zlib).
 * JPEG: the Independent JPEG Group's libjpeg 6b (jpeg-6b/), the library Java's JPEG readers are
 * built on, with its default integer IDCT and fancy upsampling. Four components without an
 * Adobe marker are Jagex's YCbCr + alpha, as std/src/java/awt/jpeg.ts decodes them.
 *
 * One image at a time: input() resets a bump allocator over the memory above the static data,
 * and everything a decode allocates is dropped by the next input(). libjpeg's errors trap; the
 * host then instantiates the module again, as a trap leaves the shadow stack pointer lowered.
 */

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include "jpeglib.h"
#include "jerror.h"
#include "zlib.h"

extern unsigned char __heap_base;

static uintptr_t heap_top;

void *malloc(size_t size) {
    uintptr_t at = (heap_top + 15) & ~(uintptr_t)15;
    uintptr_t end = at + size;
    if (end < at) return NULL;
    uintptr_t have = (uintptr_t)__builtin_wasm_memory_size(0) * 65536u;
    if (end > have) {
        uintptr_t pages = (end - have + 65535u) / 65536u;
        if (__builtin_wasm_memory_grow(0, pages) == (size_t)-1) return NULL;
    }
    heap_top = end;
    return (void *)at;
}

void free(void *address) {
    (void)address;
}

static unsigned char *input_bytes;
static unsigned char *output_bytes;
static unsigned image_width, image_height, image_components;
static int last_jpeg_error;

/* The next image's encoded bytes go here. Earlier images' memory is reused. */
unsigned char *input(unsigned length) {
    heap_top = (uintptr_t)&__heap_base;
    output_bytes = NULL;
    image_width = image_height = image_components = 0;
    input_bytes = malloc(length ? length : 1);
    return input_bytes;
}

unsigned char *output(void) { return output_bytes; }
unsigned width(void) { return image_width; }
unsigned height(void) { return image_height; }
unsigned components(void) { return image_components; }
/* libjpeg's message code (jerror.h) for the error that trapped the last JPEG decode. */
int jpeg_error(void) { return last_jpeg_error; }

enum {
    ERR_MEMORY = -1,
    ERR_PNG_HEADER = -2,
    ERR_PNG_FORMAT = -3,
    ERR_PNG_CHUNK = -4,
    ERR_PNG_DATA = -5,
    ERR_PNG_LENGTH = -6,
    ERR_PNG_FILTER = -7,
    ERR_PNG_PALETTE = -8,
    ERR_JPEG_COMPONENTS = -20,
    ERR_JPEG_TYPE = -21,
};

/* One pixel, as straight RGBA bytes (ImageData) or as a little-endian ARGB int (BufferedImage.setRGB). */
static void put_pixel(unsigned char *out, int rgba, unsigned a, unsigned r, unsigned g, unsigned b) {
    if (rgba) {
        out[0] = (unsigned char)r;
        out[1] = (unsigned char)g;
        out[2] = (unsigned char)b;
    } else {
        out[0] = (unsigned char)b;
        out[1] = (unsigned char)g;
        out[2] = (unsigned char)r;
    }
    out[3] = (unsigned char)a;
}

/* ---- PNG (std/src/javax/imageio/png.ts) ------------------------------------------------------ */

#define BE32(p) (((uint32_t)(p)[0] << 24) | ((uint32_t)(p)[1] << 16) | ((uint32_t)(p)[2] << 8) | (uint32_t)(p)[3])
#define TAG_IDAT 0x49444154u
#define TAG_IEND 0x49454e44u
#define TAG_PLTE 0x504c5445u
#define TAG_TRNS 0x74524e53u

static const unsigned char CHANNELS[7] = {1, 0, 3, 1, 2, 0, 4};
static const unsigned char SINGLE_PASS[1][4] = {{0, 0, 1, 1}};
static const unsigned char ADAM7[7][4] = {{0, 0, 8, 8}, {4, 0, 8, 8}, {0, 4, 4, 8}, {2, 0, 4, 4}, {0, 2, 2, 4}, {1, 0, 2, 2}, {0, 1, 1, 2}};

/* PNG section 9.4, the Paeth predictor for one byte of a scanline. */
static unsigned paeth(int left, int above, int corner) {
    int p = left + above - corner;
    int a = p > left ? p - left : left - p;
    int b = p > above ? p - above : above - p;
    int c = p > corner ? p - corner : corner - p;
    if (a <= b && a <= c) return (unsigned)left;
    return (unsigned)(b <= c ? above : corner);
}

/* PNG sections 8 and 9. Each Adam7 pass starts with an empty previous scanline. */
static int unfilter(unsigned char *row, const unsigned char *previous, size_t length, unsigned stride, unsigned filter) {
    if (filter == 0) return 0;
    if (filter > 4) return ERR_PNG_FILTER;
    for (size_t i = 0; i < length; i++) {
        unsigned left = i >= stride ? row[i - stride] : 0;
        unsigned above = previous ? previous[i] : 0;
        unsigned add;
        if (filter == 1) add = left;
        else if (filter == 2) add = above;
        else if (filter == 3) add = (left + above) >> 1;
        else add = paeth((int)left, (int)above, i >= stride && previous ? previous[i - stride] : 0);
        row[i] = (unsigned char)(row[i] + add);
    }
    return 0;
}

/* PNG sections 7.2 and 11.2.3. Sub-byte samples are packed most significant bit first. */
static unsigned sample(const unsigned char *row, size_t at, unsigned depth) {
    if (depth == 8) return row[at];
    if (depth == 16) return ((unsigned)row[at * 2] << 8) | row[at * 2 + 1];
    size_t bit = at * depth;
    return (row[bit >> 3] >> (8 - depth - (bit & 7))) & ((1u << depth) - 1);
}

static voidpf zlib_alloc(voidpf opaque, uInt items, uInt size) {
    (void)opaque;
    if (size != 0 && items > SIZE_MAX / size) return Z_NULL;
    return malloc((size_t)items * size);
}

static void zlib_free(voidpf opaque, voidpf address) {
    (void)opaque;
    (void)address;
}

/* The caller has checked the PNG signature. */
int decode_png(unsigned length, int rgba) {
    const unsigned char *bytes = input_bytes;
    if (length < 33 || BE32(bytes + 8) != 13 || BE32(bytes + 12) != 0x49484452u) return ERR_PNG_HEADER;
    uint32_t width = BE32(bytes + 16), height = BE32(bytes + 20);
    unsigned depth = bytes[24], type = bytes[25];
    unsigned channels = type < 7 ? CHANNELS[type] : 0;
    if (!width || !height || !channels || !(depth == 1 || depth == 2 || depth == 4 || depth == 8 || depth == 16) ||
        (depth < 8 && type != 0 && type != 3) || (depth == 16 && type == 3) || bytes[26] != 0 || bytes[27] != 0 || bytes[28] > 1)
        return ERR_PNG_FORMAT;
    const unsigned char(*passes)[4] = bytes[28] == 0 ? SINGLE_PASS : ADAM7;
    unsigned pass_count = bytes[28] == 0 ? 1 : 7;

    /* Every chunk must be whole before any is used; the last PLTE and tRNS count. */
    const unsigned char *palette = NULL, *alpha = NULL;
    uint32_t palette_length = 0, alpha_length = 0;
    for (uint64_t at = 33; at + 12 <= length;) {
        uint32_t size = BE32(bytes + at), tag = BE32(bytes + at + 4);
        uint64_t start = at + 8;
        at += (uint64_t)size + 12;
        if (at > length) return ERR_PNG_CHUNK;
        if (tag == TAG_IEND) break;
        if (tag == TAG_PLTE) {
            palette = bytes + start;
            palette_length = size;
        } else if (tag == TAG_TRNS) {
            alpha = bytes + start;
            alpha_length = size;
        }
    }
    uint32_t palette_words_length = palette_length / 3;
    uint32_t *palette_words = malloc(palette_words_length * sizeof(uint32_t) + 4);
    if (!palette_words) return ERR_MEMORY;
    for (uint32_t i = 0; i < palette_words_length; i++) {
        unsigned a = alpha && i < alpha_length ? alpha[i] : 255;
        palette_words[i] = (a << 24) | ((uint32_t)palette[3 * i] << 16) | ((uint32_t)palette[3 * i + 1] << 8) | palette[3 * i + 2];
    }
    int transparent = alpha && type != 3 && alpha_length == (type == 0 ? 2u : 6u);
    long key_r = transparent ? (long)(((unsigned)alpha[0] << 8) | alpha[1]) : -1;
    long key_g = transparent && type == 2 ? (long)(((unsigned)alpha[2] << 8) | alpha[3]) : -1;
    long key_b = transparent && type == 2 ? (long)(((unsigned)alpha[4] << 8) | alpha[5]) : -1;

    uint64_t scanline_bytes = 0;
    for (unsigned p = 0; p < pass_count; p++) {
        unsigned x = passes[p][0], y = passes[p][1], dx = passes[p][2], dy = passes[p][3];
        if (x >= width || y >= height) continue;
        uint64_t row_bytes = (((uint64_t)(width - x + dx - 1) / dx) * channels * depth + 7) / 8;
        scanline_bytes += (row_bytes + 1) * ((height - y + dy - 1) / dy);
    }
    if (scanline_bytes + 1 > 0x7fffffffu || (uint64_t)width * height > 0x1fffffffu) return ERR_MEMORY;
    unsigned char *inflated = malloc((size_t)scanline_bytes + 1);
    unsigned char *out = malloc((size_t)width * height * 4);
    if (!inflated || !out) return ERR_MEMORY;

    z_stream stream = {0};
    stream.zalloc = zlib_alloc;
    stream.zfree = zlib_free;
    if (inflateInit(&stream) != Z_OK) return ERR_MEMORY;
    stream.next_out = inflated;
    stream.avail_out = (uInt)scanline_bytes + 1;
    int finished = 0;
    for (uint64_t at = 33; at + 12 <= length && !finished;) {
        uint32_t size = BE32(bytes + at), tag = BE32(bytes + at + 4);
        const unsigned char *start = bytes + at + 8;
        at += (uint64_t)size + 12;
        if (tag == TAG_IEND) break;
        if (tag != TAG_IDAT) continue;
        stream.next_in = start;
        stream.avail_in = size;
        while (stream.avail_in > 0 && stream.avail_out > 0) {
            int ret = inflate(&stream, Z_NO_FLUSH);
            if (ret == Z_STREAM_END) {
                finished = 1;
                break;
            }
            if (ret != Z_OK) {
                if (ret == Z_BUF_ERROR) break;
                return ERR_PNG_DATA;
            }
        }
    }
    if (stream.total_out != scanline_bytes) return ERR_PNG_LENGTH;

    unsigned stride = (channels * depth + 7) / 8, max = (1u << depth) - 1;
    size_t pos = 0;
    for (unsigned p = 0; p < pass_count; p++) {
        unsigned x0 = passes[p][0], y0 = passes[p][1], dx = passes[p][2], dy = passes[p][3];
        if (x0 >= width || y0 >= height) continue;
        size_t row_bytes = (size_t)((((uint64_t)(width - x0 + dx - 1) / dx) * channels * depth + 7) / 8);
        const unsigned char *previous = NULL;
        for (uint32_t y = y0; y < height; y += dy) {
            unsigned filter = inflated[pos++];
            unsigned char *row = inflated + pos;
            pos += row_bytes;
            int error = unfilter(row, previous, row_bytes, stride, filter);
            if (error) return error;
            previous = row;
            size_t at = 0;
            for (uint32_t x = x0; x < width; x += dx, at += channels) {
                unsigned char *pixel = out + ((size_t)y * width + x) * 4;
                unsigned r = sample(row, at, depth);
                if (type == 3) {
                    if (r >= palette_words_length) return ERR_PNG_PALETTE;
                    uint32_t word = palette_words[r];
                    put_pixel(pixel, rgba, word >> 24, (word >> 16) & 255, (word >> 8) & 255, word & 255);
                    continue;
                }
                int gray = type == 0 || type == 4;
                unsigned g = gray ? r : sample(row, at + 1, depth);
                unsigned b = gray ? r : sample(row, at + 2, depth);
                unsigned a = max;
                if (type == 4 || type == 6) a = sample(row, at + channels - 1, depth);
                else if ((long)r == key_r && (gray || ((long)g == key_g && (long)b == key_b))) a = 0;
                if (depth == 8) put_pixel(pixel, rgba, a, r, g, b);
                else
                    /* Math.round(v * 255 / max) */
                    put_pixel(pixel, rgba, (a * 510 + max) / (2 * max), (r * 510 + max) / (2 * max),
                              (g * 510 + max) / (2 * max), (b * 510 + max) / (2 * max));
            }
        }
    }
    output_bytes = out;
    image_width = width;
    image_height = height;
    image_components = channels;
    return 0;
}

/* ---- JPEG (IJG libjpeg 6b) ------------------------------------------------------------------- */

/* jerror.c's manager prints and exits. Here an error records its code and traps. */
static void error_exit(j_common_ptr cinfo) {
    last_jpeg_error = cinfo->err->msg_code;
    __builtin_trap();
}
static void emit_message(j_common_ptr cinfo, int level) { (void)cinfo; (void)level; }
static void output_message(j_common_ptr cinfo) { (void)cinfo; }
static void format_message(j_common_ptr cinfo, char *buffer) { (void)cinfo; buffer[0] = 0; }
static void reset_error_mgr(j_common_ptr cinfo) {
    cinfo->err->num_warnings = 0;
    cinfo->err->msg_code = 0;
}

struct jpeg_error_mgr *jpeg_std_error(struct jpeg_error_mgr *err) {
    err->error_exit = error_exit;
    err->emit_message = emit_message;
    err->output_message = output_message;
    err->format_message = format_message;
    err->reset_error_mgr = reset_error_mgr;
    err->trace_level = 0;
    err->num_warnings = 0;
    err->msg_code = 0;
    err->jpeg_message_table = NULL;
    err->last_jpeg_message = 0;
    err->addon_message_table = NULL;
    err->first_addon_message = 0;
    err->last_addon_message = 0;
    return err;
}

/* The whole file is in memory. Past its end, a fake EOI ends the image as jdatasrc.c does. */
static void init_source(j_decompress_ptr cinfo) { (void)cinfo; }
static void term_source(j_decompress_ptr cinfo) { (void)cinfo; }
static boolean fill_input_buffer(j_decompress_ptr cinfo) {
    static const JOCTET eoi[2] = {0xFF, JPEG_EOI};
    WARNMS(cinfo, JWRN_JPEG_EOF);
    cinfo->src->next_input_byte = eoi;
    cinfo->src->bytes_in_buffer = 2;
    return TRUE;
}
static void skip_input_data(j_decompress_ptr cinfo, long count) {
    struct jpeg_source_mgr *src = cinfo->src;
    if (count <= 0) return;
    if ((size_t)count > src->bytes_in_buffer) {
        (void)fill_input_buffer(cinfo);
        return;
    }
    src->next_input_byte += count;
    src->bytes_in_buffer -= (size_t)count;
}

/* jdcolor.c's YCbCr to RGB tables, for the YCbCr + alpha images libjpeg leaves unconverted. */
static int cr_r[256], cb_b[256], cr_g[256], cb_g[256];
static int ycc_ready;

static void build_ycc_tables(void) {
    for (int i = 0; i < 256; i++) {
        int x = i - 128;
        cr_r[i] = (91881 * x + 32768) >> 16;
        cb_b[i] = (116130 * x + 32768) >> 16;
        cr_g[i] = -46802 * x;
        cb_g[i] = -22554 * x + 32768;
    }
    ycc_ready = 1;
}

static unsigned clamp(int v) { return v < 0 ? 0u : v > 255 ? 255u : (unsigned)v; }

static struct jpeg_decompress_struct cinfo;
static struct jpeg_error_mgr jerr;
static struct jpeg_source_mgr source;

int decode_jpeg(unsigned length, int rgba) {
    last_jpeg_error = 0;
    cinfo.err = jpeg_std_error(&jerr);
    jpeg_create_decompress(&cinfo);
    source.next_input_byte = input_bytes;
    source.bytes_in_buffer = length;
    source.init_source = init_source;
    source.fill_input_buffer = fill_input_buffer;
    source.skip_input_data = skip_input_data;
    source.resync_to_restart = jpeg_resync_to_restart;
    source.term_source = term_source;
    cinfo.src = &source;
    jpeg_read_header(&cinfo, TRUE);
    int n = cinfo.num_components;
    if (n == 4) {
        if (cinfo.saw_Adobe_marker) return ERR_JPEG_TYPE; /* CMYK and YCCK, which Java's reader rejects */
        cinfo.jpeg_color_space = JCS_UNKNOWN;
        cinfo.out_color_space = JCS_UNKNOWN;
        if (!ycc_ready) build_ycc_tables();
    } else if (n == 3) {
        cinfo.out_color_space = JCS_RGB;
    } else if (n == 1) {
        cinfo.out_color_space = JCS_GRAYSCALE;
    } else {
        return ERR_JPEG_COMPONENTS;
    }
    jpeg_start_decompress(&cinfo);
    unsigned w = cinfo.output_width, h = cinfo.output_height;
    if ((uint64_t)w * h > 0x1fffffffu) return ERR_MEMORY;
    unsigned char *out = malloc((size_t)w * h * 4);
    JSAMPROW row = malloc((size_t)w * (unsigned)n);
    if (!out || !row) return ERR_MEMORY;
    while (cinfo.output_scanline < h) {
        unsigned y = cinfo.output_scanline;
        jpeg_read_scanlines(&cinfo, &row, 1);
        unsigned char *pixel = out + (size_t)y * w * 4;
        for (unsigned x = 0; x < w; x++, pixel += 4) {
            const JSAMPLE *s = row + (size_t)x * (unsigned)n;
            if (n == 1) {
                put_pixel(pixel, rgba, 255, s[0], s[0], s[0]);
            } else if (n == 3) {
                put_pixel(pixel, rgba, 255, s[0], s[1], s[2]);
            } else {
                int y0 = s[0], cb = s[1], cr = s[2];
                put_pixel(pixel, rgba, s[3], clamp(y0 + cr_r[cr]), clamp(y0 + ((cb_g[cb] + cr_g[cr]) >> 16)),
                          clamp(y0 + cb_b[cb]));
            }
        }
    }
    jpeg_finish_decompress(&cinfo);
    jpeg_destroy_decompress(&cinfo);
    output_bytes = out;
    image_width = w;
    image_height = h;
    image_components = (unsigned)n;
    return 0;
}
