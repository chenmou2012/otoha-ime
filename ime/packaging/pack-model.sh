#!/usr/bin/env bash
# 将任意已验证的 Otoha ONNX v2 模型包目录确定性打包为跨平台发布归档：
#   - <model_id>.tar.zst（供 Arch Linux AUR otoha-model-pro）
#   - <model_id>.zip（供 Windows 安装程序 URL 下载与手动解压）
#   - SHA256SUMS.txt（校验清单）
# 自动随包附带 Apache-2.0 LICENSE 与 MODEL_CARD.md。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

usage() {
  cat <<'EOF'
用法：bash ime/packaging/pack-model.sh <模型目录> [输出目录]

示例：
  bash ime/packaging/pack-model.sh \
    ~/.local/share/otoha/models/otoha-20261129a-int8dyn-gated-conv3-ds006.6-last \
    ime/packaging/dist/models
EOF
}

if [[ $# -lt 1 || "$1" == "-h" || "$1" == "--help" ]]; then
  usage
  exit 1
fi

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
src_dir="$(readlink -f "$1")"
out_dir="${2:-$repo_root/ime/packaging/dist/models}"

if [[ ! -d "$src_dir" || ! -f "$src_dir/COMPLETE" || ! -f "$src_dir/manifest.json" ]]; then
  echo "错误：目录缺少 COMPLETE 或 manifest.json：$src_dir" >&2
  exit 1
fi

model_id="$(basename "$src_dir")"
mkdir -p "$out_dir"
stage_root="$(mktemp -d)"
trap 'rm -rf "$stage_root"' EXIT
stage_dir="$stage_root/$model_id"
mkdir -p "$stage_dir"

# 仅复制模型运行必需文件，保持干净、确定性打包
for f in COMPLETE manifest.json encoder.onnx decoder.onnx lm_head.bin; do
  if [[ -f "$src_dir/$f" ]]; then
    install -m 644 "$src_dir/$f" "$stage_dir/$f"
  fi
done
# 兼容附加外部权重或数据文件（如 *.onnx.data、engram.bin）
for f in "$src_dir"/*.onnx.data "$src_dir"/*.bin; do
  [[ -f "$f" ]] || continue
  base="$(basename "$f")"
  [[ -f "$stage_dir/$base" ]] || install -m 644 "$f" "$stage_dir/$base"
done

# 写入 Apache-2.0 许可证
license_src="$repo_root/ime/packaging/licenses/LICENSE-APACHE-2.0.txt"
if [[ -f "$src_dir/LICENSE" ]]; then
  install -m 644 "$src_dir/LICENSE" "$stage_dir/LICENSE"
elif [[ -f "$license_src" ]]; then
  install -m 644 "$license_src" "$stage_dir/LICENSE"
else
  echo "错误：未找到 Apache-2.0 许可证模板：$license_src" >&2
  exit 1
fi

# 生成自描述 MODEL_CARD.md（读取 manifest.json 元信息）
if [[ -f "$src_dir/MODEL_CARD.md" ]]; then
  install -m 644 "$src_dir/MODEL_CARD.md" "$stage_dir/MODEL_CARD.md"
else
  python3 - "$src_dir/manifest.json" "$model_id" "$stage_dir/MODEL_CARD.md" <<'PY'
import json, sys
from pathlib import Path

manifest = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
model_id = sys.argv[2]
out_path = Path(sys.argv[3])
cfg = manifest.get("config", {})
fmt = manifest.get("format_version", 2)
sha = manifest.get("checkpoint_sha256", "")
step = manifest.get("step", 0)

out_path.write_text(
    f"""# Otoha 神经拼音整句模型权重卡（{model_id}）

- **模型代号**：`{model_id}`
- **权重许可证**：Apache License 2.0（`Apache-2.0`）
- **导出格式**：ONNX v{fmt}
- **源检查点 SHA-256**：`{sha}`
- **训练步数**：`{step}`
- **词表规模**：`{cfg.get('tokens', 'unknown')}` 汉字 token · `{len(manifest.get('syllables', []))}` 拼音音节
- **隐层维度 / 解码器层数**：`hidden={cfg.get('hidden', 'unknown')}` · `decoder_layers={cfg.get('decoder_layers', 'unknown')}` · `max_length={cfg.get('max_length', 'unknown')}`
- **项目主页**：https://github.com/sakura-madoromi/otoha-ime

## 使用方式

- **Arch Linux**：通过 AUR 安装 `otoha-model-pro`（解压至 `/usr/share/otoha/models/{model_id}`），或在 **Otoha Studio → 本地模型** 导入本目录。
- **Windows**：安装向导自动下载，或在 **Otoha Studio → 本地模型** 导入解压后的目录即可即时热激活。
""",
    encoding="utf-8",
)
PY
fi

tar_out="$out_dir/${model_id}.tar.zst"
zip_out="$out_dir/${model_id}.zip"

# 确定性 tar.zst（固定所有者与排序）
tar --sort=name --owner=0 --group=0 --numeric-owner -C "$stage_root" -cf - "$model_id" \
  | zstd -T0 -19 -q -f -o "$tar_out"

# 跨平台 zip（使用 Python zipfile 保证无额外 zip 命令行依赖）
python3 - "$stage_root" "$model_id" "$zip_out" <<'PY'
import os, sys, zipfile
from pathlib import Path

root = Path(sys.argv[1])
model_id = sys.argv[2]
zip_path = Path(sys.argv[3])
base = root / model_id
with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
    for p in sorted(base.rglob("*")):
        if p.is_file():
            zf.write(p, arcname=str(p.relative_to(root)))
PY

(
  cd "$out_dir"
  sha256sum "${model_id}.tar.zst" "${model_id}.zip" > "${model_id}.SHA256SUMS.txt"
)

echo "打包完成："
ls -lh "$tar_out" "$zip_out"
cat "$out_dir/${model_id}.SHA256SUMS.txt"
