#!/usr/bin/env sh
# Otoha 音羽输入法跨平台自托管安装与卸载脚本（Linux / macOS，不依赖系统包管理器）。
#
# 用法：
#   curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh
#   sh install.sh [--yes] [--version <ver>] [--no-sudo] [--offline] [--offline-dir <dir>] [--uninstall]
#
# 许可证：GPL-3.0-or-later
set -eu

OTOHA_DEFAULT_VERSION="0.4.2-rc.1"
OTOHA_DEFAULT_MODEL_ID="otoha-20261205h"
OTOHA_DEFAULT_MODEL_FILENAME="otoha-20261205h.omp"
OTOHA_DEFAULT_MODEL_URL="https://otoha-updates.xyber-nova.space/models/otoha-20261205h.omp"
OTOHA_DEFAULT_MODEL_SHA256="88787c3ff934dcd6dbaebfdbf577bb1b00b93c45226069dcb9e308a94938b9f0"

OTOHA_PRIMARY_RELEASE_BASE="${OTOHA_RELEASE_BASE_URL:-https://otoha-updates.xyber-nova.space/releases}"
OTOHA_FALLBACK_RELEASE_BASE="https://github.com/sakura-madoromi/otoha-ime/releases/download"
OTOHA_HOME="${OTOHA_HOME:-$HOME/.otoha}"
OTOHA_BIN_DIR="${OTOHA_BIN_DIR:-$HOME/.local/bin}"

VERSION="$OTOHA_DEFAULT_VERSION"
ASSUME_YES=0
OFFLINE_MODE=0
OFFLINE_DIR=""
NO_SUDO=0
DO_UNINSTALL=0

usage() {
  cat <<'EOF'
Otoha 音羽输入法安装程序（Linux / macOS）

用法：
  install.sh [选项]

选项：
  -y, --yes              跳过交互确认（通过管道执行时默认启用）
  --version <ver>        指定安装版本号（默认：0.4.2-rc.1）
  --no-sudo              Linux 纯用户态安装（将 libotoha.so 放在 ~/.otoha/fcitx5 并写 environment.d）
  --offline              纯离线模式（安装基础模型，关闭启动后自动联网追新）
  --offline-dir <dir>    从本地目录读取离线归档与 .omp 基础模型包，不访问网络
  --uninstall            卸载由本脚本安装的 Otoha 程序、服务与插件（保留用户模型与词库）
  -h, --help             显示帮助信息
EOF
}

log_info() {
  printf '==> %s\n' "$*"
}

log_warn() {
  printf '警告：%s\n' "$*" >&2
}

log_err() {
  printf '错误：%s\n' "$*" >&2
}

die() {
  log_err "$@"
  exit 1
}

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    die "缺少必需命令：$1，请先安装后再重试"
  fi
}

calc_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    die "缺少 sha256sum 或 shasum 命令，无法校验文件完整性"
  fi
}

download_file() {
  url="$1"
  out="$2"
  tmp_out="${out}.part.$$"
  rm -f "$tmp_out"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 --connect-timeout 15 --progress-bar "$url" -o "$tmp_out" || {
      rm -f "$tmp_out"
      return 1
    }
  elif command -v wget >/dev/null 2>&1; then
    wget -q --show-progress --tries=3 --timeout=15 -O "$tmp_out" "$url" || {
      rm -f "$tmp_out"
      return 1
    }
  else
    die "缺少 curl 或 wget 命令，无法下载安装包"
  fi
  mv -f "$tmp_out" "$out"
}

fetch_release_asset() {
  ver="$1"
  filename="$2"
  dest="$3"
  if [ -n "$OFFLINE_DIR" ]; then
    src="$OFFLINE_DIR/$filename"
    [ -f "$src" ] || die "离线目录缺少文件：$src"
    cp -f "$src" "$dest"
    return 0
  fi
  primary="${OTOHA_PRIMARY_RELEASE_BASE}/v${ver}/${filename}"
  fallback="${OTOHA_FALLBACK_RELEASE_BASE}/v${ver}/${filename}"
  if download_file "$primary" "$dest"; then
    return 0
  fi
  log_warn "主镜像下载失败，正在回退至 GitHub Releases：$fallback"
  download_file "$fallback" "$dest" || die "无法下载 $filename（已尝试主镜像与 GitHub Releases）"
}

