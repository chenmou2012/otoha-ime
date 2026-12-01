#!/usr/bin/env bash
# OtohaRuntime 守护进程启动封装：按脚本所在目录自动定位同级二进制，兼容系统安装与用户本地开发安装。
set -euo pipefail
umask 077
ulimit -c 0
self_dir="$(cd "$(dirname "$0")" && pwd)"
runtime="${XDG_RUNTIME_DIR:?}/otoha"
mkdir -p "$runtime"
chmod 700 "$runtime"
if [[ -z "${ORT_DYLIB_PATH:-}" && -f "$self_dir/libonnxruntime.so.1.24.4" ]]; then
  export ORT_DYLIB_PATH="$self_dir/libonnxruntime.so.1.24.4"
fi
exec "$self_dir/otoha-runtime" serve --auto "$runtime/worker.sock"
