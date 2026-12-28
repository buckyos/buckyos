#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
windev_require_sdk
workspace="$(realpath "${1:-$BUCKYOS_REPO/src}")"
windev_select_openssl "$workspace"
dest="$X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR"
sdk="$XWIN_CACHE_DIR/xwin"
export TMPDIR="$dest-work"
mkdir -p "$TMPDIR"
cd "$TMPDIR"
cat > link-test.c <<'C'
#include <stdio.h>
#include <openssl/ssl.h>
#include <openssl/rand.h>
int main(void) {
    unsigned char dummy[32];
    SSL_CTX *context = SSL_CTX_new(TLS_method());
    if (!context || RAND_bytes(dummy, sizeof(dummy)) != 1) return 1;
    printf("%s\n", OpenSSL_version(OPENSSL_VERSION));
    SSL_CTX_free(context);
    return 0;
}
C
clang-cl /nologo --target=x86_64-pc-windows-msvc /MD /O2 /c link-test.c /Folink-test.obj \
     "/I$dest/include" "/imsvc$sdk/crt/include" "/imsvc$sdk/sdk/include/ucrt" \
     "/imsvc$sdk/sdk/include/um" "/imsvc$sdk/sdk/include/shared" "/imsvc$sdk/sdk/include/winrt"
"$WINDEV/bin/lld-link" /nologo /subsystem:console /out:link-test.exe link-test.obj \
    "/libpath:$dest/lib" "/libpath:$sdk/crt/lib/x86_64" "/libpath:$sdk/sdk/lib/ucrt/x86_64" \
    "/libpath:$sdk/sdk/lib/um/x86_64" libssl.lib libcrypto.lib gdi32.lib user32.lib crypt32.lib \
    ws2_32.lib advapi32.lib kernel32.lib
file link-test.exe
llvm-readobj --coff-imports link-test.exe > link-test.imports
grep -E 'Name:|^Format:' link-test.imports
grep -q '^Format: COFF-x86-64' link-test.imports
grep -aFq "OpenSSL $WINDEV_OPENSSL_RELEASE " link-test.exe
grep -aFq 'C:/Program Files/Common Files/SSL' link-test.exe
if grep -Eiq 'Name:.*(lib(crypto|ssl)|mingw|libgcc|libstdc)' link-test.imports; then
    echo "Unexpected dynamic dependency in the MSVC smoke test" >&2
    exit 1
fi
