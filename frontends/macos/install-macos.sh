#!/usr/bin/env bash
# Otoha 音羽输入法 macOS 发行包一键安装脚本（面向直接下载归档的非 Homebrew 用户）。
# 安装 Otoha.app（输入法）与 Otoha Studio.app（控制面板），并注册 launchd 后台推理服务。
#
# 用法：
#   bash install-macos.sh [--enable-auto-update]
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

ENABLE_AUTO_UPDATE=0
for arg in "$@"; do
  case "$arg" in
    --enable-auto-update) ENABLE_AUTO_UPDATE=1 ;;
    -h|--help)
      sed -n '2,8p' "$0"
      exit 0
      ;;
    *)
      echo "错误：未知参数：$arg（支持 --enable-auto-update）" >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC_IM_APP="$SCRIPT_DIR/Otoha.app"
SRC_STUDIO_APP="$SCRIPT_DIR/Otoha Studio.app"

TARGET_IM_DIR="$HOME/Library/Input Methods"
TARGET_IM_APP="$TARGET_IM_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：本脚本仅适用于 macOS。" >&2
  exit 1
fi

if [[ ! -d "$SRC_IM_APP" ]]; then
  echo "错误：当前目录下未找到 Otoha.app，请在解压后的发行目录内运行本脚本。" >&2
  exit 1
fi

if [[ ! -f "$SRC_IM_APP/Contents/MacOS/Otoha" ]]; then
  echo "错误：安装包结构不完整，缺少 $SRC_IM_APP/Contents/MacOS/Otoha。" >&2
  exit 1
fi

# 校验宿主机架构与输入法可执行文件架构是否匹配，兼容 Universal 二进制。
HOST_ARCH="$(uname -m)"
if command -v lipo >/dev/null 2>&1; then
  BIN_ARCHS="$(lipo -archs "$SRC_IM_APP/Contents/MacOS/Otoha" 2>/dev/null || true)"
  if [[ -n "$BIN_ARCHS" && " $BIN_ARCHS " != *" $HOST_ARCH "* ]]; then
    echo "错误：架构不匹配。当前设备架构为 ${HOST_ARCH}，但 Otoha.app 仅包含：${BIN_ARCHS}。请下载对应架构的发行包。" >&2
    exit 1
  fi
fi

# 在目标应用同目录下先拷贝到临时目录，再执行原子替换，避免升级中途中断留下半成品。
CLEANUP_PATHS=()
cleanup_temp() {
  for p in "${CLEANUP_PATHS[@]+"${CLEANUP_PATHS[@]}"}"; do
    rm -rf "$p" 2>/dev/null || true
  done
}
trap cleanup_temp EXIT

atomic_replace_app() {
  local src="$1"
  local dst="$2"
  local parent
  parent="$(dirname "$dst")"
  local base
  base="$(basename "$dst")"
  mkdir -p "$parent"

  local stage_dir
  stage_dir="$(mktemp -d "$parent/.otoha-stage.XXXXXX")"
  CLEANUP_PATHS+=("$stage_dir")
  local staged_app="$stage_dir/$base"
  cp -R "$src" "$staged_app"
  xattr -dr com.apple.quarantine "$staged_app" >/dev/null 2>&1 || true

  local backup_app=""
  if [[ -e "$dst" ]]; then
    backup_app="$parent/.${base}.old.$$"
    rm -rf "$backup_app"
    mv "$dst" "$backup_app"
    CLEANUP_PATHS+=("$backup_app")
  fi

  if ! mv "$staged_app" "$dst"; then
    if [[ -n "$backup_app" && -e "$backup_app" ]]; then
      mv "$backup_app" "$dst" || true
    fi
    echo "错误：原子替换 $dst 失败，已尝试恢复原有版本。" >&2
    exit 1
  fi

  if [[ -n "$backup_app" ]]; then
    rm -rf "$backup_app"
  fi
  rm -rf "$stage_dir"
}

echo "==> [1/4] 停止旧版 Otoha Studio、输入法与后台守护进程（如有）..."
if [[ -x "$TARGET_IM_APP/Contents/MacOS/otohactl" ]]; then
  "$TARGET_IM_APP/Contents/MacOS/otohactl" service stop >/dev/null 2>&1 || true
elif [[ -x "$LOCAL_BIN/otohactl" ]]; then
  "$LOCAL_BIN/otohactl" service stop >/dev/null 2>&1 || true
fi
pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "==> [2/4] 安装 Otoha.app 至 $TARGET_IM_APP ..."
mkdir -p "$TARGET_IM_DIR" "$LOCAL_BIN"
atomic_replace_app "$SRC_IM_APP" "$TARGET_IM_APP"

ln -sf "$TARGET_IM_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
ln -sf "$TARGET_IM_APP/Contents/MacOS/otohactl" "$LOCAL_BIN/otohactl"

if [[ -d "$SRC_STUDIO_APP" ]]; then
  if [[ -w "/Applications" ]]; then
    TARGET_STUDIO_APP="/Applications/Otoha Studio.app"
  else
    mkdir -p "$HOME/Applications"
    TARGET_STUDIO_APP="$HOME/Applications/Otoha Studio.app"
  fi
  echo "==> [3/4] 安装 Otoha Studio.app 至 $TARGET_STUDIO_APP ..."
  atomic_replace_app "$SRC_STUDIO_APP" "$TARGET_STUDIO_APP"
else
  echo "==> [3/4] 未检测到 Otoha Studio.app，跳过控制面板安装。"
fi

echo "==> [4/4] 注册 macOS launchd 后台推理服务并刷新系统输入法列表..."
"$TARGET_IM_APP/Contents/MacOS/otohactl" service install || true
if [[ "$ENABLE_AUTO_UPDATE" -eq 1 ]]; then
  echo "    已显式传入 --enable-auto-update，正在开启在线更新检测与模型自动更新..."
  "$TARGET_IM_APP/Contents/MacOS/otohactl" update consent --allow-check --auto-model=true --if-undecided >/dev/null 2>&1 || true
fi

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$TARGET_IM_APP" >/dev/null 2>&1 || true
fi
if ! "$TARGET_IM_APP/Contents/MacOS/Otoha" --register-input-source "$TARGET_IM_APP"; then
  echo "警告：自动注册输入源失败，请在系统设置中手动添加或注销后重新登录。" >&2
fi
killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true
# 注册与菜单栏刷新后再次清理可能被 TextInputMenuAgent 竞态拉起的旧输入法进程。
pkill -x Otoha 2>/dev/null || true

if [[ "$ENABLE_AUTO_UPDATE" -eq 1 ]]; then
  "$TARGET_IM_APP/Contents/MacOS/otohactl" update run >/dev/null 2>&1 &
fi

echo
echo "安装完成！"
if [[ "$ENABLE_AUTO_UPDATE" -eq 0 ]]; then
  echo "隐私说明：默认保持纯离线未决态，不会在未经同意的情况下发起联网更新检查；如需开启自动更新，可在 Otoha Studio 中授权或重跑脚本并附加 --enable-auto-update。"
fi
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
