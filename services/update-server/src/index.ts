/**
 * Otoha 更新目录、官方公告与匿名活跃度统计 Cloudflare Worker 入口。
 * 许可证：GPL-3.0-or-later
 *
 * 隐私边界：
 * - GET /v1/catalog 为纯只读边缘缓存接口，零标识、零 D1 写入；
 * - POST /v1/telemetry/heartbeat 严格校检 6 字段白名单，不读取也不保存客户端 IP 与 User-Agent。
 */

import {
  computeWeakEtag,
  constantTimeEqual,
  isValidArmoredPgpSignature,
  parseTrustedPgpFingerprints,
  parseTrustedPublicKeys,
  verifyEd25519Signature,
} from "./crypto.js";
import { aggregateDaySummary, formatUtcDay, queryAdminStats, recordHeartbeat, shiftUtcDay } from "./stats.js";
import type { Env, SignatureFormat, SignedCatalogEnvelope } from "./types.js";
import {
  validateCatalogPayload,
  validateHeartbeatPayload,
  validateSignedEnvelope,
} from "./validation.js";

const SECURITY_HEADERS: Record<string, string> = {
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
};

function jsonResponse(body: unknown, status = 200, extraHeaders: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...SECURITY_HEADERS,
      ...extraHeaders,
    },
  });
}

function checkAdminAuth(request: Request, env: Env): boolean {
  const secret = env.ADMIN_API_TOKEN?.trim();
  if (!secret) return false;
  const auth = request.headers.get("Authorization") ?? "";
  if (!auth.startsWith("Bearer ")) return false;
  const token = auth.slice("Bearer ".length).trim();
  return token.length > 0 && constantTimeEqual(token, secret);
}

const MAX_HEARTBEAT_BYTES = 2 * 1024;
const MAX_CATALOG_UPLOAD_BYTES = 1024 * 1024;

function ifNoneMatchMatches(headerVal: string | null, currentEtag: string): boolean {
  if (!headerVal) return false;
  const norm = (s: string) => s.trim().replace(/^W\//i, "");
  const target = norm(currentEtag);
  return headerVal.split(",").some((part) => {
    const trimmed = part.trim();
    return trimmed === "*" || norm(trimmed) === target;
  });
}

async function readBoundedJson(
  request: Request,
  maxBytes: number,
): Promise<{ ok: true; data: unknown } | { ok: false; status: number; error: string }> {
  const clHeader = request.headers.get("Content-Length");
  if (clHeader) {
    const declared = Number.parseInt(clHeader, 10);
    if (Number.isFinite(declared) && declared > maxBytes) {
      return { ok: false, status: 413, error: `请求体超过大小上限（${maxBytes} 字节）` };
    }
  }

  // 流式分块读取并强制按字节计数，防止无 Content-Length 的分块传输耗尽 Worker 内存
  let rawBytes: Uint8Array;
  if (request.body) {
    const reader = request.body.getReader();
    const chunks: Uint8Array[] = [];
    let total = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value) {
          total += value.byteLength;
          if (total > maxBytes) {
            await reader.cancel();
            return { ok: false, status: 413, error: `请求体超过大小上限（${maxBytes} 字节）` };
          }
          chunks.push(value);
        }
      }
    } finally {
      reader.releaseLock();
    }
    rawBytes = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
      rawBytes.set(chunk, offset);
      offset += chunk.byteLength;
    }
  } else {
    const text = await request.text();
    rawBytes = new TextEncoder().encode(text);
    if (rawBytes.byteLength > maxBytes) {
      return { ok: false, status: 413, error: `请求体超过大小上限（${maxBytes} 字节）` };
    }
  }

  try {
    const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(rawBytes);
    return { ok: true, data: JSON.parse(text) };
  } catch {
    return { ok: false, status: 400, error: "无效的 JSON 请求体" };
  }
}

function getEdgeCache(): Cache | null {
  if (typeof caches !== "undefined" && "default" in caches) {
    return (caches as unknown as { default: Cache }).default;
  }
  return null;
}

