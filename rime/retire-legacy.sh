#!/usr/bin/env bash
# 归档并清理早期独立实验注册项与二进制，不影响当前 Rime 配置、模型包或脱敏统计。
set -euo pipefail
umask 077
base="$HOME/.local/share/otoha/retired-standalone"
mkdir -p "$base"
for file in "$HOME/.local/share/fcitx5/addon/otoha.conf" \
  "$HOME/.local/share/fcitx5/inputmethod/otoha-pinyin.conf" \
  "$HOME/.local/share/fcitx5/inputmethod/otoha-flypy.conf" \
  "$HOME/.local/lib/fcitx5/otoha.so" \
  "$HOME/.local/libexec/otoha/otoha-rime"; do
  if [[ -f "$file" ]]; then
    target="$base/$(basename "$file")"
    [[ ! -e "$target" ]] || target="$target.$(date +%s)"
    mv "$file" "$target"
  fi
done
printf '%s\n' '已清理旧版独立注册项与二进制，未重启当前 Rime 进程。'
