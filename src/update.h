// The two decisions the updater rests on, kept free of windows.h so `make test` runs them.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include "../third_party/monocypher/monocypher-ed25519.h"

// kUpdateKey of the macOS app (src/ThockApp.swift), decoded. The private half signs releases.
static const uint8_t UPDATE_KEY[32] = {
    0x05, 0xb2, 0x6c, 0xed, 0xe9, 0x38, 0x36, 0x3f, 0x81, 0x96, 0xa7, 0xb9, 0xcc, 0x5c, 0x7d, 0x55,
    0xc8, 0xf5, 0xad, 0x97, 0xc7, 0x7e, 0xcf, 0x3e, 0x17, 0xcc, 0x28, 0x0e, 0x08, 0x82, 0x22, 0xaf,
};

// A package is installed only when its .sig matches: a stolen GitHub account cannot ship code.
static bool update_signed(const uint8_t *data, size_t size, const uint8_t *signature, size_t signature_size) {
    return signature_size == 64 && !crypto_ed25519_check(signature, UPDATE_KEY, data, size);
}

// "1.2.3" into numbers. Anything else is refused: the text goes into file names and URLs.
static bool version_parse(const char *text, unsigned part[3]) {
    for (int i = 0; i < 3; i++) {
        if (*text < '0' || *text > '9') return false;
        part[i] = 0;
        while (*text >= '0' && *text <= '9') {
            part[i] = part[i] * 10 + (unsigned)(*text++ - '0');
            if (part[i] > 65535) return false; // the most a version field of an MSI holds
        }
        if (i < 2 && *text++ != '.') return false;
    }
    return !*text;
}

static bool version_newer(const char *candidate, const char *current) {
    unsigned a[3], b[3];
    if (!version_parse(candidate, a) || !version_parse(current, b)) return false;
    for (int i = 0; i < 3; i++)
        if (a[i] != b[i]) return a[i] > b[i];
    return false;
}
