/* TinySoundFont + TinyMidiLoader WASM bridge compiled with `zig cc`.
 * midi_render is adapted from Zorian Medwid's tinymidipcm (MIT).
 * https://github.com/misterhat/tinymidipcm (see LICENSE.md)
 *
 * Exposes a clean C ABI (no stdio, no Emscripten runtime) for synthesizing
 * MIDI tracks to interleaved stereo float32 PCM chunks in the browser.
 */
#define TSF_NO_STDIO
#define TSF_IMPLEMENTATION
#include "tsf.h"

#define TML_NO_STDIO
#define TML_IMPLEMENTATION
#include "tml.h"

#include <stdlib.h>

void *wasm_malloc(size_t size) {
    return malloc(size);
}

void wasm_free(void *ptr) {
    free(ptr);
}

#ifdef SF2_PACKED_LEN
extern const unsigned char sf2_packed_data[];
const unsigned char *sf2_packed_ptr(void) {
    return sf2_packed_data;
}
size_t sf2_packed_len(void) {
    return (size_t)SF2_PACKED_LEN;
}
#else
const unsigned char *sf2_packed_ptr(void) {
    return NULL;
}
size_t sf2_packed_len(void) {
    return 0;
}
#endif

tml_message *midi_render(
    tsf *synth,
    tml_message *msg,
    int channels,
    int sample_rate,
    float *out_buf,
    int out_buf_bytes,
    double *msec_ptr
) {
    int sample_count = out_buf_bytes / (channels * (int)sizeof(float));
    int sample_block = TSF_RENDER_EFFECTSAMPLEBLOCK;
    double msec = *msec_ptr;
    unsigned char *stream = (unsigned char *)out_buf;

    for (; sample_count > 0; sample_count -= sample_block, stream += (sample_block * channels * (int)sizeof(float))) {
        if (sample_block > sample_count) {
            sample_block = sample_count;
        }
        msec += sample_block * (1000.0 / (double)sample_rate);
        for (; msg && msec >= msg->time; msg = msg->next) {
            switch (msg->type) {
                case TML_PROGRAM_CHANGE:
                    tsf_channel_set_presetnumber(synth, msg->channel, msg->program, (msg->channel == 9));
                    break;
                case TML_NOTE_ON:
                    tsf_channel_note_on(synth, msg->channel, msg->key, msg->velocity / 127.0f);
                    break;
                case TML_NOTE_OFF:
                    tsf_channel_note_off(synth, msg->channel, msg->key);
                    break;
                case TML_PITCH_BEND:
                    tsf_channel_set_pitchwheel(synth, msg->channel, msg->pitch_bend);
                    break;
                case TML_CONTROL_CHANGE:
                    tsf_channel_midi_control(synth, msg->channel, msg->control, msg->control_value);
                    break;
                default:
                    break;
            }
        }
        tsf_render_float(synth, (float *)stream, sample_block, 0);
    }

    *msec_ptr = msec;
    return msg;
}
