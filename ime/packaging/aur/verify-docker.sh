#!/usr/bin/env bash
# 在全新 Arch Linux Docker 容器中执行端到端 AUR 打包、namcap 审计与实机推理验收。
# 绝不触碰宿主机桌面配置或运行中的 fcitx5。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../../.." && pwd)"
pkgver="0.3.0"
model_ver="20261129a"
model_id="otoha-20261129a-int8dyn-gated-conv3-ds006.6-last"

lexicon_src="${OTOHA_LEXICON_SRC:-$HOME/.local/share/otoha/otoha-lexicon.bin}"
model_src="${OTOHA_MODEL_SRC:-$HOME/.local/share/otoha/models/$model_id}"

if [[ ! -f "$lexicon_src" ]]; then
  echo "错误：未找到 OLEX 词库文件：$lexicon_src" >&2
  exit 1
fi
if [[ ! -f "$model_src/COMPLETE" ]]; then
  echo "错误：未找到待验证模型目录：$model_src" >&2
  exit 1
fi

work_dir="$(mktemp -d /tmp/otoha-aur-docker.XXXXXX)"
trap 'rm -rf "$work_dir"' EXIT

echo "==> [1/4] 准备本地模拟 Release 源码包、词库与模型包..."
src_stage="$work_dir/otoha-ime-${pkgver}"
mkdir -p "$src_stage"
# 仅打包源码与构建清单，排除大型缓存与构建目录
tar -C "$repo_root" \
  --exclude='.git' \
  --exclude='.jj' \
  --exclude='.venv' \
  --exclude='.venv-*' \
  --exclude='data' \
  --exclude='outputs' \
  --exclude='ime/.deps' \
  --exclude='ime/fcitx5/build' \
  --exclude='ime/rime/build' \
  --exclude='ime/runtime/target' \
  --exclude='ime/studio/node_modules' \
  --exclude='ime/studio/dist' \
  --exclude='ime/studio/src-tauri/target' \
  --exclude='ime/packaging/dist' \
  --exclude='ime/packaging/windows/work' \
  -cf - . | tar -C "$src_stage" -xf -

mkdir -p "$work_dir/aur-otoha" "$work_dir/aur-model"
tar -C "$work_dir" -czf "$work_dir/aur-otoha/otoha-ime-${pkgver}.tar.gz" "otoha-ime-${pkgver}"
cp "$lexicon_src" "$work_dir/aur-otoha/otoha-lexicon-v${pkgver}.bin"
cp "$repo_root/ime/packaging/aur/otoha/PKGBUILD" "$work_dir/aur-otoha/PKGBUILD"
cp "$repo_root/ime/packaging/aur/otoha/otoha.install" "$work_dir/aur-otoha/otoha.install"

# 复用 pack-model.sh 打包 otoha-model-pro 模型归档
bash "$repo_root/ime/packaging/pack-model.sh" "$model_src" "$work_dir/aur-model"
cp "$repo_root/ime/packaging/aur/otoha-model-pro/PKGBUILD" "$work_dir/aur-model/PKGBUILD"

