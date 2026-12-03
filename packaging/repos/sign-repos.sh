#!/usr/bin/env bash
# 统一使用宿主机官方 OpenPGP 主密钥为 Arch / APT / RPM 静态软件源产物与元数据签名，
# 并导出公开的 ASCII (.asc) 与二进制 (.gpg) 公钥环。
# 全程绝不将私钥目录挂载入容器；RPM 签名通过 gpg-agent extra-socket 安全代理完成。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
repos_dir="${1:-$repo_root/packaging/dist/repos}"
gpg_fpr="${OTOHA_GPG_FPR:-4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0}"

mkdir -p "$repos_dir"

echo "==> [1/4] 导出官方签名公钥环（.asc / .gpg）..."
gpg --batch --yes --armor --export "$gpg_fpr" > "$repos_dir/otoha-archive-keyring.asc"
gpg --batch --yes --export "$gpg_fpr" > "$repos_dir/otoha-archive-keyring.gpg"
test -s "$repos_dir/otoha-archive-keyring.asc"
test -s "$repos_dir/otoha-archive-keyring.gpg"

# 预热一次宿主机 gpg-agent（若尚未缓存口令，会弹出图形 pinentry 输入一次并按 agent TTL 缓存）
echo "==> 预检宿主机 GPG 签名密钥 ${gpg_fpr}..."
printf 'otoha-repo-sign-preflight\n' \
  | gpg --yes --local-user "$gpg_fpr" --armor --detach-sign >/dev/null

# ── 2. Arch Linux pacman 软件源签名与建库 ──
arch_dir="$repos_dir/archlinux/x86_64"
if [[ -d "$arch_dir" ]] && compgen -G "$arch_dir/*.pkg.tar.zst" >/dev/null; then
  echo "==> [2/4] 签名 Arch Linux 软件包并生成已签名的 otoha.db / otoha.files..."
  rm -f "$arch_dir"/*.pkg.tar.zst.sig "$arch_dir"/otoha.db* "$arch_dir"/otoha.files*
  for pkg in "$arch_dir"/*.pkg.tar.zst; do
    gpg --batch --yes --local-user "$gpg_fpr" --detach-sign --output "${pkg}.sig" "$pkg"
  done
  (
    cd "$arch_dir"
    repo-add --sign --key "$gpg_fpr" otoha.db.tar.zst ./*.pkg.tar.zst
    # 静态 HTTP / Cloudflare R2 不支持符号链接，必须将 .db / .files 及其 .sig 实体化为普通文件
    for base in otoha.db otoha.files; do
      rm -f "${base}" "${base}.sig"
      cp -f "${base}.tar.zst" "${base}"
      cp -f "${base}.tar.zst.sig" "${base}.sig"
    done
  )
  ls -lh "$arch_dir"
else
  echo "==> [2/4] 未发现 Arch 软件包目录，跳过 Arch 签名。"
fi

# ── 3. Debian / Ubuntu APT 源 Release 签名 ──
apt_dists="$repos_dir/apt/dists"
if [[ -d "$apt_dists" ]]; then
  echo "==> [3/4] 签名 Debian / Ubuntu APT Release（生成 InRelease 与 Release.gpg）..."
  for rel in "$apt_dists"/*/Release; do
    [[ -f "$rel" ]] || continue
    suite_dir="$(dirname "$rel")"
    rm -f "$suite_dir/InRelease" "$suite_dir/Release.gpg"
    gpg --batch --yes --digest-algo SHA256 --local-user "$gpg_fpr" \
      --clearsign -o "$suite_dir/InRelease" "$rel"
    gpg --batch --yes --digest-algo SHA256 --local-user "$gpg_fpr" \
      --armor --detach-sign -o "$suite_dir/Release.gpg" "$rel"
    echo "    已签名：$(basename "$suite_dir") -> InRelease + Release.gpg"
  done
else
  echo "==> [3/4] 未发现 APT 仓库目录，跳过 APT 签名。"
fi

