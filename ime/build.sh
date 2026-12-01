#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
task_deps="${OTOHA_BUILD_DEPS:-$PWD/ime/.deps}"
mkdir -p "$task_deps"
mkdir -p "$task_deps/tmp"
export TMPDIR="${TMPDIR:-$task_deps/tmp}"
if [[ ! -f "$task_deps/librime/src/rime/service.h" ]]; then
  git clone --depth 1 --branch 1.17.0 https://github.com/rime/librime.git "$task_deps/librime"
fi
[[ "$(git -C "$task_deps/librime" rev-parse HEAD)" == 33e78140250125871856cdc5b42ddc6a5fcd3cd4 ]]
if [[ ! -f "$task_deps/json.hpp" ]]; then
  curl -fLsS https://raw.githubusercontent.com/nlohmann/json/v3.12.0/single_include/nlohmann/json.hpp -o "$task_deps/json.hpp"
fi
if [[ ! -f "$task_deps/darts.h" ]]; then
  curl -fLsS https://raw.githubusercontent.com/s-yata/darts-clone/master/include/darts.h -o "$task_deps/darts.h"
fi
echo 'aaf127c04cb31c406e5b04a63f1ae89369fccde6d8fa7cdda1ed4f32dfc5de63  json.hpp' | (cd "$task_deps" && sha256sum -c -)
echo 'acfb9cb7522d4c6a6f6099b981f7f12edb17a9b77fe33b3d38da9c20cd77301a  darts.h' | (cd "$task_deps" && sha256sum -c -)
# Boost headers must be installed, or supplied by OTOHA_BUILD_DEPS/usr/include.
archive="$task_deps/fcitx5-rime-5.1.16.tar.gz"
if [[ ! -f "$archive" ]]; then
  curl -fLsS https://github.com/fcitx/fcitx5-rime/archive/refs/tags/5.1.16.tar.gz -o "$archive.new"
  mv "$archive.new" "$archive"
fi
printf '%s  %s\n' 30cc0a39099dd1b36a2bd291947c137c85eb0339acfabc1412b9e14b70128f66 "$archive" | sha256sum -c -
upstream="$task_deps/fcitx5-rime-otoha-5.1.16"
if [[ -e "$upstream" ]]; then mv "$upstream" "$task_deps/tmp/upstream-$(date +%s%N)"; fi
mkdir -p "$upstream"
tar -xzf "$archive" --strip-components=1 -C "$upstream"
patch -d "$upstream" -p1 --batch < ime/rime/upstream.patch
cmake -S ime/rime -B ime/rime/build -DUPSTREAM="$upstream" -DDEPS="$task_deps" -DCMAKE_BUILD_TYPE=Release
cmake --build ime/rime/build -j "${CMAKE_BUILD_PARALLEL_LEVEL:-8}"
cargo build --locked --release --manifest-path ime/runtime/Cargo.toml
