#!/usr/bin/env bash
# 零 rime-ice 纯净隔离端到端回归脚本：不读取宿主机 ~/.local/share/fcitx5/rime！
set -euo pipefail
cd "$(dirname "$0")/../.."
repo="$PWD"
ulimit -c 0
test_root="$(mktemp -d "${TMPDIR:-/tmp}/otoha-rime-test.XXXXXX")"
chmod 700 "$test_root"
worker_pid=""
cleanup() {
  if [[ -n "$worker_pid" ]]; then
    kill "$worker_pid" 2>/dev/null || true
    wait "$worker_pid" 2>/dev/null || true
  fi
}
trap cleanup EXIT

mkdir -p "$test_root/home/.config/otoha" "$test_root/home/.local/share/fcitx5/addon" "$test_root/run/otoha" "$test_root/models"
chmod 700 "$test_root/run"

# 仅部署独立 otoha.schema.yaml，完全不拷贝或软链宿主机任何 rime-ice 词库/Lua！
.venv/bin/python ime/rime/provision.py --isolated --output "$test_root/home/.local/share/fcitx5/rime"
printf '%s\n' '{"enabled":true,"input_scheme":"full_pinyin","partial_completion_enabled":true,"stats_enabled":true,"excluded_apps":[]}' > "$test_root/home/.config/otoha/config.json"

primary_model="$repo/outputs/gated-last-1287614-onnx-v2-int8-001"
ln -s "$primary_model" "$test_root/models/gated-last-1287614-onnx-v2-int8-001"

cat > "$test_root/home/.local/share/fcitx5/addon/rime.conf" <<EOF
[Addon]
Name=Rime
Category=InputMethod
Type=SharedLibrary
Library=$repo/ime/rime/build/rime-otoha-adapter
OnDemand=True
[Addon/Dependencies]
0=core
EOF
mkdir -p "$test_root/home/.config/fcitx5"
cat > "$test_root/home/.config/fcitx5/profile" <<'EOF'
[Groups/0]
Name=Test
Default Layout=us
DefaultIM=rime
[Groups/0/Items/0]
Name=rime
[GroupOrder]
0=Test
EOF

export ORT_DYLIB_PATH="$repo/.venv/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.24.4"
export OTOHA_RIME_MODULE="$repo/ime/rime/build/librime-otoha.so"
export OTOHA_WORKER_SOCKET="$test_root/run/otoha/worker.sock"
export OTOHA_CONFIG_PATH="$test_root/home/.config/otoha/config.json"
export OTOHA_STATS_PATH="$test_root/stats.sqlite3"
export OTOHA_USER_PHRASES_PATH="$test_root/home/.config/otoha/user_phrases.json"
export OTOHA_CUSTOM_KEYMAP_PATH="$test_root/home/.config/otoha/custom_double_pinyin.json"
export OTOHA_LEXICON_PATH="$HOME/.local/share/otoha/otoha-lexicon.bin"
export OTOHA_MODELS_DIR="$test_root/models"

ime/runtime/target/release/otoha-runtime serve "$test_root/models/gated-last-1287614-onnx-v2-int8-001" "$OTOHA_WORKER_SOCKET" > "$test_root/worker.log" 2>&1 &
worker_pid=$!
for _ in $(seq 1 50); do [[ ! -S "$OTOHA_WORKER_SOCKET" ]] || break; sleep 0.1; done

run_test() {
  HOME="$test_root/home" XDG_CONFIG_HOME="$test_root/home/.config" XDG_DATA_HOME="$test_root/home/.local/share" XDG_RUNTIME_DIR="$test_root/run" \
    dbus-run-session -- "$repo/ime/rime/build/otoha-rime-acceptance" --disable=all --enable=rime --keep
}

# 1. 在线全链路验收（零雾凇、多双拼热切、模糊音、简繁、以词定字、自定义短语、计算器、防抖 ⇥、统计 v2）
run_test

# 校验 SQLite v2 统计库零明文不变量与新增指标写入
[[ -f "$OTOHA_STATS_PATH" ]]
! rg -a -q '我爱写代码|woaixiedaima|天气真|tianqizhen|今天|jbtm|明天|中国|zongguo|音羽研发组|otohadev|他去了北京|她去了北京' "$OTOHA_STATS_PATH"
ime/runtime/target/release/otoha-runtime stats "$OTOHA_WORKER_SOCKET" today | jq -e '
  .report.overview.commits_total >= 4 and
  .report.overview.keystrokes_total >= 20 and
  .report.overview.punct_commits_total >= 1 and
  .report.overview.beam_steps_pruned >= 1 and
  (.report.schemes | length) >= 2
' >/dev/null
printf '%s\n' '{"sqlite_stats_v2_zero_plaintext":true,"passed":true}'

kill "$worker_pid"
wait "$worker_pid" || true
worker_pid=""

# 2. 离线显式报错模式验收（必须展示「OtohaRuntime 离线」，空格不误上屏，Enter 直出英文）
OTOHA_TEST_OFFLINE=1 run_test
printf '隔离测试产物目录：%s\n' "$test_root"