verify_against_sha256sums() {
  sums_file="$1"
  filename="$2"
  actual_file="$3"
  expected="$(awk -v f="$filename" '$2 == f || $2 == ("*" f) { print tolower($1); exit }' "$sums_file")"
  [ -n "$expected" ] || die "SHA256SUMS.txt 中未找到 $filename 的校验值"
  actual="$(calc_sha256 "$actual_file" | tr 'A-Z' 'a-z')"
  if [ "$actual" != "$expected" ]; then
    die "$filename SHA-256 校验失败（预期 $expected，实际 $actual）"
  fi
  log_info "SHA-256 校验通过：$filename"
}

detect_distro_family() {
  if [ ! -r /etc/os-release ]; then
    echo "unknown"
    return
  fi
  # shellcheck disable=SC1091
  . /etc/os-release
  ids="${ID:-} ${ID_LIKE:-}"
  case "$ids" in
    *arch*|*manjaro*|*endeavouros*|*cachyos*) echo "arch" ;;
    *debian*|*ubuntu*|*mint*|*pop*) echo "debian" ;;
    *fedora*|*rhel*|*centos*|*rocky*|*alma*) echo "fedora" ;;
    *suse*|*opensuse*) echo "suse" ;;
    *) echo "${ID:-unknown}" ;;
  esac
}

detect_fcitx5_sys_addondir() {
  if command -v pkg-config >/dev/null 2>&1; then
    pc_dir="$(pkg-config --variable=addondir Fcitx5Core 2>/dev/null || true)"
    if [ -n "$pc_dir" ] && [ -d "$pc_dir" ]; then
      (cd "$pc_dir" 2>/dev/null && pwd -P) || echo "$pc_dir"
      return 0
    fi
  fi
  arch_gnu="$(uname -m)-linux-gnu"
  for cand in \
    "/usr/lib/${arch_gnu}/fcitx5" \
    "/usr/lib64/fcitx5" \
    "/usr/lib/fcitx5" \
    "/usr/local/lib/fcitx5"; do
    if [ -d "$cand" ]; then
      (cd "$cand" 2>/dev/null && pwd -P) || echo "$cand"
      return 0
    fi
  done
  return 1
}

try_reload_fcitx5() {
  mode="${1:-reload}"
  if [ "$mode" = "restart" ] && [ -x "$OTOHA_HOME/current/bin/otohactl" ]; then
    if "$OTOHA_HOME/current/bin/otohactl" service reload-frontend --restart >/dev/null 2>&1; then
      return 0
    fi
  fi
  if ! command -v fcitx5-remote >/dev/null 2>&1; then
    return 0
  fi
  if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ ! -S "${XDG_RUNTIME_DIR:-/nonexistent}/bus" ]; then
    return 0
  fi
  fcitx5-remote -r >/dev/null 2>&1 || true
}

print_fcitx5_install_hint() {
  family="$1"
  case "$family" in
    debian) log_warn "未检测到 Fcitx5。请先安装输入法框架：sudo apt update && sudo apt install -y fcitx5 fcitx5-config-qt" ;;
    arch)   log_warn "未检测到 Fcitx5。请先安装输入法框架：sudo pacman -S --needed fcitx5 fcitx5-configtool" ;;
    fedora) log_warn "未检测到 Fcitx5。请先安装输入法框架：sudo dnf install -y fcitx5 fcitx5-configtool" ;;
    suse)   log_warn "未检测到 Fcitx5。请先安装输入法框架：sudo zypper install -y fcitx5 fcitx5-configtool" ;;
    *)      log_warn "未检测到 Fcitx5。请先使用发行版包管理器安装 fcitx5 输入法框架。" ;;
  esac
}

