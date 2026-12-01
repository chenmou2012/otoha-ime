#!/usr/bin/env bash
# 用户级本地安装脚本（不重启 fcitx5，不修改宿主激活配置）。
# 用法：bash install.sh [可选：模型包路径 .omp 或 OMP v1.0 目录]
# 许可证：GPL-3.0-or-later
set -euo pipefail
umask 077
cd "$(dirname "$0")"

base="${XDG_DATA_HOME:-$HOME/.local/share}/otoha"
private_config="${XDG_CONFIG_HOME:-$HOME/.config}/otoha"
mkdir -p "$base/models" "$private_config" "$HOME/.local/libexec/otoha" \
  "$HOME/.local/share/fcitx5/addon" "$HOME/.local/share/fcitx5/inputmethod" \
  "$HOME/.local/lib/fcitx5" "$HOME/.local/lib/otoha" "$HOME/.local/bin"
chmod 700 "$base" "$private_config"

runtime_bin="$PWD/target/release/otoha-runtime"
if [[ ! -x "$runtime_bin" ]]; then
  echo "错误：未找到 $runtime_bin，请先运行 bash build.sh 或 cargo build --release --locked -p otoha-runtime" >&2
  exit 1
fi

model_arg="${1:-}"
if [[ -n "$model_arg" ]]; then
  "$runtime_bin" check "$model_arg"
  "$runtime_bin" import "$model_arg"
fi

# 原子替换动态库与二进制，避免覆写运行中进程正在映射的 inode
atomic_install() { install -m "$1" "$2" "$3.new"; mv -f "$3.new" "$3"; }
atomic_install 755 "$runtime_bin" "$HOME/.local/libexec/otoha/otoha-runtime"

if [[ -f rime/build/librime-otoha.so && -f rime/build/rime-otoha-adapter.so ]]; then
  bash rime/retire-legacy.sh
  atomic_install 755 rime/build/librime-otoha.so "$HOME/.local/lib/otoha/librime-otoha.so"
  atomic_install 755 rime/build/rime-otoha-adapter.so "$HOME/.local/lib/fcitx5/rime-otoha-adapter.so"
  install -m 600 rime/upstream.patch "$base/rime-upstream.patch"
  if [[ -f .deps/fcitx5-rime-otoha-5.1.16/LICENSES/LGPL-2.1-or-later.txt ]]; then
    install -m 644 .deps/fcitx5-rime-otoha-5.1.16/LICENSES/LGPL-2.1-or-later.txt "$base/FCITX5-RIME-LICENSE"
  fi
  sha256sum rime/build/librime-otoha.so rime/build/rime-otoha-adapter.so rime/upstream.patch > "$base/rime-build.sha256"
  python3 rime/provision.py --output "$HOME/.local/share/fcitx5/rime" --register
  if [[ -f /usr/share/fcitx5/addon/rime.conf ]]; then
    sed "s|^Library=.*|Library=$HOME/.local/lib/fcitx5/rime-otoha-adapter|" /usr/share/fcitx5/addon/rime.conf > "$base/rime-addon.conf"
  fi
  install -m 755 rime/activate.sh "$HOME/.local/libexec/otoha/otoha-rime-activate"
  install -m 755 rime/deactivate.sh "$HOME/.local/libexec/otoha/otoha-rime-deactivate"
fi

if [[ ! -f "$private_config/config.json" ]]; then
  printf '%s\n' '{"enabled":true,"input_scheme":"full_pinyin","partial_completion_enabled":true,"stats_enabled":true,"excluded_apps":[]}' > "$private_config/config.json"
fi

if [[ -n "${ORT_DYLIB_PATH:-}" && -f "${ORT_DYLIB_PATH}" ]]; then
  atomic_install 644 "$ORT_DYLIB_PATH" "$HOME/.local/libexec/otoha/$(basename "$ORT_DYLIB_PATH")"
fi

mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
sed 's|^ExecStart=/usr/bin/otoha-runtime serve --auto$|ExecStart=%h/.local/libexec/otoha/otoha-runtime serve --auto|' \
  packaging/systemd/otoha-worker.service > "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/otoha-worker.service"
chmod 644 "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/otoha-worker.service"
systemctl --user daemon-reload || true

printf '%s\n' "已完成 Otoha 用户级本地安装，宿主桌面运行态未改动。" \
  "请按需导入 .omp 模型包：~/.local/libexec/otoha/otoha-runtime import <model.omp>" \
  "启用后台守护进程：systemctl --user enable --now otoha-worker.service"