async function handleGetCatalog(request: Request, env: Env, headOnly = false): Promise<Response> {
  const url = new URL(request.url);
  const cacheKey = new Request(`${url.origin}/v1/catalog`, { method: "GET" });
  const cache = getEdgeCache();

  if (cache) {
    const cached = await cache.match(cacheKey);
    if (cached) {
      const etag = cached.headers.get("ETag");
      const cacheControl = cached.headers.get("Cache-Control");
      if (etag && ifNoneMatchMatches(request.headers.get("If-None-Match"), etag)) {
        const headers: Record<string, string> = { ETag: etag, ...SECURITY_HEADERS };
        if (cacheControl) headers["Cache-Control"] = cacheControl;
        return new Response(null, { status: 304, headers });
      }
      if (headOnly) {
        return new Response(null, { status: cached.status, headers: cached.headers });
      }
      return cached;
    }
  }

  const row = await env.DB.prepare(
    `SELECT seq, sig_format, key_id, payload, signature FROM catalog_snapshots ORDER BY seq DESC LIMIT 1`,
  ).first<{ seq: number; sig_format: string; key_id: string; payload: string; signature: string }>();

  if (!row) {
    return jsonResponse({ ok: false, error: "尚未发布任何签名更新目录" }, 404, {
      "Cache-Control": "no-store",
    });
  }

  const envelope: SignedCatalogEnvelope = {
    sig_format: (row.sig_format === "openpgp" ? "openpgp" : "ed25519") as SignatureFormat,
    key_id: row.key_id,
    signature: row.signature,
    payload: row.payload,
  };
  const maxAge = Math.max(30, Number.parseInt(env.CATALOG_CACHE_MAX_AGE ?? "300", 10) || 300);
  const cacheControl = `public, max-age=${maxAge}, stale-while-revalidate=${maxAge * 2}`;
  const etag = await computeWeakEtag(Number(row.seq), row.signature);

  const response = jsonResponse(envelope, 200, {
    "Cache-Control": cacheControl,
    ETag: etag,
  });

  if (cache) {
    await cache.put(cacheKey, response.clone());
  }

  if (ifNoneMatchMatches(request.headers.get("If-None-Match"), etag)) {
    return new Response(null, {
      status: 304,
      headers: { ETag: etag, "Cache-Control": cacheControl, ...SECURITY_HEADERS },
    });
  }

  if (headOnly) {
    return new Response(null, { status: 200, headers: response.headers });
  }
  return response;
}

async function handleTelemetryHeartbeat(request: Request, env: Env, now: Date): Promise<Response> {
  const bodyRes = await readBoundedJson(request, MAX_HEARTBEAT_BYTES);
  if (!bodyRes.ok) {
    return jsonResponse({ ok: false, error: bodyRes.error }, bodyRes.status);
  }

  const parsed = validateHeartbeatPayload(bodyRes.data);
  if (!parsed.ok) {
    return jsonResponse({ ok: false, error: parsed.error }, 400);
  }

  const utcDay = formatUtcDay(now);
  const res = await recordHeartbeat(env.DB, parsed.data, utcDay);
  if (res.degraded) {
    return jsonResponse({ ok: true, recorded: false, degraded: true, utc_day: utcDay }, 202, {
      "Cache-Control": "no-store",
    });
  }
  return jsonResponse({ ok: true, recorded: true, utc_day: utcDay }, 200, {
    "Cache-Control": "no-store",
  });
}

