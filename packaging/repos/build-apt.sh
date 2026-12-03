#!/usr/bin/env bash
# 在干净 Ubuntu 24.04 (noble) / 26.04 (resolute) 与 Debian 13 (trixie) Docker 容器中构建 Otoha 拆分 .deb 包
# （内置微软官方 ONNX Runtime 1.24.4 动态库至 /usr/lib/otoha/，不污染系统库目录），
# 并生成标准 APT 仓库目录结构（pool + dists/<suite>/Release；GPG 签名由宿主机 sign-repos.sh 统一完成）。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
out_root="${1:-$repo_root/packaging/dist/repos/apt}"
shift || true
suites=("$@")
if [[ "${#suites[@]}" -eq 0 ]]; then
  suites=(noble resolute trixie)
fi

cache_dir="${OTOHA_REPO_CACHE:-/tmp/otoha-repo-cache}"
pkgver="$(sed -n 's/^pkgver=//p' "$repo_root/packaging/aur/otoha/PKGBUILD" | head -n1)"
pkgrel="$(sed -n 's/^pkgrel=//p' "$repo_root/packaging/aur/otoha/PKGBUILD" | head -n1)"
tarball_name="otoha-ime-${pkgver}.tar.gz"
tarball_url="https://github.com/sakura-madoromi/otoha-ime/archive/refs/tags/v${pkgver}.tar.gz"
ort_ver="1.24.4"
ort_nupkg="$cache_dir/microsoft.ml.onnxruntime.${ort_ver}.nupkg"
ort_dir="$cache_dir/ort-${ort_ver}-linux-x64"
node_ver="22.14.0"
node_tar="$cache_dir/node-v${node_ver}-linux-x64.tar.xz"

mkdir -p "$out_root/pool/main/o/otoha" "$cache_dir/cargo" "$cache_dir/pnpm"

if [[ ! -f "$cache_dir/$tarball_name" ]]; then
  echo "==> 下载官方源码归档 ${tarball_name}..."
  curl -fL --retry 3 "$tarball_url" -o "$cache_dir/$tarball_name"
fi

expected_tar_sha="$(sed -n "/^sha256sums=(/,/)/p" "$repo_root/packaging/aur/otoha/PKGBUILD" | grep -oE "'([0-9a-f]{64}|SKIP)'" | head -n1 | tr -d "'")"
if [[ "$expected_tar_sha" =~ ^[0-9a-f]{64}$ ]]; then
  actual_tar_sha="$(sha256sum "$cache_dir/$tarball_name" | awk '{print $1}')"
  if [[ "$actual_tar_sha" != "$expected_tar_sha" ]]; then
    echo "错误：${tarball_name} SHA-256 校验不匹配（预期 ${expected_tar_sha}，实际 ${actual_tar_sha}）" >&2
    exit 1
  fi
fi

if [[ ! -f "$ort_dir/libonnxruntime.so" ]]; then
  if [[ ! -f "$ort_nupkg" ]]; then
    echo "==> 下载微软官方 ONNX Runtime ${ort_ver} NuGet 包..."
    curl -fL --retry 3 \
      "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/${ort_ver}/microsoft.ml.onnxruntime.${ort_ver}.nupkg" \
      -o "$ort_nupkg"
  fi
  mkdir -p "$ort_dir"
  python3 - "$ort_nupkg" "$ort_dir" <<'PY'
import os, sys, zipfile
nupkg, out_dir = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(nupkg) as z:
    for src, dst in [
        ("runtimes/linux-x64/native/libonnxruntime.so", "libonnxruntime.so"),
        ("LICENSE", "LICENSE"),
    ]:
        with z.open(src) as f_in, open(os.path.join(out_dir, dst), "wb") as f_out:
            f_out.write(f_in.read())
PY
fi

if [[ ! -f "$node_tar" ]]; then
  echo "==> 下载 Node.js v${node_ver} Linux x64 归档..."
  curl -fL --retry 3 \
    "https://nodejs.org/dist/v${node_ver}/node-v${node_ver}-linux-x64.tar.xz" \
    -o "$node_tar"
fi

