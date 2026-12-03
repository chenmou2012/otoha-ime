#!/usr/bin/env bash
# 卸载用户目录下的 Otoha macOS 原生输入法与本地套接字。
# 许可证：GPL-3.0-or-later
set -euo pipefail

pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.2

rm -rf "$HOME/Library/Input Methods/Otoha.app"
rm -f "$HOME/.local/bin/otoha-runtime"
rm -f "$HOME/Library/Caches/otoha/worker.sock"
rm -f "/tmp/otoha/worker.sock"

echo "已移除 ~/Library/Input Methods/Otoha.app 与 ~/.local/bin/otoha-runtime。"
echo "（您的 ~/.config/otoha 与 ~/.local/share/otoha 个人配置/模型已保留，如需彻底清除请手动删除。）"