async function handleAdminPublishCatalog(request: Request, env: Env, now: Date): Promise<Response> {
  if (!checkAdminAuth(request, env)) {
    return jsonResponse({ ok: false, error: "未授权" }, 401);
  }

  const bodyRes = await readBoundedJson(request, MAX_CATALOG_UPLOAD_BYTES);
  if (!bodyRes.ok) {
    return jsonResponse({ ok: false, error: bodyRes.error }, bodyRes.status);
  }

  const envCheck = validateSignedEnvelope(bodyRes.data);
  if (!envCheck.ok) {
    return jsonResponse({ ok: false, error: envCheck.error }, 400);
  }
  const { envelope } = envCheck;

  const sigFormat: SignatureFormat = envelope.sig_format ?? "ed25519";
  if (sigFormat === "openpgp") {
    let trustedFprs: Set<string>;
    try {
      trustedFprs = parseTrustedPgpFingerprints(env.TRUSTED_PGP_FINGERPRINTS_JSON);
    } catch (e) {
      return jsonResponse({ ok: false, error: `OpenPGP 指纹配置错误：${String(e)}` }, 500);
    }
    if (!trustedFprs.has(envelope.key_id.toUpperCase())) {
      return jsonResponse({ ok: false, error: `未信任的 OpenPGP 主密钥指纹：${envelope.key_id}` }, 400);
    }
    if (!isValidArmoredPgpSignature(envelope.signature)) {
      return jsonResponse({ ok: false, error: "OpenPGP 分离签名块格式无效" }, 400);
    }
  } else {
    let keys: Record<string, string>;
    try {
      keys = parseTrustedPublicKeys(env.TRUSTED_PUBLIC_KEYS_JSON);
    } catch (e) {
      return jsonResponse({ ok: false, error: `公钥配置错误：${String(e)}` }, 500);
    }

    const pubKey = keys[envelope.key_id];
    if (!pubKey) {
      return jsonResponse({ ok: false, error: `未知的签名公钥标识：${envelope.key_id}` }, 400);
    }

    const sigValid = await verifyEd25519Signature(pubKey, envelope.payload, envelope.signature);
    if (!sigValid) {
      return jsonResponse({ ok: false, error: "Ed25519 签名校验失败，拒绝发布" }, 400);
    }
  }

  const catCheck = validateCatalogPayload(envelope.payload);
  if (!catCheck.ok) {
    return jsonResponse({ ok: false, error: catCheck.error }, 400);
  }
  const { catalog } = catCheck;

  const latest = await env.DB.prepare(
    `SELECT MAX(seq) AS max_seq FROM catalog_snapshots`,
  ).first<{ max_seq: number | null }>();
  const currentMax = Number(latest?.max_seq ?? 0);
  if (catalog.catalog_seq <= currentMax) {
    return jsonResponse(
      {
        ok: false,
        error: `catalog_seq 必须严格递增（当前线上为 ${currentMax}，提交为 ${catalog.catalog_seq}）`,
      },
      409,
    );
  }

  try {
    await env.DB.prepare(
      `INSERT INTO catalog_snapshots (seq, sig_format, key_id, payload, signature, published_at, created_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)`,
    )
      .bind(
        catalog.catalog_seq,
        sigFormat,
        envelope.key_id,
        envelope.payload,
        envelope.signature,
        catalog.published_at,
        now.toISOString(),
      )
      .run();
  } catch (err) {
    if (/UNIQUE|PRIMARY KEY/i.test(String(err))) {
      return jsonResponse({ ok: false, error: `并发冲突：catalog_seq ${catalog.catalog_seq} 已存在` }, 409);
    }
    throw err;
  }

  const cache = getEdgeCache();
  if (cache) {
    const url = new URL(request.url);
    await cache.delete(new Request(`${url.origin}/v1/catalog`, { method: "GET" }));
  }

  return jsonResponse({
    ok: true,
    catalog_seq: catalog.catalog_seq,
    preferred_app: catalog.apps.preferred_version,
    preferred_model: catalog.models.preferred_model_id,
    lexicons_count: catalog.lexicons?.releases.length ?? 0,
    rules_count: catalog.rules?.releases.length ?? 0,
    announcements_count: catalog.announcements.length,
  });
}

async function handleAdminStats(request: Request, env: Env, now: Date): Promise<Response> {
  if (!checkAdminAuth(request, env)) {
    return jsonResponse({ ok: false, error: "未授权" }, 401);
  }
  const url = new URL(request.url);
  const days = Number.parseInt(url.searchParams.get("days") ?? "30", 10) || 30;
  const stats = await queryAdminStats(env.DB, days, formatUtcDay(now));
  return jsonResponse({ ok: true, ...stats }, 200, { "Cache-Control": "no-store" });
}

export async function handleFetch(request: Request, env: Env, now: Date = new Date()): Promise<Response> {
  const url = new URL(request.url);
  const { pathname } = url;
  const method = request.method.toUpperCase();

  if (method === "GET" && pathname === "/healthz") {
    return jsonResponse({ ok: true, service: "otoha-update-server" }, 200, {
      "Cache-Control": "no-store",
    });
  }
  if ((method === "GET" || method === "HEAD") && pathname === "/v1/catalog") {
    return handleGetCatalog(request, env, method === "HEAD");
  }
  if (method === "POST" && pathname === "/v1/telemetry/heartbeat") {
    return handleTelemetryHeartbeat(request, env, now);
  }
  if (method === "PUT" && pathname === "/v1/admin/catalog") {
    return handleAdminPublishCatalog(request, env, now);
  }
  if (method === "GET" && pathname === "/v1/admin/stats") {
    return handleAdminStats(request, env, now);
  }

  return jsonResponse({ ok: false, error: "未找到对应接口" }, 404);
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    return handleFetch(request, env);
  },

  async scheduled(_controller: ScheduledController, env: Env): Promise<void> {
    const yesterday = shiftUtcDay(formatUtcDay(new Date()), -1);
    await aggregateDaySummary(env.DB, yesterday);
  },
};
