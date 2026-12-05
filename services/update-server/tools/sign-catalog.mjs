#!/usr/bin/env node
/**
 * Otoha 更新目录离线签名与发布工具（同时支持 Ed25519 与 OpenPGP / GPG，零第三方依赖）。
 * 许可证：GPL-3.0-or-later
 *
 * 用法（Ed25519）：
 *   node tools/sign-catalog.mjs keygen --out-private ./otoha-ed25519.pem --key-id otoha-ed25519-2026v1
 *   node tools/sign-catalog.mjs sign --in ./catalog.example.json --key ./otoha-ed25519.pem --key-id otoha-ed25519-2026v1 --out ./signed-catalog.json
 *   node tools/sign-catalog.mjs verify --in ./signed-catalog.json --pub <base64_32B_pubkey>
 *
 * 用法（OpenPGP / GPG，支持主密钥或独立签名子密钥与硬件密钥）：
 *   node tools/sign-catalog.mjs export-gpg-pub --local-user <主指纹或邮箱>
 *   node tools/sign-catalog.mjs sign-gpg --in ./catalog.example.json --local-user <主指纹或子密钥!> --out ./signed-catalog.json
 *   node tools/sign-catalog.mjs verify-gpg --in ./signed-catalog.json
 *
 * 推送至线上：
 *   node tools/sign-catalog.mjs publish --in ./signed-catalog.json --endpoint https://update.example.com --token <ADMIN_API_TOKEN>
 */

import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

function parseArgs(argv) {
  const args = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const token = argv[i];
    if (token.startsWith("--")) {
      const key = token.slice(2);
      const next = argv[i + 1];
      if (!next || next.startsWith("--")) {
        args[key] = true;
      } else {
        args[key] = next;
        i++;
      }
    } else {
      args._.push(token);
    }
  }
  return args;
}

function validateAndCanonicalizeCatalog(inPath) {
  const rawText = fs.readFileSync(String(inPath), "utf8");
  const parsed = JSON.parse(rawText);
  if (parsed.schema_version !== 1) {
    throw new Error("schema_version 必须为 1");
  }
  const preferredApps = (parsed.apps?.releases ?? []).filter((r) => r.preferred === true);
  if (
    preferredApps.length !== 1 ||
    preferredApps[0].version !== parsed.apps?.preferred_version ||
    preferredApps[0].yanked === true
  ) {
    throw new Error("apps.releases 中必须且仅有一条未撤回的 preferred=true 且匹配 apps.preferred_version");
  }
  const preferredModels = (parsed.models?.releases ?? []).filter((m) => m.preferred === true);
  if (
    preferredModels.length !== 1 ||
    preferredModels[0].model_id !== parsed.models?.preferred_model_id ||
    preferredModels[0].deprecated === true
  ) {
    throw new Error("models.releases 中必须且仅有一条未弃用的 preferred=true 且匹配 models.preferred_model_id");
  }
  const seenLex = new Set();
  for (const l of parsed.lexicons?.releases ?? []) {
    if (!l.lexicon_id || seenLex.has(l.lexicon_id)) {
      throw new Error(`lexicons.releases 存在非法或重复 lexicon_id：${l.lexicon_id}`);
    }
    seenLex.add(l.lexicon_id);
    if (!String(l.filename ?? "").endsWith(".olp")) {
      throw new Error(`lexicons.releases[${l.lexicon_id}].filename 必须以 .olp 结尾`);
    }
    if (!/^[0-9a-f]{64}$/.test(String(l.sha256 ?? ""))) {
      throw new Error(`lexicons.releases[${l.lexicon_id}].sha256 必须为 64 位小写 hex`);
    }
  }
  const seenRules = new Set();
  for (const r of parsed.rules?.releases ?? []) {
    if (!r.rule_id || seenRules.has(r.rule_id)) {
      throw new Error(`rules.releases 存在非法或重复 rule_id：${r.rule_id}`);
    }
    seenRules.add(r.rule_id);
    if (!String(r.filename ?? "").endsWith(".orp")) {
      throw new Error(`rules.releases[${r.rule_id}].filename 必须以 .orp 结尾`);
    }
    if (!/^[0-9a-f]{64}$/.test(String(r.sha256 ?? ""))) {
      throw new Error(`rules.releases[${r.rule_id}].sha256 必须为 64 位小写 hex`);
    }
  }
  return { parsed, canonicalPayload: JSON.stringify(parsed) };
}

