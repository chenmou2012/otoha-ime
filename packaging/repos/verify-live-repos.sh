#!/usr/bin/env bash
# 在全新官方发行版容器（Arch / Ubuntu 24.04 & 26.04 / Debian 13 / Fedora 43–45）中，
# 直接从线上 Cloudflare R2 静态源安装 otoha，并端到端校验签名、动态库链接、推理与体检。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
base_url="${OTOHA_REPO_BASE_URL:-https://otoha-updates.xyber-nova.space/repos}"
gpg_fpr="${OTOHA_GPG_FPR:-4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0}"
omp_src="${OTOHA_OMP_SRC:-$repo_root/packaging/dist/otoha-20261202y.omp}"

targets=("$@")
if [[ "${#targets[@]}" -eq 0 ]]; then
  targets=(arch noble resolute trixie fc43 fc44 fc45)
fi

use_cn_mirrors="${OTOHA_USE_CN_MIRRORS:-}"
if [[ -z "$use_cn_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
  use_cn_mirrors=1
fi

no_proxy_val="${NO_PROXY:-localhost,127.0.0.1}"
if [[ "$use_cn_mirrors" == "1" ]]; then
  no_proxy_val="${no_proxy_val},mirrors.ustc.edu.cn"
fi

docker_net_args=()
if [[ -n "${HTTPS_PROXY:-}${HTTP_PROXY:-}" ]]; then
  docker_net_args+=(--network host -e "HTTP_PROXY=${HTTP_PROXY:-}" -e "HTTPS_PROXY=${HTTPS_PROXY:-}" -e "NO_PROXY=${no_proxy_val}" -e "no_proxy=${no_proxy_val}")
fi

omp_mount=()
if [[ -f "$omp_src" ]]; then
  omp_mount=(-v "$omp_src:/tmp/test-model.omp:ro")
fi

# 跨发行版统一的运行期与体检验证片段
read -r -d '' verify_runtime_snippet <<'VERIFY' || true
set -euo pipefail
test -x /usr/bin/otoha-runtime
test -x /usr/bin/otohactl
test -x /usr/bin/otoha-studio
test -f /usr/lib/systemd/user/otoha-worker.service
test -f /usr/lib/systemd/user/otoha-update.service
test -f /usr/lib/systemd/user/otoha-update.timer
test -f /usr/share/fcitx5/addon/otoha.conf
test -f /usr/share/fcitx5/inputmethod/otoha.conf
test -f /usr/share/fcitx5/themes/otoha-light/theme.conf
test -f /usr/share/fcitx5/themes/otoha-dark/theme.conf
test -f /usr/share/applications/otoha-studio.desktop
! test -e /etc/xdg/autostart/otoha-studio.desktop

libotoha=""
for cand in /usr/lib/fcitx5/libotoha.so /usr/lib64/fcitx5/libotoha.so /usr/lib/x86_64-linux-gnu/fcitx5/libotoha.so; do
  if [[ -f "$cand" ]]; then
    libotoha="$cand"
    break
  fi
done
test -n "$libotoha"
ldd "$libotoha" | grep -q libFcitx5Core
! ldd "$libotoha" | grep -q "not found"
! ldd /usr/bin/otoha-runtime | grep -q "not found"
! ldd /usr/bin/otohactl | grep -q "not found"
! ldd /usr/bin/otoha-studio | grep -q "not found"
grep -qa "https://otoha-api.xyber-nova.space" /usr/bin/otohactl
grep -qa "4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0" /usr/bin/otohactl
grep -qa "A44733CFF7E1E7F0E8BD18BD8FD936DEB084DF7B" /usr/bin/otohactl
! grep -qa "https://otoha-api.xyber-nova.space" /usr/bin/otoha-studio
! grep -qa "4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0" /usr/bin/otoha-studio
! grep -qa "https://otoha-api.xyber-nova.space" /usr/bin/otoha-runtime

export XDG_RUNTIME_DIR="/tmp/otoha-run"
export XDG_CONFIG_HOME="/tmp/otoha-cfg"
export XDG_DATA_HOME="/tmp/otoha-data"
export XDG_STATE_HOME="/tmp/otoha-state"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
chmod 700 "$XDG_RUNTIME_DIR"

/usr/bin/otoha-runtime serve --auto >/tmp/worker.log 2>&1 &
wpid=$!
trap 'kill $wpid 2>/dev/null || true' EXIT

for _ in $(seq 1 50); do
  if otohactl status --json >/tmp/status.json 2>/dev/null; then
    break
  fi
  sleep 0.1
done
cat /tmp/status.json

# 未授权状态下 update tick 必须静默返回且不触网；不依赖测试模型即可先验收 snapshot/tick/doctor
otohactl update tick --json >/tmp/tick.json
otohactl snapshot --json >/tmp/snapshot.json
otohactl doctor --json >/tmp/diag.json

python3 - /tmp/diag.json /tmp/tick.json /tmp/snapshot.json <<'PY'
import json, sys
diag = json.load(open(sys.argv[1]))
by_id = {c["id"]: c for c in diag["checks"]}
assert by_id["ort"]["status"] == "ok", by_id["ort"]
assert by_id["rime_adapter"]["status"] == "ok", by_id["rime_adapter"]
assert by_id["updater_keys"]["status"] == "ok", by_id["updater_keys"]
assert "OpenPGP 公钥 2 把" in by_id["updater_keys"]["detail"], by_id["updater_keys"]
assert all(c.get("title") for c in diag["checks"]), diag["checks"]
tick = json.load(open(sys.argv[2]))
assert tick.get("skipped") is True and tick.get("reason") == "no_consent" and tick.get("skipped_no_consent") is True, tick
snap = json.load(open(sys.argv[3]))
assert snap["runtime_online"] is True, snap
assert snap["updater"]["endpoint_configured"] is True, snap["updater"]
print("OK:", by_id["ort"]["detail"], "|", by_id["updater_keys"]["detail"])
PY

if [[ -f /tmp/test-model.omp ]]; then
  otohactl model import /tmp/test-model.omp --switch --json >/tmp/import.json
  otoha-runtime compose wshizgr >/tmp/compose.json
  cat /tmp/compose.json
  otohactl doctor --json >/tmp/diag-with-model.json
  python3 - /tmp/compose.json /tmp/diag-with-model.json <<'PY'
import json, sys
comp = json.load(open(sys.argv[1]))
assert comp["error"] is None, comp
assert comp["candidates"][0]["text"] == "我是中国人", comp
diag = json.load(open(sys.argv[2]))
assert diag["ok"] is True, diag
PY
fi

otohactl service stop --json >/dev/null || otoha-runtime shutdown
wait "$wpid"
VERIFY

verify_one() {
  local target="$1"
  echo ""
  echo "================================================================"
  echo "==> 线上 R2 软件源实测验收：${target}"
  echo "================================================================"
  case "$target" in
    arch)
      local arch_mirrors="${OTOHA_ARCH_MIRRORS:-}"
      if [[ -z "$arch_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
        arch_mirrors='Server = https://mirrors.ustc.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirrors.tuna.tsinghua.edu.cn/archlinux/$repo/os/$arch'
      fi
      docker run --rm "${docker_net_args[@]}" "${omp_mount[@]}" \
        -e "BASE_URL=${base_url}" -e "GPG_FPR=${gpg_fpr}" -e "ARCH_MIRRORS=${arch_mirrors}" \
        archlinux:latest bash -euo pipefail -c "
          if [[ -n \"\${ARCH_MIRRORS}\" ]]; then
            printf '%b\\n' \"\${ARCH_MIRRORS}\" > /etc/pacman.d/mirrorlist
          fi
          sed -i 's/^#ParallelDownloads.*/ParallelDownloads = 8/' /etc/pacman.conf
          pacman-key --init
          pacman-key --populate archlinux
          curl -fsSL \"\${BASE_URL}/otoha-archive-keyring.asc\" | pacman-key -a -
          pacman-key --lsign-key \"\${GPG_FPR}\"
          cat >> /etc/pacman.conf <<EOF

[otoha]
SigLevel = Required DatabaseRequired
Server = \${BASE_URL}/archlinux/\\\$arch
EOF
          pacman -Syu --noconfirm --needed onnxruntime-cpu python otoha
          ${verify_runtime_snippet}
        "
      ;;
    noble|resolute|trixie)
      local img="ubuntu:24.04"
      local mirror_cmd="true"
      if [[ "$target" == "trixie" ]]; then
        img="debian:trixie"
        [[ "$use_cn_mirrors" == "1" ]] && mirror_cmd="sed -i 's|http://deb.debian.org|http://mirrors.ustc.edu.cn|g' /etc/apt/sources.list.d/debian.sources"
      else
        [[ "$target" == "resolute" ]] && img="ubuntu:26.04"
        [[ "$use_cn_mirrors" == "1" ]] && mirror_cmd="sed -i 's|http://archive.ubuntu.com|http://mirrors.ustc.edu.cn|g; s|http://security.ubuntu.com|http://mirrors.ustc.edu.cn|g' /etc/apt/sources.list.d/ubuntu.sources"
      fi
      docker run --rm "${docker_net_args[@]}" "${omp_mount[@]}" \
        -e "BASE_URL=${base_url}" -e "SUITE=${target}" -e "DEBIAN_FRONTEND=noninteractive" \
        "$img" bash -euo pipefail -c "
          ${mirror_cmd}
          apt-get update
          apt-get install -y --no-install-recommends ca-certificates curl python3
          install -d -m 0755 /etc/apt/keyrings
          curl -fsSL \"\${BASE_URL}/otoha-archive-keyring.gpg\" -o /etc/apt/keyrings/otoha.gpg
          cat > /etc/apt/sources.list.d/otoha.sources <<EOF
Types: deb
URIs: \${BASE_URL}/apt
Suites: \${SUITE}
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/otoha.gpg
EOF
          apt-get update
          apt-get install -y otoha
          ${verify_runtime_snippet}
        "
      ;;
    fc42|fc43|fc44|fc45)
      local fver="${target#fc}"
      local mirror_cmd="true"
      [[ "$use_cn_mirrors" == "1" ]] && mirror_cmd="for f in /etc/yum.repos.d/fedora.repo /etc/yum.repos.d/fedora-updates.repo /usr/share/dnf5/repos.d/fedora.repo /usr/share/dnf5/repos.d/fedora-updates.repo; do if [ -f \"\$f\" ]; then sed -e 's|^metalink=|#metalink=|g' -e 's|^#baseurl=http://download.example/pub/fedora/linux|baseurl=https://mirrors.ustc.edu.cn/fedora|g' -i \"\$f\"; fi; done"
      docker run --rm "${docker_net_args[@]}" "${omp_mount[@]}" \
        -e "BASE_URL=${base_url}" \
        "fedora:${fver}" bash -euo pipefail -c "
          ${mirror_cmd}
          curl -fsSL \"\${BASE_URL}/rpm/otoha.repo\" -o /etc/yum.repos.d/otoha.repo
          dnf install -y --setopt=install_weak_deps=False python3 otoha
          ${verify_runtime_snippet}
        "
      ;;
    *)
      echo "错误：未知验收目标：${target}" >&2
      exit 1
      ;;
  esac
  echo ">>> 线上 R2 验收通过：${target}"
}

for t in "${targets[@]}"; do
  verify_one "$t"
done

echo ""
echo "==> 全部目标发行版线上 R2 软件源验收通过！"
