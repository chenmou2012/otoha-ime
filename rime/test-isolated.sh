#!/usr/bin/env bash
# 零雾凇、全功能隔离端到端验收脚本（绝不触碰宿主机桌面配置或运行中的 fcitx5）。
# 环境变量：
#   OTOHA_TEST_OMP_MODEL : 指向 .omp 或 OMP v1.0 目录（默认 packaging/dist/otoha-20261129a-pro.omp）
#   ORT_DYLIB_PATH       : 可选，指定 ONNX Runtime 动态库路径（未设时使用系统 libonnxruntime.so）
set -euo pipefail
cd "$(dirname "$0")/.."
repo="$PWD"
omp_model="${OTOHA_TEST_OMP_MODEL:-$repo/packaging/dist/otoha-20261129a-pro.omp}"
if [[ ! -e "$omp_model" ]]; then
  echo "错误：未找到测试模型包 $omp_model（请通过 OTOHA_TEST_OMP_MODEL 指定）" >&2
  exit 1
fi
runtime_bin="$repo/target/release/otoha-runtime"
if [[ ! -x "$runtime_bin" ]]; then
  echo "错误：未找到 $runtime_bin，请先运行 bash build.sh" >&2
  exit 1
fi

test_root="$(mktemp -d "${TMPDIR:-/tmp}/otoha-rime-test.XXXXXX")"
worker_pid=""
cleanup() {
  if [[ -n "$worker_pid" ]]; then
    kill "$worker_pid" 2>/dev/null || true
    wait "$worker_pid" 2>/dev/null || true
  fi
}
trap cleanup EXIT

mkdir -p "$test_root/home/.config/otoha" "$test_root/home/.local/share/fcitx5/rime" \
  "$test_root/home/.local/share/otoha/models" "$test_root/run/otoha"
chmod 700 "$test_root/run/otoha" "$test_root/home/.config/otoha"

python3 rime/provision.py --isolated --output "$test_root/home/.local/share/fcitx5/rime"
printf '%s\n' '{"enabled":true,"input_scheme":"full_pinyin","partial_completion_enabled":true,"stats_enabled":true,"excluded_apps":[]}' > "$test_root/home/.config/otoha/config.json"

export OTOHA_RIME_MODULE="$repo/rime/build/librime-otoha.so"
export OTOHA_WORKER_SOCKET="$test_root/run/otoha/worker.sock"
export OTOHA_CONFIG_PATH="$test_root/home/.config/otoha/config.json"
export OTOHA_STATS_PATH="$test_root/stats.sqlite3"
export OTOHA_USER_PHRASES_PATH="$test_root/home/.config/otoha/user_phrases.json"
export OTOHA_CUSTOM_KEYMAP_PATH="$test_root/home/.config/otoha/custom_double_pinyin.json"
export OTOHA_MODELS_DIR="$test_root/home/.local/share/otoha/models"
export OTOHA_NO_SYSTEM_MODELS=1

"$runtime_bin" serve "$omp_model" "$OTOHA_WORKER_SOCKET" > "$test_root/worker.log" 2>&1 &
worker_pid=$!
for _ in $(seq 1 60); do [[ ! -S "$OTOHA_WORKER_SOCKET" ]] || break; sleep 0.1; done

run_test() {
  HOME="$test_root/home" XDG_CONFIG_HOME="$test_root/home/.config" \
    XDG_DATA_HOME="$test_root/home/.local/share" XDG_RUNTIME_DIR="$test_root/run" \
    dbus-run-session -- "$repo/rime/build/otoha-rime-acceptance" --disable=all --enable=rime --keep
}

run_test

[[ -f "$OTOHA_STATS_PATH" ]]
! rg -a -q '我爱写代码|woaixiedaima|天气真|tianqizhen|今天|jbtm|明天|中国|zongguo|音羽研发组|otohadev|他去了北京|她去了北京' "$OTOHA_STATS_PATH"
"$runtime_bin" stats "$OTOHA_WORKER_SOCKET" today | jq -e '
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

OTOHA_TEST_OFFLINE=1 run_test
printf '隔离测试产物目录：%s\n' "$test_root"
