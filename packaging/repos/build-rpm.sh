#!/usr/bin/env bash
# 在干净 Fedora Docker 容器中构建 Otoha 拆分 .rpm 包
# （内置微软官方 ONNX Runtime 1.24.4 动态库至 /usr/lib64/otoha/，并屏蔽私有依赖导出），
# 并生成标准 DNF/RPM 软件源结构与 otoha.repo（GPG 签名由 sign-repos.sh 统一完成）。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
out_root="${1:-$repo_root/packaging/dist/repos/rpm}"
shift || true
fedoras=("$@")
if [[ "${#fedoras[@]}" -eq 0 ]]; then
  fedoras=(43 44 45)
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

mkdir -p "$out_root" "$cache_dir/cargo" "$cache_dir/pnpm"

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

build_fedora() {
  local fver="$1"
  local base_image="fedora:${fver}"
  local builder_img="otoha-rpm-builder-fc${fver}:latest"

  if ! docker image inspect "$builder_img" >/dev/null 2>&1; then
    echo "==> 构建 Fedora ${fver} 干净编译容器镜像 ${builder_img}..."
    local df_dir
    df_dir="$(mktemp -d /tmp/otoha-rpm-df.XXXXXX)"
    local mirror_cmd="true"
    local rustup_env=""
    if [[ "$use_cn_mirrors" == "1" ]]; then
      mirror_cmd="for f in /etc/yum.repos.d/fedora.repo /etc/yum.repos.d/fedora-updates.repo /usr/share/dnf5/repos.d/fedora.repo /usr/share/dnf5/repos.d/fedora-updates.repo; do if [ -f \"\$f\" ]; then sed -e 's|^metalink=|#metalink=|g' -e 's|^#baseurl=http://download.example/pub/fedora/linux|baseurl=https://mirrors.ustc.edu.cn/fedora|g' -i \"\$f\"; fi; done"
      rustup_env="RUSTUP_DIST_SERVER=https://mirrors.ustc.edu.cn/rust-static RUSTUP_UPDATE_ROOT=https://mirrors.ustc.edu.cn/rust-static/rustup"
    fi
    cat > "$df_dir/Dockerfile" <<EOF
FROM ${base_image}
RUN ${mirror_cmd} && dnf install -y --setopt=install_weak_deps=False \\
      ca-certificates \\
      cmake \\
      createrepo_c \\
      curl \\
      fcitx5 \\
      fcitx5-devel \\
      gcc \\
      gcc-c++ \\
      git \\
      gtk3-devel \\
      json-devel \\
      libayatana-appindicator-gtk3-devel \\
      librsvg2-devel \\
      libsoup3-devel \\
      ninja-build \\
      openssl-devel \\
      patch \\
      pkgconf-pkg-config \\
      rpm-build \\
      rpm-sign \\
      systemd-rpm-macros \\
      tar \\
      webkit2gtk4.1-devel \\
      xz \\
    && dnf clean all
RUN ${rustup_env} curl -fsSL https://sh.rustup.rs | ${rustup_env} sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH="/root/.cargo/bin:/opt/node/bin:\${PATH}"
EOF
    docker build "${docker_build_proxy_args[@]}" -t "$builder_img" "$df_dir"
    rm -rf "$df_dir"
  fi

  local work_dir
  work_dir="$(mktemp -d "/tmp/otoha-rpm-work-fc${fver}.XXXXXX")"
  trap 'rm -rf "$work_dir"' RETURN

  mkdir -p "$work_dir/in" "$work_dir/out"
  cp "$cache_dir/$tarball_name" "$work_dir/in/$tarball_name"
  cp "$node_tar" "$work_dir/in/node.tar.xz"
  cp "$ort_dir/libonnxruntime.so" "$work_dir/in/libonnxruntime.so"
  cp "$ort_dir/LICENSE" "$work_dir/in/LICENSE-ONNXRUNTIME-MIT"
  cp "$repo_root/packaging/aur/otoha/otoha-release-keys.json" "$work_dir/in/otoha-release-keys.json"

  cat > "$work_dir/in/otoha.spec" <<'SPEC'
%global debug_package %{nil}
%global _lto_cflags %{nil}
%global __provides_exclude_from ^%{_libdir}/otoha/.*$
%global __requires_exclude ^libonnxruntime\.so.*$

Name:           otoha
Version:        @PKGVER@
Release:        @PKGREL@%{?dist}
Summary:        音羽本地神经网络中文输入法完整套件
License:        GPL-3.0-or-later
URL:            https://otoha.xyber-nova.space
Source0:        otoha-ime-%{version}.tar.gz
Source1:        otoha-release-keys.json
Source2:        libonnxruntime.so
Source3:        LICENSE-ONNXRUNTIME-MIT

Requires:       otoha-runtime = %{version}-%{release}
Requires:       otoha-ctl = %{version}-%{release}
Requires:       otoha-studio = %{version}-%{release}
Requires:       fcitx5-otoha = %{version}-%{release}

%description
音羽本地神经网络中文输入法完整套件元包，自动安装 otoha-runtime、otoha-ctl、otoha-studio 与 fcitx5-otoha。

%package runtime
Summary:        音羽本地神经网络中文输入法推理与编排守护进程（OMP v1.0，纯离线）
Requires:       libstdc++
Requires:       libgcc

%description runtime
纯本地离线单核 CPU 神经整句推理守护进程，内置兼容的 ONNX Runtime @ORT_VER@ 私有动态库。

%package ctl
Summary:        音羽输入法统一控制面命令行工具（otohactl）
Requires:       otoha-runtime = %{version}-%{release}
Requires:       ca-certificates

%description ctl
提供服务托管、离线/在线模型包管理、体检诊断与签名更新目录周期性检查。

%package studio
Summary:        音羽输入法可选桌面图形控制面板
Requires:       otoha-runtime = %{version}-%{release}
Requires:       otoha-ctl = %{version}-%{release}
Requires:       hicolor-icon-theme
Requires:       libayatana-appindicator-gtk3

%description studio
底层统一调用 otohactl，提供模型管理、输入方案配置与本地统计看板。

%package -n fcitx5-otoha
Summary:        音羽原生直连 Fcitx5 输入法插件（含极光深浅主题）
Requires:       otoha-runtime = %{version}-%{release}
Requires:       otoha-ctl = %{version}-%{release}
Requires:       fcitx5 >= 5.1

%description -n fcitx5-otoha
通过私有 Unix Domain Socket 直连 otoha-runtime，不依赖 librime，可与 fcitx5-rime 共存。

%prep
%setup -q -n otoha-ime-%{version}
cp -f %{SOURCE3} LICENSE-ONNXRUNTIME-MIT

%build
export PATH="/root/.cargo/bin:/opt/node/bin:${PATH}"
export CARGO_TARGET_DIR=target
unset OTOHA_UPDATE_BASE_URL OTOHA_UPDATE_PUBKEYS_JSON OTOHA_UPDATE_PGP_KEYS_JSON

# 1. 构建 otoha-runtime
cargo build --locked --release -p otoha-runtime --manifest-path Cargo.toml

# 2. 构建唯一控制面 otohactl（注入官方更新地址与双 OpenPGP 公钥）
OTOHA_UPDATE_BASE_URL="https://otoha-api.xyber-nova.space" \
OTOHA_UPDATE_PGP_KEYS_JSON="$(< %{SOURCE1})" \
  cargo build --locked --release -p otoha-ctl --bin otohactl --manifest-path Cargo.toml

# 3. 构建 otoha-studio（零直接网络依赖）
(
  cd apps/studio
  pnpm install --frozen-lockfile --store-dir /root/.pnpm-store
  pnpm build
)
cargo build --locked --release --features custom-protocol -p otoha-studio --manifest-path Cargo.toml

# 4. 构建 fcitx5-otoha 原生插件并运行测试
cmake -S frontends/fcitx5 -B frontends/fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX=%{_prefix} \
  -DBUILD_TESTING=ON
cmake --build frontends/fcitx5/build
ctest --test-dir frontends/fcitx5/build --output-on-failure

%install
# ── otoha-runtime ──
install -Dm755 target/release/otoha-runtime %{buildroot}%{_libdir}/otoha/otoha-runtime
install -dm755 %{buildroot}%{_bindir}
ln -s %{_libdir}/otoha/otoha-runtime %{buildroot}%{_bindir}/otoha-runtime
install -Dm644 %{SOURCE2} %{buildroot}%{_libdir}/otoha/libonnxruntime.so.@ORT_VER@
ln -s libonnxruntime.so.@ORT_VER@ %{buildroot}%{_libdir}/otoha/libonnxruntime.so.1
install -Dm644 packaging/systemd/otoha-worker.service %{buildroot}%{_prefix}/lib/systemd/user/otoha-worker.service

# ── otoha-ctl ──
install -Dm755 target/release/otohactl %{buildroot}%{_bindir}/otohactl
install -Dm644 packaging/systemd/otoha-update.service %{buildroot}%{_prefix}/lib/systemd/user/otoha-update.service
install -Dm644 packaging/systemd/otoha-update.timer %{buildroot}%{_prefix}/lib/systemd/user/otoha-update.timer

# ── otoha-studio ──
install -Dm755 target/release/otoha-studio %{buildroot}%{_bindir}/otoha-studio
install -Dm644 apps/studio/otoha-studio.desktop %{buildroot}%{_datadir}/applications/otoha-studio.desktop
install -Dm644 apps/studio/src-tauri/icons/32x32.png %{buildroot}%{_datadir}/icons/hicolor/32x32/apps/otoha-studio.png
install -Dm644 apps/studio/src-tauri/icons/128x128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/otoha-studio.png
install -Dm644 apps/studio/src-tauri/icons/128x128@2x.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/otoha-studio.png
install -Dm644 docs/assets/otoha-logo.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/otoha-studio.svg

# ── fcitx5-otoha ──
DESTDIR=%{buildroot} cmake --install frontends/fcitx5/build
for theme in otoha-light otoha-dark; do
  install -dm755 %{buildroot}%{_datadir}/fcitx5/themes/${theme}
  install -Dm644 packaging/fcitx5-themes/${theme}/* %{buildroot}%{_datadir}/fcitx5/themes/${theme}/
done

%post -n fcitx5-otoha
if [ "$1" -ge 2 ]; then
  cat <<'MSG'
==> Otoha 音羽输入法已升级，建议执行以下命令重载后台服务与 Fcitx5 插件：
  otohactl service restart
MSG
else
  cat <<'MSG'
==> Otoha 音羽输入法已安装，请按以下三步启用：
  1. 启用后台推理服务：
       otohactl service install
  2. 获取首个 .omp 模型包：
       otohactl update consent --allow-check && otohactl update check && otohactl model install
       （也可运行 otohactl model import /path/to/otoha-*.omp --switch 或打开 Otoha Studio 导入）
  3. 重载 Fcitx5 并在 fcitx5-configtool 中添加「Otoha（音羽）」输入法（主题可选 otoha-light / otoha-dark）。
MSG
fi

%files
%license NOTICE

%files runtime
%license NOTICE
%license LICENSE-ONNXRUNTIME-MIT
%dir %{_libdir}/otoha
%{_libdir}/otoha/otoha-runtime
%{_libdir}/otoha/libonnxruntime.so.@ORT_VER@
%{_libdir}/otoha/libonnxruntime.so.1
%{_bindir}/otoha-runtime
%{_prefix}/lib/systemd/user/otoha-worker.service

%files ctl
%license NOTICE
%{_bindir}/otohactl
%{_prefix}/lib/systemd/user/otoha-update.service
%{_prefix}/lib/systemd/user/otoha-update.timer

%files studio
%license NOTICE
%{_bindir}/otoha-studio
%{_datadir}/applications/otoha-studio.desktop
%{_datadir}/icons/hicolor/32x32/apps/otoha-studio.png
%{_datadir}/icons/hicolor/128x128/apps/otoha-studio.png
%{_datadir}/icons/hicolor/256x256/apps/otoha-studio.png
%{_datadir}/icons/hicolor/scalable/apps/otoha-studio.svg

%files -n fcitx5-otoha
%license NOTICE
%{_libdir}/fcitx5/libotoha.so
%{_datadir}/fcitx5/addon/otoha.conf
%{_datadir}/fcitx5/inputmethod/otoha.conf
%{_datadir}/fcitx5/themes/otoha-light/
%{_datadir}/fcitx5/themes/otoha-dark/
SPEC

  sed -i \
    -e "s/@PKGVER@/${pkgver}/g" \
    -e "s/@PKGREL@/${pkgrel}/g" \
    -e "s/@ORT_VER@/${ort_ver}/g" \
    "$work_dir/in/otoha.spec"

  echo "==> 在 ${builder_img} 中编译并打包 Fedora ${fver} RPM 软件包..."
  docker run --rm \
    "${docker_net_args[@]}" \
    -v "$work_dir:/work:rw" \
    -v "$cache_dir/cargo:/root/.cargo/registry:rw" \
    -v "$cache_dir/pnpm:/root/.pnpm-store:rw" \
    "$builder_img" \
    bash -euo pipefail -c '
      mkdir -p /opt/node /root/rpmbuild/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
      tar -xf /work/in/node.tar.xz -C /opt/node --strip-components=1
      export PATH="/root/.cargo/bin:/opt/node/bin:${PATH}"
      corepack enable
      corepack prepare pnpm@12 --activate

      cp /work/in/otoha-ime-*.tar.gz /root/rpmbuild/SOURCES/
      cp /work/in/otoha-release-keys.json /root/rpmbuild/SOURCES/
      cp /work/in/libonnxruntime.so /root/rpmbuild/SOURCES/
      cp /work/in/LICENSE-ONNXRUNTIME-MIT /root/rpmbuild/SOURCES/
      cp /work/in/otoha.spec /root/rpmbuild/SPECS/otoha.spec

      rpmbuild -bb /root/rpmbuild/SPECS/otoha.spec
      find /root/rpmbuild/RPMS -name "*.rpm" -exec cp -f {} /work/out/ \;
      ls -lh /work/out/*.rpm
    '

  local target_dir="$out_root/fedora/${fver}/x86_64"
  rm -rf "$target_dir"
  mkdir -p "$target_dir"
  cp -f "$work_dir/out"/*.rpm "$target_dir/"
  echo "==> Fedora ${fver} RPM 软件包已产出至 ${target_dir}"
}

for fv in "${fedoras[@]}"; do
  build_fedora "$fv"
done

# 生成标准 DNF .repo 配置文件（同时开启包签名与仓库元数据签名校验）
cat > "$out_root/otoha.repo" <<'REPO'
[otoha]
name=Otoha 音羽输入法官方软件源 (Fedora $releasever - $basearch)
baseurl=https://otoha-updates.xyber-nova.space/repos/rpm/fedora/$releasever/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc
metadata_expire=5m
REPO

echo "==> Fedora RPM 产物与 otoha.repo 已生成至 ${out_root}（待 sign-repos.sh 执行 RPM 签名与 createrepo_c 索引）"
find "$out_root" -maxdepth 4 -type f | sort
