#!/usr/bin/env node
/**
 * 构建前单源同步脚本：
 * 1. 将仓库 docs/assets/ 中的矢量图标与评测图表同步至 website/public/assets/；
 * 2. 将仓库权威规范（MODEL_STANDARD.md、UPDATE_PROTOCOL.md、SECURITY.md）同步生成对应文档页，
 *    并将指向仓库其他目录的相对链接转换为 GitHub 规范外链，确保静态站零死链。
 *
 * 许可证：GPL-3.0-or-later
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const websiteRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(websiteRoot, "..");

const GITHUB_REPO = "https://github.com/sakura-madoromi/otoha-ime";

/** 需要同步到站点静态目录的品牌图标与评测图片 */
const ASSET_FILES = [
  "otoha-logo.svg",
  "otoha-mark.svg",
  "otoha-tray-symbolic.svg",
  "e01_ecosystem_ob_chal_p1_zh.png",
  "e01_ecosystem_overview_4bench_zh.png",
];

function syncAssets() {
  const srcDir = path.join(repoRoot, "docs", "assets");
  const dstDir = path.join(websiteRoot, "public", "assets");
  fs.mkdirSync(dstDir, { recursive: true });

  for (const name of ASSET_FILES) {
    const src = path.join(srcDir, name);
    const dst = path.join(dstDir, name);
    if (!fs.existsSync(src)) {
      throw new Error(`缺少必需静态资源：${src}`);
    }
    const srcBuf = fs.readFileSync(src);
    if (!fs.existsSync(dst) || !fs.readFileSync(dst).equals(srcBuf)) {
      fs.writeFileSync(dst, srcBuf);
    }
  }

  // 同步文档实拍截图目录（docs/assets/screenshots -> website/public/assets/screenshots）
  const shotSrcDir = path.join(srcDir, "screenshots");
  const shotDstDir = path.join(dstDir, "screenshots");
  if (fs.existsSync(shotSrcDir)) {
    fs.mkdirSync(shotDstDir, { recursive: true });
    for (const entry of fs.readdirSync(shotSrcDir)) {
      if (!entry.endsWith(".png") && !entry.endsWith(".webp") && !entry.endsWith(".svg")) {
        continue;
      }
      const src = path.join(shotSrcDir, entry);
      const dst = path.join(shotDstDir, entry);
      const buf = fs.readFileSync(src);
      if (!fs.existsSync(dst) || !fs.readFileSync(dst).equals(buf)) {
        fs.writeFileSync(dst, buf);
      }
    }
  }

  // 同时复制浏览器标签页图标 favicon
  const faviconSrc = path.join(srcDir, "otoha-logo.svg");
  const faviconDst = path.join(websiteRoot, "public", "favicon.svg");
  const favBuf = fs.readFileSync(faviconSrc);
  if (!fs.existsSync(faviconDst) || !fs.readFileSync(faviconDst).equals(favBuf)) {
    fs.writeFileSync(faviconDst, favBuf);
  }
}

/** 将仓库内相对路径链接转换为 GitHub 主分支外链 */
function rewriteRepoLinks(markdown) {
  return markdown
    .replaceAll(
      "(../services/update-server/)",
      `(${GITHUB_REPO}/tree/main/services/update-server)`,
    )
    .replaceAll(
      "(../schema/otoha-update-catalog.schema.json)",
      `(${GITHUB_REPO}/blob/main/schema/otoha-update-catalog.schema.json)`,
    )
    .replaceAll(
      "(../schema/otoha-model-manifest.schema.json)",
      `(${GITHUB_REPO}/blob/main/schema/otoha-model-manifest.schema.json)`,
    )
    .replaceAll(
      "(LICENSE)",
      `(${GITHUB_REPO}/blob/main/LICENSE)`,
    )
    .replaceAll(
      "(NOTICE)",
      `(${GITHUB_REPO}/blob/main/NOTICE)`,
    );
}