use_cn_mirrors="${OTOHA_CN_MIRRORS:-}"
if [[ -z "$use_cn_mirrors" && -f /etc/pacman.d/mirrorlist ]] && grep -qE 'edu\.cn|tuna|ustc|aliyun' /etc/pacman.d/mirrorlist; then
  use_cn_mirrors="1"
fi

no_proxy_eff="${NO_PROXY:-localhost,127.0.0.1}"
if [[ "$use_cn_mirrors" == "1" ]]; then
  no_proxy_eff="${no_proxy_eff},mirrors.ustc.edu.cn,mirrors.tuna.tsinghua.edu.cn"
fi

docker_net_args=()
docker_build_proxy_args=()
if [[ -n "${HTTPS_PROXY:-}${HTTP_PROXY:-}" ]]; then
  docker_net_args+=(--network host -e "HTTP_PROXY=${HTTP_PROXY:-}" -e "HTTPS_PROXY=${HTTPS_PROXY:-}" -e "NO_PROXY=${no_proxy_eff}" -e "no_proxy=${no_proxy_eff}")
  docker_build_proxy_args+=(--network host --build-arg "HTTP_PROXY=${HTTP_PROXY:-}" --build-arg "HTTPS_PROXY=${HTTPS_PROXY:-}" --build-arg "NO_PROXY=${no_proxy_eff}" --build-arg "no_proxy=${no_proxy_eff}")
fi

build_suite() {
  local suite="$1"
  local base_image=""
  local deb_suffix=""
  case "$suite" in
    noble)
      base_image="ubuntu:24.04"
      deb_suffix="~ubuntu24.04"
      ;;
    resolute)
      base_image="ubuntu:26.04"
      deb_suffix="~ubuntu26.04"
      ;;
    trixie)
      base_image="debian:trixie"
      deb_suffix="~debian13"
      ;;
    *)
      echo "错误：不支持的 APT suite：${suite}（支持 noble / resolute / trixie）" >&2
      exit 1
      ;;
  esac

  local debver="${pkgver}-${pkgrel}${deb_suffix}"
  local builder_img="otoha-apt-builder-${suite}:latest"

  if ! docker image inspect "$builder_img" >/dev/null 2>&1; then
    echo "==> 构建 ${suite} (${base_image}) 干净编译容器镜像 ${builder_img}..."
    local df_dir
    df_dir="$(mktemp -d /tmp/otoha-apt-df.XXXXXX)"
    cat > "$df_dir/Dockerfile" <<EOF
