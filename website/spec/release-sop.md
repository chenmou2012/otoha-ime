---
title: 发版标准流程（Release SOP）
description: Otoha 音羽输入法跨平台发版完整操作手册：版本号同步、前置门禁、jj 硬件签名推 Tag、Windows 云构建、多发行版 Linux 软件源、Cloudflare R2、GitHub Release 与签名目录发布。
---

# 发版标准流程（Release SOP）

本手册记录 Otoha 音羽输入法（[`otoha-ime`](https://github.com/sakura-madoromi/otoha-ime)）每次正式发版的标准操作流程，涵盖代码升版、本地门禁、签名打标、Windows 与多发行版 Linux 产物构建、Cloudflare R2 分发、GitHub Release 发布以及签名更新目录（`/v1/catalog`）同步。

> 若仅发布新的 `.omp` 神经网络模型包或紧急切换远程特性开关 / 公告，无需重发程序本体，直接跳至 [第 6 节：签发并推送更新目录](#_6-第四步-签发并推送签名更新目录-v1-catalog)。

## 1. 发版产物与分发矩阵

一次完整的小版本发版（以 `vX.Y.Z` 为例）需要对齐并产出以下全部资产：

| 产物类别 | 构建方式与位置 | 分发目标 | 校验与签名机制 |
| :--- | :--- | :--- | :--- |
| 源码标签归档 `vX.Y.Z.tar.gz` | 推送 `vX.Y.Z` 标签后由 GitHub 自动生成 | GitHub Tag / AUR / Linux 容器构建源 | SSH FIDO2 签名提交 + 归档 SHA-256 |
| Windows 安装包 `Otoha-Setup-X.Y.Z-x64.exe` | GitHub Actions [`release.yml`](https://github.com/sakura-madoromi/otoha-ime/blob/main/.github/workflows/release.yml)（`windows-2022`） | Cloudflare R2 `releases/vX.Y.Z/` + GitHub Release | `Otoha-Setup-X.Y.Z-x64.sha256`、`SHA256SUMS.txt`、更新目录离线签名 |
| macOS 安装包 `Otoha-X.Y.Z-macos-arm64.{pkg,tar.gz}` | GitHub Actions [`release.yml`](https://github.com/sakura-madoromi/otoha-ime/blob/main/.github/workflows/release.yml)（`macos-latest`） | GitHub Release（及可选 Homebrew Tap） | `SHA256SUMS-macos-arm64.txt`、`SHA256SUMS.txt`、`vtool` `minos 14.0` 核验、更新目录离线签名 |
| Arch Linux `pacman` 源 | `packaging/repos/build-arch.sh`（干净 Arch 容器） | Cloudflare R2 `repos/archlinux/x86_64/` | 包体 `.pkg.tar.zst.sig` + 实体化 `otoha.db.sig` / `otoha.files.sig` |
| Ubuntu / Debian `APT` 源 | `packaging/repos/build-apt.sh`（`noble` / `resolute` / `trixie`） | Cloudflare R2 `repos/apt/` | `InRelease` + `Release.gpg`（SHA-256 OpenPGP） |
| Fedora `DNF / RPM` 源 | `packaging/repos/build-rpm.sh`（Fedora `43` / `44` / `45`） | Cloudflare R2 `repos/rpm/` | `rpmsign` 包签名 + `repomd.xml.asc` |
| AUR 包声明 | `packaging/aur/otoha/{PKGBUILD,.SRCINFO}` | `otoha-ime` 仓库（及 AUR 同步） | 回填 `vX.Y.Z.tar.gz` 真实 SHA-256 |
| 更新与统计 Worker | `services/update-server/`（仅后端变更时部署） | Cloudflare Workers（`otoha-api.xyber-nova.space`） | 本地隔离配置部署，严禁将真实 `wrangler.toml` 入库 |
| 签名更新目录与公告 | `services/update-server/tools/sign-catalog.mjs` | `PUT /v1/admin/catalog`（D1 + 边缘缓存） | 单调递增 `catalog_seq` + OpenPGP 主钥分离签名 |
| 官网与下载页数据 | `website/scripts/sync-catalog.mjs` + VitePress | `website/data/releases.json` | 与签名目录单源同步 + VitePress 零死链构建 |

## 2. 前置环境与凭证清单

开始发版前，确认宿主机已就绪以下工具与凭证（所有密钥仅保存在本机或硬件令牌中，绝不写入 Git 或容器镜像）：

- **版本控制与硬件签名**：已安装 `jj`（Jujutsu）与 `git`，FIDO2 硬件签名密钥已插入，且 `jj config list signing` 指向本机签名私钥；KDE Wayland 环境下可配合 `ksshaskpass` 完成图形弹窗鉴权。
- **OpenPGP 发布主钥**：本机 GnuPG 密钥环中持有官方发布主钥 `4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0`（`gpg --list-secret-keys` 可见），且 `gpg-agent` 正常运行（RPM 容器代签依赖 `agent-extra-socket`）。
- **GitHub CLI**：`gh auth status` 对 `sakura-madoromi/otoha-ime` 拥有 `admin` / `push` 权限。
- **Cloudflare 凭证**：`services/update-server` 已完成 `wrangler login`（具备 Worker 部署与 R2 存储桶 `otoha-updates` 写入权限），并持有线上更新目录发布的管理员令牌 `OTOHA_ADMIN_TOKEN`。
- **本地构建工具**：Rust stable + `clippy` + `x86_64-pc-windows-gnu` 目标、Node.js 22+、pnpm 12+、CMake / Ninja / Fcitx5 开发包，以及运行中的 Docker 守护进程。

## 3. 第一步：统一升级版本号与本地全量门禁

### 3.1 版本号对齐范围

版本号修改必须先获得发版授权。将程序版本号升级为 `X.Y.Z` 时，需同步更新以下全部文件（完整清单由 [`scripts/check-release-consistency.sh`](https://github.com/sakura-madoromi/otoha-ime/blob/main/scripts/check-release-consistency.sh) 自动核验）：

- **Rust 工作区**：`crates/otoha-protocol/Cargo.toml`、`runtime/Cargo.toml`、`studio/src-tauri/Cargo.toml`，随后执行 `cargo update --workspace --offline` 刷新 `Cargo.lock`。
- **原生输入法前端**：`fcitx5/CMakeLists.txt`、`fcitx5/otoha-addon.conf`、`rime/otoha.schema.yaml`、`macos/Info.plist`（`CFBundleShortVersionString` 与 `CFBundleVersion`）、`macos/Tests/ipc_smoke_test.swift`。
- **Otoha Studio 与更新服务**：`studio/package.json`、`studio/src-tauri/tauri.conf.json`、`services/update-server/package.json`，以及 Studio 离线默认回退文案（`studio/src/App.vue`、`studio/src/views/ModelsView.vue`、`studio/src/components/ui/ConsentDialog.vue`）。
- **安装包与工作流默认值**：`packaging/windows/otoha-setup.iss`（`MyAppVersion`）、`packaging/windows/build-installer.ps1`（`$Version`）、`packaging/macos/homebrew/otoha.rb`（`version`）、`.github/workflows/release.yml`（`workflow_dispatch` 默认值）、`README.md`。
- **AUR 包声明**：`packaging/aur/otoha/PKGBUILD` 与 `.SRCINFO` 先将 `pkgver` 设为 `X.Y.Z`、`vX.Y.Z.tar.gz` 的哈希暂置 `'SKIP'`（待推送 Tag 后立即回填真实 SHA-256，切勿填写虚构哈希）。

> **不要改动协议与模型兼容下限**：既有 `.omp` 模型的 `min_runtime_version`（如 `"0.4.0"`）、OMP `v1.0` 规范版本及更新目录 `schema_version: 1` 属于向后兼容契约，小版本发版一律保持不变。`website/data/releases.json` 建议在 Windows 安装包构建完成后再同步真实大小与 SHA-256，避免官网短暂暴露失效链接。

### 3.2 本地全量测试与一致性自检

推送前在仓库根目录依次通过全部检查：

```bash
# 1. 刷新 Cargo.lock（仅变更工作区版本号）
cargo update --workspace --offline

# 2. 构建 Studio 前端与验证更新服务单测
(cd studio && pnpm build)
(cd services/update-server && pnpm typecheck && pnpm test)

# 3. 全量 Rust 单元测试、集成测试、严格 Clippy 与 Windows 目标交叉检查
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo check --locked --target x86_64-pc-windows-gnu -p otoha-studio --lib

# 4. Linux Fcitx5 原生插件编译与无头测试
cmake -S fcitx5 -B /tmp/otoha-fcitx5-release-check -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON
cmake --build /tmp/otoha-fcitx5-release-check
ctest --test-dir /tmp/otoha-fcitx5-release-check --output-on-failure
rm -rf /tmp/otoha-fcitx5-release-check

# 5. 发版一致性与 otoha-runtime 零网络依赖门禁
#    （注：发 Tag 前若 website/data/releases.json 尚未同步，可先核对除该项外其余全部 OK）
./scripts/check-release-consistency.sh --expected-version X.Y.Z --check-zero-net
```

## 4. 第二步：硬件签名提交、打标签并推送 GitHub

本仓库日常使用 **Jujutsu（`jj`）** 配合底层 Git 协同工作，提交签名采用 `revsets.git-sign-on-push = "~signed() & mine()"`：

```bash
# 1. 检查工作副本变更（若新增大体积评测图超过 1 MiB，可临时放宽 snapshot.max-new-file-size）
jj --no-pager --config snapshot.max-new-file-size=2MiB status
# 安全红线：务必确认 services/update-server/wrangler.toml 未被修改或纳入提交

# 2. 填写发版提交说明、移动 main 书签并切出干净工作副本
jj --no-pager describe -m "release: vX.Y.Z（本次发版摘要）"
jj --no-pager bookmark set main -r @
jj --no-pager new

# 3. 执行硬件签名、在已签名提交上打 vX.Y.Z 标签并一次性推送
#    （在非 TTY 的桌面自动化环境中，显式指定 SSH_ASKPASS=/usr/bin/ksshaskpass 与 SSH_ASKPASS_REQUIRE=force）
jj --no-pager sign -r main
jj --no-pager tag set vX.Y.Z -r main
jj --no-pager git push --bookmark main --tag vX.Y.Z
```

推送 `vX.Y.Z` 后会自动触发三条 GitHub Actions 流水线：
- **CI**（`.github/workflows/ci.yml`）：Linux / Windows 全套测试与零联网审计；
- **Website Build & Link Check**（`.github/workflows/website.yml`）：文档站类型检查与死链审计；
- **Release**（`.github/workflows/release.yml`）：在 `windows-2022` 上并行编译 Rust 运行时、Otoha Studio 与隔离版 Rime + Weasel，封装 `Otoha-Setup-X.Y.Z-x64.exe` 并创建 **Draft** 状态的 GitHub Release `vX.Y.Z`。

### 可选：同步部署更新服务 Worker

若本次发版修改了 `services/update-server/` 的校验或路由逻辑，在独立临时目录中合并生产 `wrangler.toml` 部署，避免 `jj` 意外快照包含真实 `database_id` 的本地配置文件：

```bash
tmp_dir="$(mktemp -d /tmp/otoha-wrangler-deploy.XXXXXX)"
chmod 700 "$tmp_dir"
cp -a services/update-server/{src,package.json,tsconfig.json,migrations} "$tmp_dir/"
ln -s "$PWD/services/update-server/node_modules" "$tmp_dir/node_modules"
# 将本地保存的生产 wrangler.toml 写入 "$tmp_dir/wrangler.toml"（权限 0600）后部署：
(cd "$tmp_dir" && ./node_modules/.bin/wrangler deploy)
rm -rf "$tmp_dir"
curl -fsS -o /dev/null -w "HTTP %{http_code}\n" https://otoha-api.xyber-nova.space/v1/catalog
```

## 5. 第三步：并行构建多平台产物、同步 R2 与发布 Release

标签推送后，可以**同时**监控 GitHub Actions Windows 构建与执行本地 Linux 多发行版容器打包。

### 5.1 拉取官方源码归档并回填 AUR 哈希

```bash
mkdir -p /tmp/otoha-repo-cache
curl -fL --retry 3 \
  "https://github.com/sakura-madoromi/otoha-ime/archive/refs/tags/vX.Y.Z.tar.gz" \
  -o "/tmp/otoha-repo-cache/otoha-ime-X.Y.Z.tar.gz"
sha256sum "/tmp/otoha-repo-cache/otoha-ime-X.Y.Z.tar.gz"
```

将输出的 64 位十六进制哈希回填至 `packaging/aur/otoha/PKGBUILD` 与 `packaging/aur/otoha/.SRCINFO`（替换临时 `'SKIP'`）。

### 5.2 构建、签名、发布并在线验收 Linux 多发行版 R2 软件源

为避免并发竞争 Cargo / pnpm 缓存锁，按顺序运行容器构建脚本（共享 `/tmp/otoha-repo-cache` 缓存，二次构建很快）：

```bash
# 1. 干净容器依次构建 Arch / Ubuntu (noble, resolute) & Debian (trixie) / Fedora (43, 44, 45)
bash packaging/repos/build-arch.sh
bash packaging/repos/build-apt.sh
bash packaging/repos/build-rpm.sh

# 2. 宿主机统一 OpenPGP 签名与建库（私钥永不挂载进容器，RPM 经 agent-extra-socket 代签）
bash packaging/repos/sign-repos.sh

# 3. 发布至 Cloudflare R2（自动保证先传不可变软件包、后传索引元数据，避免悬空索引）
bash packaging/repos/publish-r2.sh

# 4. 在 7 个全新官方发行版容器中直接从线上 R2 安装、验签、跑推理与体检
bash packaging/repos/verify-live-repos.sh
```

### 5.3 下载 Windows 构建产物、同步 R2 并转正 GitHub Release

等待 GitHub Actions `Release` 流水线绿灯完成：

```bash
# 查看并等待 Release 流水线完成
gh run list -w Release -L 3
gh run watch <RUN_ID> --exit-status --compact
```

流水线完成后，拉取 Draft Release 资产、核对 SHA-256、上传至 Cloudflare R2 `releases/vX.Y.Z/` 并正式发布 GitHub Release：

```bash
win_dir="$(mktemp -d /tmp/otoha-win-release.XXXXXX)"
gh release download vX.Y.Z -D "$win_dir"

# 1. 核验 SHA-256 并生成标准 .sha256 文件（与官网及校验指南命名一致）
(
  cd "$win_dir"
  sha256sum -c SHA256SUMS.txt
  sha256sum "Otoha-Setup-X.Y.Z-x64.exe" > "Otoha-Setup-X.Y.Z-x64.sha256"
  ls -l "Otoha-Setup-X.Y.Z-x64.exe"
  cat "Otoha-Setup-X.Y.Z-x64.sha256"
)

# 2. 上传安装包与校验文件至 Cloudflare R2（包体不可变长缓存，校验文件短缓存）
(
  cd services/update-server
  ./node_modules/.bin/wrangler r2 object put \
    "otoha-updates/releases/vX.Y.Z/Otoha-Setup-X.Y.Z-x64.exe" \
    --remote \
    --file "$win_dir/Otoha-Setup-X.Y.Z-x64.exe" \
    --content-type "application/vnd.microsoft.portable-executable" \
    --cache-control "public, max-age=31536000, immutable"

  ./node_modules/.bin/wrangler r2 object put \
    "otoha-updates/releases/vX.Y.Z/Otoha-Setup-X.Y.Z-x64.sha256" \
    --remote \
    --file "$win_dir/Otoha-Setup-X.Y.Z-x64.sha256" \
    --content-type "text/plain; charset=utf-8" \
    --cache-control "public, max-age=3600"
)

# 3. 校验 R2 公网地址可达（HTTP 200 且字节数匹配）
curl -fsSI "https://otoha-updates.xyber-nova.space/releases/vX.Y.Z/Otoha-Setup-X.Y.Z-x64.exe"
curl -fsSL "https://otoha-updates.xyber-nova.space/releases/vX.Y.Z/Otoha-Setup-X.Y.Z-x64.sha256"

# 4. 将 Draft Release 补齐发版标题与说明并正式公开（同时附加 .sha256 方便核验）
gh release upload vX.Y.Z "$win_dir/Otoha-Setup-X.Y.Z-x64.sha256" --clobber
gh release edit vX.Y.Z \
  --draft=false \
  --latest \
  --title "Otoha 音羽输入法 vX.Y.Z" \
  --notes-file /tmp/release-notes-vX.Y.Z.md
```

## 6. 第四步：签发并推送签名更新目录（`/v1/catalog`）

所有安装包与镜像地址（Cloudflare R2 + GitHub Releases）确认公网可达后，更新线上签名目录，通知全网 Windows / Linux / macOS 客户端：

1. 拉取当前线上目录作为基线：
   ```bash
   curl -fsSL https://otoha-api.xyber-nova.space/v1/catalog -o /tmp/catalog-live.json
   ```
2. 基于 `payload` 构造新目录文件 `/tmp/catalog-vX.Y.Z.json`：
   - **严格递增 `catalog_seq`**（`原序号 + 1`），更新 `published_at` 为当前 UTC ISO-8601 时间；
   - 在 `apps.releases` 中保留历史版本（将其 `preferred` 设为 `false`），新增 `version: "X.Y.Z"`、`preferred: true`，填入精确 `size_bytes`、`sha256` 以及 R2（`priority: 1`）与 GitHub Releases（`priority: 2`）双镜像，并将 `apps.preferred_version` 与 `apps.preferred_by_channel.stable` 切换为 `"X.Y.Z"`；
   - 按需维护 `models.releases`（全目录须恰好有 1 条 `preferred: true`）、`announcements`（官方公告）以及 `feature_flags`（如 `short_lexicon_only` 临时特性开关）。
3. 使用离线 OpenPGP 发布主钥签名并自检：
   ```bash
   node services/update-server/tools/sign-catalog.mjs sign-gpg \
     --in /tmp/catalog-vX.Y.Z.json \
     --local-user 4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0 \
     --out /tmp/signed-catalog-vX.Y.Z.json
   ```
4. 推送至线上并核验生效：
   ```bash
   OTOHA_ADMIN_TOKEN="<你的 ADMIN_API_TOKEN>" \
   node services/update-server/tools/sign-catalog.mjs publish \
     --in /tmp/signed-catalog-vX.Y.Z.json \
     --endpoint https://otoha-api.xyber-nova.space

   # 验证线上已返回新 catalog_seq 与首选版本
   curl -fsSL https://otoha-api.xyber-nova.space/v1/catalog \
     | jq '.payload | fromjson | {catalog_seq, app: .apps.preferred_version, feature_flags, announcements: [.announcements[] | {id, title}]}'
   ```

## 7. 第五步：同步官网数据与收尾提交

更新目录推送完成后，将官网元数据、AUR 哈希与发版一致性自检全部收口到一笔后续提交中（**切勿移动已发布的 `vX.Y.Z` 标签**）：

```bash
# 1. 从线上已生效目录或本地 catalog JSON 同步 website/data/releases.json（含镜像可达性探测）
node website/scripts/sync-catalog.mjs \
  --from /tmp/catalog-vX.Y.Z.json \
  --check-mirrors

# 2. 更新官网导航与文档中的版本引用（website/.vitepress/config.mts、website/package.json 等）
# 3. 运行发版一致性终检与 VitePress 零死链构建
./scripts/check-release-consistency.sh --expected-version X.Y.Z --check-zero-net
(cd website && pnpm typecheck && pnpm build)

# 4. 使用 jj 提交并推送 main（不影响 vX.Y.Z 标签指向）
jj --no-pager describe -m "chore(release): 同步 vX.Y.Z AUR 源码哈希与官网下载清单"
jj --no-pager bookmark set main -r @
jj --no-pager new
jj --no-pager sign -r main
jj --no-pager git push --bookmark main
```

## 8. 应急响应与回滚预案

- **模型短词或线上特性异常**：无需重发程序，直接通过签名目录开启或调整 `feature_flags` 并下发公告；在线客户端将在下一轮 10 分钟 `ETag` 轮询内自动同步生效。
- **程序新版本出现严重回归**：在签名目录中递增 `catalog_seq`，将问题版本标记为 `yanked: true`，把 `apps.preferred_version` 与 `apps.preferred_by_channel.stable` 切回上一稳定版本后重新 GPG 签名推送；Windows 自动下载与官网下载页将立即停止分发问题版本。
- **Linux 软件源异常**：保留旧版软件包或在本地重新生成目标版本的签名索引后，执行 `packaging/repos/sign-repos.sh && packaging/repos/publish-r2.sh` 覆盖短缓存元数据（60 秒内全网生效），再用 `verify-live-repos.sh` 复检。
