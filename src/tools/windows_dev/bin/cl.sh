#!/usr/bin/env bash
set -eu
read -r -a flags <<< "${CXXFLAGS_x86_64_pc_windows_msvc:?run via cargo xwin}"
exec clang-cl "${flags[@]}" -Wno-nonportable-include-path "$@" -Wno-error=sign-compare
