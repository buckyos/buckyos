#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"

usage() {
    echo "Usage: $0 [--accept-ms-license | --check]"
    echo "Pass --accept-ms-license only if you accept Microsoft's Windows SDK and Visual C++ CRT license terms."
    echo "The first SDK download requires this flag. --check inspects the local cache without downloading or rebuilding."
}

node="$BUCKYOS_REPO/src"
gateway="$BUCKYOS_REPO/../cyfs-gateway/src"
app="$BUCKYOS_REPO/../BuckyOSApp/src-tauri"
[[ $# -le 1 ]] || { usage >&2; exit 2; }
case "${1:-}" in
    -h|--help) usage; exit 0 ;;
    --check)
        windev_require_sdk
        for file in bin/{cl.exe,lib.exe,lld-link,nasm} tools/bin/{cargo-xwin,ninja}; do
            [[ -x $WINDEV/$file ]] || { echo "Missing $WINDEV/$file" >&2; exit 1; }
        done
        compgen -G "$WINDEV/sysroot/lib/rustlib/$WINDEV_TARGET/lib/libstd-*.rlib" >/dev/null ||
            { echo "Missing local Rust standard library for $WINDEV_TARGET" >&2; exit 1; }
        for repo in "$node" "$gateway"; do
            windev_select_openssl "$repo"
            for file in include/openssl/ssl.h lib/{libssl,libcrypto}.lib; do
                [[ -s $X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR/$file ]] ||
                    { echo "Missing $X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR/$file" >&2; exit 1; }
            done
        done
        echo "Found Windows x64 toolchain files in $WINDEV"
        exit 0 ;;
    ''|--accept-ms-license) ;;
    *) usage >&2; exit 2 ;;
esac
if ! windev_require_sdk 2>/dev/null && [[ ${1:-} != --accept-ms-license ]]; then
    usage >&2
    exit 2
fi
[[ -f $gateway/Cargo.toml ]] || { echo "Missing $gateway/Cargo.toml" >&2; exit 1; }

mkdir -p "$WINDEV"
cd "$WINDEV"
mkdir -p bin cache sysroot logs licenses
if [[ ! -x tools/bin/cargo-xwin || ! -x tools/bin/ninja ||
      ! -d tools/cargo_xwin-0.25.0.dist-info || ! -d tools/ninja-1.13.2.dist-info ]]; then
    uv --cache-dir ./cache/uv pip install --target ./tools cargo-xwin==0.25.0 ninja==1.13.2
fi
if [[ ! -x bin/nasm ]] && ! command -v nasm >/dev/null; then
    if [[ ! -x nasm-tools/usr/bin/nasm ]]; then
        compgen -G 'nasm_*_amd64.deb' >/dev/null || apt-get download nasm
        deb=(nasm_*_amd64.deb)
        dpkg-deb --extract "${deb[0]}" nasm-tools
    fi
    ln -sfn ../nasm-tools/usr/bin/nasm bin/nasm
fi
if [[ ! -x bin/nasm ]]; then ln -sfn "$(command -v nasm)" bin/nasm; fi
for tool in cl lib; do
    if [[ ! -x bin/$tool.exe || -L bin/$tool.exe ]]; then
        ln -sfn "$WINDEV_TOOLS/bin/$tool.sh" "bin/$tool.exe"
    fi
done
rustlib="$(rustc --print sysroot)/lib/rustlib"
host="$(rustc -vV | sed -n 's/^host: //p')"
ln -sfn "$rustlib/$host/bin/rust-lld" bin/lld-link

check_std() {
    rustc --crate-name windows_std_check --crate-type lib --sysroot "$WINDEV/sysroot" \
        --target "$WINDEV_TARGET" --emit=metadata --out-dir "$WINDEV/cache" - </dev/null
}
if ! check_std 2>/dev/null; then
    read -r url sha < <(python3 - "$rustlib/multirust-channel-manifest.toml" "$WINDEV_TARGET" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    std = tomllib.load(f)["pkg"]["rust-std"]["target"][sys.argv[2]]
print(std["xz_url"], std["xz_hash"])
PY
    )
    archive=cache/rust-std.tar.xz
    if ! echo "$sha  $archive" | sha256sum --check --status 2>/dev/null; then
        curl --proto '=https' -fsSL --retry 3 "$url" -o "$archive.part"
        echo "$sha  $archive.part" | sha256sum --check
        mv "$archive.part" "$archive"
    fi
    if [[ -d sysroot/lib/rustlib/$WINDEV_TARGET ]]; then
        mv "sysroot/lib/rustlib/$WINDEV_TARGET" "$(mktemp -d cache/previous-std.XXXXXXXX)/"
    fi
    top=${url##*/}
    tar -xJf "$archive" -C sysroot --strip-components=2 "${top%.tar.xz}/rust-std-$WINDEV_TARGET/lib"
    check_std
fi
if ! windev_require_sdk 2>/dev/null; then
    [[ ${1:-} == --accept-ms-license ]] || { usage >&2; exit 2; }
    cargo xwin cache xwin
    windev_require_sdk
fi

fetch_workspace() (
    cd "$1"
    shift
    if [[ -f Cargo.lock ]]; then
        cargo fetch -q --locked --offline "$@" || cargo fetch --locked "$@"
    else
        cargo fetch "$@"
    fi
)
fetch_workspace "$node" --target "$WINDEV_TARGET"
fetch_workspace "$gateway" --target "$WINDEV_TARGET"
if [[ -f $app/Cargo.toml ]]; then fetch_workspace "$app" --target "$WINDEV_TARGET"; fi
ipstack="$(windev_crate_version "$gateway" ipstack)"
for crate in "$CARGO_HOME"/registry/src/*/ipstack-"$ipstack"; do
    fetch_workspace "$crate"
done
prepare_openssl() {
    windev_select_openssl "$1"
    local dest="$X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR"
    if [[ -s $dest/lib/libssl.lib && -s $dest/lib/libcrypto.lib && -s $dest/LICENSE.txt &&
          -s $dest/include/openssl/ssl.h ]] &&
          grep -Fq "OpenSSL $WINDEV_OPENSSL_RELEASE " "$dest/include/openssl/opensslv.h"; then
        "$WINDEV_TOOLS/openssl-check.sh" "$1"
    else
        "$WINDEV_TOOLS/openssl-build.sh" "$1"
    fi
    cp "$dest/LICENSE.txt" "$WINDEV/licenses/openssl-$2.txt"
}
prepare_openssl "$node" buckyos
prepare_openssl "$gateway" gateway
