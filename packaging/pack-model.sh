#!/usr/bin/env bash
# 将 Otoha 模型目录与 OLEX v1 经典词库确定性打包为跨平台单一 `.omp`（`tar + zstd`）归档与 `.omp.sha256`。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

usage() {
  cat <<'EOF'
用法：bash packaging/pack-model.sh <模型目录> [词库路径.olex] [输出目录] [额外透传给 pack_omp.py 的参数...]

示例：
  bash packaging/pack-model.sh \
    /path/to/exported-model-dir \
    ~/.local/share/otoha/otoha-lexicon.bin \
    packaging/dist \
    --model-id otoha-20261202a \
    --display-name "Otoha 2026.12 (INT8)"
EOF
}

if [[ $# -lt 1 || "$1" == "-h" || "$1" == "--help" ]]; then
  usage
  exit 1
fi

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
src_dir="$(readlink -f "$1")"
shift

lex_args=()
if [[ $# -ge 1 && "$1" != --* ]]; then
  if [[ -f "$1" ]]; then
    lex_args=(--lexicon "$(readlink -f "$1")")
    shift
  elif [[ "$1" == *.olex || "$1" == *.bin ]]; then
    echo "错误：指定的词库文件不存在：$1" >&2
    exit 1
  fi
fi

out_dir="$repo_root/packaging/dist"
if [[ $# -ge 1 && "$1" != --* ]]; then
  out_dir="$1"
  shift
fi

exec python3 "$repo_root/tools/pack_omp.py" \
  --source "$src_dir" \
  "${lex_args[@]}" \
  --output-dir "$out_dir" \
  "$@"
