#!/usr/bin/env bash
# 将已签名的多发行版静态软件源目录树（packaging/dist/repos/）发布至 Cloudflare R2 存储桶。
# 上传顺序：先上传不可变软件包与公钥环，最后上传仓库元数据，避免客户端读到悬空索引。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
repos_dir="${1:-$repo_root/packaging/dist/repos}"
bucket="${OTOHA_R2_BUCKET:-otoha-updates}"
prefix="${OTOHA_R2_REPOS_PREFIX:-repos}"
wrangler_bin="$repo_root/services/update-server/node_modules/.bin/wrangler"

if [[ ! -x "$wrangler_bin" ]]; then
  echo "错误：未找到 wrangler 可执行文件：${wrangler_bin}" >&2
  exit 1
fi
if [[ ! -d "$repos_dir" ]]; then
  echo "错误：待发布目录不存在：${repos_dir}" >&2
  exit 1
fi

content_type_for() {
  local f="$1"
  case "$f" in
    *.asc|*.repo|*/Release|*/Release.gpg|*/InRelease|*/Packages)
      echo "text/plain; charset=utf-8" ;;
    *.gpg|*.sig)
      echo "application/pgp-signature" ;;
    *.xml)
      echo "application/xml; charset=utf-8" ;;
    *.gz)
      echo "application/gzip" ;;
    *.zst)
      echo "application/zstd" ;;
    *.deb)
      echo "application/vnd.debian.binary-package" ;;
    *.rpm)
      echo "application/x-rpm" ;;
    *)
      echo "application/octet-stream" ;;
  esac
}

cache_control_for() {
  local f="$1"
  case "$f" in
    *.pkg.tar.zst|*.pkg.tar.zst.sig|*.deb|*.rpm|*/by-hash/*)
      # 带版本号的不可变软件包与内容寻址 by-hash 索引，允许 CDN 长效缓存
      echo "public, max-age=31536000, immutable" ;;
    */repodata/*|*/dists/*|*/otoha.db*|*/otoha.files*)
      # 软件源可变索引及其签名（含 Release / Release.gpg / InRelease / repomd.xml / repomd.xml.asc）统一短缓存，
      # 防止签名文件与清单文件的 CDN TTL 错配导致验签失败
      echo "public, max-age=60, must-revalidate" ;;
    *.asc|*.gpg|*.repo)
      # 顶层公钥环与 .repo 配置文件
      echo "public, max-age=3600" ;;
    *)
      echo "public, max-age=60, must-revalidate" ;;
  esac
}

# 将上传分为三阶段：
# 1) 不可变软件包、by-hash 内容寻址索引、公钥环与 .repo 配置
# 2) 次级索引文件（Packages / Packages.gz / repodata 哈希压缩表）
# 3) 顶层清单与签名（Release / Release.gpg / InRelease / repomd.xml / repomd.xml.asc / otoha.db* / otoha.files*）
classify_stage() {
  local rel="$1"
  case "$rel" in
    */by-hash/*)
      echo "1" ;;
    */Release|*/Release.gpg|*/InRelease|*/repodata/repomd.xml|*/repodata/repomd.xml.asc|*/otoha.db*|*/otoha.files*)
      echo "3" ;;
    */dists/*|*/repodata/*)
      echo "2" ;;
    *)
      echo "1" ;;
  esac
}

upload_one() {
  local rel="$1"
  local full="$repos_dir/$rel"
  local ct cc key
  ct="$(content_type_for "$rel")"
  cc="$(cache_control_for "$rel")"
  key="${bucket}/${prefix}/${rel}"
  echo "  -> 上传 ${prefix}/${rel}  [${ct} | ${cc}]"
  (
    cd "$repo_root/services/update-server"
    "$wrangler_bin" r2 object put "$key" \
      --remote \
      --file "$full" \
      --content-type "$ct" \
      --cache-control "$cc" >/dev/null
  )
}

stage1_files=()
stage2_files=()
stage3_files=()

while IFS= read -r -d '' f; do
  rel="${f#"$repos_dir"/}"
  case "$(classify_stage "$rel")" in
    1) stage1_files+=("$rel") ;;
    2) stage2_files+=("$rel") ;;
    3) stage3_files+=("$rel") ;;
  esac
done < <(find "$repos_dir" -type f -print0 | sort -z)

echo "==> [1/3] 上传不可变软件包、by-hash 索引、公钥环与 .repo 配置（共 ${#stage1_files[@]} 个文件）..."
for rel in "${stage1_files[@]}"; do
  upload_one "$rel"
done

echo "==> [2/3] 上传次级软件源索引文件（共 ${#stage2_files[@]} 个文件）..."
for rel in "${stage2_files[@]}"; do
  upload_one "$rel"
done

echo "==> [3/3] 上传顶层仓库清单与签名（共 ${#stage3_files[@]} 个文件）..."
for rel in "${stage3_files[@]}"; do
  upload_one "$rel"
done

echo "==> Cloudflare R2 静态多发行版源发布完成！根地址：https://otoha-updates.xyber-nova.space/${prefix}/"
