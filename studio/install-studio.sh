#!/usr/bin/env bash
# 将 Otoha Studio（Tauri 2 托盘与控制面板）安装至当前用户本地目录。
set -euo pipefail
cd "$(dirname "$0")"
pnpm install --frozen-lockfile || pnpm install
pnpm build
cargo build --release --locked --features custom-protocol -p otoha-studio --manifest-path ../Cargo.toml
mkdir -p "$HOME/.local/bin" "$HOME/.local/share/icons/hicolor/128x128/apps" "$HOME/.local/share/applications"
install -m 755 ../target/release/otoha-studio "$HOME/.local/bin/otoha-studio.new"
mv -f "$HOME/.local/bin/otoha-studio.new" "$HOME/.local/bin/otoha-studio"
install -m 644 src-tauri/icons/128x128.png "$HOME/.local/share/icons/hicolor/128x128/apps/otoha-studio.png"
sed "s|/usr/bin/otoha-studio|$HOME/.local/bin/otoha-studio|g" otoha-studio.desktop > "$HOME/.local/share/applications/otoha-studio.desktop"
printf '%s\n' "Installed ~/.local/bin/otoha-studio and desktop entry." \
  "Launch panel: ~/.local/bin/otoha-studio" \
  "Launch minimized to tray: ~/.local/bin/otoha-studio --minimized"
