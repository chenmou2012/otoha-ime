/**
 * 更新目录信封、多版本首选不变式与匿名遥测白名单校验器。
 * 许可证：GPL-3.0-or-later
 */

import type {
  AnnouncementEntry,
  AppReleaseEntry,
  BinaryAsset,
  CatalogPayload,
  HeartbeatPayload,
  LexiconReleaseEntry,
  MirrorUrl,
  ModelReleaseEntry,
  RuleReleaseEntry,
  SignedCatalogEnvelope,
} from "./types.js";

const SEMVER_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?$/;
const MODEL_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const PACK_ID_RE = /^[a-z0-9][a-z0-9._-]{1,63}$/;
const MAX_OLP_ARCHIVE_BYTES = 2_684_354_560; // 2560 MiB（对齐 OLP-SPEC-1.0）
const MAX_ORP_ARCHIVE_BYTES = 16_777_216; // 16 MiB（对齐 ORP-SPEC-1.0）
const ALLOWED_OLP_ROLES = new Set(["base", "domain", "patch", "mapping"]);
const ALLOWED_OLP_LOAD_MODES = new Set(["resident", "paged"]);
const ALLOWED_ORP_PERMISSIONS = new Set([
  "read_app_context",
  "read_surrounding_text",
  "read_clock",
  "rewrite_commit",
]);
const ALLOWED_ORP_HOOKS = new Set([
  "on_init",
  "on_segment",
  "on_decode_bias",
  "on_candidates",
  "on_commit",
]);
const WINDOWS_RESERVED_STEMS = new Set([
  "CON",
  "PRN",
  "AUX",
  "NUL",
  "COM1",
  "COM2",
  "COM3",
  "COM4",
  "COM5",
  "COM6",
  "COM7",
  "COM8",
  "COM9",
  "LPT1",
  "LPT2",
  "LPT3",
  "LPT4",
  "LPT5",
  "LPT6",
  "LPT7",
  "LPT8",
  "LPT9",
]);

function isSafeModelId(v: unknown): v is string {
  if (typeof v !== "string" || !MODEL_ID_RE.test(v)) return false;
  if (v.endsWith(".") || v.includes("..")) return false;
  const stem = v.split(".", 1)[0].toUpperCase();
  return !WINDOWS_RESERVED_STEMS.has(stem);
}

function isSafePackId(v: unknown): v is string {
  if (typeof v !== "string" || !PACK_ID_RE.test(v)) return false;
  if (v.endsWith(".") || v.includes("..")) return false;
  const stem = v.split(".", 1)[0].toUpperCase();
  return !WINDOWS_RESERVED_STEMS.has(stem);
}
const SAFE_FILENAME_RE = /^[A-Za-z0-9._-]{1,160}$/;
const SHA256_RE = /^[0-9a-f]{64}$/;
const KEY_ID_RE = /^[A-Za-z0-9._-]{1,64}$/;
const PGP_FPR_RE = /^[0-9A-Fa-f]{40}$/;
const ANN_ID_RE = /^[A-Za-z0-9._-]{1,64}$/;
const UUID_V4_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isIsoDate(v: unknown): v is string {
  return typeof v === "string" && !Number.isNaN(Date.parse(v));
}

function isValidHttpsUrl(v: unknown, maxLen: number): v is string {
  if (typeof v !== "string" || v.length > maxLen) return false;
  if (/[\u0000-\u001F\u007F]/.test(v)) return false;
  try {
    const parsed = new URL(v);
    return parsed.protocol === "https:" && parsed.hostname.length > 0;
  } catch {
    return false;
  }
}

function validateMirrors(raw: unknown, ctx: string): string | null {
  if (!Array.isArray(raw) || raw.length === 0 || raw.length > 8) {
    return `${ctx}: mirrors 必须为 1–8 条数组`;
  }
  for (let i = 0; i < raw.length; i++) {
    const m = raw[i] as Partial<MirrorUrl>;
    if (!isRecord(m)) return `${ctx}.mirrors[${i}] 必须为对象`;
    if (typeof m.name !== "string" || m.name.trim().length === 0 || m.name.length > 64) {
      return `${ctx}.mirrors[${i}].name 非法`;
    }
    if (!isValidHttpsUrl(m.url, 1024)) {
      return `${ctx}.mirrors[${i}].url 必须为合法 https:// 地址`;
    }
    if (m.priority !== undefined && (!Number.isInteger(m.priority) || m.priority < 1 || m.priority > 100)) {
      return `${ctx}.mirrors[${i}].priority 必须为 1–100 整数`;
    }
  }
  return null;
}