has_any_installed_model() {
  xdg_data="${XDG_DATA_HOME:-$HOME/.local/share}"
  for root in "$OTOHA_HOME/models" "$xdg_data/otoha/models"; do
    if [ -d "$root" ]; then
      for complete_file in "$root"/*/COMPLETE; do
        if [ -f "$complete_file" ]; then
          return 0
        fi
      done
    fi
  done
  return 1
}

ensure_linux_base_model() {
  runtime_bin="$1"
  work_dir="$2"
  if has_any_installed_model; then
    log_info "已检测到现有可用模型，跳过重复下载基础模型包。"
    return 0
  fi
  omp_file="$work_dir/$OTOHA_DEFAULT_MODEL_FILENAME"
  if [ -n "$OFFLINE_DIR" ]; then
    src_omp="$OFFLINE_DIR/$OTOHA_DEFAULT_MODEL_FILENAME"
    [ -f "$src_omp" ] || die "离线目录缺少基础模型包：$src_omp"
    cp -f "$src_omp" "$omp_file"
  else
    log_info "正在下载默认自包含基础模型包（$OTOHA_DEFAULT_MODEL_FILENAME，约 59 MiB）..."
    download_file "$OTOHA_DEFAULT_MODEL_URL" "$omp_file" || die "基础模型包下载失败：$OTOHA_DEFAULT_MODEL_URL"
  fi
  actual_sha="$(calc_sha256 "$omp_file" | tr 'A-Z' 'a-z')"
  if [ "$actual_sha" != "$OTOHA_DEFAULT_MODEL_SHA256" ]; then
    die "基础模型包 SHA-256 校验失败（预期 $OTOHA_DEFAULT_MODEL_SHA256，实际 $actual_sha）"
  fi
  mkdir -p "$OTOHA_HOME/models"
  log_info "正在使用内置解包器预解包基础模型至 $OTOHA_HOME/models/$OTOHA_DEFAULT_MODEL_ID ..."
  "$runtime_bin" unpack-omp "$omp_file" "$OTOHA_HOME/models/$OTOHA_DEFAULT_MODEL_ID" >/dev/null
  rm -f "$omp_file"
  log_info "基础模型 $OTOHA_DEFAULT_MODEL_ID 已就绪（只读内置，离线可用）。"
}

write_install_manifest() {
  mode="$1"
  ver="$2"
  addon_dir="$3"
  now_iso="$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || echo '1970-01-01T00:00:00Z')"
  tmp_m="$OTOHA_HOME/install-manifest.json.tmp.$$"
  if [ -n "$addon_dir" ]; then
    addon_json="\"$addon_dir\""
  else
    addon_json="null"
  fi
  cat >"$tmp_m" <<EOF
{
  "schema_version": 1,
  "install_mode": "$mode",
  "current_version": "$ver",
  "fcitx5_addon_dir": $addon_json,
  "updated_at": "$now_iso"
}
EOF
  mv -f "$tmp_m" "$OTOHA_HOME/install-manifest.json"
}

uninstall_linux() {
  log_info "正在卸载 Linux 自托管安装的 Otoha 音羽输入法..."
  if [ -x "$OTOHA_HOME/current/bin/otohactl" ]; then
    "$OTOHA_HOME/current/bin/otohactl" service uninstall >/dev/null 2>&1 || true
  elif command -v otohactl >/dev/null 2>&1; then
    otohactl service uninstall >/dev/null 2>&1 || true
  fi

  manifest="$OTOHA_HOME/install-manifest.json"
  sys_addon=""
  if [ -f "$manifest" ]; then
    sys_addon="$(sed -n 's/^[[:space:]]*"fcitx5_addon_dir"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -n1)"
    install_mode="$(sed -n 's/^[[:space:]]*"install_mode"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -n1)"
    if [ "$install_mode" = "system_addon" ] && [ -n "$sys_addon" ] && [ -f "$sys_addon/libotoha.so" ]; then
      if [ -w "$sys_addon" ]; then
        rm -f "$sys_addon/libotoha.so"
      elif [ "$NO_SUDO" -eq 0 ] && command -v sudo >/dev/null 2>&1; then
        log_info "正在移除系统插件 $sys_addon/libotoha.so（需要 sudo 权限）..."
        sudo rm -f "$sys_addon/libotoha.so" || log_warn "未能移除 $sys_addon/libotoha.so，请手动删除"
      else
        log_warn "请手动删除系统插件：sudo rm -f $sys_addon/libotoha.so"
      fi
    fi
  fi

  xdg_data="${XDG_DATA_HOME:-$HOME/.local/share}"
  xdg_config="${XDG_CONFIG_HOME:-$HOME/.config}"
  rm -f \
    "$OTOHA_BIN_DIR/otoha-runtime" \
    "$OTOHA_BIN_DIR/otohactl" \
    "$OTOHA_BIN_DIR/otoha-studio" \
    "$xdg_data/fcitx5/addon/otoha.conf" \
    "$xdg_data/fcitx5/inputmethod/otoha.conf" \
    "$xdg_data/applications/otoha-studio.desktop" \
    "$xdg_data/icons/hicolor/scalable/apps/otoha-studio.svg" \
    "$xdg_config/autostart/otoha-studio.desktop" \
    "$xdg_config/environment.d/60-otoha-fcitx5.conf"
  rm -rf \
    "$xdg_data/fcitx5/themes/otoha-light" \
    "$xdg_data/fcitx5/themes/otoha-dark" \
    "$OTOHA_HOME"
  try_reload_fcitx5 reload
  log_info "卸载完成。您的用户配置与下载模型保留在 $xdg_config/otoha 与 $xdg_data/otoha，如需彻底清除请手动删除。"
}

install_linux() {
  arch_raw="$(uname -m)"
  case "$arch_raw" in
    x86_64|amd64) arch="x86_64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *) die "暂不支持的 Linux CPU 架构：$arch_raw" ;;
  esac

  family="$(detect_distro_family)"
  log_info "检测到平台：Linux ($arch，发行版家族：$family)"

  if [ -x /usr/bin/otoha-runtime ]; then
    log_warn "检测到 /usr/bin/otoha-runtime（可能由旧版系统包安装）。建议先通过包管理器卸载旧版 otoha，以免与 $OTOHA_BIN_DIR 产生路径冲突。"
  fi

  if ! command -v fcitx5 >/dev/null 2>&1; then
    print_fcitx5_install_hint "$family"
  fi

  work_dir="$(mktemp -d "${TMPDIR:-/tmp}/otoha-install.XXXXXX")"
  trap 'rm -rf "$work_dir"' EXIT

  tarball="otoha-${VERSION}-linux-${arch}.tar.gz"
  log_info "正在获取 Otoha v${VERSION} 便携程序包（$tarball）..."
  fetch_release_asset "$VERSION" "$tarball" "$work_dir/$tarball"
  fetch_release_asset "$VERSION" "SHA256SUMS.txt" "$work_dir/SHA256SUMS.txt"
  verify_against_sha256sums "$work_dir/SHA256SUMS.txt" "$tarball" "$work_dir/$tarball"

  stage_dir="$work_dir/extracted"
  mkdir -p "$stage_dir"
  tar -xzf "$work_dir/$tarball" -C "$stage_dir"

  src_root="$stage_dir"
  if [ ! -f "$src_root/bin/otoha-runtime" ]; then
    for d in "$stage_dir"/*; do
      if [ -d "$d" ] && [ -f "$d/bin/otoha-runtime" ]; then
        src_root="$d"
        break
      fi
    done
  fi
  [ -f "$src_root/bin/otoha-runtime" ] || die "便携归档结构异常：缺少 bin/otoha-runtime"
  [ -f "$src_root/bin/otohactl" ] || die "便携归档结构异常：缺少 bin/otohactl"

  rel_dir="$OTOHA_HOME/releases/$VERSION"
  tmp_rel="$OTOHA_HOME/releases/.installing-${VERSION}.$$"
  mkdir -p "$OTOHA_HOME/releases" "$OTOHA_BIN_DIR"
  rm -rf "$tmp_rel"
  cp -R "$src_root" "$tmp_rel"
  chmod 755 "$tmp_rel/bin/otoha-runtime" "$tmp_rel/bin/otohactl"
  if [ -f "$tmp_rel/bin/otoha-studio" ]; then
    chmod 755 "$tmp_rel/bin/otoha-studio"
  fi
  rm -rf "$rel_dir"
  mv "$tmp_rel" "$rel_dir"

  # 原子翻转 current 软链并暴露到 ~/.local/bin（注意：mv -f 对已有目录软链会把源移进目标目录，必须用 -Tf 或 ln -sfn）
  tmp_link="$OTOHA_HOME/.current.tmp.$$"
  rm -f "$tmp_link"
  ln -s "releases/$VERSION" "$tmp_link"
  if ! mv -Tf "$tmp_link" "$OTOHA_HOME/current" 2>/dev/null; then
    rm -f "$tmp_link"
    ln -sfn "releases/$VERSION" "$OTOHA_HOME/current"
  fi

  ln -sf "$OTOHA_HOME/current/bin/otoha-runtime" "$OTOHA_BIN_DIR/otoha-runtime"
  ln -sf "$OTOHA_HOME/current/bin/otohactl" "$OTOHA_BIN_DIR/otohactl"
  if [ -f "$OTOHA_HOME/current/bin/otoha-studio" ]; then
    ln -sf "$OTOHA_HOME/current/bin/otoha-studio" "$OTOHA_BIN_DIR/otoha-studio"
  fi

  # 安装 Fcitx5 用户级元数据、桌面入口与图标（无需 root）
  xdg_data="${XDG_DATA_HOME:-$HOME/.local/share}"
  xdg_config="${XDG_CONFIG_HOME:-$HOME/.config}"
  mkdir -p \
    "$xdg_data/fcitx5/addon" \
    "$xdg_data/fcitx5/inputmethod" \
    "$xdg_data/fcitx5/themes" \
    "$xdg_data/applications" \
    "$xdg_data/icons/hicolor/scalable/apps"

  if [ -f "$rel_dir/share/fcitx5/addon/otoha.conf" ]; then
    cp -f "$rel_dir/share/fcitx5/addon/otoha.conf" "$xdg_data/fcitx5/addon/otoha.conf"
  fi
  if [ -f "$rel_dir/share/fcitx5/inputmethod/otoha.conf" ]; then
    cp -f "$rel_dir/share/fcitx5/inputmethod/otoha.conf" "$xdg_data/fcitx5/inputmethod/otoha.conf"
  fi
  for theme_name in otoha-light otoha-dark; do
    if [ -d "$rel_dir/share/fcitx5/themes/$theme_name" ]; then
      rm -rf "$xdg_data/fcitx5/themes/$theme_name"
      cp -R "$rel_dir/share/fcitx5/themes/$theme_name" "$xdg_data/fcitx5/themes/$theme_name"
    fi
  done
  if [ -f "$rel_dir/share/applications/otoha-studio.desktop" ]; then
    sed "s|^Exec=.*|Exec=$OTOHA_BIN_DIR/otoha-studio|" \
      "$rel_dir/share/applications/otoha-studio.desktop" > "$xdg_data/applications/otoha-studio.desktop"
  fi
  if [ -f "$rel_dir/share/icons/hicolor/scalable/apps/otoha-studio.svg" ]; then
    cp -f "$rel_dir/share/icons/hicolor/scalable/apps/otoha-studio.svg" \
      "$xdg_data/icons/hicolor/scalable/apps/otoha-studio.svg"
  fi

  # 安装 Fcitx5 共享插件 libotoha.so
  so_src="$rel_dir/lib/fcitx5/libotoha.so"
  sys_addondir="$(detect_fcitx5_sys_addondir || true)"
  install_mode="user_only"
  recorded_addondir="$OTOHA_HOME/fcitx5"
  need_relogin=0

  if [ -f "$so_src" ]; then
    if [ "$NO_SUDO" -eq 0 ] && [ -n "$sys_addondir" ]; then
      if [ -w "$sys_addondir" ]; then
        install -Dm755 "$so_src" "$sys_addondir/libotoha.so"
        install_mode="system_addon"
        recorded_addondir="$sys_addondir"
      elif command -v sudo >/dev/null 2>&1; then
        log_info "正在将 Fcitx5 插件 libotoha.so 安装到 $sys_addondir（仅此单文件需 sudo，便于免注销热重载）..."
        if sudo install -Dm755 "$so_src" "$sys_addondir/libotoha.so"; then
          install_mode="system_addon"
          recorded_addondir="$sys_addondir"
        else
          log_warn "sudo 安装被跳过或失败，自动切换为纯用户态模式（--no-sudo）。"
        fi
      fi
    fi

    if [ "$install_mode" = "user_only" ]; then
      mkdir -p "$OTOHA_HOME/fcitx5" "$xdg_config/environment.d"
      install -Dm755 "$so_src" "$OTOHA_HOME/fcitx5/libotoha.so"
      if [ -n "$sys_addondir" ]; then
        printf 'FCITX_ADDON_DIRS=%s:%s\n' "$OTOHA_HOME/fcitx5" "$sys_addondir" > "$xdg_config/environment.d/60-otoha-fcitx5.conf"
      else
        printf 'FCITX_ADDON_DIRS=%s:/usr/lib/fcitx5\n' "$OTOHA_HOME/fcitx5" > "$xdg_config/environment.d/60-otoha-fcitx5.conf"
      fi
      need_relogin=1
    fi
  else
    log_warn "归档未包含 lib/fcitx5/libotoha.so，已跳过 Fcitx5 插件安装。"
  fi

  write_install_manifest "$install_mode" "$VERSION" "$recorded_addondir"

  # 预解包自包含基础模型（已有模型时跳过重下）
  ensure_linux_base_model "$OTOHA_HOME/current/bin/otoha-runtime" "$work_dir"

  # 配置启动后自动追新模型授权与后台托管服务（仅在尚未做过决定时写入，不覆盖旧版本用户的既有偏好）
  if [ "$OFFLINE_MODE" -eq 1 ]; then
    "$OTOHA_HOME/current/bin/otohactl" update deny --if-undecided >/dev/null 2>&1 || true
  else
    "$OTOHA_HOME/current/bin/otohactl" update consent --if-undecided --allow-check --auto-model=true >/dev/null 2>&1 || true
  fi

  log_info "正在注册并启动后台推理服务与定时更新任务..."
  "$OTOHA_HOME/current/bin/otohactl" service install || log_warn "后台服务自动注册未完成，可稍后手动运行 otohactl service install"

  if [ "$OFFLINE_MODE" -eq 0 ]; then
    log_info "已在后台异步检查并追新最新签名模型包（当前基础模型已可立即打字）..."
    "$OTOHA_HOME/current/bin/otohactl" update tick >/dev/null 2>&1 &
  fi

  if [ "$install_mode" = "system_addon" ]; then
    try_reload_fcitx5 restart
  else
    try_reload_fcitx5 reload
  fi

  # 检测可选 Otoha Studio 运行库（仅提示，不影响打字）
  if [ -f "$OTOHA_HOME/current/bin/otoha-studio" ] && command -v ldconfig >/dev/null 2>&1; then
    if ! ldconfig -p 2>/dev/null | grep -q 'libwebkit2gtk-4\.1\.so\.0'; then
      log_warn "未检测到 libwebkit2gtk-4.1.so.0（可选的 Otoha Studio 图形控制面板依赖，不影响打字与 otohactl）。"
    fi
  fi

  printf '\nOtoha 音羽输入法 v%s 安装完成！\n' "$VERSION"
  printf '  安装目录：%s\n' "$OTOHA_HOME"
  printf '  命令入口：%s/{otohactl,otoha-runtime,otoha-studio}\n' "$OTOHA_BIN_DIR"
  case ":${PATH:-}:" in
    *":$OTOHA_BIN_DIR:"*) ;;
    *) printf '  提示：%s 尚未加入 PATH，建议在 shell 配置中添加 export PATH="%s:$PATH"\n' "$OTOHA_BIN_DIR" "$OTOHA_BIN_DIR" ;;
  esac
  if [ "$need_relogin" -eq 1 ]; then
    printf '  后续步骤：纯用户态模式需注销并重新登录一次桌面会话，再在 Fcitx5 配置中添加「Otoha（音羽）」即可打字。\n'
  else
    printf '  后续步骤：打开 Fcitx5 配置添加「Otoha（音羽）」输入法，即可立即开始中文整句输入。\n'
  fi
}

uninstall_macos() {
  target_app="$HOME/Library/Input Methods/Otoha.app"
  log_info "正在卸载 macOS 自托管安装的 Otoha 音羽输入法..."
  if [ -x "$target_app/Contents/MacOS/otohactl" ]; then
    "$target_app/Contents/MacOS/otohactl" service uninstall >/dev/null 2>&1 || true
  fi
  uid="$(id -u)"
  for label in space.xyber-nova.otoha.runtime space.xyber-nova.otoha.updater space.xyber-nova.otoha.studio; do
    launchctl bootout "gui/${uid}/${label}" >/dev/null 2>&1 || true
    rm -f "$HOME/Library/LaunchAgents/${label}.plist"
  done
  pkill -x Otoha >/dev/null 2>&1 || true
  pkill -x otoha-runtime >/dev/null 2>&1 || true
  rm -rf "$target_app"
  rm -f \
    "$HOME/Library/Caches/otoha/worker.sock" \
    "$OTOHA_BIN_DIR/otoha-runtime" \
    "$OTOHA_BIN_DIR/otohactl" \
    "$OTOHA_BIN_DIR/otoha-studio"
  log_info "已卸载 $target_app（用户配置与下载模型保留在 ~/.config/otoha 与 ~/.local/share/otoha）。"
}

install_macos() {
  arch_raw="$(uname -m)"
  case "$arch_raw" in
    arm64|aarch64) arch="arm64" ;;
    x86_64)
      die "当前官方 macOS 预编译包仅提供 Apple Silicon (arm64) 架构；Intel Mac 请克隆仓库后运行 bash frontends/macos/build.sh 从源码编译安装。"
      ;;
    *) die "暂不支持的 macOS CPU 架构：$arch_raw" ;;
  esac

  log_info "检测到平台：macOS ($arch)"
  work_dir="$(mktemp -d "${TMPDIR:-/tmp}/otoha-install.XXXXXX")"
  trap 'rm -rf "$work_dir"' EXIT

  tarball="Otoha-${VERSION}-macos-${arch}.tar.gz"
  log_info "正在获取 Otoha v${VERSION} 自包含输入法包（$tarball）..."
  fetch_release_asset "$VERSION" "$tarball" "$work_dir/$tarball"
  fetch_release_asset "$VERSION" "SHA256SUMS.txt" "$work_dir/SHA256SUMS.txt"
  verify_against_sha256sums "$work_dir/SHA256SUMS.txt" "$tarball" "$work_dir/$tarball"

  stage_dir="$work_dir/extracted"
  mkdir -p "$stage_dir"
  tar -xzf "$work_dir/$tarball" -C "$stage_dir"
  app_src="$stage_dir/Otoha.app"
  [ -d "$app_src" ] || die "macOS 归档缺少 Otoha.app"

  target_dir="$HOME/Library/Input Methods"
  target_app="$target_dir/Otoha.app"
  mkdir -p "$target_dir" "$OTOHA_BIN_DIR"

  if [ -x "$target_app/Contents/MacOS/otohactl" ]; then
    "$target_app/Contents/MacOS/otohactl" service stop >/dev/null 2>&1 || true
  fi
  pkill -x Otoha >/dev/null 2>&1 || true
  pkill -x otoha-runtime >/dev/null 2>&1 || true
  sleep 0.3

  rm -rf "$target_app"
  mv "$app_src" "$target_app"
  ln -sf "$target_app/Contents/MacOS/otoha-runtime" "$OTOHA_BIN_DIR/otoha-runtime"
  ln -sf "$target_app/Contents/MacOS/otohactl" "$OTOHA_BIN_DIR/otohactl"

  if [ "$OFFLINE_MODE" -eq 1 ]; then
    "$target_app/Contents/MacOS/otohactl" update deny --if-undecided >/dev/null 2>&1 || true
  else
    "$target_app/Contents/MacOS/otohactl" update consent --if-undecided --allow-check --auto-model=true >/dev/null 2>&1 || true
  fi

  log_info "正在注册 macOS launchd 后台推理与更新服务..."
  "$target_app/Contents/MacOS/otohactl" service install || true

  lsreg="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
  if [ -x "$lsreg" ]; then
    "$lsreg" -f "$target_app" >/dev/null 2>&1 || true
  fi
  killall TextInputMenuAgent >/dev/null 2>&1 || true
  killall TextInputSwitcher >/dev/null 2>&1 || true

  if [ "$OFFLINE_MODE" -eq 0 ]; then
    "$target_app/Contents/MacOS/otohactl" update tick >/dev/null 2>&1 &
  fi

  printf '\nOtoha 音羽输入法 v%s 安装完成！（已内置基础模型与 ONNX Runtime）\n' "$VERSION"
  printf '  后续步骤：打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑… → + → 简体中文 → Otoha 音羽输入法」。\n'
}

while [ $# -gt 0 ]; do
  case "$1" in
    -y|--yes) ASSUME_YES=1; shift ;;
    --version)
      [ $# -ge 2 ] || die "--version 需要指定版本号"
      VERSION="${2#v}"
      shift 2
      ;;
    --offline) OFFLINE_MODE=1; shift ;;
    --offline-dir)
      [ $# -ge 2 ] || die "--offline-dir 需要指定目录路径"
      OFFLINE_DIR="$2"
      shift 2
      ;;
    --no-sudo) NO_SUDO=1; shift ;;
    --uninstall) DO_UNINSTALL=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "未知选项：$1（运行 --help 查看用法）" ;;
  esac
done

need_cmd tar
need_cmd uname

os_name="$(uname -s)"
if [ "$DO_UNINSTALL" -eq 1 ]; then
  case "$os_name" in
    Linux) uninstall_linux ;;
    Darwin) uninstall_macos ;;
    *) die "不支持的操作系统：$os_name" ;;
  esac
  exit 0
fi

# 管道非交互执行自动按默认确认推进
if [ ! -t 0 ]; then
  ASSUME_YES=1
fi
if [ "$ASSUME_YES" -eq 0 ]; then
  printf '即将安装 Otoha 音羽输入法 v%s（含自包含基础模型）至本机，是否继续？[Y/n] ' "$VERSION"
  read -r ans || ans="y"
  case "${ans:-y}" in
    y|Y|yes|YES) ;;
    *) echo "已取消安装。"; exit 0 ;;
  esac
fi

case "$os_name" in
  Linux) install_linux ;;
  Darwin) install_macos ;;
  *) die "本脚本仅支持 Linux 与 macOS；Windows 请直接运行 Otoha-Setup-${VERSION}-x64.exe" ;;
esac