FROM ${base_image}
ARG USE_CN_MIRRORS=0
ENV DEBIAN_FRONTEND=noninteractive
RUN if [ "\$USE_CN_MIRRORS" = "1" ]; then \\
      sed -i 's|http://archive.ubuntu.com|http://mirrors.ustc.edu.cn|g; s|http://security.ubuntu.com|http://mirrors.ustc.edu.cn|g; s|http://deb.debian.org|http://mirrors.ustc.edu.cn|g; s|https://deb.debian.org|http://mirrors.ustc.edu.cn|g' /etc/apt/sources.list /etc/apt/sources.list.d/*.sources 2>/dev/null || true; \\
    fi \\
    && apt-get update && apt-get install -y --no-install-recommends \\
      build-essential \\
      ca-certificates \\
      cmake \\
      curl \\
      dpkg-dev \\
      apt-utils \\
      fcitx5 \\
      libfcitx5core-dev \\
      libfcitx5utils-dev \\
      libfcitx5config-dev \\
      fcitx5-modules-dev \\
      git \\
      libayatana-appindicator3-dev \\
      libgtk-3-dev \\
      librsvg2-dev \\
      libsoup-3.0-dev \\
      libssl-dev \\
      libwebkit2gtk-4.1-dev \\
      ninja-build \\
      nlohmann-json3-dev \\
      patch \\
      pkg-config \\
      python3 \\
      xz-utils \\
    && rm -rf /var/lib/apt/lists/*
RUN if [ "\$USE_CN_MIRRORS" = "1" ]; then \\
      export RUSTUP_DIST_SERVER=https://mirrors.ustc.edu.cn/rust-static; \\
      export RUSTUP_UPDATE_ROOT=https://mirrors.ustc.edu.cn/rust-static/rustup; \\
    fi \\
    && curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH="/root/.cargo/bin:/opt/node/bin:\${PATH}"
EOF
    docker build "${docker_build_proxy_args[@]}" --build-arg "USE_CN_MIRRORS=${use_cn_mirrors:-0}" -t "$builder_img" "$df_dir"
    rm -rf "$df_dir"
  fi

  local work_dir
  work_dir="$(mktemp -d "/tmp/otoha-apt-work-${suite}.XXXXXX")"
  trap 'rm -rf "$work_dir"' RETURN

  mkdir -p "$work_dir/in" "$work_dir/out"
  cp "$cache_dir/$tarball_name" "$work_dir/in/$tarball_name"
  cp "$node_tar" "$work_dir/in/node.tar.xz"
  cp "$ort_dir/libonnxruntime.so" "$work_dir/in/libonnxruntime.so"
  cp "$ort_dir/LICENSE" "$work_dir/in/LICENSE-ONNXRUNTIME-MIT"
  cp "$repo_root/packaging/aur/otoha/otoha-release-keys.json" "$work_dir/in/otoha-release-keys.json"

  echo "==> 在 ${builder_img} 中编译并打包 ${suite} (${debver})..."
  docker run --rm \
    "${docker_net_args[@]}" \
    -e "PKGVER=${pkgver}" \
    -e "DEBVER=${debver}" \
    -e "ORT_VER=${ort_ver}" \
    -e "SUITE=${suite}" \
    -v "$work_dir:/work:rw" \
    -v "$cache_dir/cargo:/root/.cargo/registry:rw" \
    -v "$cache_dir/pnpm:/root/.pnpm-store:rw" \
    "$builder_img" \
    bash -euo pipefail -c '
      mkdir -p /opt/node /build
      tar -xf /work/in/node.tar.xz -C /opt/node --strip-components=1
      export PATH="/root/.cargo/bin:/opt/node/bin:${PATH}"
      corepack enable
      corepack prepare pnpm@12 --activate

      tar -xzf "/work/in/otoha-ime-${PKGVER}.tar.gz" -C /build
      cd "/build/otoha-ime-${PKGVER}"

      unset OTOHA_UPDATE_BASE_URL OTOHA_UPDATE_PUBKEYS_JSON OTOHA_UPDATE_PGP_KEYS_JSON

      # 1. 构建 otoha-runtime
      cargo build --locked --release -p otoha-runtime --manifest-path Cargo.toml

      # 2. 构建唯一控制面 otohactl（注入官方更新地址与双 OpenPGP 公钥）
      OTOHA_UPDATE_BASE_URL="https://otoha-api.xyber-nova.space" \
      OTOHA_UPDATE_PGP_KEYS_JSON="$(< /work/in/otoha-release-keys.json)" \
        cargo build --locked --release -p otoha-ctl --bin otohactl --manifest-path Cargo.toml

      # 3. 构建 otoha-studio（零直接网络依赖）
      (
        cd apps/studio
        pnpm install --frozen-lockfile --store-dir /root/.pnpm-store
        pnpm build
      )
      cargo build --locked --release --features custom-protocol -p otoha-studio --manifest-path Cargo.toml

      # 4. 构建 fcitx5-otoha 原生插件并执行测试
      cmake -S frontends/fcitx5 -B frontends/fcitx5/build -G Ninja \
        -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX=/usr \
        -DBUILD_TESTING=ON
      cmake --build frontends/fcitx5/build
      ctest --test-dir frontends/fcitx5/build --output-on-failure

      # 5. 利用 dpkg-shlibdeps 计算各二进制在当前发行版下的精确运行期共享库依赖
      mkdir -p /tmp/shlib/debian
      cat > /tmp/shlib/debian/control <<CTRL
Source: otoha
Section: utils
Priority: optional
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>

Package: otoha-runtime
Architecture: amd64

Package: otoha-ctl
Architecture: amd64

Package: otoha-studio
Architecture: amd64

Package: fcitx5-otoha
Architecture: amd64
CTRL

      calc_shlibs() {
        local bin
        bin="$(realpath "$1")"
        (
          cd /tmp/shlib
          dpkg-shlibdeps -O "$bin" | sed -n "s/^shlibs:Depends=//p"
        )
      }

      runtime_shlibs="$(calc_shlibs target/release/otoha-runtime)"
      ctl_shlibs="$(calc_shlibs target/release/otohactl)"
      studio_shlibs="$(calc_shlibs target/release/otoha-studio)"
      fcitx5_shlibs="$(calc_shlibs frontends/fcitx5/build/libotoha.so)"

      # ── 打包 1: otoha-runtime ──
      stage=/tmp/pkg/otoha-runtime
      rm -rf "$stage"
      install -Dm755 target/release/otoha-runtime "$stage/usr/lib/otoha/otoha-runtime"
      install -dm755 "$stage/usr/bin"
      ln -s /usr/lib/otoha/otoha-runtime "$stage/usr/bin/otoha-runtime"
      install -Dm644 /work/in/libonnxruntime.so "$stage/usr/lib/otoha/libonnxruntime.so.${ORT_VER}"
      ln -s "libonnxruntime.so.${ORT_VER}" "$stage/usr/lib/otoha/libonnxruntime.so.1"
      install -Dm644 packaging/systemd/otoha-worker.service "$stage/usr/lib/systemd/user/otoha-worker.service"
      install -Dm644 NOTICE "$stage/usr/share/doc/otoha-runtime/NOTICE"
      install -Dm644 /work/in/LICENSE-ONNXRUNTIME-MIT "$stage/usr/share/doc/otoha-runtime/LICENSE-ONNXRUNTIME-MIT"
      mkdir -p "$stage/DEBIAN"
      size_kb="$(du -sk "$stage" | awk "{print \$1}")"
      cat > "$stage/DEBIAN/control" <<CTRL
Package: otoha-runtime
Version: ${DEBVER}
Architecture: amd64
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>
Section: utils
Priority: optional
Installed-Size: ${size_kb}
Depends: ${runtime_shlibs}, libstdc++6, libgcc-s1
Recommends: otoha-ctl, fcitx5-otoha, otoha-studio
Homepage: https://otoha.xyber-nova.space
Description: 音羽本地神经网络中文输入法推理与编排守护进程（OMP v1.0）
 纯本地离线单核 CPU 神经整句推理守护进程，内置兼容的 ONNX Runtime ${ORT_VER} 私有动态库。
CTRL
      dpkg-deb --root-owner-group -Zxz --build "$stage" "/work/out/otoha-runtime_${DEBVER}_amd64.deb"

      # ── 打包 2: otoha-ctl ──
      stage=/tmp/pkg/otoha-ctl
      rm -rf "$stage"
      install -Dm755 target/release/otohactl "$stage/usr/bin/otohactl"
      install -Dm644 packaging/systemd/otoha-update.service "$stage/usr/lib/systemd/user/otoha-update.service"
      install -Dm644 packaging/systemd/otoha-update.timer "$stage/usr/lib/systemd/user/otoha-update.timer"
      install -Dm644 NOTICE "$stage/usr/share/doc/otoha-ctl/NOTICE"
      mkdir -p "$stage/DEBIAN"
      size_kb="$(du -sk "$stage" | awk "{print \$1}")"
      cat > "$stage/DEBIAN/control" <<CTRL
Package: otoha-ctl
Version: ${DEBVER}
Architecture: amd64
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>
Section: utils
Priority: optional
Installed-Size: ${size_kb}
Depends: otoha-runtime (= ${DEBVER}), ${ctl_shlibs}, ca-certificates
Homepage: https://otoha.xyber-nova.space
Description: 音羽输入法统一控制面命令行工具（otohactl）
 提供服务托管、离线/在线模型包管理、体检诊断与签名更新目录周期性检查。
CTRL
      dpkg-deb --root-owner-group -Zxz --build "$stage" "/work/out/otoha-ctl_${DEBVER}_amd64.deb"

      # ── 打包 3: otoha-studio ──
      stage=/tmp/pkg/otoha-studio
      rm -rf "$stage"
      install -Dm755 target/release/otoha-studio "$stage/usr/bin/otoha-studio"
      install -Dm644 apps/studio/otoha-studio.desktop "$stage/usr/share/applications/otoha-studio.desktop"
      install -Dm644 apps/studio/src-tauri/icons/32x32.png "$stage/usr/share/icons/hicolor/32x32/apps/otoha-studio.png"
      install -Dm644 apps/studio/src-tauri/icons/128x128.png "$stage/usr/share/icons/hicolor/128x128/apps/otoha-studio.png"
      install -Dm644 apps/studio/src-tauri/icons/128x128@2x.png "$stage/usr/share/icons/hicolor/256x256/apps/otoha-studio.png"
      install -Dm644 docs/assets/otoha-logo.svg "$stage/usr/share/icons/hicolor/scalable/apps/otoha-studio.svg"
      install -Dm644 NOTICE "$stage/usr/share/doc/otoha-studio/NOTICE"
      mkdir -p "$stage/DEBIAN"
      size_kb="$(du -sk "$stage" | awk "{print \$1}")"
      cat > "$stage/DEBIAN/control" <<CTRL
Package: otoha-studio
Version: ${DEBVER}
Architecture: amd64
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>
Section: utils
Priority: optional
Installed-Size: ${size_kb}
Depends: otoha-runtime (= ${DEBVER}), otoha-ctl (= ${DEBVER}), ${studio_shlibs}, hicolor-icon-theme, libayatana-appindicator3-1
Homepage: https://otoha.xyber-nova.space
Description: 音羽输入法可选桌面图形控制面板
 底层统一调用 otohactl，提供模型管理、输入方案配置与本地统计看板。
CTRL
      dpkg-deb --root-owner-group -Zxz --build "$stage" "/work/out/otoha-studio_${DEBVER}_amd64.deb"

      # ── 打包 4: fcitx5-otoha ──
      stage=/tmp/pkg/fcitx5-otoha
      rm -rf "$stage"
      DESTDIR="$stage" cmake --install frontends/fcitx5/build
      for theme in otoha-light otoha-dark; do
        install -dm755 "$stage/usr/share/fcitx5/themes/${theme}"
        install -Dm644 "packaging/fcitx5-themes/${theme}"/* "$stage/usr/share/fcitx5/themes/${theme}/"
      done
      install -Dm644 NOTICE "$stage/usr/share/doc/fcitx5-otoha/NOTICE"
      mkdir -p "$stage/DEBIAN"
      size_kb="$(du -sk "$stage" | awk "{print \$1}")"
      cat > "$stage/DEBIAN/control" <<CTRL
Package: fcitx5-otoha
Version: ${DEBVER}
Architecture: amd64
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>
Section: utils
Priority: optional
Installed-Size: ${size_kb}
Depends: otoha-runtime (= ${DEBVER}), otoha-ctl (= ${DEBVER}), fcitx5 (>= 5.1), ${fcitx5_shlibs}
Homepage: https://otoha.xyber-nova.space
Description: 音羽原生直连 Fcitx5 输入法插件（含极光深浅主题）
 通过私有 Unix Domain Socket 直连 otoha-runtime，不依赖 librime，可与 fcitx5-rime 共存。
CTRL
      cat > "$stage/DEBIAN/postinst" <<POST
#!/bin/sh
set -e
if [ "\$1" = "configure" ] && [ -n "\${2:-}" ]; then
  cat <<MSG
==> Otoha 音羽输入法已升级，建议执行以下命令重载后台服务与 Fcitx5 插件：
  otohactl service restart
MSG
elif [ "\$1" = "configure" ]; then
  cat <<MSG
==> Otoha 音羽输入法已安装，请按以下三步启用：
  1. 启用后台推理服务：
       otohactl service install
  2. 获取首个 .omp 模型包：
       otohactl update consent --allow-check && otohactl update check && otohactl model install
       （也可运行 otohactl model import /path/to/otoha-*.omp --switch 或打开 Otoha Studio 导入）
  3. 重载 Fcitx5 并在 fcitx5-configtool 中添加「Otoha（音羽）」输入法（主题可选 otoha-light / otoha-dark）。
MSG
fi
POST
      chmod 0755 "$stage/DEBIAN/postinst"
      dpkg-deb --root-owner-group -Zxz --build "$stage" "/work/out/fcitx5-otoha_${DEBVER}_amd64.deb"

      # ── 打包 5: otoha 元包 ──
      stage=/tmp/pkg/otoha
      rm -rf "$stage"
      install -Dm644 NOTICE "$stage/usr/share/doc/otoha/NOTICE"
      mkdir -p "$stage/DEBIAN"
      size_kb="$(du -sk "$stage" | awk "{print \$1}")"
      cat > "$stage/DEBIAN/control" <<CTRL
Package: otoha
Version: ${DEBVER}
Architecture: all
Maintainer: Sakura Madoromi <sakuramadoromi@gmail.com>
Section: metapackages
Priority: optional
Installed-Size: ${size_kb}
Depends: otoha-runtime (= ${DEBVER}), otoha-ctl (= ${DEBVER}), otoha-studio (= ${DEBVER}), fcitx5-otoha (= ${DEBVER})
Homepage: https://otoha.xyber-nova.space
Description: 音羽本地神经网络中文输入法完整套件
 一次性安装 otoha-runtime、otoha-ctl、otoha-studio 与 fcitx5-otoha 四个组件。
CTRL
      dpkg-deb --root-owner-group -Zxz --build "$stage" "/work/out/otoha_${DEBVER}_all.deb"

      ls -lh /work/out/*.deb
    '

  # 将该 suite 产物写入独立 pool 子目录，避免跨发行版 ABI 混入
  rm -rf "$out_root/pool/main/o/otoha/${suite}"
  mkdir -p "$out_root/pool/main/o/otoha/${suite}" "$out_root/dists/${suite}/main/binary-amd64"
  cp -f "$work_dir/out"/*.deb "$out_root/pool/main/o/otoha/${suite}/"

  echo "==> 生成 APT dists/${suite} 索引元数据（Packages / Packages.gz / Release）..."
  docker run --rm \
    -e "SUITE=${suite}" \
    -v "$out_root:/repo:rw" \
    "$builder_img" \
    bash -euo pipefail -c '
      cd /repo
      rm -rf "dists/${SUITE}/main/binary-amd64/by-hash"
      rm -f "dists/${SUITE}/main/binary-amd64/Packages" "dists/${SUITE}/main/binary-amd64/Packages.gz"
      dpkg-scanpackages --multiversion "pool/main/o/otoha/${SUITE}" > "dists/${SUITE}/main/binary-amd64/Packages"
      gzip -k -9 -f "dists/${SUITE}/main/binary-amd64/Packages"
      rm -f "dists/${SUITE}/Release" "dists/${SUITE}/Release.gpg" "dists/${SUITE}/InRelease"
      # 开启 Acquire-By-Hash=yes：APT 客户端直接按 SHA-256 内容寻址拉取不可变索引，彻底免疫 CDN 边缘缓存失配
      apt-ftparchive \
        -o APT::FTPArchive::Release::Origin="Otoha" \
        -o APT::FTPArchive::Release::Label="Otoha" \
        -o APT::FTPArchive::Release::Suite="${SUITE}" \
        -o APT::FTPArchive::Release::Codename="${SUITE}" \
        -o APT::FTPArchive::Release::Architectures="amd64" \
        -o APT::FTPArchive::Release::Components="main" \
        -o APT::FTPArchive::Release::Acquire-By-Hash="yes" \
        -o APT::FTPArchive::Release::Description="Otoha 音羽本地神经网络中文输入法官方 APT 软件源 (${SUITE})" \
        release "dists/${SUITE}" > "dists/${SUITE}/Release"
      mkdir -p "dists/${SUITE}/main/binary-amd64/by-hash/SHA256" "dists/${SUITE}/main/binary-amd64/by-hash/SHA512"
      for idx in Packages Packages.gz; do
        src="dists/${SUITE}/main/binary-amd64/${idx}"
        cp -f "$src" "dists/${SUITE}/main/binary-amd64/by-hash/SHA256/$(sha256sum "$src" | awk "{print \$1}")"
        cp -f "$src" "dists/${SUITE}/main/binary-amd64/by-hash/SHA512/$(sha512sum "$src" | awk "{print \$1}")"
      done
    '
}

for s in "${suites[@]}"; do
  build_suite "$s"
done

echo "==> APT 软件源静态文件已生成至 ${out_root}（待 sign-repos.sh 执行 GPG 签名）"
find "$out_root" -maxdepth 4 -type f | sort