function validateAsset(raw: unknown, ctx: string): string | null {
  if (!isRecord(raw)) return `${ctx} 必须为对象`;
  const a = raw as Partial<BinaryAsset>;
  if (typeof a.filename !== "string" || !SAFE_FILENAME_RE.test(a.filename) || a.filename.includes("..")) {
    return `${ctx}.filename 非法`;
  }
  if (typeof a.size_bytes !== "number" || !Number.isInteger(a.size_bytes) || a.size_bytes <= 0) {
    return `${ctx}.size_bytes 必须为正整数`;
  }
  if (typeof a.sha256 !== "string" || !SHA256_RE.test(a.sha256)) {
    return `${ctx}.sha256 必须为 64 位小写十六进制`;
  }
  return validateMirrors(a.mirrors, ctx);
}

/** 校验目录信封基本字段（兼容 Ed25519 与 OpenPGP / GPG 双签名体系）。 */
export function validateSignedEnvelope(raw: unknown): { ok: true; envelope: SignedCatalogEnvelope } | { ok: false; error: string } {
  if (!isRecord(raw)) {
    return { ok: false, error: "请求体必须为 JSON 对象" };
  }
  const { sig_format, key_id, signature, payload } = raw;
  const format = sig_format === undefined ? "ed25519" : sig_format;
  if (format !== "ed25519" && format !== "openpgp") {
    return { ok: false, error: "sig_format 仅支持 ed25519 或 openpgp" };
  }
  if (typeof key_id !== "string" || !KEY_ID_RE.test(key_id)) {
    return { ok: false, error: "key_id 格式非法" };
  }
  if (format === "openpgp") {
    if (!PGP_FPR_RE.test(key_id)) {
      return { ok: false, error: "openpgp 模式下 key_id 必须为 40 位十六进制主密钥指纹" };
    }
    if (typeof signature !== "string" || signature.trim().length < 80 || signature.trim().length > 16384) {
      return { ok: false, error: "openpgp 签名块长度非法" };
    }
  } else if (typeof signature !== "string" || signature.trim().length < 80 || signature.trim().length > 128) {
    return { ok: false, error: "ed25519 signature 长度非法" };
  }
  if (typeof payload !== "string" || payload.length < 2 || payload.length > 512 * 1024) {
    return { ok: false, error: "payload 必须为非空字符串且不超过 512 KiB" };
  }
  return {
    ok: true,
    envelope: {
      sig_format: format,
      key_id: format === "openpgp" ? key_id.toUpperCase() : key_id,
      signature: signature.trim(),
      payload,
    },
  };
}

