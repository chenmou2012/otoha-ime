#!/usr/bin/env bash
# User-local install only. Never restarts fcitx5 or edits its active profile.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
base="$HOME/.local/share/otoha"
if [[ -n "${1:-}" ]]; then
  model="$1"
elif [[ -L "$base/model" && -f "$base/model/COMPLETE" ]]; then
  model="$(readlink -f "$base/model")"
else
  model="outputs/gated-last-1287614-onnx-v2-int8-001"
fi
[[ -f "$model/COMPLETE" ]]
export ORT_DYLIB_PATH="$PWD/.venv/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.24.4"
ime/runtime/target/release/otoha-runtime check "$model"
private_config="${XDG_CONFIG_HOME:-$HOME/.config}/otoha"
mkdir -p "$base/models" "$private_config" "$HOME/.local/libexec/otoha" "$HOME/.local/share/fcitx5/addon" "$HOME/.local/share/fcitx5/inputmethod"
mkdir -p "$HOME/.local/lib/fcitx5" "$HOME/.local/lib/otoha" "$HOME/.local/bin"
chmod 700 "$base" "$private_config"

canonical_model_id() {
  case "$(basename "$1")" in
    gated-last-1287614-onnx-v2-int8-001) printf '%s\n' 'otoha-20261110-int8dyn-gated-ds002-last' ;;
    gated-last-1287614-onnx-v2-fp32-001) printf '%s\n' 'otoha-20261110-fp32-gated-ds002-last' ;;
    gated-last-1287614-onnx-int8-001) printf '%s\n' 'otoha-20261110-int8dyn-onnxv1-gated-ds002-last' ;;
    1118base-last-onnx-v2-int8) printf '%s\n' 'otoha-20261118-int8dyn-nogate-ds004-last' ;;
    1118base-last-onnx-v2-fp32) printf '%s\n' 'otoha-20261118-fp32-nogate-ds004-last' ;;
    1118base-best-onnx-v2-int8) printf '%s\n' 'otoha-20261118-int8dyn-nogate-ds004-best' ;;
    1118base-best-onnx-v2-fp32) printf '%s\n' 'otoha-20261118-fp32-nogate-ds004-best' ;;
    *) basename "$1" ;;
  esac
}

stage_model() {
  local src="$1"
  [[ -f "$src/COMPLETE" ]] || return 0
  local mid
  mid="$(canonical_model_id "$src")"
  if [[ ! -d "$base/models/$mid" ]]; then
    cp -a "$src" "$base/models/.$mid.installing"
    mv "$base/models/.$mid.installing" "$base/models/$mid"
  elif [[ "$(readlink -f "$src")" != "$(readlink -f "$base/models/$mid")" ]]; then
    cmp "$src/manifest.json" "$base/models/$mid/manifest.json"
    install -m 600 "$src/COMPLETE" "$base/models/$mid/COMPLETE.new"
    mv -f "$base/models/$mid/COMPLETE.new" "$base/models/$mid/COMPLETE"
  fi
}

stage_model "$model"
# Also stage optional local sibling ONNX v2 INT8 model packs so hot switching works out of the box.
for extra in outputs/gated-last-1287614-onnx-v2-int8-001 outputs/otoha-20261111-int8dyn-gated-conv3-ds002-last; do
  if [[ -f "$extra/COMPLETE" ]]; then
    stage_model "$extra"
  fi
done

model_id="$(canonical_model_id "$model")"
ln -s "$base/models/$model_id" "$base/model.new"
mv -Tf "$base/model.new" "$base/model"

# 如尚未编译 OLEX v1 常驻二进制词库，或旧词库缺少段 8 声母倒排索引，自动构建一份到用户数据目录
need_lexicon_build=0
if [[ ! -f "$base/otoha-lexicon.bin" ]]; then
  need_lexicon_build=1
elif ! .venv/bin/python -c '
import struct, sys
data = open(sys.argv[1], "rb").read(64)
if len(data) < 64 or data[:4] != b"OLEX":
    sys.exit(1)
flags = struct.unpack_from("<I", data, 8)[0]
sys.exit(0 if (flags & (1 << 2)) else 1)
' "$base/otoha-lexicon.bin"; then
  need_lexicon_build=1
fi
if [[ "$need_lexicon_build" -eq 1 ]]; then
  .venv/bin/python ime/tools/build_lexicon.py --out "$base/otoha-lexicon.bin"
fi

# 原子替换动态库与二进制，避免覆写运行中进程正在映射的 inode
atomic_install() { install -m "$1" "$2" "$3.new"; mv -f "$3.new" "$3"; }
bash ime/rime/retire-legacy.sh
atomic_install 755 ime/rime/build/librime-otoha.so "$HOME/.local/lib/otoha/librime-otoha.so"
atomic_install 755 ime/rime/build/rime-otoha-adapter.so "$HOME/.local/lib/fcitx5/rime-otoha-adapter.so"
install -m 600 ime/rime/upstream.patch "$base/rime-upstream.patch"
install -m 644 ime/.deps/fcitx5-rime-otoha-5.1.16/LICENSES/LGPL-2.1-or-later.txt "$base/FCITX5-RIME-LICENSE"
sha256sum ime/rime/build/librime-otoha.so ime/rime/build/rime-otoha-adapter.so ime/rime/upstream.patch > "$base/rime-build.sha256"
atomic_install 755 ime/runtime/target/release/otoha-runtime "$HOME/.local/libexec/otoha/otoha-runtime"
.venv/bin/python ime/rime/provision.py --output "$HOME/.local/share/fcitx5/rime" --register
# 保留原版插件图标与配置，仅将插件库指向补丁版适配器
sed "s|^Library=.*|Library=$HOME/.local/lib/fcitx5/rime-otoha-adapter|" /usr/share/fcitx5/addon/rime.conf > "$base/rime-addon.conf"
if [[ ! -f "$private_config/config.json" ]]; then
  printf '%s\n' '{"enabled":true,"input_scheme":"full_pinyin","partial_completion_enabled":true,"stats_enabled":true,"excluded_apps":[]}' > "$private_config/config.json"
fi
ortlib="$PWD/.venv/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.24.4"
atomic_install 644 "$ortlib" "$HOME/.local/libexec/otoha/libonnxruntime.so.1.24.4"
cp .venv/lib/python3.13/site-packages/onnxruntime/LICENSE "$HOME/.local/libexec/otoha/ONNXRUNTIME-LICENSE"
install -m 755 ime/worker.sh "$HOME/.local/libexec/otoha/otoha-worker"
mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
sed 's|^ExecStart=/usr/lib/otoha/otoha-worker$|ExecStart=%h/.local/libexec/otoha/otoha-worker|' \
  ime/otoha-worker.service > "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/otoha-worker.service"
chmod 644 "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/otoha-worker.service"
systemctl --user daemon-reload
install -m 755 ime/rime/activate.sh "$HOME/.local/libexec/otoha/otoha-rime-activate"
install -m 755 ime/rime/deactivate.sh "$HOME/.local/libexec/otoha/otoha-rime-deactivate"
printf '%s\n' "已完成零雾凇 Rime 接入层安装（当前模型：$model_id），桌面状态未改动。" \
  '准备就绪后可执行：~/.local/libexec/otoha/otoha-rime-activate' \
  '随后在 Rime 方案菜单（Ctrl+`）选择「Otoha 音羽」，并在 Otoha Studio 中随时热切全拼或各双拼方案。'