# ── 4. Fedora RPM 包签名 + createrepo_c + repomd.xml.asc 签名 ──
rpm_fedora_dir="$repos_dir/rpm/fedora"
if [[ -d "$rpm_fedora_dir" ]]; then
  echo "==> [4/4] 签名 Fedora RPM 包并生成已签名的 repodata/repomd.xml.asc..."
  extra_sock="$(gpgconf --list-dirs agent-extra-socket)"
  if [[ ! -S "$extra_sock" ]]; then
    echo "错误：未找到 gpg-agent extra socket（${extra_sock}），无法安全代签 RPM。" >&2
    exit 1
  fi

  tmp_gnupg=""
  cleanup_rpm_gnupg() {
    if [[ -n "${tmp_gnupg:-}" && -d "$tmp_gnupg" ]]; then
      rm -rf "$tmp_gnupg"
    fi
  }
  trap cleanup_rpm_gnupg EXIT

  for ver_dir in "$rpm_fedora_dir"/*/x86_64; do
    [[ -d "$ver_dir" ]] || continue
    fver="$(basename "$(dirname "$ver_dir")")"
    builder_img="otoha-rpm-builder-fc${fver}:latest"
    if ! docker image inspect "$builder_img" >/dev/null 2>&1; then
      # 回退使用任意已存在的 otoha-rpm-builder 镜像（用 sed -n '1p' 避免 pipefail 下 head 触发 SIGPIPE）
      builder_img="$(docker images --filter 'reference=otoha-rpm-builder-fc*' --format '{{.Repository}}:{{.Tag}}' | sed -n '1p')"
    fi
    if [[ -z "$builder_img" ]]; then
      echo "错误：未找到 Fedora 构建镜像用于执行 rpmsign / createrepo_c。" >&2
      exit 1
    fi

    echo "    -> Fedora ${fver}：通过 extra-socket 代签 .rpm 并生成 createrepo_c 元数据..."
    rm -rf "$ver_dir/repodata"
    tmp_gnupg="$(mktemp -d /tmp/otoha-rpm-gnupg.XXXXXX)"
    chmod 700 "$tmp_gnupg"
    docker run --rm \
      --user "$(id -u):$(id -g)" \
      -e "GPG_FPR=${gpg_fpr}" \
      -e "HOME=/tmp/rpmhome" \
      -e "GNUPGHOME=/tmp/gnupg" \
      -v "$tmp_gnupg:/tmp/gnupg:rw" \
      -v "$extra_sock:/tmp/gnupg/S.gpg-agent" \
      -v "$repos_dir/otoha-archive-keyring.asc:/tmp/pubkey.asc:ro" \
      -v "$ver_dir:/rpmrepo:rw" \
      "$builder_img" \
      bash -euo pipefail -c '
        mkdir -p /tmp/rpmhome
        gpg --batch --no-autostart --import /tmp/pubkey.asc >/dev/null 2>&1

        cat > /tmp/rpmhome/.rpmmacros <<MACROS
%_gpg_path /tmp/gnupg
%_gpg_name ${GPG_FPR}
%_gpg_digest_algo sha256
%_gpg_sign_cmd_extra_args --batch --no-autostart
MACROS

        rpmsign --addsign /rpmrepo/*.rpm
        rpm --dbpath /tmp/rpmdb --import /tmp/pubkey.asc
        rpm --dbpath /tmp/rpmdb --checksig /rpmrepo/*.rpm
        createrepo_c --no-database /rpmrepo
      '
    rm -rf "$tmp_gnupg"
    tmp_gnupg=""

    # 在宿主机为 repodata/repomd.xml 生成 ASCII 独立签名
    rm -f "$ver_dir/repodata/repomd.xml.asc"
    gpg --batch --yes --digest-algo SHA256 --local-user "$gpg_fpr" \
      --armor --detach-sign \
      -o "$ver_dir/repodata/repomd.xml.asc" \
      "$ver_dir/repodata/repomd.xml"
    echo "    已签名：Fedora ${fver} RPM 包与 repodata/repomd.xml.asc"
  done
else
  echo "==> [4/4] 未发现 Fedora RPM 目录，跳过 RPM 签名。"
fi

echo "==> 全部软件源签名完成！"