echo "==> [2/4] 构建干净 Arch Linux 验包 Docker 镜像..."
arch_mirrors="${OTOHA_ARCH_MIRRORS:-}"
if [[ -z "$arch_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
  arch_mirrors='Server = https://mirrors.ustc.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirror.nju.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirrors.tuna.tsinghua.edu.cn/archlinux/$repo/os/$arch'
fi
docker build -t otoha-arch-aur-test:latest \
  --build-arg "ARCH_MIRRORS=${arch_mirrors}" \
  -f "$repo_root/ime/packaging/aur/Dockerfile.arch-test" \
  "$repo_root/ime/packaging/aur"

echo "==> [3/4] 在容器内执行 makepkg、namcap 与 pacman -U 实机推理验收..."
docker run --rm \
  -v "$work_dir:/work:rw" \
  otoha-arch-aur-test:latest \
  bash -euo pipefail -c '
    cp -a /work/aur-otoha /home/builder/aur-otoha
    cp -a /work/aur-model /home/builder/aur-model

    echo "--- 构建 pkgbase=otoha (4 个子包) ---"
    cd /home/builder/aur-otoha
    makepkg -sfc --noconfirm

    echo "--- 构建 otoha-model-pro ---"
    cd /home/builder/aur-model
    makepkg -sfc --noconfirm

    echo "--- 生成并校验 .pkg.tar.zst 清单 ---"
    ls -lh /home/builder/aur-otoha/*.pkg.tar.zst /home/builder/aur-model/*.pkg.tar.zst

    echo "--- namcap 合规审计（跳过 makepkg 自动生成的 -debug 符号包） ---"
    namcap_fail=0
    for pkg in /home/builder/aur-otoha/*.pkg.tar.zst /home/builder/aur-model/*.pkg.tar.zst; do
      case "$(basename "$pkg")" in
        *-debug-*.pkg.tar.zst) continue ;;
      esac
      echo ">>> namcap $(basename "$pkg")"
      out="$(namcap "$pkg" || true)"
      printf "%s\n" "$out"
      if printf "%s\n" "$out" | grep -q " E: "; then
        namcap_fail=1
      fi
    done
    if [[ "$namcap_fail" -ne 0 ]]; then
      echo "错误：namcap 检出严重错误（E:），请修复 PKGBUILD！" >&2
      exit 1
    fi

    echo "--- pacman -U 安装全部 5 个包 ---"
    sudo pacman -U --noconfirm \
      /home/builder/aur-otoha/otoha-runtime-*.pkg.tar.zst \
      /home/builder/aur-otoha/otoha-studio-*.pkg.tar.zst \
      /home/builder/aur-otoha/fcitx5-otoha-*.pkg.tar.zst \
      /home/builder/aur-otoha/otoha-[0-9]*.pkg.tar.zst \
      /home/builder/aur-model/otoha-model-pro-*.pkg.tar.zst

    echo "--- 核实核心文件路径与动态库链接 ---"
    test -x /usr/lib/otoha/otoha-runtime
    test -x /usr/bin/otoha-runtime
    test -x /usr/lib/otoha/otoha-worker
    test -x /usr/bin/otoha-studio
    test -f /usr/lib/systemd/user/otoha-worker.service
    test -f /usr/share/otoha/otoha-lexicon.bin
    test -f /usr/lib/fcitx5/libotoha.so
    test -f /usr/share/fcitx5/addon/otoha.conf
    test -f /usr/share/fcitx5/inputmethod/otoha.conf
    test -f /usr/share/applications/otoha-studio.desktop
    test -f /etc/xdg/autostart/otoha-studio.desktop
    ldd /usr/lib/fcitx5/libotoha.so | grep -q libFcitx5Core

    echo "--- 实测 Arch 官方 onnxruntime-cpu 拉起 /usr/lib/otoha/otoha-worker 并推理 ---"
    export XDG_RUNTIME_DIR="/tmp/otoha-run"
    export XDG_CONFIG_HOME="/tmp/otoha-cfg"
    export XDG_DATA_HOME="/tmp/otoha-data"
    mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
    chmod 700 "$XDG_RUNTIME_DIR"

    /usr/lib/otoha/otoha-worker >/tmp/worker.log 2>&1 &
    worker_pid=$!
    trap "kill $worker_pid 2>/dev/null || true" EXIT

    for _ in $(seq 1 50); do
      if otoha-runtime status >/tmp/status.json 2>/dev/null; then
        break
      fi
      sleep 0.1
    done
    cat /tmp/status.json
    python3 - /tmp/status.json <<PY
import json, sys
st = json.load(open(sys.argv[1]))
assert st["model_ready"] is True, st
assert st["lexicon_ready"] is True, st
assert "20261129a" in st["model_id"], st
PY

    echo "--- 实测全拼简码推理 wshizgr -> 我是中国人 ---"
    otoha-runtime compose wshizgr >/tmp/compose.json
    cat /tmp/compose.json
    python3 - /tmp/compose.json <<PY
import json, sys
res = json.load(open(sys.argv[1]))
assert res["error"] is None, res
top1 = res["candidates"][0]["text"]
print("Top-1:", top1)
assert top1 == "我是中国人", f"预期 我是中国人，实际 {top1}"
PY

    echo "--- 实测 diagnostics（确认命中 Arch 系统 onnxruntime 与 fcitx5-otoha）---"
    otoha-runtime diagnostics >/tmp/diag.json
    cat /tmp/diag.json
    python3 - /tmp/diag.json <<PY
import json, sys
d = json.load(open(sys.argv[1]))
assert d["ok"] is True
by_id = {c["id"]: c for c in d["checks"]}
for cid in ("daemon", "model", "lexicon", "ort", "scheme", "rime_schema", "rime_adapter"):
    assert by_id[cid]["status"] == "ok", f"{cid}: {by_id[cid]}"
assert "/usr/lib/libonnxruntime.so" in by_id["ort"]["detail"], by_id["ort"]
assert "/usr/lib/fcitx5/libotoha.so" in by_id["rime_adapter"]["detail"], by_id["rime_adapter"]
print("全部诊断探针全绿！ORT =", by_id["ort"]["detail"])
PY

    echo "--- 实测 shutdown 优雅退出 ---"
    otoha-runtime shutdown
    wait "$worker_pid"
    echo ">>> Arch Linux Docker 容器 AUR 全流程验收通过！"
  '

echo "==> [4/4] 验收圆满完成！"