function runGpg(gpgArgs, inputBuffer) {
  const gpgBin = process.env.OTOHA_GPG_BIN || "gpg";
  const res = spawnSync(gpgBin, gpgArgs, {
    input: inputBuffer,
    encoding: "utf8",
  });
  if (res.error) {
    throw new Error(`无法调用 ${gpgBin}：${res.error.message}`);
  }
  if (res.status !== 0) {
    throw new Error(`${gpgBin} 执行失败（退出码 ${res.status}）：${(res.stderr || "").trim()}`);
  }
  return res.stdout;
}

/** 解析给定 GPG 标识对应的 40 位主密钥指纹（即使传入带 `!` 后缀的签名子密钥也能准确回溯主指纹）。 */
function resolvePrimaryGpgFingerprint(localUser) {
  const queryId = String(localUser).replace(/!+$/, "");
  const out = runGpg(["--with-colons", "--fingerprint", queryId]);
  let inPub = false;
  for (const line of out.split(/\r?\n/)) {
    const fields = line.split(":");
    if (fields[0] === "pub") {
      inPub = true;
    } else if (fields[0] === "sub") {
      inPub = false;
    } else if (fields[0] === "fpr" && inPub && fields[9]) {
      const fpr = fields[9].trim().toUpperCase();
      if (/^[0-9A-F]{40}$/.test(fpr)) {
        return fpr;
      }
    }
  }
  throw new Error(`未在本地 GPG 密钥环中找到对应主密钥指纹：${localUser}`);
}

/** 从 SPKI DER 公钥提取 32 字节原始 Ed25519 公钥（兼容 WebCrypto 与 ed25519-dalek）。 */
function extractRawEd25519PublicKey(publicKeyObj) {
  const spki = publicKeyObj.export({ type: "spki", format: "der" });
  if (spki.length !== 44) {
    throw new Error(`非预期 Ed25519 SPKI 长度：${spki.length}`);
  }
  return spki.subarray(12);
}

/** 将 32 字节原始 Ed25519 公钥封装为 SPKI DER，便于 Node crypto.verify 使用。 */
function rawPublicKeyToSpki(raw32) {
  if (raw32.length !== 32) {
    throw new Error(`Ed25519 原始公钥长度必须为 32 字节，实际为 ${raw32.length}`);
  }
  const prefix = Buffer.from("302a300506032b6570032100", "hex");
  return crypto.createPublicKey({
    key: Buffer.concat([prefix, raw32]),
    format: "der",
    type: "spki",
  });
}

function cmdKeygen(args) {
  const outPriv = String(args["out-private"] ?? "./otoha-ed25519-private.pem");
  const keyId = String(args["key-id"] ?? "otoha-ed25519-2026v1");

  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
  const privPem = privateKey.export({ type: "pkcs8", format: "pem" });
  const rawPubB64 = extractRawEd25519PublicKey(publicKey).toString("base64");

  fs.mkdirSync(path.dirname(path.resolve(outPriv)), { recursive: true });
  fs.writeFileSync(outPriv, privPem, { mode: 0o600 });

  console.log("已生成离线 Ed25519 密钥对（建议另生成一把冷备应急密钥一并预埋）：");
  console.log(`  私钥文件（严禁提交至 Git / 勿上传云端）：${path.resolve(outPriv)}`);
  console.log(`  key_id : ${keyId}`);
  console.log(`  公钥 (Base64 32B) : ${rawPubB64}`);
  console.log("");
  console.log("请将该公钥同步填入：");
  console.log(`  1. wrangler.toml [vars] TRUSTED_PUBLIC_KEYS_JSON = '{"${keyId}":"${rawPubB64}"}'`);
  console.log(`  2. 构建环境变量 OTOHA_UPDATE_PUBKEYS_JSON 或 crates/otoha-ctl/src/updater/verify.rs`);
}