/** 同步权威规范 Markdown，保留头部 Frontmatter 与单源说明提示 */
const SYNCED_DOCS = [
  {
    src: path.join(repoRoot, "docs", "MODEL_STANDARD.md"),
    dst: path.join(websiteRoot, "spec", "omp-v1.md"),
    frontmatter: {
      title: "OMP v1.0 与 OLEX v1 模型包规范",
      description:
        "Otoha 模型包标准（OMP v1.0）：tar+zstd 单文件归档布局、manifest.json 契约、ONNX v2 推理接口与 OLEX v1 经典词库规范。",
    },
    sourceLabel: "docs/MODEL_STANDARD.md",
    extraIntro:
      `> 本文与仓库 [\`docs/MODEL_STANDARD.md\`](${GITHUB_REPO}/blob/main/docs/MODEL_STANDARD.md) 单源同步。配套 JSON Schema 见 [\`schema/otoha-model-manifest.schema.json\`](${GITHUB_REPO}/blob/main/schema/otoha-model-manifest.schema.json)。`,
  },
  {
    src: path.join(repoRoot, "docs", "UPDATE_PROTOCOL.md"),
    dst: path.join(websiteRoot, "spec", "update-protocol.md"),
    frontmatter: {
      title: "更新目录、双签名与遥测协议（v1）",
      description:
        "Otoha 客户端与更新服务之间的 HTTPS 通信契约、Ed25519 / OpenPGP 双体系离线验签流程、防回放单调序号与 6 字段零 IP 匿名活跃度边界。",
    },
    sourceLabel: "docs/UPDATE_PROTOCOL.md",
    extraIntro:
      `> 本文与仓库 [\`docs/UPDATE_PROTOCOL.md\`](${GITHUB_REPO}/blob/main/docs/UPDATE_PROTOCOL.md) 单源同步。配套 JSON Schema 见 [\`schema/otoha-update-catalog.schema.json\`](${GITHUB_REPO}/blob/main/schema/otoha-update-catalog.schema.json)。`,
  },
  {
    src: path.join(repoRoot, "SECURITY.md"),
    dst: path.join(websiteRoot, "security", "policy.md"),
    frontmatter: {
      title: "安全策略与漏洞披露",
      description:
        "Otoha 音羽输入法的受支持版本周期、物理零网络边界说明以及私密漏洞报告渠道。",
    },
    sourceLabel: "SECURITY.md",
    extraIntro:
      `> 本文与仓库根目录 [\`SECURITY.md\`](${GITHUB_REPO}/blob/main/SECURITY.md) 单源同步。`,
  },
];

function syncMarkdownDocs() {
  for (const item of SYNCED_DOCS) {
    if (!fs.existsSync(item.src)) {
      throw new Error(`缺少源规范文档：${item.src}`);
    }
    const raw = fs.readFileSync(item.src, "utf8").replace(/\r\n/g, "\n").trimStart();
    const rewritten = rewriteRepoLinks(raw);

    // 在首个一级标题之后插入单源同步来源说明
    const lines = rewritten.split("\n");
    let body;
    if (lines[0]?.startsWith("# ")) {
      body = [lines[0], "", item.extraIntro, "", ...lines.slice(1)].join("\n");
    } else {
      body = [item.extraIntro, "", rewritten].join("\n");
    }

    const header = [
      "---",
      `title: ${JSON.stringify(item.frontmatter.title)}`,
      `description: ${JSON.stringify(item.frontmatter.description)}`,
      "---",
      "",
      `<!-- 自动同步自仓库 ${item.sourceLabel}，请修改源文件后运行 pnpm sync -->`,
      "",
    ].join("\n");

    const finalText = `${header}${body.trimEnd()}\n`;
    fs.mkdirSync(path.dirname(item.dst), { recursive: true });
    if (!fs.existsSync(item.dst) || fs.readFileSync(item.dst, "utf8") !== finalText) {
      fs.writeFileSync(item.dst, finalText, "utf8");
    }
  }
}

syncAssets();
syncMarkdownDocs();
console.log("已同步品牌资源与单源技术规范文档。");
