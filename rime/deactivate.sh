#!/usr/bin/env bash
set -euo pipefail
base="$HOME/.local/share/otoha"
addon="$HOME/.local/share/fcitx5/addon/rime.conf"
if [[ -f "$base/rime-activation-state" ]]; then
  if [[ "$(cat "$base/rime-activation-state")" == existing ]]; then
    install -m 600 "$base/rime-addon.previous" "$addon.new"
    mv -f "$addon.new" "$addon"
  else
    rm -f "$addon"
  fi
  rm -f "$base/rime-activation-state"
fi
systemctl --user disable --now otoha-worker.service || true
if [[ "${1:-}" == --restart ]]; then
  kwriteconfig6 --file kwinrc --group Wayland --key InputMethod --notify ''
  sleep 1
  fcitx5-remote -e || true
  sleep 1
  kwriteconfig6 --file kwinrc --group Wayland --key InputMethod --notify /usr/share/applications/fcitx5-wayland-launcher.desktop
  sleep 2
  fcitx5-remote -s rime || true
  fcitx5-remote -o || true
fi
printf '%s\n' 'Previous Rime adapter restored on disk. Models, keys and encrypted records retained.'
