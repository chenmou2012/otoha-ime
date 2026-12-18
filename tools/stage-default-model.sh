#!/usr/bin/env bash
# 读取 packaging/default-model.json，校验 SHA-256 并将默认基础 .omp 模型包安全预解包至目标模型目录。
#
# 用法：
#   tools/stage-default-model.sh <target_models_dir> [--runtime-bin <otoha-runtime>] [--cache-dir <dir>]
#
# 环境变量：
#   OTOHA_DEFAULT_OMP_PATH  可选，指向本地已缓存的 .omp 文件路径，免重复联网下载
#   OTOHA_RUNTIME_BIN       可选，指向 otoha-runtime 可执行文件（优先使用其内置纯 Rust unpack-omp，无需系统 zstd）
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "用法：$0 <target_models_dir> [--runtime-bin <otoha-runtime>] [--cache-dir <dir>]" >&2
  exit 2
fi

TARGET_MODELS_DIR="$1"
shift

RUNTIME_BIN="${OTOHA_RUNTIME_BIN:-}"
CACHE_DIR="${OTOHA_MODEL_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/otoha/model-cache}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --runtime-bin)
      [[ $# -ge 2 ]] || { echo "错误：--runtime-bin 需要指定路径" >&2; exit 2; }
      RUNTIME_BIN="$2"
      shift 2
      ;;
    --cache-dir)
      [[ $# -ge 2 ]] || { echo "错误：--cache-dir 需要指定路径" >&2; exit 2; }
      CACHE_DIR="$2"
      shift 2
      ;;
    *)
      echo "未知参数：$1" >&2
      exit 2
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
MANIFEST_PATH="$REPO_ROOT/packaging/default-model.json"

if [[ ! -f "$MANIFEST_PATH" ]]; then
  echo "错误：找不到默认模型清单 $MANIFEST_PATH" >&2
  exit 1
fi

read_json_field() {
  local key="$1"
  if command -v python3 >/dev/null 2>&1; then
    python3 -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))[sys.argv[2]])' "$MANIFEST_PATH" "$key"
  else
    sed -n "s/^[[:space:]]*\"${key}\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" "$MANIFEST_PATH" | head -n1
  fi
}

MODEL_ID="$(read_json_field model_id)"
OMP_FILENAME="$(read_json_field omp_filename)"
DOWNLOAD_URL="$(read_json_field download_url)"
EXPECTED_SHA256="$(read_json_field sha256 | tr 'A-Z' 'a-z')"

if [[ -z "$MODEL_ID" || -z "$OMP_FILENAME" || -z "$DOWNLOAD_URL" || ! "$EXPECTED_SHA256" =~ ^[0-9a-f]{64}$ ]]; then
  echo "错误：默认模型清单字段不完整或 SHA-256 非法：$MANIFEST_PATH" >&2
  exit 1
fi

calc_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    echo "错误：缺少 sha256sum 或 shasum 命令" >&2
    exit 1
  fi
}

OMP_PATH=""
if [[ -n "${OTOHA_DEFAULT_OMP_PATH:-}" ]]; then
  if [[ ! -f "$OTOHA_DEFAULT_OMP_PATH" ]]; then
    echo "错误：OTOHA_DEFAULT_OMP_PATH 指向的文件不存在：$OTOHA_DEFAULT_OMP_PATH" >&2
    exit 1
  fi
  OMP_PATH="$OTOHA_DEFAULT_OMP_PATH"
else
  mkdir -p "$CACHE_DIR"
  OMP_PATH="$CACHE_DIR/$OMP_FILENAME"
  if [[ ! -f "$OMP_PATH" ]]; then
    echo "==> 正在下载默认基础模型包 $OMP_FILENAME ..."
    tmp_dl="${OMP_PATH}.tmp.$$"
    trap 'rm -f "$tmp_dl"' EXIT
    curl -fL --retry 3 --connect-timeout 15 "$DOWNLOAD_URL" -o "$tmp_dl"
    mv -f "$tmp_dl" "$OMP_PATH"
    trap - EXIT
  fi
fi

ACTUAL_SHA256="$(calc_sha256 "$OMP_PATH" | tr 'A-Z' 'a-z')"
if [[ "$ACTUAL_SHA256" != "$EXPECTED_SHA256" ]]; then
  echo "错误：默认模型包 SHA-256 校验失败（预期 $EXPECTED_SHA256，实际 $ACTUAL_SHA256）：$OMP_PATH" >&2
  exit 1
fi

DEST_DIR="$TARGET_MODELS_DIR/$MODEL_ID"
mkdir -p "$TARGET_MODELS_DIR"

if [[ -n "$RUNTIME_BIN" && -x "$RUNTIME_BIN" ]]; then
  echo "==> 使用 otoha-runtime unpack-omp 解包至 $DEST_DIR ..."
  "$RUNTIME_BIN" unpack-omp "$OMP_PATH" "$DEST_DIR"
else
  TMP_DIR="${DEST_DIR}.staging.$$"
  rm -rf "$TMP_DIR"
  mkdir -p "$TMP_DIR"
  trap 'rm -rf "$TMP_DIR"' EXIT

  if command -v zstd >/dev/null 2>&1; then
    # 先完整读取归档列表再检查，避免 set -o pipefail 下 grep -Eq 提前退出触发 SIGPIPE 误判放行
    tar_listing="$(zstd -dc "$OMP_PATH" | tar -tvf -)"
    if printf '%s\n' "$tar_listing" | grep -Eq '(^[lh]|(^|[[:space:]])\.\.(/|$)|[[:space:]]/)'; then
      echo "错误：OMP 归档包含非法路径或符号链接条目，已拒绝解包" >&2
      exit 1
    fi
    zstd -dc "$OMP_PATH" | tar -xf - -C "$TMP_DIR"
  else
    echo "错误：请提供 --runtime-bin <otoha-runtime> 或安装 zstd 以解包 .omp 模型" >&2
    exit 1
  fi

  # 若归档外包单一顶层目录，则剥离之，保证目标目录下直接存在 manifest.json 与 COMPLETE
  SRC_ROOT="$TMP_DIR"
  if [[ ! -f "$SRC_ROOT/manifest.json" ]]; then
    first_sub="$(find "$TMP_DIR" -mindepth 1 -maxdepth 1 -type d | head -n1)"
    if [[ -n "$first_sub" && -f "$first_sub/manifest.json" ]]; then
      SRC_ROOT="$first_sub"
    fi
  fi

  if [[ ! -f "$SRC_ROOT/manifest.json" || ! -f "$SRC_ROOT/COMPLETE" ]]; then
    echo "错误：解包后的模型目录缺少 manifest.json 或 COMPLETE 锚点" >&2
    exit 1
  fi

  rm -rf "$DEST_DIR"
  mv "$SRC_ROOT" "$DEST_DIR"
  rm -rf "$TMP_DIR"
  trap - EXIT
fi

echo "==> 默认基础模型 $MODEL_ID 已就绪：$DEST_DIR"
