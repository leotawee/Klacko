// Feeds wav_read good and broken files. Run with `make test`.
#include <assert.h>
#include "../src/wav.h"

static FILE *wav(unsigned tag, unsigned ch, unsigned bits, unsigned data, unsigned claimed, size_t cut) {
    unsigned char b[128] = "RIFF....WAVEfmt ";
    unsigned fmt = tag == 0xFFFE ? 40 : 16;
    b[16] = fmt; b[20] = tag & 255; b[21] = tag >> 8; b[22] = ch;
    b[24] = 0x44; b[25] = 0xAC; // 44100
    b[34] = bits;
    if (tag == 0xFFFE) b[44] = 1; // sub-format: PCM
    unsigned char *d = b + 20 + fmt;
    memcpy(d, "data", 4);
    d[4] = claimed;
    for (unsigned i = 0; i < data; i++) d[8 + i] = 0x40;
    FILE *f = tmpfile();
    fwrite(b, 1, 28 + fmt + data - cut, f);
    rewind(f);
    return f;
}

static size_t frames_of(FILE *f) {
    float *pcm;
    size_t frames;
    unsigned rate = 0;
    bool ok = wav_read(f, &pcm, &frames, &rate);
    assert(ok == (pcm != NULL));
    if (ok) assert(rate == 44100 && pcm[0] == pcm[1]);
    free(pcm);
    return ok ? frames : 0;
}

int main(void) {
    assert(frames_of(wav(1, 1, 16, 8, 8, 0)) == 4);       // mono 16-bit
    assert(frames_of(wav(1, 2, 16, 8, 8, 0)) == 2);       // stereo 16-bit
    assert(frames_of(wav(1, 2, 32, 16, 16, 0)) == 2);     // 32-bit integer
    assert(frames_of(wav(3, 1, 32, 8, 8, 0)) == 2);       // float
    assert(frames_of(wav(0xFFFE, 1, 16, 8, 8, 0)) == 4);  // extensible
    assert(frames_of(wav(1, 1, 16, 8, 200, 0)) == 0);     // data chunk longer than the file
    assert(frames_of(wav(1, 1, 16, 8, 8, 4)) == 0);       // truncated
    assert(frames_of(wav(1, 1, 16, 0, 0, 0)) == 0);       // no samples
    assert(frames_of(wav(1, 3, 16, 8, 8, 0)) == 0);       // too many channels
    assert(frames_of(wav(1, 1, 24, 8, 8, 0)) == 0);       // unsupported depth
    assert(frames_of(wav(2, 1, 16, 8, 8, 0)) == 0);       // unsupported codec
    assert(frames_of(NULL) == 0);
    puts("wav_test: ok");
}