function cmdSign(args) {
  const inPath = args.in;
  const keyPath = args.key;
  const keyId = String(args["key-id"] ?? "otoha-ed25519-2026v1");
  const outPath = String(args.out ?? "./signed-catalog.json");

  if (!inPath || !keyPath) {
    throw new Error("缺少必填参数：--in <目录JSON> --key <私钥PEM>");
  }

  const { parsed, canonicalPayload } = validateAndCanonicalizeCatalog(inPath);
  const privateKey = crypto.createPrivateKey(fs.readFileSync(String(keyPath), "utf8"));
  const sig = crypto.sign(null, Buffer.from(canonicalPayload, "utf8"), privateKey);

  const envelope = {
    sig_format: "ed25519",
    key_id: keyId,
    signature: sig.toString("base64"),
    payload: canonicalPayload,
  };

  fs.mkdirSync(path.dirname(path.resolve(outPath)), { recursive: true });
  fs.writeFileSync(outPath, `${JSON.stringify(envelope, null, 2)}\n`, "utf8");
  console.log(`Ed25519 签名成功：${path.resolve(outPath)} (seq=${parsed.catalog_seq}, key_id=${keyId})`);
}

function cmdVerify(args) {
  const inPath = args.in;
  const pubB64 = args.pub;
  if (!inPath || !pubB64) {
    throw new Error("缺少必填参数：--in <签名信封JSON> --pub <Base64公钥>");
  }
  const envelope = JSON.parse(fs.readFileSync(String(inPath), "utf8"));
  const pubKey = rawPublicKeyToSpki(Buffer.from(String(pubB64), "base64"));
  const ok = crypto.verify(
    null,
    Buffer.from(String(envelope.payload), "utf8"),
    pubKey,
    Buffer.from(String(envelope.signature), "base64"),
  );
  if (!ok) {
    console.error("验签失败：Ed25519 签名与载荷不匹配");
    process.exit(1);
  }
  const cat = JSON.parse(envelope.payload);
  console.log(
    `Ed25519 验签通过：key_id=${envelope.key_id}, seq=${cat.catalog_seq}, preferred_app=${cat.apps.preferred_version}, preferred_model=${cat.models.preferred_model_id}`,
  );
}

function cmdExportGpgPub(args) {
  const localUser = args["local-user"];
  if (!localUser) {
    throw new Error("缺少必填参数：--local-user <GPG 主指纹、邮箱或密钥 ID>");
  }
  const primaryFpr = resolvePrimaryGpgFingerprint(String(localUser));
  const armored = runGpg(["--armor", "--export", primaryFpr]).trim();
  const clientJson = JSON.stringify({ [primaryFpr]: armored });
  const serverJson = JSON.stringify([primaryFpr]);
  console.log("OpenPGP (GPG) 主指纹与公钥导出完成：");
  console.log(`  主密钥指纹 (key_id)：${primaryFpr}`);
  console.log(`  1. wrangler.toml TRUSTED_PGP_FINGERPRINTS_JSON = '${serverJson}'`);
  console.log(`  2. 客户端构建注入 OTOHA_UPDATE_PGP_KEYS_JSON = '${clientJson}'`);
}

function cmdSignGpg(args) {
  const inPath = args.in;
  const localUser = args["local-user"];
  const outPath = String(args.out ?? "./signed-catalog.json");
  if (!inPath || !localUser) {
    throw new Error("缺少必填参数：--in <目录JSON> --local-user <GPG 指纹或签名子密钥!>");
  }

  const { parsed, canonicalPayload } = validateAndCanonicalizeCatalog(inPath);
  const primaryFpr = resolvePrimaryGpgFingerprint(String(localUser));
  const payloadBuf = Buffer.from(canonicalPayload, "utf8");

  const gpgArgs = ["--armor", "--detach-sign", "--local-user", String(localUser)];
  if (args.batch) {
    gpgArgs.unshift("--batch", "--yes");
  }
  const armoredSig = runGpg(gpgArgs, payloadBuf).trim();

  // 落盘前立刻用本机 gpg --status-fd 1 --verify 自检并核对主指纹一致，确保离线签名无误
  verifyGpgDetached(payloadBuf, armoredSig, primaryFpr);

  const envelope = {
    sig_format: "openpgp",
    key_id: primaryFpr,
    signature: armoredSig,
    payload: canonicalPayload,
  };

  fs.mkdirSync(path.dirname(path.resolve(outPath)), { recursive: true });
  fs.writeFileSync(outPath, `${JSON.stringify(envelope, null, 2)}\n`, "utf8");
  console.log(`OpenPGP 签名并自检通过：${path.resolve(outPath)} (seq=${parsed.catalog_seq}, primary_fpr=${primaryFpr})`);
}

