#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
bash ime/rime/deactivate.sh
bash ime/rime/retire-legacy.sh
printf '%s\n' 'Disabled. Local model packs, schemas, configuration and numeric stats retained.' 'Run deactivation with --restart when convenient to reload the stock Rime adapter.'
