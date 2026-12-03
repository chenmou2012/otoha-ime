#!/usr/bin/env bash
# 在干净 Arch Linux Docker 容器中基于 packaging/aur/otoha/PKGBUILD 构建 5 个二进制包，
# 并导出至静态软件源暂存目录（不含 debug 符号包，签名由宿主机 sign-repos.sh 统一执行）。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
out_dir="${1:-$repo_root/packaging/dist/repos/archlinux/x86_64}"
cache_dir="${OTOHA_REPO_CACHE:-/tmp/otoha-repo-cache}"
pkgver="$(sed -n 's/^pkgver=//p' "$repo_root/packaging/aur/otoha/PKGBUILD" | head -n1)"
tarball_name="otoha-ime-${pkgver}.tar.gz"
tarball_url="https://github.com/sakura-madoromi/otoha-ime/archive/refs/tags/v${pkgver}.tar.gz"

mkdir -p "$out_dir" "$cache_dir"

if [[ ! -f "$cache_dir/$tarball_name" ]]; then
  echo "==> 下载官方源码归档 ${tarball_name}..."
  curl -fL --retry 3 "$tarball_url" -o "$cache_dir/$tarball_name"
fi

work_dir="$(mktemp -d /tmp/otoha-arch-repo.XXXXXX)"
trap 'rm -rf "$work_dir"' EXIT

mkdir -p "$work_dir/aur-otoha" "$work_dir/out"
cp "$repo_root/packaging/aur/otoha/PKGBUILD" "$work_dir/aur-otoha/PKGBUILD"
cp "$repo_root/packaging/aur/otoha/otoha.install" "$work_dir/aur-otoha/otoha.install"
cp "$repo_root/packaging/aur/otoha/otoha-release-keys.json" "$work_dir/aur-otoha/otoha-release-keys.json"
cp "$cache_dir/$tarball_name" "$work_dir/aur-otoha/$tarball_name"

# 确保干净的 Arch 构建镜像已存在
if ! docker image inspect otoha-arch-aur-test:latest >/dev/null 2>&1; then
  arch_mirrors="${OTOHA_ARCH_MIRRORS:-}"
  if [[ -z "$arch_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
    arch_mirrors='Server = https://mirrors.ustc.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirror.nju.edu.cn/archlinux/$repo/os/$arch\nServer = https://mirrors.tuna.tsinghua.edu.cn/archlinux/$repo/os/$arch'
  fi
  docker build -t otoha-arch-aur-test:latest \
    --build-arg "ARCH_MIRRORS=${arch_mirrors}" \
    -f "$repo_root/packaging/aur/Dockerfile.arch-test" \
    "$repo_root/packaging/aur"
fi

# 透传宿主机代理（若存在），加快容器内 cargo / pnpm 依赖拉取
docker_net_args=()
if [[ -n "${HTTPS_PROXY:-}${HTTP_PROXY:-}" ]]; then
  docker_net_args+=(--network host -e "HTTP_PROXY=${HTTP_PROXY:-}" -e "HTTPS_PROXY=${HTTPS_PROXY:-}" -e "NO_PROXY=${NO_PROXY:-localhost,127.0.0.1}")
fi

echo "==> 在干净 Arch Docker 容器内构建 pkgbase=otoha (v${pkgver}) 并执行 namcap 审计..."
docker run --rm \
  "${docker_net_args[@]}" \
  -v "$work_dir:/work:rw" \
  otoha-arch-aur-test:latest \
  bash -euo pipefail -c '
    cp -a /work/aur-otoha /home/builder/aur-otoha
    cd /home/builder/aur-otoha
    makepkg -sfc --noconfirm

    namcap_fail=0
    for pkg in /home/builder/aur-otoha/*.pkg.tar.zst; do
      base="$(basename "$pkg")"
      case "$base" in
        *-debug-*.pkg.tar.zst) continue ;;
      esac
      echo ">>> namcap $base"
      out="$(namcap "$pkg" || true)"
      printf "%s\n" "$out"
      if printf "%s\n" "$out" | grep -q " E: "; then
        namcap_fail=1
      fi
      cp -f "$pkg" "/work/out/$base"
    done

    if [[ "$namcap_fail" -ne 0 ]]; then
      echo "错误：namcap 检出严重错误（E:）" >&2
      exit 1
    fi
  '

# 清理旧产物并拷贝本次构建出的 5 个软件包
rm -f "$out_dir"/*.pkg.tar.zst "$out_dir"/*.pkg.tar.zst.sig \
      "$out_dir"/otoha.db* "$out_dir"/otoha.files*
cp -f "$work_dir/out"/*.pkg.tar.zst "$out_dir/"

echo "==> Arch Linux 软件包已产出至 ${out_dir}："
ls -lh "$out_dir"/*.pkg.tar.zst