function verifyGpgDetached(payloadBuf, armoredSig, expectedPrimaryFpr) {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "otoha-gpg-verify-"));
  try {
    const dataFile = path.join(tmpDir, "payload.json");
    const sigFile = path.join(tmpDir, "payload.json.asc");
    fs.writeFileSync(dataFile, payloadBuf);
    fs.writeFileSync(sigFile, `${armoredSig}\n`, "utf8");
    const statusOut = runGpg(["--status-fd", "1", "--verify", sigFile, dataFile]);
    const validLine = statusOut
      .split(/\r?\n/)
      .find((line) => line.startsWith("[GNUPG:] VALIDSIG "));
    if (!validLine) {
      throw new Error("gpg 未返回 VALIDSIG 状态行，验签失败");
    }
    // GnuPG VALIDSIG 格式：[GNUPG:] VALIDSIG <sig_fpr> <date> <ts> <exp> <version> <rsv> <pkalgo> <hashalgo> <sigclass> [<primary_fpr>]
    const parts = validLine.trim().split(/\s+/);
    const sigFpr = (parts[2] ?? "").toUpperCase();
    const primaryFpr = (parts[11] ?? sigFpr).toUpperCase();
    if (expectedPrimaryFpr && primaryFpr !== expectedPrimaryFpr.toUpperCase()) {
      throw new Error(
        `OpenPGP 签发主指纹与信封 key_id 不一致（预期 ${expectedPrimaryFpr}，实际 ${primaryFpr}）`,
      );
    }
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

function cmdVerifyGpg(args) {
  const inPath = args.in;
  if (!inPath) {
    throw new Error("缺少必填参数：--in <OpenPGP 签名信封JSON>");
  }
  const envelope = JSON.parse(fs.readFileSync(String(inPath), "utf8"));
  if (envelope.sig_format !== "openpgp") {
    throw new Error(`信封 sig_format 为 ${envelope.sig_format ?? "ed25519"}，非 openpgp`);
  }
  verifyGpgDetached(
    Buffer.from(String(envelope.payload), "utf8"),
    String(envelope.signature),
    String(envelope.key_id ?? ""),
  );
  const cat = JSON.parse(envelope.payload);
  console.log(
    `OpenPGP (gpg --verify) 验签通过：primary_fpr=${envelope.key_id}, seq=${cat.catalog_seq}, preferred_app=${cat.apps.preferred_version}, preferred_model=${cat.models.preferred_model_id}`,
  );
}

async function cmdPublish(args) {
  const inPath = args.in;
  const endpoint = String(args.endpoint ?? "").replace(/\/+$/, "");
  const token = String(args.token ?? process.env.OTOHA_ADMIN_TOKEN ?? "");
  if (!inPath || !endpoint || !token) {
    throw new Error("缺少必填参数：--in <签名信封JSON> --endpoint <服务基址> --token <ADMIN_API_TOKEN>");
  }
  const body = fs.readFileSync(String(inPath), "utf8");
  const resp = await fetch(`${endpoint}/v1/admin/catalog`, {
    method: "PUT",
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      Authorization: `Bearer ${token}`,
    },
    body,
  });
  const text = await resp.text();
  if (!resp.ok) {
    throw new Error(`发布失败（HTTP ${resp.status}）：${text}`);
  }
  console.log(`发布成功：${text}`);
}

const args = parseArgs(process.argv.slice(2));
const cmd = args._[0];

try {
  if (cmd === "keygen") {
    cmdKeygen(args);
  } else if (cmd === "sign") {
    cmdSign(args);
  } else if (cmd === "verify") {
    cmdVerify(args);
  } else if (cmd === "export-gpg-pub") {
    cmdExportGpgPub(args);
  } else if (cmd === "sign-gpg") {
    cmdSignGpg(args);
  } else if (cmd === "verify-gpg") {
    cmdVerifyGpg(args);
  } else if (cmd === "publish") {
    await cmdPublish(args);
  } else {
    console.log(
      "用法：node tools/sign-catalog.mjs <keygen|sign|verify|export-gpg-pub|sign-gpg|verify-gpg|publish> [选项]",
    );
    process.exit(1);
  }
} catch (err) {
  console.error(`错误：${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
