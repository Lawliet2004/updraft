#!/usr/bin/env bash
# Downloads the native speech library and checks it against a pinned hash.
# The crate would download the same file by itself, but without any check, so
# .cargo/config.toml makes it use this folder instead. Run this once.
# On Windows, run it in Git Bash.
set -euo pipefail
cd "$(dirname "$0")/.."
version=2.0.4
dir=target/speech-libs
mkdir -p "$dir"

fetch() { # <archive> <sha256>
    [ -f "$dir/$1" ] && echo "$2  $dir/$1" | sha256sum -c --quiet - && return
    curl -sSfL --retry 3 -o "$dir/$1.part" \
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$version/$1"
    echo "$2  $dir/$1.part" | sha256sum -c --quiet -
    mv "$dir/$1.part" "$dir/$1"
}
linux() {
    fetch "sherpa-onnx-v$version-linux-x64-static-lib.tar.bz2" \
        26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed
}
windows() {
    local name=sherpa-onnx-v$version-win-x64-shared-MT-Release-lib
    fetch "$name.tar.bz2" 895a0160132486804490370626028fc97eac9c2fa3fcf6284b838ebbe4d15050
    # The installer needs the DLLs before the app is compiled.
    mkdir -p "$dir/windows"
    tar --no-same-owner -xjf "$dir/$name.tar.bz2" -C "$dir/windows" --strip-components=2 "$name/lib"
}

case ${1:-$(uname -s)} in
    Linux | linux) linux ;;
    MINGW* | MSYS* | windows) windows ;;
    *) echo "No speech library is set up for $(uname -s) yet." >&2; exit 1 ;;
esac