/** 校验解析后的目录载荷，确保多版本结构与唯一首选版本不变式全部成立。 */
export function validateCatalogPayload(payloadStr: string): { ok: true; catalog: CatalogPayload } | { ok: false; error: string } {
  let raw: unknown;
  try {
    raw = JSON.parse(payloadStr);
  } catch {
    return { ok: false, error: "payload 不是合法 JSON" };
  }
  if (!isRecord(raw)) {
    return { ok: false, error: "payload 根节点必须为对象" };
  }
  if (raw.schema_version !== 1) {
    return { ok: false, error: "不支持的 schema_version（仅支持 1）" };
  }
  if (typeof raw.catalog_seq !== "number" || !Number.isInteger(raw.catalog_seq) || raw.catalog_seq < 1) {
    return { ok: false, error: "catalog_seq 必须为正整数" };
  }
  if (!isIsoDate(raw.published_at)) {
    return { ok: false, error: "published_at 必须为合法 RFC 3339 时间" };
  }

  // 1. 校验程序多版本目录及唯一首选版本约束
  if (!isRecord(raw.apps)) {
    return { ok: false, error: "缺少 apps 字段" };
  }
  const apps = raw.apps;
  if (typeof apps.preferred_version !== "string" || !SEMVER_RE.test(apps.preferred_version)) {
    return { ok: false, error: "apps.preferred_version 不是合法 SemVer" };
  }
  if (!Array.isArray(apps.releases) || apps.releases.length === 0) {
    return { ok: false, error: "apps.releases 至少包含一个版本" };
  }
  const seenAppVersions = new Set<string>();
  let preferredAppCount = 0;
  let preferredAppMatched = false;

  for (let i = 0; i < apps.releases.length; i++) {
    const r = apps.releases[i] as Partial<AppReleaseEntry>;
    const ctx = `apps.releases[${i}]`;
    if (!isRecord(r)) return { ok: false, error: `${ctx} 必须为对象` };
    if (typeof r.version !== "string" || !SEMVER_RE.test(r.version)) {
      return { ok: false, error: `${ctx}.version 不是合法 SemVer` };
    }
    if (seenAppVersions.has(r.version)) {
      return { ok: false, error: `apps.releases 存在重复版本号：${r.version}` };
    }
    seenAppVersions.add(r.version);
    if (r.channel !== "stable" && r.channel !== "beta") {
      return { ok: false, error: `${ctx}.channel 必须为 stable 或 beta` };
    }
    if (typeof r.preferred !== "boolean") {
      return { ok: false, error: `${ctx}.preferred 必须为布尔值` };
    }
    if (!isIsoDate(r.published_at)) {
      return { ok: false, error: `${ctx}.published_at 非法` };
    }
    if (r.yanked !== undefined && typeof r.yanked !== "boolean") {
      return { ok: false, error: `${ctx}.yanked 必须为布尔值` };
    }
    if (r.security_fix !== undefined && typeof r.security_fix !== "boolean") {
      return { ok: false, error: `${ctx}.security_fix 必须为布尔值` };
    }
    if (r.min_upgrade_from !== undefined && r.min_upgrade_from !== null) {
      if (typeof r.min_upgrade_from !== "string" || !SEMVER_RE.test(r.min_upgrade_from)) {
        return { ok: false, error: `${ctx}.min_upgrade_from 不是合法 SemVer` };
      }
    }
    if (typeof r.notes_md !== "string" || r.notes_md.length > 8192) {
      return { ok: false, error: `${ctx}.notes_md 非法` };
    }
    if (r.release_page_url !== undefined && r.release_page_url !== null) {
      if (!isValidHttpsUrl(r.release_page_url, 512)) {
        return { ok: false, error: `${ctx}.release_page_url 必须为合法 https://` };
      }
    }
    if (r.assets !== undefined) {
      if (!isRecord(r.assets)) return { ok: false, error: `${ctx}.assets 必须为对象` };
      for (const [plat, asset] of Object.entries(r.assets)) {
        const err = validateAsset(asset, `${ctx}.assets.${plat}`);
        if (err) return { ok: false, error: err };
      }
    }
    if (r.preferred) {
      preferredAppCount += 1;
      if (r.yanked) {
        return { ok: false, error: `首选程序版本 ${r.version} 不能同时标记 yanked=true` };
      }
      if (r.version === apps.preferred_version) {
        preferredAppMatched = true;
      }
    }
  }
  if (preferredAppCount !== 1 || !preferredAppMatched) {
    return {
      ok: false,
      error: "apps.releases 中必须且仅有一条 preferred=true 记录，且版本号须等于 apps.preferred_version",
    };
  }
  if (apps.preferred_by_channel !== undefined) {
    if (!isRecord(apps.preferred_by_channel)) {
      return { ok: false, error: "apps.preferred_by_channel 必须为对象" };
    }
    for (const [ch, ver] of Object.entries(apps.preferred_by_channel)) {
      if (ch !== "stable" && ch !== "beta") {
        return { ok: false, error: `apps.preferred_by_channel 包含未知通道：${ch}` };
      }
      const target = (apps.releases as Partial<AppReleaseEntry>[]).find((x) => x.version === ver);
      if (typeof ver !== "string" || !target || target.yanked) {
        return { ok: false, error: `apps.preferred_by_channel.${ch} 引用了不存在或已撤回的版本 ${String(ver)}` };
      }
      if (ch === "stable" && target.channel !== "stable") {
        return { ok: false, error: `apps.preferred_by_channel.stable 不能指向非稳定通道版本 ${ver}` };
      }
    }
  }

  // 2. 校验模型多版本目录及唯一首选模型约束
  if (!isRecord(raw.models)) {
    return { ok: false, error: "缺少 models 字段" };
  }
  const models = raw.models;
  if (!isSafeModelId(models.preferred_model_id)) {
    return { ok: false, error: "models.preferred_model_id 非法" };
  }
  if (!Array.isArray(models.releases) || models.releases.length === 0) {
    return { ok: false, error: "models.releases 至少包含一个模型" };
  }
  const seenModels = new Set<string>();
  let preferredModelCount = 0;
  let preferredModelMatched = false;

  for (let i = 0; i < models.releases.length; i++) {
    const m = models.releases[i] as Partial<ModelReleaseEntry>;
    const ctx = `models.releases[${i}]`;
    if (!isRecord(m)) return { ok: false, error: `${ctx} 必须为对象` };
    if (!isSafeModelId(m.model_id)) {
      return { ok: false, error: `${ctx}.model_id 非法` };
    }
    if (seenModels.has(m.model_id)) {
      return { ok: false, error: `models.releases 存在重复 model_id：${m.model_id}` };
    }
    seenModels.add(m.model_id);
    if (typeof m.display_name !== "string" || m.display_name.trim().length === 0 || m.display_name.length > 128) {
      return { ok: false, error: `${ctx}.display_name 非法` };
    }
    if (typeof m.version !== "string" || m.version.trim().length === 0 || m.version.length > 64) {
      return { ok: false, error: `${ctx}.version 非法` };
    }
    if (m.track !== "flagship" && m.track !== "lite" && m.track !== "beta") {
      return { ok: false, error: `${ctx}.track 必须为 flagship、lite 或 beta` };
    }
    if (typeof m.preferred !== "boolean") {
      return { ok: false, error: `${ctx}.preferred 必须为布尔值` };
    }
    if (!isIsoDate(m.published_at)) {
      return { ok: false, error: `${ctx}.published_at 非法` };
    }
    if (typeof m.min_runtime_version !== "string" || !SEMVER_RE.test(m.min_runtime_version)) {
      return { ok: false, error: `${ctx}.min_runtime_version 不是合法 SemVer` };
    }
    if (m.max_runtime_version !== undefined && m.max_runtime_version !== null) {
      if (typeof m.max_runtime_version !== "string" || !SEMVER_RE.test(m.max_runtime_version)) {
        return { ok: false, error: `${ctx}.max_runtime_version 不是合法 SemVer` };
      }
    }
    if (m.recommended_for_track !== undefined && typeof m.recommended_for_track !== "boolean") {
      return { ok: false, error: `${ctx}.recommended_for_track 必须为布尔值` };
    }
    if (m.deprecated !== undefined && typeof m.deprecated !== "boolean") {
      return { ok: false, error: `${ctx}.deprecated 必须为布尔值` };
    }
    if (m.superseded_by !== undefined && m.superseded_by !== null) {
      if (!isSafeModelId(m.superseded_by)) {
        return { ok: false, error: `${ctx}.superseded_by 非法` };
      }
      if (m.superseded_by === m.model_id) {
        return { ok: false, error: `${ctx}.superseded_by 不能指向自身` };
      }
    }
    if (typeof m.license !== "string" || m.license.trim().length === 0) {
      return { ok: false, error: `${ctx}.license 不能为空` };
    }
    if (
      typeof m.filename !== "string" ||
      !SAFE_FILENAME_RE.test(m.filename) ||
      !m.filename.endsWith(".omp") ||
      m.filename.includes("..")
    ) {
      return { ok: false, error: `${ctx}.filename 必须为安全 .omp 文件名` };
    }
    if (typeof m.size_bytes !== "number" || !Number.isInteger(m.size_bytes) || m.size_bytes <= 0) {
      return { ok: false, error: `${ctx}.size_bytes 必须为正整数` };
    }
    if (typeof m.sha256 !== "string" || !SHA256_RE.test(m.sha256)) {
      return { ok: false, error: `${ctx}.sha256 必须为 64 位小写十六进制` };
    }
    const mirrorErr = validateMirrors(m.mirrors, ctx);
    if (mirrorErr) return { ok: false, error: mirrorErr };

    if (m.preferred) {
      preferredModelCount += 1;
      if (m.deprecated) {
        return { ok: false, error: `首选模型 ${m.model_id} 不能同时标记 deprecated=true` };
      }
      if (m.model_id === models.preferred_model_id) {
        preferredModelMatched = true;
      }
    }
  }
  if (preferredModelCount !== 1 || !preferredModelMatched) {
    return {
      ok: false,
      error: "models.releases 中必须且仅有一条 preferred=true 记录，且 model_id 须等于 models.preferred_model_id",
    };
  }
  if (models.preferred_by_track !== undefined) {
    if (!isRecord(models.preferred_by_track)) {
      return { ok: false, error: "models.preferred_by_track 必须为对象" };
    }
    for (const [tr, mid] of Object.entries(models.preferred_by_track)) {
      if (tr !== "flagship" && tr !== "lite" && tr !== "beta") {
        return { ok: false, error: `models.preferred_by_track 包含未知轨道：${tr}` };
      }
      const target = (models.releases as Partial<ModelReleaseEntry>[]).find((x) => x.model_id === mid);
      if (typeof mid !== "string" || !target || target.deprecated) {
        return { ok: false, error: `models.preferred_by_track.${tr} 引用了不存在或已弃用的模型 ${String(mid)}` };
      }
      if (target.track !== tr) {
        return { ok: false, error: `models.preferred_by_track.${tr} 引用了其他轨道的模型 ${mid}` };
      }
    }
  }

  // 2.5 校验可选官方扩展词库包（lexicons，.olp）与官方规则包（rules，.orp）
  if (raw.lexicons !== undefined) {
    if (!isRecord(raw.lexicons) || !Array.isArray(raw.lexicons.releases)) {
      return { ok: false, error: "lexicons 必须为包含 releases 数组的对象" };
    }
    const seenLex = new Set<string>();
    for (let i = 0; i < raw.lexicons.releases.length; i++) {
      const l = raw.lexicons.releases[i] as Partial<LexiconReleaseEntry>;
      const ctx = `lexicons.releases[${i}]`;
      if (!isRecord(l)) return { ok: false, error: `${ctx} 必须为对象` };
      if (!isSafePackId(l.lexicon_id)) {
        return { ok: false, error: `${ctx}.lexicon_id 非法` };
      }
      if (seenLex.has(l.lexicon_id)) {
        return { ok: false, error: `lexicons.releases 存在重复 lexicon_id：${l.lexicon_id}` };
      }
      seenLex.add(l.lexicon_id);
      if (typeof l.display_name !== "string" || l.display_name.trim().length === 0 || l.display_name.length > 128) {
        return { ok: false, error: `${ctx}.display_name 非法` };
      }
      if (typeof l.version !== "string" || !SEMVER_RE.test(l.version)) {
        return { ok: false, error: `${ctx}.version 不是合法 SemVer` };
      }
      if (typeof l.role !== "string" || !ALLOWED_OLP_ROLES.has(l.role)) {
        return { ok: false, error: `${ctx}.role 必须为 base、domain、patch 或 mapping` };
      }
      if (!isIsoDate(l.published_at)) {
        return { ok: false, error: `${ctx}.published_at 非法` };
      }
      if (typeof l.min_runtime_version !== "string" || !SEMVER_RE.test(l.min_runtime_version)) {
        return { ok: false, error: `${ctx}.min_runtime_version 不是合法 SemVer` };
      }
      if (l.max_runtime_version !== undefined && l.max_runtime_version !== null) {
        if (typeof l.max_runtime_version !== "string" || !SEMVER_RE.test(l.max_runtime_version)) {
          return { ok: false, error: `${ctx}.max_runtime_version 不是合法 SemVer` };
        }
      }
      if (l.recommended_load_mode !== undefined && l.recommended_load_mode !== null) {
        if (typeof l.recommended_load_mode !== "string" || !ALLOWED_OLP_LOAD_MODES.has(l.recommended_load_mode)) {
          return { ok: false, error: `${ctx}.recommended_load_mode 非法` };
        }
      }
      if (l.entry_count !== undefined && l.entry_count !== null) {
        if (typeof l.entry_count !== "number" || !Number.isInteger(l.entry_count) || l.entry_count < 0) {
          return { ok: false, error: `${ctx}.entry_count 必须为非负整数` };
        }
      }
      if (l.deprecated !== undefined && typeof l.deprecated !== "boolean") {
        return { ok: false, error: `${ctx}.deprecated 必须为布尔值` };
      }
      if (l.superseded_by !== undefined && l.superseded_by !== null) {
        if (!isSafePackId(l.superseded_by)) {
          return { ok: false, error: `${ctx}.superseded_by 非法` };
        }
        if (l.superseded_by === l.lexicon_id) {
          return { ok: false, error: `${ctx}.superseded_by 不能指向自身` };
        }
      }
      if (typeof l.license !== "string" || l.license.trim().length === 0 || l.license.length > 128) {
        return { ok: false, error: `${ctx}.license 不能为空` };
      }
      if (
        typeof l.filename !== "string" ||
        !SAFE_FILENAME_RE.test(l.filename) ||
        !l.filename.endsWith(".olp") ||
        l.filename.includes("..")
      ) {
        return { ok: false, error: `${ctx}.filename 必须为安全 .olp 文件名` };
      }
      if (
        typeof l.size_bytes !== "number" ||
        !Number.isInteger(l.size_bytes) ||
        l.size_bytes <= 0 ||
        l.size_bytes > MAX_OLP_ARCHIVE_BYTES
      ) {
        return { ok: false, error: `${ctx}.size_bytes 必须为不超过 2560 MiB 的正整数` };
      }
      if (typeof l.sha256 !== "string" || !SHA256_RE.test(l.sha256)) {
        return { ok: false, error: `${ctx}.sha256 必须为 64 位小写十六进制` };
      }
      const mirrorErr = validateMirrors(l.mirrors, ctx);
      if (mirrorErr) return { ok: false, error: mirrorErr };
    }
  }

  if (raw.rules !== undefined) {
    if (!isRecord(raw.rules) || !Array.isArray(raw.rules.releases)) {
      return { ok: false, error: "rules 必须为包含 releases 数组的对象" };
    }
    const seenRules = new Set<string>();
    for (let i = 0; i < raw.rules.releases.length; i++) {
      const r = raw.rules.releases[i] as Partial<RuleReleaseEntry>;
      const ctx = `rules.releases[${i}]`;
      if (!isRecord(r)) return { ok: false, error: `${ctx} 必须为对象` };
      if (!isSafePackId(r.rule_id)) {
        return { ok: false, error: `${ctx}.rule_id 非法` };
      }
      if (seenRules.has(r.rule_id)) {
        return { ok: false, error: `rules.releases 存在重复 rule_id：${r.rule_id}` };
      }
      seenRules.add(r.rule_id);
      if (typeof r.display_name !== "string" || r.display_name.trim().length === 0 || r.display_name.length > 128) {
        return { ok: false, error: `${ctx}.display_name 非法` };
      }
      if (typeof r.version !== "string" || !SEMVER_RE.test(r.version)) {
        return { ok: false, error: `${ctx}.version 不是合法 SemVer` };
      }
      if (!isIsoDate(r.published_at)) {
        return { ok: false, error: `${ctx}.published_at 非法` };
      }
      if (typeof r.min_runtime_version !== "string" || !SEMVER_RE.test(r.min_runtime_version)) {
        return { ok: false, error: `${ctx}.min_runtime_version 不是合法 SemVer` };
      }
      if (r.max_runtime_version !== undefined && r.max_runtime_version !== null) {
        if (typeof r.max_runtime_version !== "string" || !SEMVER_RE.test(r.max_runtime_version)) {
          return { ok: false, error: `${ctx}.max_runtime_version 不是合法 SemVer` };
        }
      }
      if (r.rhai_api_version !== undefined) {
        if (typeof r.rhai_api_version !== "number" || !Number.isInteger(r.rhai_api_version) || r.rhai_api_version < 1) {
          return { ok: false, error: `${ctx}.rhai_api_version 必须为正整数` };
        }
      }
      if (!Array.isArray(r.permissions)) {
        return { ok: false, error: `${ctx}.permissions 必须为数组` };
      }
      for (const perm of r.permissions) {
        if (typeof perm !== "string" || !ALLOWED_ORP_PERMISSIONS.has(perm)) {
          return { ok: false, error: `${ctx}.permissions 包含未知权限：${String(perm)}` };
        }
      }
      if (r.hooks !== undefined) {
        if (!Array.isArray(r.hooks)) {
          return { ok: false, error: `${ctx}.hooks 必须为数组` };
        }
        for (const h of r.hooks) {
          if (typeof h !== "string" || !ALLOWED_ORP_HOOKS.has(h)) {
            return { ok: false, error: `${ctx}.hooks 包含未知钩子：${String(h)}` };
          }
        }
      }
      if (r.deprecated !== undefined && typeof r.deprecated !== "boolean") {
        return { ok: false, error: `${ctx}.deprecated 必须为布尔值` };
      }
      if (r.superseded_by !== undefined && r.superseded_by !== null) {
        if (!isSafePackId(r.superseded_by)) {
          return { ok: false, error: `${ctx}.superseded_by 非法` };
        }
        if (r.superseded_by === r.rule_id) {
          return { ok: false, error: `${ctx}.superseded_by 不能指向自身` };
        }
      }
      if (typeof r.license !== "string" || r.license.trim().length === 0 || r.license.length > 128) {
        return { ok: false, error: `${ctx}.license 不能为空` };
      }
      if (
        typeof r.filename !== "string" ||
        !SAFE_FILENAME_RE.test(r.filename) ||
        !r.filename.endsWith(".orp") ||
        r.filename.includes("..")
      ) {
        return { ok: false, error: `${ctx}.filename 必须为安全 .orp 文件名` };
      }
      if (
        typeof r.size_bytes !== "number" ||
        !Number.isInteger(r.size_bytes) ||
        r.size_bytes <= 0 ||
        r.size_bytes > MAX_ORP_ARCHIVE_BYTES
      ) {
        return { ok: false, error: `${ctx}.size_bytes 必须为不超过 16 MiB 的正整数` };
      }
      if (typeof r.sha256 !== "string" || !SHA256_RE.test(r.sha256)) {
        return { ok: false, error: `${ctx}.sha256 必须为 64 位小写十六进制` };
      }
      const mirrorErr = validateMirrors(r.mirrors, ctx);
      if (mirrorErr) return { ok: false, error: mirrorErr };
    }
  }

  // 3. 校验公告列表
  if (!Array.isArray(raw.announcements)) {
    return { ok: false, error: "announcements 必须为数组" };
  }
  const seenAnn = new Set<string>();
  for (let i = 0; i < raw.announcements.length; i++) {
    const a = raw.announcements[i] as Partial<AnnouncementEntry>;
    const ctx = `announcements[${i}]`;
    if (!isRecord(a)) return { ok: false, error: `${ctx} 必须为对象` };
    if (typeof a.id !== "string" || !ANN_ID_RE.test(a.id)) {
      return { ok: false, error: `${ctx}.id 非法` };
    }
    if (seenAnn.has(a.id)) {
      return { ok: false, error: `announcements 存在重复 id：${a.id}` };
    }
    seenAnn.add(a.id);
    if (a.level !== "info" && a.level !== "warning" && a.level !== "critical") {
      return { ok: false, error: `${ctx}.level 必须为 info、warning 或 critical` };
    }
    if (typeof a.title !== "string" || a.title.trim().length === 0 || a.title.length > 160) {
      return { ok: false, error: `${ctx}.title 非法` };
    }
    if (typeof a.body !== "string" || a.body.trim().length === 0 || a.body.length > 2048) {
      return { ok: false, error: `${ctx}.body 非法` };
    }
    if (a.action_url !== undefined && a.action_url !== null) {
      if (!isValidHttpsUrl(a.action_url, 512)) {
        return { ok: false, error: `${ctx}.action_url 必须为合法 https:// 地址` };
      }
    }
    if (a.target_os !== undefined && a.target_os !== null) {
      if (!Array.isArray(a.target_os)) {
        return { ok: false, error: `${ctx}.target_os 必须为数组` };
      }
      for (const osName of a.target_os) {
        if (osName !== "windows" && osName !== "linux" && osName !== "macos") {
          return { ok: false, error: `${ctx}.target_os 包含未知平台：${String(osName)}` };
        }
      }
    }
    if (a.min_app_version !== undefined && a.min_app_version !== null) {
      if (typeof a.min_app_version !== "string" || !SEMVER_RE.test(a.min_app_version)) {
        return { ok: false, error: `${ctx}.min_app_version 不是合法 SemVer` };
      }
    }
    if (a.max_app_version !== undefined && a.max_app_version !== null) {
      if (typeof a.max_app_version !== "string" || !SEMVER_RE.test(a.max_app_version)) {
        return { ok: false, error: `${ctx}.max_app_version 不是合法 SemVer` };
      }
    }
    if (!isIsoDate(a.starts_at)) {
      return { ok: false, error: `${ctx}.starts_at 非法` };
    }
    if (a.expires_at !== undefined && a.expires_at !== null && !isIsoDate(a.expires_at)) {
      return { ok: false, error: `${ctx}.expires_at 非法` };
    }
    if (typeof a.dismissible !== "boolean") {
      return { ok: false, error: `${ctx}.dismissible 必须为布尔值` };
    }
  }

  // 4. 校验可选远程特性开关（feature_flags）
  if (raw.feature_flags !== undefined) {
    if (!isRecord(raw.feature_flags)) {
      return { ok: false, error: "feature_flags 必须为对象" };
    }
    const allowedFlags = new Set(["short_lexicon_only"]);
    for (const fk of Object.keys(raw.feature_flags)) {
      if (!allowedFlags.has(fk)) {
        return { ok: false, error: `feature_flags 包含未知开关：${fk}` };
      }
    }
    const slo = raw.feature_flags.short_lexicon_only;
    if (slo !== undefined && slo !== null) {
      if (!isRecord(slo)) {
        return { ok: false, error: "feature_flags.short_lexicon_only 必须为对象" };
      }
      if (typeof slo.enabled !== "boolean") {
        return { ok: false, error: "feature_flags.short_lexicon_only.enabled 必须为布尔值" };
      }
      if (slo.max_chars !== undefined) {
        if (
          typeof slo.max_chars !== "number" ||
          !Number.isInteger(slo.max_chars) ||
          slo.max_chars < 1 ||
          slo.max_chars > 4
        ) {
          return {
            ok: false,
            error: "feature_flags.short_lexicon_only.max_chars 必须为 1 到 4 之间的整数",
          };
        }
      }
    }
  }

  return { ok: true, catalog: raw as unknown as CatalogPayload };
}

