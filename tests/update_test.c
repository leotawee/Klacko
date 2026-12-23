// Signature and version checks of the Windows updater. With two arguments, checks a real file
// against its .sig: update_test ThocKey-X-windows-x64.msi ThocKey-X-windows-x64.msi.sig
#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include "../windows/update.h"

static size_t slurp(const char *path, uint8_t **data) {
    FILE *f = fopen(path, "rb");
    assert(f);
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    *data = malloc(n ? n : 1);
    assert(fread(*data, 1, n, f) == (size_t)n);
    fclose(f);
    return n;
}

int main(int argc, char **argv) {
    if (argc == 3) {
        uint8_t *data, *signature;
        size_t size = slurp(argv[1], &data), signature_size = slurp(argv[2], &signature);
        bool ok = update_signed(data, size, signature, signature_size);
        puts(ok ? "signature valid" : "signature INVALID");
        return !ok;
    }

    assert(version_newer("0.1.11", "0.1.10"));
    assert(version_newer("0.2.0", "0.1.99"));
    assert(version_newer("1.0.0", "0.9.9"));
    assert(!version_newer("0.1.10", "0.1.10"));
    assert(!version_newer("0.1.9", "0.1.10")); // numbers, not text
    const char *bad[] = {"", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1.2.3/..", "1.2.-3", "1..3", "1.2.99999"};
    for (size_t i = 0; i < sizeof bad / sizeof *bad; i++) assert(!version_newer(bad[i], "0.0.1"));

    // Signed by nobody: a zeroed or short signature never passes. (A good one is checked against a
    // published release with the two-argument form; the private key is not available to tests.)
    uint8_t none[64] = {0};
    assert(!update_signed((const uint8_t *)"package", 7, none, 64));
    assert(!update_signed((const uint8_t *)"package", 7, none, 63));
    puts("update_test: ok");
    return 0;
}
