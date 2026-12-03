#!/usr/bin/env bash
# 从微软官方 NuGet 包提取独立自包含的 macOS ONNX Runtime 动态库（零 Homebrew 外部依赖）。
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ORT_VER="${ORT_VERSION:-1.24.4}"
ARCH="${1:-$(uname -m)}"

case "$ARCH" in
  arm64|aarch64)
    NUGET_RID="osx-arm64"
    OUT_ARCH="arm64"
    ;;
  x86_64|amd64)
    NUGET_RID="osx-x64"
    OUT_ARCH="x86_64"
    ;;
  *)
    echo "错误：不支持的 macOS 架构：$ARCH（仅支持 arm64 / x86_64）" >&2
    exit 1
    ;;
esac

OUT_DIR="$ROOT/packaging/macos/work/deps/onnxruntime-osx-${OUT_ARCH}-${ORT_VER}"
OUT_DYLIB="$OUT_DIR/libonnxruntime.dylib"
OUT_LICENSE="$OUT_DIR/LICENSE-ONNXRUNTIME-MIT.txt"

if [[ -f "$OUT_DYLIB" ]]; then
  echo "已复用缓存的独立 ONNX Runtime：$OUT_DYLIB"
  exit 0
fi

mkdir -p "$OUT_DIR"
TMP_ZIP="$(mktemp "/tmp/otoha-ort-${ORT_VER}.XXXXXX.zip")"
trap 'rm -f "$TMP_ZIP"' EXIT

NUGET_URL="https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/${ORT_VER}/microsoft.ml.onnxruntime.${ORT_VER}.nupkg"
echo "正在下载微软官方 Microsoft.ML.OnnxRuntime ${ORT_VER}（${NUGET_RID}）..."
curl -fL --retry 3 --retry-delay 2 "$NUGET_URL" -o "$TMP_ZIP"

DYLIB_ENTRY="runtimes/${NUGET_RID}/native/libonnxruntime.dylib"
unzip -p "$TMP_ZIP" "$DYLIB_ENTRY" > "$OUT_DYLIB"
chmod 755 "$OUT_DYLIB"

if unzip -l "$TMP_ZIP" | grep -qE '[[:space:]]LICENSE(\.txt)?$'; then
  LIC_ENTRY="$(unzip -l "$TMP_ZIP" | awk '/[[:space:]]LICENSE(\.txt)?$/{print $4; exit}')"
  unzip -p "$TMP_ZIP" "$LIC_ENTRY" > "$OUT_LICENSE"
fi

# 校验提取产物不依赖任何 Homebrew 或 /usr/local 外部动态库，确保可跨机独立分发
if command -v otool >/dev/null 2>&1; then
  BAD_DEPS="$(otool -L "$OUT_DYLIB" | tail -n +2 | grep -E '/opt/homebrew/|/usr/local/' || true)"
  if [[ -n "$BAD_DEPS" ]]; then
    echo "错误：提取的 libonnxruntime.dylib 仍包含非系统外部依赖：" >&2
    echo "$BAD_DEPS" >&2
    rm -f "$OUT_DYLIB"
    exit 1
  fi
fi

echo "已准备独立 ONNX Runtime：$OUT_DYLIB"
