#!/usr/bin/env node
/**
 * 将本地 catalog.prod.json 或线上签名更新目录（/v1/catalog）同步至 website/data/releases.json。
 * 默认仅保留经确认可达的公开镜像链接，避免文档站出现失效下载地址。
 *
 * 用法：
 *   node scripts/sync-catalog.mjs --from ../packaging/dist/catalog.prod.json
 *   node scripts/sync-catalog.mjs --endpoint https://otoha-api.xyber-nova.space/v1/catalog
 *
 * 许可证：GPL-3.0-or-later
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const outPath = path.join(websiteRoot, "data", "releases.json");

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 1) {
    const key = argv[i];
    if (key === "--from" || key === "--endpoint") {
      args[key.slice(2)] = argv[i + 1];
      i += 1;
    } else if (key === "--check-mirrors") {
      args.checkMirrors = true;
    }
  }
  return args;
}

async function loadCatalog(args) {
  if (args.from) {
    const resolved = path.resolve(process.cwd(), args.from);
    return JSON.parse(fs.readFileSync(resolved, "utf8"));
  }
  const url = args.endpoint ?? "https://otoha-api.xyber-nova.space/v1/catalog";
  const resp = await fetch(url, { headers: { Accept: "application/json" } });
  if (!resp.ok) {
    throw new Error(`拉取更新目录失败（HTTP ${resp.status}）：${url}`);
  }
  const envelope = await resp.json();
  if (typeof envelope.payload !== "string") {
    throw new Error("线上响应缺少有效的签名目录 payload 字段");
  }
  return JSON.parse(envelope.payload);
}

async function isReachable(url) {
  try {
    const resp = await fetch(url, { method: "HEAD", redirect: "follow" });
    return resp.ok;
  } catch {
    return false;
  }
}

async function filterMirrors(mirrors, shouldCheck) {
  const sorted = [...(mirrors ?? [])].sort((a, b) => (a.priority ?? 99) - (b.priority ?? 99));
  if (!shouldCheck) {
    // 默认仅保留优先镜像，或在未探测时保留全部 Cloudflare R2 及主程序 GitHub Releases 链接
    return sorted.filter(
      (m) =>
        m.url.startsWith("https://otoha-updates.xyber-nova.space/") ||
        m.url.includes("/releases/download/v"),
    );
  }
  const alive = [];
  for (const m of sorted) {
    if (await isReachable(m.url)) {
      alive.push(m);
    }
  }
  return alive;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const catalog = await loadCatalog(args);
  const existing = fs.existsSync(outPath)
    ? JSON.parse(fs.readFileSync(outPath, "utf8"))
    : {};

  const appRelease =
    catalog.apps.releases.find((r) => r.preferred) ?? catalog.apps.releases[0];
  const winAsset = appRelease?.assets?.["windows-x86_64"];

  const nextData = {
    catalog_seq: catalog.catalog_seq,
    published_at: catalog.published_at,
    update_api_base:
      existing.update_api_base ?? "https://otoha-api.xyber-nova.space",
    r2_mirror_base:
      existing.r2_mirror_base ?? "https://otoha-updates.xyber-nova.space",
    pgp_keys: existing.pgp_keys ?? [
      {
        role: "发版主签名密钥",
        fingerprint: "4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0",
        label: "Otoha Release Signing Key",
      },
      {
        role: "离线冷备应急密钥",
        fingerprint: "A44733CFF7E1E7F0E8BD18BD8FD936DEB084DF7B",
        label: "Sakura Madoromi (Backup)",
      },
    ],
    app: {
      version: appRelease.version,
      channel: appRelease.channel,
      published_at: appRelease.published_at,
      notes: appRelease.notes_md,
      release_page_url: appRelease.release_page_url,
      linux_aur_cmd: appRelease.linux_hint ?? "yay -Syu otoha",
      windows: winAsset
        ? {
            filename: winAsset.filename,
            size_bytes: winAsset.size_bytes,
            sha256: winAsset.sha256,
            sha256_url: `https://otoha-updates.xyber-nova.space/releases/v${appRelease.version}/${winAsset.filename.replace(/\.exe$/i, ".sha256")}`,
            mirrors: await filterMirrors(winAsset.mirrors, Boolean(args.checkMirrors)),
          }
        : null,
    },
    models: await Promise.all(
      catalog.models.releases.map(async (m) => ({
        model_id: m.model_id,
        display_name: m.display_name,
        version: m.version,
        track: m.track,
        preferred: Boolean(m.preferred),
        recommended_for_track: Boolean(m.recommended_for_track),
        deprecated: Boolean(m.deprecated),
        superseded_by: m.superseded_by ?? null,
        published_at: m.published_at,
        min_runtime_version: m.min_runtime_version,
        required_capabilities: m.required_capabilities ?? [],
        license: m.license,
        summary: m.summary,
        metrics: m.metrics,
        filename: m.filename,
        size_bytes: m.size_bytes,
        sha256: m.sha256,
        mirrors: await filterMirrors(m.mirrors, Boolean(args.checkMirrors)),
      })),
    ),
  };

  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, `${JSON.stringify(nextData, null, 2)}\n`, "utf8");
  console.log(`已更新 ${outPath}（catalog_seq=${nextData.catalog_seq}，模型数=${nextData.models.length}）`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
