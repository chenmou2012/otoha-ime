---
title: 自托管更新与统计服务
description: 在 Cloudflare Workers + D1 免费额度上部署开源的 Otoha 更新目录、公告与匿名活跃度服务。
---

# 自托管更新与统计服务

官方更新、公告与匿名活跃度服务端位于 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server)，基于 Cloudflare Workers + D1（SQLite）编写，无第三方运行时依赖，可在 Cloudflare 免费额度内运行，也可按同一协议部署到自建 HTTPS 后端。

## 1. 初始化数据库与密钥

```bash
cd services/update-server
pnpm install

# 1. 创建 Cloudflare D1 数据库，把输出的 database_id 填入 wrangler.toml
npx wrangler d1 create otoha-updates

# 2. 执行远程建表迁移（catalog_snapshots / clients / daily_active / daily_summary）
pnpm db:migrate:remote

# 3. 写入管理员发版与查询密钥（不要提交到 Git）
npx wrangler secret put ADMIN_API_TOKEN
```

## 2. 配置离线签名密钥

支持 OpenPGP（GPG）与 Ed25519，并支持「常用发版主钥 + 离线冷备应急钥」双公钥轮换。个人部署建议直接使用 OpenPGP（支持独立签名子密钥 `SUBKEY!` 或 YubiKey 硬件卡）：

```bash
# 导出本机 GPG 公钥（供客户端编译期注入）
node tools/sign-catalog.mjs export-gpg-pub --local-user <40位主密钥指纹>
```

在 `wrangler.toml` 里把受信任的 40 位大写主指纹数组填入 `TRUSTED_PGP_FINGERPRINTS_JSON`（如果只用 GPG，把 `TRUSTED_PUBLIC_KEYS_JSON` 留空为 `"{}"`），然后部署：

```bash
pnpm deploy
```

::: tip 自定义域名与 Universal SSL
建议在 Cloudflare 控制台为 Worker 绑定一级子域名（例如 `otoha-api.your-domain.example`），既能避开 `workers.dev` 在部分网络环境连不上的问题，也能直接使用 Universal SSL 自动签发证书（Universal SSL 默认不覆盖 `a.b.your-domain.example` 这类二级子域名）。
:::

## 3. 签名推送目录与公告

日常发版、切换首选模型或发布定向公告，只需修改单份目录 JSON 并递增 `catalog_seq`：

```bash
# 1. 复制模板并编辑版本、模型镜像与 announcements 数组
cp catalog.example.json catalog.prod.json

# 2. 本机 GPG 离线签名（脚本会自动调用 gpg --verify 自检）
node tools/sign-catalog.mjs sign-gpg \
  --in catalog.prod.json \
  --local-user <主指纹或签名子密钥!> \
  --out signed-catalog.json

# 3. 推送至线上服务并刷新边缘缓存
node tools/sign-catalog.mjs publish \
  --in signed-catalog.json \
  --endpoint https://otoha-api.your-domain.example \
  --token "$OTOHA_ADMIN_TOKEN"
```

## 4. 查询活跃度与留存统计

Worker 每天在 UTC 01:00（北京时间 09:00）运行一次 Cron 聚合任务，统计前一日的 DAU / WAU / MAU、新增客户端、系统/版本/模型分布以及 D1 / D7 / D30 留存，同时清理 95 天前的原始活跃明细。查询接口如下：

```bash
curl -sS -H "Authorization: Bearer $OTOHA_ADMIN_TOKEN" \
  "https://otoha-api.your-domain.example/v1/admin/stats?days=30" | jq .
```

返回的 JSON 包含 `today_live`（当天 UTC 实时汇总）和 `summaries`（按日预聚合报表数组）。如需查看累计分布，也可以直接用 `npx wrangler d1 execute otoha-updates --remote --command "..."` 查询 `clients` 与 `daily_active` 表。
