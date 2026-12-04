#!/usr/bin/env bash
# 在全新 Arch Linux Docker 容器中执行 AUR pkgbase=otoha 打包、namcap 审计与安装验证。
# 绝不触碰宿主机桌面配置或运行中的 fcitx5。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
pkgver="$(sed -n 's/^pkgver=//p' "$repo_root/packaging/aur/otoha/PKGBUILD" | head -n1)"
omp_src="${OTOHA_OMP_SRC:-}"

work_dir="$(mktemp -d /tmp/otoha-aur-docker.XXXXXX)"
trap 'rm -rf "$work_dir"' EXIT

echo "==> [1/4] 准备 AUR 构建目录（支持校验真实 Release 包或本地快照）..."
mkdir -p "$work_dir/aur-otoha"
cp "$repo_root/packaging/aur/otoha/PKGBUILD" "$work_dir/aur-otoha/PKGBUILD"
cp "$repo_root/packaging/aur/otoha/otoha.install" "$work_dir/aur-otoha/otoha.install"
cp "$repo_root/packaging/aur/otoha/otoha-release-keys.json" "$work_dir/aur-otoha/otoha-release-keys.json"

if [[ "${OTOHA_AUR_USE_LOCAL_TREE:-0}" == "1" ]]; then
  src_stage="$work_dir/otoha-ime-${pkgver}"
  mkdir -p "$src_stage"
  tar -C "$repo_root" \
    --exclude='.git' \
    --exclude='.jj' \
    --exclude='.venv' \
    --exclude='.deps' \
    --exclude='target' \
    --exclude='frontends/common/build' \
    --exclude='frontends/fcitx5/build' \
    --exclude='frontends/windows-weasel/build' \
    --exclude='frontends/macos/build' \
    --exclude='crates/otoha-runtime/target' \
    --exclude='apps/studio/node_modules' \
    --exclude='apps/studio/dist' \
    --exclude='apps/studio/src-tauri/target' \
    --exclude='services/update-server/node_modules' \
    --exclude='services/update-server/.wrangler' \
    --exclude='services/update-server/wrangler.toml' \
    --exclude='website/node_modules' \
    --exclude='website/.vitepress/dist' \
    --exclude='packaging/dist' \
    --exclude='packaging/windows/work' \
    -cf - . | tar -C "$src_stage" -xf -
  tar -C "$work_dir" -czf "$work_dir/aur-otoha/otoha-ime-${pkgver}.tar.gz" "otoha-ime-${pkgver}"
  # 本地源码树模式仅替换 sha256sums 数组中的首个条目（即使当前已是 'SKIP' 也不误改第二项公钥文件哈希）
  sed -i "/^sha256sums=(/,/)/{0,/'\([0-9a-f]\{64\}\|SKIP\)'/s//'SKIP'/}" "$work_dir/aur-otoha/PKGBUILD"
fi

if [[ -n "$omp_src" && -f "$omp_src" ]]; then
  cp "$omp_src" "$work_dir/test-model.omp"
fi