const HEARTBEAT_ALLOWED_KEYS = new Set([
  "client_id",
  "os",
  "arch",
  "app_version",
  "model_id",
  "channel",
]);

/** 严格白名单校验匿名活跃度心跳，拒绝任何多余或疑似敏感字段。 */
export function validateHeartbeatPayload(raw: unknown): { ok: true; data: HeartbeatPayload } | { ok: false; error: string } {
  if (!isRecord(raw)) {
    return { ok: false, error: "请求体必须为 JSON 对象" };
  }
  for (const key of Object.keys(raw)) {
    if (!HEARTBEAT_ALLOWED_KEYS.has(key)) {
      return { ok: false, error: `包含不允许的字段：${key}` };
    }
  }
  const { client_id, os, arch, app_version, model_id, channel } = raw;
  if (typeof client_id !== "string" || !UUID_V4_RE.test(client_id)) {
    return { ok: false, error: "client_id 必须为标准 UUIDv4" };
  }
  if (os !== "windows" && os !== "linux" && os !== "macos") {
    return { ok: false, error: "os 仅支持 windows、linux 或 macos" };
  }
  if (arch !== "x86_64" && arch !== "aarch64") {
    return { ok: false, error: "arch 仅支持 x86_64 或 aarch64" };
  }
  if (typeof app_version !== "string" || app_version.length > 32 || !SEMVER_RE.test(app_version)) {
    return { ok: false, error: "app_version 必须为合法 SemVer" };
  }
  if (
    typeof model_id !== "string" ||
    (model_id !== "none" && !isSafeModelId(model_id))
  ) {
    return { ok: false, error: "model_id 格式非法" };
  }
  if (channel !== "stable" && channel !== "beta") {
    return { ok: false, error: "channel 仅支持 stable 或 beta" };
  }
  return {
    ok: true,
    data: {
      client_id: client_id.toLowerCase(),
      os,
      arch,
      app_version,
      model_id,
      channel,
    },
  };
}
