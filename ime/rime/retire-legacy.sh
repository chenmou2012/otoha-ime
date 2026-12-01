#!/usr/bin/env bash
# Remove registrations and old standalone binaries without touching Rime,
# current input sessions, the model packs, keys, or encrypted captures.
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
printf '%s\n' 'Legacy standalone registrations and binaries retired. Current Rime was not restarted.'
