#!/usr/bin/env bash
WINDEV_TOOLS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
BUCKYOS_REPO="$(git -C "$WINDEV_TOOLS" rev-parse --show-toplevel)"
WINDEV="$(realpath -m "${BUCKYOS_WINDEV_DIR:-$BUCKYOS_REPO/.win-dev}")"
export WINDEV_TOOLS BUCKYOS_REPO WINDEV BUCKYOS_WINDEV_DIR="$WINDEV"
export WINDEV_TARGET=x86_64-pc-windows-msvc
if command -v llvm-config-19 >/dev/null; then
    PATH="$(llvm-config-19 --bindir):$PATH"
fi
export PATH="$WINDEV/bin:$WINDEV/tools/bin:$HOME/.deno/bin:$PATH"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export CARGO_TARGET_DIR="$WINDEV/target"
export XWIN_CACHE_DIR="$WINDEV/cache/xwin"
export XWIN_ARCH=x86_64
export XWIN_CROSS_COMPILER=clang-cl
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="--sysroot=$WINDEV/sysroot"
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-12}"
export CARGO_PROFILE_DEV_INCREMENTAL=false
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export X86_64_PC_WINDOWS_MSVC_OPENSSL_NO_VENDOR=1
export X86_64_PC_WINDOWS_MSVC_OPENSSL_STATIC=1
export VCINSTALLDIR="$XWIN_CACHE_DIR/xwin/crt"
export VSCMD_ARG_TGT_ARCH=x64

windev_require_sdk() {
    local root="$XWIN_CACHE_DIR/xwin"
    if [[ ! -s $root/DONE || ! -s $root/crt/include/vcruntime.h ||
          ! -s $root/sdk/include/um/windows.h || ! -s $root/sdk/include/ucrt/stdio.h ||
          ! -s $root/sdk/lib/um/x86_64/kernel32.lib || ! -s $root/crt/lib/x86_64/msvcrt.lib ]] ||
        ! grep -qx x86_64 "$root/DONE"; then
        echo "Missing Windows x64 SDK/CRT. See $WINDEV_TOOLS/bootstrap.sh --help" >&2
        return 1
    fi
}

windev_crate_version() {
    python3 - "$1/Cargo.lock" "$2" <<'PY'
import sys, tomllib
from pathlib import Path
lock = Path(sys.argv[1])
if not lock.is_file():
    raise SystemExit(f"Missing {lock}. Run bootstrap.sh first.")
versions = [p["version"] for p in tomllib.loads(lock.read_text())["package"] if p["name"] == sys.argv[2]]
if len(versions) != 1:
    raise SystemExit(f"Expected one {sys.argv[2]} in {lock}, found {versions}")
print(versions[0])
PY
}

windev_select_openssl() {
    WINDEV_OPENSSL_CRATE="$(windev_crate_version "$1" openssl-src)" || return 1
    WINDEV_OPENSSL_RELEASE="${WINDEV_OPENSSL_CRATE#*+}"
    export X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR="$WINDEV/openssl-$WINDEV_OPENSSL_CRATE"
}

windev_build() {
    windev_require_sdk
    windev_select_openssl "$PWD"
    if [[ ! -s $X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR/lib/libcrypto.lib ]]; then
        echo "Missing Windows OpenSSL $WINDEV_OPENSSL_RELEASE. Run bootstrap.sh first." >&2
        return 1
    fi
    BUCKYOS_GIT_COMMIT="$(git rev-parse --short=12 HEAD)"
    BUCKYOS_GIT_BRANCH="$(git branch --show-current)"
    export BUCKYOS_GIT_COMMIT BUCKYOS_GIT_BRANCH VERSION VERSION_EXTEND="dev.$BUCKYOS_GIT_COMMIT"
    export BUCKYOS_BUILD_DATE="$(date -u +%F)" BUCKYOS_BUILD_TIMESTAMP="$(date -u +%FT%TZ)"
    cargo xwin build --locked --offline --target "$WINDEV_TARGET" --keep-going "$@"
}
