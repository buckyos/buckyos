#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
windev_require_sdk
workspace="$(realpath "${1:-$BUCKYOS_REPO/src}")"
windev_select_openssl "$workspace"
dest="$X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR"
sdk="$XWIN_CACHE_DIR/xwin"
work="$dest-work"
mkdir -p "$work" "$dest/lib" "$dest/include/openssl"
shopt -s nullglob
src=( "$CARGO_HOME"/registry/src/*/openssl-src-"$WINDEV_OPENSSL_CRATE"/openssl )
[[ ${#src[@]} -gt 0 ]] || { echo "Missing openssl-src-$WINDEV_OPENSSL_CRATE in $CARGO_HOME" >&2; exit 1; }
export TMPDIR="$work"
cd "$work"
if [[ ! -f source/Configure ]]; then
  cp -a "${src[0]}" source
fi
cd source
if [[ ! -f Configurations/99-cross-msvc.conf ]]; then
cat > Configurations/99-cross-msvc.conf <<'CONF'
my %targets = (
    "mingw64-msvc-abi" => {
        inherit_from => [ "mingw64" ],
        sys_id => "WIN64A",
        defines => add("OPENSSL_SYS_WIN32", "_CRT_SECURE_NO_DEPRECATE",
                       "_WINSOCK_DEPRECATED_NO_WARNINGS"),
    },
);
CONF
fi
export CC=clang AR=llvm-ar RANLIB=llvm-ranlib
flags=(
    --target=x86_64-pc-windows-msvc -fms-runtime-lib=dll -fms-extensions
    -ffunction-sections -fdata-sections -O2 -Wno-nonportable-include-path
    -isystem "$sdk/crt/include"
    -isystem "$sdk/sdk/include/ucrt"
    -isystem "$sdk/sdk/include/um"
    -isystem "$sdk/sdk/include/shared"
    -isystem "$sdk/sdk/include/winrt"
)
export CFLAGS="${flags[*]}"
if [[ ! -f Makefile || "$WINDEV_TOOLS/openssl-build.sh" -nt Makefile ]]; then
  perl ./Configure mingw64-msvc-abi --prefix=/usr/local --libdir=lib \
    no-asm no-shared no-module no-tests no-comp no-zlib no-zlib-dynamic \
    no-legacy no-ssl3 no-md2 no-rc5 no-weak-ssl-ciphers no-camellia no-idea no-seed no-capieng
fi
make -j4 OPENSSLDIR='C:/Program Files/Common Files/SSL' \
    ENGINESDIR='C:/Program Files/OpenSSL/lib/engines-3' \
    MODULESDIR='C:/Program Files/OpenSSL/lib/ossl-modules' build_libs
for name in libssl libcrypto; do
  llvm-lib "/out:$dest/lib/$name.lib" "/machine:x64" "$name.a"
done
cp -f include/openssl/*.h "$dest/include/openssl/"
cp -f LICENSE.txt "$dest/"
echo "Installed development headers and static libraries in $dest"
"$WINDEV_TOOLS/openssl-check.sh" "$workspace"
