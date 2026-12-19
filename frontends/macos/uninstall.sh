#!/usr/bin/env bash
# 卸载用户目录下的 Otoha macOS 原生输入法、控制面板、launchd 服务与本地套接字。
# 为避免与发行包卸载脚本分叉，本入口统一复用同目录下的 uninstall-macos.sh（支持 --purge）。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$SCRIPT_DIR/uninstall-macos.sh" "$@"
