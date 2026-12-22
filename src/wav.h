// WAV reader shared by the macOS and Windows engines. PCM 16/32-bit or float32, mono or
// stereo (also as WAVE_FORMAT_EXTENSIBLE), decoded to interleaved float stereo.
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static unsigned le16(const unsigned char *p) { return p[0] | p[1] << 8; }
static unsigned le32(const unsigned char *p) {
    return (unsigned)p[0] | p[1] << 8 | p[2] << 16 | (unsigned)p[3] << 24;
}

// Takes ownership of f (NULL is fine). On success the caller frees *pcm; on failure it is NULL.
static bool wav_read(FILE *f, float **pcm, size_t *frames, unsigned *rate) {
    *pcm = NULL;
    *frames = 0;
    if (!f) return false;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    unsigned char *file = n > 11 ? malloc(n) : NULL;
    bool ok = file && fread(file, 1, n, f) == (size_t)n &&
              !memcmp(file, "RIFF", 4) && !memcmp(file + 8, "WAVE", 4);
    fclose(f);

    unsigned ch = 0, bits = 0, tag = 0;
    bool have_data = false;
    for (size_t o = 12; ok && o + 8 <= (size_t)n;) {
        const unsigned char *chunk = file + o;
        size_t sz = le32(chunk + 4);
        if (sz > (size_t)n - o - 8) break;

        if (!memcmp(chunk, "fmt ", 4) && sz >= 16) {
            tag = le16(chunk + 8);
            ch = le16(chunk + 10);
            *rate = le32(chunk + 12);
            bits = le16(chunk + 22);
            // WAVE_FORMAT_EXTENSIBLE keeps the real format at the start of the sub-format
            // GUID, 24 bytes into the format body (which begins after the chunk header).
            if (tag == 0xFFFE && sz >= 40) tag = le16(chunk + 8 + 24);
            ok = (tag == 1 || tag == 3) && ch >= 1 && ch <= 2 && (bits == 16 || bits == 32) && *rate;
        } else if (!memcmp(chunk, "data", 4)) {
            if (!ch) break;
            *frames = sz / (ch * bits / 8);
            *pcm = *frames ? malloc(*frames * 2 * sizeof **pcm) : NULL;
            for (size_t i = 0; *pcm && i < *frames * 2; i++) {
                const unsigned char *p = chunk + 8 + (i / 2 * ch + (ch == 2 ? i % 2 : 0)) * (bits / 8);
                if (bits == 16) (*pcm)[i] = (int16_t)le16(p) / 32768.0f;
                else if (tag == 1) (*pcm)[i] = (int32_t)le32(p) / 2147483648.0f;
                else { uint32_t u = le32(p); memcpy(&(*pcm)[i], &u, 4); }
            }
            have_data = *pcm != NULL;
            break;
        }
        o += 8 + sz + (sz & 1);
    }
    free(file);
    return ok && have_data;
}
