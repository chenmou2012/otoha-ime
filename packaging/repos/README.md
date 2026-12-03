# Otoha 多发行版静态软件源（Cloudflare R2）

本目录维护托管在 Cloudflare R2（`https://otoha-updates.xyber-nova.space/repos/`）上的官方 OpenPGP 签名静态 Linux 软件源构建、签名、发布与端到端验收集。

所有发行版共享同一把发版主签名密钥（指纹 `4C84 4E31 16EB 18AF 6625 9AB8 F9DA 9C74 D4FC 34D0`），神经网络 `.omp` 模型包统一通过 `otohactl`（或 Otoha Studio 图形界面）分发。

## 静态源目录结构

```text
https://otoha-updates.xyber-nova.space/repos/
├── otoha-archive-keyring.asc              # ASCII Armored 公钥（Arch / Fedora / 人工核验）
├── otoha-archive-keyring.gpg              # 二进制公钥环（Ubuntu / Debian APT Signed-By）
├── archlinux/x86_64/                      # Arch Linux pacman 源（依赖系统 extra/onnxruntime）
│   ├── otoha.db / otoha.db.sig            # 实体化索引（非符号链接）+ OpenPGP 签名
│   ├── otoha.files / otoha.files.sig
│   └── {otoha-runtime,otoha-ctl,otoha-studio,fcitx5-otoha,otoha}-*.pkg.tar.zst{,.sig}
├── apt/                                   # Debian 13 (trixie) & Ubuntu 24.04 (noble) / 26.04 (resolute) APT 源
│   ├── pool/main/o/otoha/<suite>/*.deb    # 5 个拆分包，otoha-runtime 内置私有 ONNX Runtime 1.24.4 至 /usr/lib/otoha/
│   └── dists/{noble,resolute,trixie}/{InRelease,Release,Release.gpg,main/binary-amd64/Packages*}
└── rpm/                                   # Fedora 43 / 44 / 45 DNF 源
    ├── otoha.repo                         # 开箱即用的 .repo（开启 gpgcheck=1 与 repo_gpgcheck=1）
    └── fedora/{43,44,45}/x86_64/          # 内置私有 ONNX Runtime 1.24.4 至 /usr/lib64/otoha/
        ├── *.rpm                          # 经 rpmsign 签名的 5 个拆分包
        └── repodata/{repomd.xml,repomd.xml.asc,...}
```

## 标准发版流水线

```bash
# 1. 分别在干净容器内构建各发行版拆分包
bash packaging/repos/build-arch.sh
bash packaging/repos/build-apt.sh          # 默认构建 noble + resolute + trixie
bash packaging/repos/build-rpm.sh          # 默认构建 Fedora 43 + 44 + 45

# 2. 在宿主机使用官方 GPG 主密钥统一签名并建库（私钥不进入容器）
bash packaging/repos/sign-repos.sh

# 3. 上传至 Cloudflare R2（包体长缓存，索引短缓存，先包后索引）
bash packaging/repos/publish-r2.sh

# 4. 在全新官方发行版容器中直接从线上 R2 安装并全链路验收
bash packaging/repos/verify-live-repos.sh
```
