#!/usr/bin/env bash
# Otoha 音羽输入法 macOS (Apple Silicon) 终端一键安装脚本（方案 B：终端下载并强制校验 SHA-256，免受浏览器隔离拦截）。
# 用法：
#   curl -fsSL https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/packaging/macos/install-release.sh | bash
# 可选环境变量：
#   OTOHA_REPO=sakura-madoromi/otoha-ime
#   OTOHA_VERSION=v0.4.1   （默认自动获取最新 Release）
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：此安装脚本仅适用于 macOS。" >&2
  exit 1
fi

ARCH_RAW="$(uname -m)"
case "$ARCH_RAW" in
  arm64|aarch64) ARCH="arm64" ;;
  x86_64|amd64)
    echo "错误：当前官方预编译包仅提供 Apple Silicon（arm64，macOS 14+）版本，暂不提供 Intel（x86_64）预编译归档。" >&2
    echo "Intel Mac 请参考仓库 macos/README.md 从源码本地构建安装。" >&2
    exit 1
    ;;
  *)
    echo "错误：不支持的 macOS 处理器架构：$ARCH_RAW" >&2
    exit 1
    ;;
esac

REPO="${OTOHA_REPO:-sakura-madoromi/otoha-ime}"

TAG="${OTOHA_VERSION:-}"
if [[ -z "$TAG" ]]; then
  echo "正在查询 ${REPO} 最新版本..."
  TAG="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
    | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
fi
if [[ -z "$TAG" ]]; then
  echo "错误：无法解析最新 Release 标签，请手动指定 OTOHA_VERSION=vX.Y.Z 后重试。" >&2
  exit 1
fi

VER="${TAG#v}"
ASSET="Otoha-${VER}-macos-${ARCH}.tar.gz"
SUM_ASSET="SHA256SUMS-macos-${ARCH}.txt"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"

TMP_DIR="$(mktemp -d "/tmp/otoha-install.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "正在下载 ${ASSET}（${TAG}）..."
curl -fL --retry 3 --retry-delay 2 "${BASE_URL}/${ASSET}" -o "${TMP_DIR}/${ASSET}"

echo "正在下载并强制校验 SHA-256 清单..."
if ! curl -fL --retry 3 --retry-delay 2 "${BASE_URL}/${SUM_ASSET}" -o "${TMP_DIR}/${SUM_ASSET}"; then
  echo "错误：无法下载校验清单 ${SUM_ASSET}，出于安全考虑已中止安装。" >&2
  exit 1
fi

EXPECTED="$(awk -v f="$ASSET" '$2 == f || $2 == "*"f {print tolower($1); exit}' "${TMP_DIR}/${SUM_ASSET}")"
if [[ ! "$EXPECTED" =~ ^[0-9a-f]{64}$ ]]; then
  echo "错误：校验清单 ${SUM_ASSET} 中缺少 ${ASSET} 的合法 64 位 SHA-256 摘要，已中止安装。" >&2
  exit 1
fi

ACTUAL="$(shasum -a 256 "${TMP_DIR}/${ASSET}" | awk '{print tolower($1)}')"
if [[ "$EXPECTED" != "$ACTUAL" ]]; then
  echo "错误：安装包 SHA-256 校验失败！（期望 ${EXPECTED}，实际 ${ACTUAL}）" >&2
  exit 1
fi
echo "SHA-256 校验通过：${ACTUAL}"

echo "正在解压安装包..."
tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
SRC_DIR="${TMP_DIR}/Otoha-${VER}-macos-${ARCH}"

if [[ ! -d "$SRC_DIR/Otoha.app" || ! -d "$SRC_DIR/Otoha Studio.app" ]]; then
  echo "错误：压缩包结构不完整。" >&2
  exit 1
fi

echo "正在停止旧版 Otoha 进程（如有）..."
pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

IM_DIR="$HOME/Library/Input Methods"
IM_APP="$IM_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"
LA_DIR="$HOME/Library/LaunchAgents"
LA_PLIST="$LA_DIR/dev.otoha.worker.plist"

if [[ -w "/Applications" ]]; then
  STUDIO_DEST="/Applications/Otoha Studio.app"
else
  mkdir -p "$HOME/Applications"
  STUDIO_DEST="$HOME/Applications/Otoha Studio.app"
fi

echo "正在安装输入法至 ${IM_APP} ..."
mkdir -p "$IM_DIR" "$LOCAL_BIN" "$LA_DIR"
rm -rf "$IM_APP"
cp -R "$SRC_DIR/Otoha.app" "$IM_APP"

echo "正在安装控制面板至 ${STUDIO_DEST} ..."
rm -rf "$STUDIO_DEST"
cp -R "$SRC_DIR/Otoha Studio.app" "$STUDIO_DEST"

# 建立单一来源软链接，避免升级后 otoha-runtime 出现双副本版本分裂
ln -sf "$IM_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"

# 显式清除可能残留的隔离属性
xattr -dr com.apple.quarantine "$IM_APP" "$STUDIO_DEST" 2>/dev/null || true

# 配置登录自启 LaunchAgent（预热 otoha-runtime 推理后台）
if [[ -f "$SRC_DIR/dev.otoha.worker.plist" ]]; then
  sed "s|__RUNTIME_BIN__|$IM_APP/Contents/MacOS/otoha-runtime|g" "$SRC_DIR/dev.otoha.worker.plist" > "$LA_PLIST"
  UID_NUM="$(id -u)"
  launchctl bootout "gui/$UID_NUM" "$LA_PLIST" 2>/dev/null || true
  launchctl bootstrap "gui/$UID_NUM" "$LA_PLIST" 2>/dev/null || launchctl load -w "$LA_PLIST" 2>/dev/null || true
fi

# 刷新 LaunchServices 与 TIS 输入源注册
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$IM_APP" "$STUDIO_DEST" >/dev/null 2>&1 || true
fi
if command -v swift >/dev/null 2>&1; then
  swift -e "import Carbon; import Foundation; TISRegisterInputSource(URL(fileURLWithPath: \"$IM_APP\") as CFURL)" >/dev/null 2>&1 || true
fi
killall TextInputMenuAgent TextInputSwitcher 2>/dev/null || true

echo
echo "Otoha 音羽输入法 ${TAG} 安装完成！"
echo "  - 输入法：${IM_APP}"
echo "  - 控制面板：${STUDIO_DEST}"
echo "  - 后台服务：已配置 LaunchAgent 开机自启（dev.otoha.worker）"
echo
echo "接下来："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」添加「Otoha 音羽输入法」"
echo "  2. 打开 Otoha Studio，在「模型管理」中一键下载或导入 .omp 模型包"
