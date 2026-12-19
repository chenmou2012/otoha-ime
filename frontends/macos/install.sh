#!/usr/bin/env bash
# 构建并安装 Otoha macOS 原生输入法（~/Library/Input Methods/Otoha.app）与 CLI 运行时。
#
# 用法：
#   bash frontends/macos/install.sh [--skip-build] [--enable-auto-update]
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

SKIP_BUILD=0
ENABLE_AUTO_UPDATE=0
for arg in "$@"; do
  case "$arg" in
    --skip-build) SKIP_BUILD=1 ;;
    --enable-auto-update) ENABLE_AUTO_UPDATE=1 ;;
    -h|--help)
      sed -n '2,7p' "$0"
      exit 0
      ;;
    *)
      echo "错误：未知参数：$arg（支持 --skip-build、--enable-auto-update）" >&2
      exit 1
      ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MACOS_DIR="$ROOT/frontends/macos"
BUILD_APP="$MACOS_DIR/build/Otoha.app"
TARGET_DIR="$HOME/Library/Input Methods"
TARGET_APP="$TARGET_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

if [[ "$SKIP_BUILD" -eq 0 || ! -d "$BUILD_APP" ]]; then
  bash "$MACOS_DIR/build.sh"
fi

# 在目标目录内先拷贝到临时目录，再执行原子替换，避免覆盖过程中产生半成品。
CLEANUP_PATHS=()
cleanup_temp() {
  for p in "${CLEANUP_PATHS[@]+"${CLEANUP_PATHS[@]}"}"; do
    rm -rf "$p" 2>/dev/null || true
  done
}
trap cleanup_temp EXIT

echo "正在停止旧版 Otoha Studio、输入法与守护进程（如有）..."
if [[ -x "$TARGET_APP/Contents/MacOS/otohactl" ]]; then
  "$TARGET_APP/Contents/MacOS/otohactl" service stop >/dev/null 2>&1 || true
elif [[ -x "$LOCAL_BIN/otohactl" ]]; then
  "$LOCAL_BIN/otohactl" service stop >/dev/null 2>&1 || true
fi
pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "正在安装至 $TARGET_APP ..."
mkdir -p "$TARGET_DIR" "$LOCAL_BIN"
STAGE_DIR="$(mktemp -d "$TARGET_DIR/.otoha-stage.XXXXXX")"
CLEANUP_PATHS+=("$STAGE_DIR")
cp -R "$BUILD_APP" "$STAGE_DIR/Otoha.app"

BACKUP_APP=""
if [[ -e "$TARGET_APP" ]]; then
  BACKUP_APP="$TARGET_DIR/.Otoha.app.old.$$"
  rm -rf "$BACKUP_APP"
  mv "$TARGET_APP" "$BACKUP_APP"
  CLEANUP_PATHS+=("$BACKUP_APP")
fi

if ! mv "$STAGE_DIR/Otoha.app" "$TARGET_APP"; then
  if [[ -n "$BACKUP_APP" && -e "$BACKUP_APP" ]]; then
    mv "$BACKUP_APP" "$TARGET_APP" || true
  fi
  echo "错误：原子替换 $TARGET_APP 失败，已尝试恢复原有版本。" >&2
  exit 1
fi
if [[ -n "$BACKUP_APP" ]]; then
  rm -rf "$BACKUP_APP"
fi
rm -rf "$STAGE_DIR"

# 以软链暴露到 ~/.local/bin，使命令行与 Otoha.app 共享同一份二进制
ln -sf "$TARGET_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
ln -sf "$TARGET_APP/Contents/MacOS/otohactl" "$LOCAL_BIN/otohactl"

echo "正在注册 macOS launchd 后台推理服务..."
"$TARGET_APP/Contents/MacOS/otohactl" service install || true
if [[ "$ENABLE_AUTO_UPDATE" -eq 1 ]]; then
  echo "已显式传入 --enable-auto-update，正在开启在线更新检测与模型自动更新..."
  "$TARGET_APP/Contents/MacOS/otohactl" update consent --allow-check --auto-model=true --if-undecided >/dev/null 2>&1 || true
fi

# 刷新 LaunchServices 与 TIS 输入源缓存，确保 Info.plist 变更（如 Caps Lock 中英切换能力）立即生效
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$TARGET_APP" >/dev/null 2>&1 || true
fi
if ! "$TARGET_APP/Contents/MacOS/Otoha" --register-input-source "$TARGET_APP"; then
  echo "警告：自动注册输入源失败，请在系统设置中手动添加或注销后重新登录。" >&2
fi
killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true
# 注册与菜单栏刷新后再次清理可能被 TextInputMenuAgent 竞态拉起的旧输入法进程。
pkill -x Otoha 2>/dev/null || true

if [[ "$ENABLE_AUTO_UPDATE" -eq 1 ]]; then
  "$TARGET_APP/Contents/MacOS/otohactl" update run >/dev/null 2>&1 &
fi

echo
echo "安装完成！（已内置纯 Rust 原生推理引擎与基础模型）"
if [[ "$ENABLE_AUTO_UPDATE" -eq 0 ]]; then
  echo "隐私说明：默认保持纯离线未决态，不会在未经同意的情况下发起联网更新检查；如需开启自动更新，可在 Otoha Studio 中授权或重跑脚本并附加 --enable-auto-update。"
fi
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
