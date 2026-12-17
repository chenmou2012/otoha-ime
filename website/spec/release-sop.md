---
title: 发版标准流程（Release SOP）
description: Otoha 音羽输入法 Linux（Fcitx5）发版完整操作手册：版本号同步、6-Crate 零网络审计、jj 硬件签名推 Tag、精简 Linux 便携包构建、Cloudflare R2、GitHub Release 与签名目录发布。
---

# 发版标准流程（Release SOP）

本手册记录 Otoha 音羽输入法（[`otoha-ime`](https://github.com/sakura-madoromi/otoha-ime)）自 `v0.5.0-rc.1` 起每次正式发版的标准操作流程，涵盖代码升版、本地自检、签名打标、精简 Linux 便携包构建、Cloudflare R2 分发、GitHub Release 发布以及签名更新目录（`/v1/catalog`）同步。

> 若仅发布新的 `.omp` / `.olp` / `.orp` 包或紧急公告，无需重发程序本体，直接跳至 [第 6 节：签发并推送签名更新目录](#_6-第四步-签发并推送签名更新目录-v1-catalog)。

## 1. 发版产物与分发矩阵

一次完整发版（以 `vX.Y.Z` 为例）需要对齐并产出以下全部资产：

| 产物类别 | 构建方式与位置 | 分发目标 | 校验与签名机制 |
| :--- | :--- | :--- | :--- |
| Linux 便携包 `otoha-X.Y.Z-linux-x86_64.tar.gz` | GitHub Actions [`release.yml`](https://github.com/sakura-madoromi/otoha-ime/blob/main/.github/workflows/release.yml)（`ubuntu-24.04`，纯 Rust SIMD 零 ORT 依赖，含 `otoha-runtime` / `otohactl` / `otoha-studio` / `libotoha.so`） | Cloudflare R2 `releases/vX.Y.Z/` + GitHub Release | `SHA256SUMS.txt` + 更新目录 OpenPGP 签名 |
| 统一安装脚本 `install.sh` | `tools/install.sh`（同步至 `website/public/install.sh`） | Cloudflare R2 `install.sh` + 官网 + GitHub Release | 与 `packaging/default-model.json` 一致性校验 |
| 官方 OMP v2.0 模型包（`.omp`） | `tools/pack_omp.py --check-bin target/release/otoha-runtime` | Cloudflare R2 `models/` + 签名目录 | `.omp.sha256` + 更新目录 OpenPGP 签名 |
| 官方 SAE 特征数据包（可选扩展） | `Otoha-5M/scripts/sae/export_public_sae_bundle.py` | Cloudflare R2 `sae/`（不写入普通用户自动更新队列） | `.tar.zst.sha256` + 官网校验表 |
| 更新与统计 Worker | `services/update-server/`（仅后端变更时部署） | Cloudflare Workers（`otoha-api.xyber-nova.space`） | 本地隔离配置部署，严禁将真实 `wrangler.toml` 入库 |
| 签名更新目录与公告 | `services/update-server/tools/sign-catalog.mjs` | `PUT /v1/admin/catalog`（D1 + 边缘缓存） | 单调递增 `catalog_seq` + OpenPGP 主钥分离签名 |
| 官网与下载页数据 | `website/scripts/sync-catalog.mjs` + VitePress | `website/data/releases.json` | 与签名目录单源同步 + VitePress 零死链构建 |

## 2. 前置环境与凭证清单

开始发版前，确认宿主机已就绪以下工具与凭证（所有密钥仅保存在本机或硬件令牌中，绝不写入 Git）：

- **版本控制与硬件签名**：已安装 `jj`（Jujutsu）与 `git`，FIDO2 硬件签名密钥已插入，且 `jj config list signing` 指向本机签名私钥。
- **OpenPGP 发布主钥**：本机 GnuPG 密钥环中持有官方发布主钥 `4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0`（`gpg --list-secret-keys` 可见）。
- **GitHub CLI**：`gh auth status` 对 `sakura-madoromi/otoha-ime` 拥有 `admin` / `push` 权限。
- **Cloudflare 凭证**：`services/update-server` 已完成 `wrangler login`（具备 Worker 部署与 R2 存储桶 `otoha-updates` 写入权限），并持有线上更新目录发布的管理员令牌 `OTOHA_ADMIN_TOKEN`。
- **本地构建工具**：Rust stable + `clippy`、Node.js 22+、pnpm 12+、CMake / Ninja / Fcitx5 开发包。

## 3. 第一步：统一升级版本号与本地全量检查

### 3.1 版本号对齐范围

版本号修改必须先获得发版授权。将程序版本号升级为 `X.Y.Z` 时，需同步更新以下活跃组件（完整清单由 [`tools/check-release-consistency.sh`](https://github.com/sakura-madoromi/otoha-ime/blob/main/tools/check-release-consistency.sh) 自动核验）：

- **Rust 8-Crate 工作区**：`crates/{otoha-rt,otoha-session,otoha-storage,otoha-protocol,otoha-updater,otoha-runtime,otoha-ctl}/Cargo.toml`、`apps/studio/src-tauri/Cargo.toml`，随后执行 `cargo update --workspace --offline` 刷新 `Cargo.lock`。
- **Linux Fcitx5 前端**：`frontends/fcitx5/CMakeLists.txt`（纯数字核心 `MAJOR.MINOR.PATCH`）、`frontends/fcitx5/otoha-addon.conf`。
- **Otoha Studio 与更新服务**：`apps/studio/package.json`、`apps/studio/src-tauri/tauri.conf.json`、`services/update-server/package.json`，以及 Studio 离线默认回退文案（`apps/studio/src/App.vue`、`apps/studio/src/views/ModelsView.vue`、`apps/studio/src/components/ui/ConsentDialog.vue`）。
- **安装脚本、官网与工作流**：`tools/install.sh`、`website/public/install.sh`（`OTOHA_DEFAULT_VERSION`）、`packaging/default-model.json`（如需更新基础模型）、`.github/workflows/release.yml`（`workflow_dispatch` 默认值）、`website/package.json`、`website/.vitepress/config.mts`。

### 3.2 本地全量测试与 6-Crate 零网络审计

推送前在仓库根目录依次通过全部检查：

```bash
# 1. 刷新 Cargo.lock（仅变更工作区版本号）
cargo update --workspace --offline

# 2. 构建 Studio 前端与验证更新服务单测
(cd apps/studio && pnpm typecheck && pnpm build)
(cd services/update-server && pnpm typecheck && pnpm test)

# 3. 全量 Rust 单元测试、集成测试与严格 Clippy
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings

# 4. Linux Fcitx5 原生插件编译与无头测试
cmake -S frontends/fcitx5 -B /tmp/otoha-fcitx5-release-check -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON
cmake --build /tmp/otoha-fcitx5-release-check
ctest --test-dir /tmp/otoha-fcitx5-release-check --output-on-failure
rm -rf /tmp/otoha-fcitx5-release-check

# 5. 发版一致性与 6-Crate 零网络依赖审计 + 官网零死链构建
./tools/check-release-consistency.sh --expected-version X.Y.Z --check-zero-net
(cd website && pnpm typecheck && pnpm build)
```

## 4. 第二步：硬件签名提交、打标签并推送 GitHub

本仓库使用 **Jujutsu（`jj`）** 配合底层 Git 协同工作：

```bash
# 1. 检查工作副本变更（安全红线：确认 services/update-server/wrangler.toml 未被修改）
jj --no-pager status

# 2. 填写发版提交说明、移动 main 书签并切出干净工作副本
jj --no-pager describe -m "release: vX.Y.Z（本次发版摘要）"
jj --no-pager bookmark set main -r @
jj --no-pager new

# 3. 执行硬件签名、在已签名提交上打 vX.Y.Z 标签并一次性推送
jj --no-pager sign -r main
jj --no-pager tag set vX.Y.Z -r main
jj --no-pager git push --bookmark main --tag vX.Y.Z
```

推送 `vX.Y.Z` 后会自动触发三条 GitHub Actions 流水线：
- **CI**（`.github/workflows/ci.yml`）：Linux 全工作区测试、6-Crate 零网络审计、`ts-rs` 零漂移、Studio、Update-Server 与 Arch Fcitx5 集成测试；
- **Website Build & Link Check**（`.github/workflows/website.yml`）：文档站类型检查与死链审计；
- **Release**（`.github/workflows/release.yml`）：在 `ubuntu-24.04` 上构建精简 `otoha-X.Y.Z-linux-x86_64.tar.gz`、`install.sh` 与 `SHA256SUMS.txt` 并创建 **Draft** 状态的 GitHub Release `vX.Y.Z`。

### 可选：同步部署更新服务 Worker

若本次发版修改了 `services/update-server/`，在独立临时目录中合并生产 `wrangler.toml` 部署，避免 `jj` 意外快照包含真实 `database_id` 的本地配置文件：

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

## 5. 第三步：同步 Linux 便携包至 Cloudflare R2 并转正 GitHub Release

等待 GitHub Actions `Release` 流水线完成后，拉取 Draft Release 资产、核对 SHA-256、上传至 Cloudflare R2 `releases/vX.Y.Z/` 与根 `install.sh`，并正式公开 GitHub Release：

```bash
gh run list -w Release -L 3
gh run watch <RUN_ID> --exit-status --compact

rel_dir="$(mktemp -d /tmp/otoha-linux-release.XXXXXX)"
gh release download vX.Y.Z -D "$rel_dir"

(
  cd "$rel_dir"
  sha256sum -c SHA256SUMS.txt
  ls -lh "otoha-X.Y.Z-linux-x86_64.tar.gz"
)

(
  cd services/update-server
  ./node_modules/.bin/wrangler r2 object put \
    "otoha-updates/releases/vX.Y.Z/otoha-X.Y.Z-linux-x86_64.tar.gz" \
    --remote --file "$rel_dir/otoha-X.Y.Z-linux-x86_64.tar.gz" \
    --content-type "application/gzip" \
    --cache-control "public, max-age=31536000, immutable"

  ./node_modules/.bin/wrangler r2 object put \
    "otoha-updates/releases/vX.Y.Z/SHA256SUMS.txt" \
    --remote --file "$rel_dir/SHA256SUMS.txt" \
    --content-type "text/plain; charset=utf-8" \
    --cache-control "public, max-age=3600"

  ./node_modules/.bin/wrangler r2 object put \
    "otoha-updates/install.sh" \
    --remote --file "$rel_dir/install.sh" \
    --content-type "text/x-shellscript; charset=utf-8" \
    --cache-control "public, max-age=300"
)

curl -fsSI "https://otoha-updates.xyber-nova.space/releases/vX.Y.Z/otoha-X.Y.Z-linux-x86_64.tar.gz"
curl -fsSL "https://otoha-updates.xyber-nova.space/releases/vX.Y.Z/SHA256SUMS.txt"

gh release edit vX.Y.Z \
  --draft=false \
  --latest \
  --title "Otoha 音羽输入法 vX.Y.Z" \
  --notes-file /tmp/release-notes-vX.Y.Z.md
```

## 6. 第四步：签发并推送签名更新目录（`/v1/catalog`）

所有安装包与模型包在 Cloudflare R2 与 GitHub Releases 确认公网可达后，更新线上签名目录：

1. 拉取当前线上目录作为基线：
   ```bash
   curl -fsSL https://otoha-api.xyber-nova.space/v1/catalog -o /tmp/catalog-live.json
   ```
2. 基于 `payload` 构造新目录文件 `/tmp/catalog-vX.Y.Z.json`：
   - **严格递增 `catalog_seq`**（`原序号 + 1`），更新 `published_at` 为当前 UTC ISO-8601 时间；
   - 在 `apps.releases` 中保留历史版本（`preferred: false`），新增 `version: "X.Y.Z"`（`channel: "stable"`、`preferred: true`、`linux-x86_64` 资产与精确 `size_bytes`/`sha256`），同步 `apps.preferred_version` 与 `apps.preferred_by_channel.stable`；
   - 在 `models.releases` 中登记现役 OMP v2.0 模型（如 `otoha-v2-flash-1217-w4dec-i8` 与 `otoha-v2-pro-1215-w4i8`）并将旧 V1 模型标为 `deprecated: true` + `superseded_by`；
   - 按需维护 `lexicons.releases`（OLP v1.0）、`rules.releases`（ORP v1.0）与 `announcements`。
3. 使用离线 OpenPGP 发布主钥签名并推送：
   ```bash
   node services/update-server/tools/sign-catalog.mjs sign-gpg \
     --in /tmp/catalog-vX.Y.Z.json \
     --local-user 4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0 \
     --out /tmp/signed-catalog-vX.Y.Z.json

   OTOHA_ADMIN_TOKEN="<你的 ADMIN_API_TOKEN>" \
   node services/update-server/tools/sign-catalog.mjs publish \
     --in /tmp/signed-catalog-vX.Y.Z.json \
     --endpoint https://otoha-api.xyber-nova.space
   ```

## 7. 第五步：同步官网数据与收尾提交

更新目录推送完成后，将官网元数据收口到一笔后续提交中（**切勿移动已发布的 `vX.Y.Z` 标签**）：

```bash
node website/scripts/sync-catalog.mjs \
  --from /tmp/catalog-vX.Y.Z.json \
  --check-mirrors

./tools/check-release-consistency.sh --expected-version X.Y.Z --check-zero-net --strict-catalog
(cd website && pnpm typecheck && pnpm build)

jj --no-pager describe -m "chore(release): 同步 vX.Y.Z 官网下载清单"
jj --no-pager bookmark set main -r @
jj --no-pager new
jj --no-pager sign -r main
jj --no-pager git push --bookmark main
```

## 8. 应急响应与回滚预案

- **程序新版本出现严重回归**：在签名目录中递增 `catalog_seq`，将问题版本标记为 `yanked: true`，把 `apps.preferred_version` 与 `apps.preferred_by_channel.stable` 切回上一稳定版本后重新 GPG 签名推送。
- **Linux 便携升级失败**：`otoha-runtime`（经 `otoha-updater`）在重启后 5 秒内自动检查新进程健康状态，失败即原子回退 `~/.otoha/current` 至上一版本槽位；也可重新运行 `install.sh --version <old_ver>` 指定版本恢复。