echo "==> [2/4] 构建干净 Arch Linux 验包 Docker 镜像..."
arch_mirrors="${OTOHA_ARCH_MIRRORS:-}"
if [[ -z "$arch_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
  arch_mirrors='Server = https://mirrors.ustc.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirror.nju.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirrors.tuna.tsinghua.edu.cn/archlinux/$repo/os/$arch'
fi
docker build -t otoha-arch-aur-test:latest \
  --build-arg "ARCH_MIRRORS=${arch_mirrors}" \
  -f "$repo_root/packaging/aur/Dockerfile.arch-test" \
  "$repo_root/packaging/aur"

echo "==> [3/4] 在容器内执行 makepkg、namcap 与 pacman -U 验收..."
docker run --rm \
  -v "$work_dir:/work:rw" \
  otoha-arch-aur-test:latest \
  bash -euo pipefail -c '
    cp -a /work/aur-otoha /home/builder/aur-otoha

    echo "--- 构建 pkgbase=otoha (5 个子包) ---"
    cd /home/builder/aur-otoha
    makepkg -sfc --noconfirm

    echo "--- 产物清单 ---"
    ls -lh /home/builder/aur-otoha/*.pkg.tar.zst

    echo "--- namcap 合规审计（跳过 makepkg 自动生成的 -debug 符号包） ---"
    namcap_fail=0
    for pkg in /home/builder/aur-otoha/*.pkg.tar.zst; do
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
      /home/builder/aur-otoha/otoha-ctl-*.pkg.tar.zst \
      /home/builder/aur-otoha/otoha-studio-*.pkg.tar.zst \
      /home/builder/aur-otoha/fcitx5-otoha-*.pkg.tar.zst \
      /home/builder/aur-otoha/otoha-[0-9]*.pkg.tar.zst

    echo "--- 核实核心文件路径、动态库链接与 otohactl 编译期注入配置 ---"
    test -x /usr/lib/otoha/otoha-runtime
    test -x /usr/bin/otoha-runtime
    test -x /usr/bin/otohactl
    test -x /usr/bin/otoha-studio
    test -f /usr/lib/systemd/user/otoha-worker.service
    test -f /usr/lib/systemd/user/otoha-update.service
    test -f /usr/lib/systemd/user/otoha-update.timer
    test -f /usr/lib/fcitx5/libotoha.so
    test -f /usr/share/fcitx5/addon/otoha.conf
    test -f /usr/share/fcitx5/inputmethod/otoha.conf
    test -f /usr/share/fcitx5/themes/otoha-light/theme.conf
    test -f /usr/share/fcitx5/themes/otoha-dark/theme.conf
    test -f /usr/share/applications/otoha-studio.desktop
    test ! -e /etc/xdg/autostart/otoha-studio.desktop
    ldd /usr/lib/fcitx5/libotoha.so | grep -q libFcitx5Core
    grep -qa "https://otoha-api.xyber-nova.space" /usr/bin/otohactl
    grep -qa "4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0" /usr/bin/otohactl
    grep -qa "A44733CFF7E1E7F0E8BD18BD8FD936DEB084DF7B" /usr/bin/otohactl
    ! grep -qa "https://otoha-api.xyber-nova.space" /usr/bin/otoha-studio
    ! grep -qa "https://otoha-api.xyber-nova.space" /usr/lib/otoha/otoha-runtime
    echo "otohactl 编译期更新地址与双 OpenPGP 公钥注入核验通过，Runtime 与 Studio 保持零直接联网配置！"

    echo "--- 启动 /usr/bin/otoha-runtime serve --auto 并通过 otohactl 验证待机、体检与模型导入推理 ---"
    export XDG_RUNTIME_DIR="/tmp/otoha-run"
    export XDG_CONFIG_HOME="/tmp/otoha-cfg"
    export XDG_DATA_HOME="/tmp/otoha-data"
    export XDG_STATE_HOME="/tmp/otoha-state"
    export XDG_CACHE_HOME="/tmp/otoha-cache"
    mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME"
    chmod 700 "$XDG_RUNTIME_DIR"

    /usr/bin/otoha-runtime serve --auto >/tmp/worker.log 2>&1 &
    worker_pid=$!
    trap "kill $worker_pid 2>/dev/null || true" EXIT

    for _ in $(seq 1 50); do
      if otohactl status --json >/tmp/status.json 2>/dev/null; then
        break
      fi
      sleep 0.1
    done
    cat /tmp/status.json

    otohactl snapshot --json >/tmp/snapshot.json
    otohactl update tick --json >/tmp/tick.json
    python3 - /tmp/snapshot.json /tmp/tick.json <<PY
import json, sys
snap = json.load(open(sys.argv[1]))
tick = json.load(open(sys.argv[2]))
assert snap["ok"] is True and snap["runtime_online"] is True, snap
assert snap["updater"]["endpoint_configured"] is True, snap["updater"]
assert tick["ok"] is True and tick.get("skipped") is True and tick.get("reason") == "no_consent" and tick.get("skipped_no_consent") is True, tick
PY

    if [[ -f /work/test-model.omp ]]; then
      otohactl model import /work/test-model.omp --switch --json
      otoha-runtime compose wshizgr >/tmp/compose.json
      cat /tmp/compose.json
      python3 - /tmp/compose.json <<PY
import json, sys
res = json.load(open(sys.argv[1]))
assert res["error"] is None, res
assert res["candidates"][0]["text"] == "我是中国人", res
PY
      otohactl doctor --json >/tmp/diag.json
      python3 - /tmp/diag.json <<PY
import json, sys
d = json.load(open(sys.argv[1]))
assert d["runtime_online"] is True, d
by_id = {c["id"]: c for c in d["checks"]}
assert "/usr/lib/libonnxruntime.so" in by_id["ort"]["detail"], by_id["ort"]
assert "/usr/lib/fcitx5/libotoha.so" in by_id["rime_adapter"]["detail"], by_id["rime_adapter"]
assert "OpenPGP 公钥 2 把" in by_id["updater_keys"]["detail"], by_id["updater_keys"]
assert all(c.get("title") for c in d["checks"]), d["checks"]
PY
    fi

    otohactl service stop --json
    wait "$worker_pid"
    echo ">>> Arch Linux Docker 容器 AUR 5 子包验证通过！"
  '

echo "==> [4/4] 验收圆满完成！"
