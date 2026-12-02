#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
bash rime/deactivate.sh
bash rime/retire-legacy.sh
printf '%s\n' '已停用 Otoha Rime 适配层；本地模型包、方案、配置与脱敏数值统计均已保留。' \
  '如需立即切回原版 Rime 适配器，可运行：bash rime/deactivate.sh --restart'
