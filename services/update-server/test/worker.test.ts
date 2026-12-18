/**
 * Otoha 更新目录、公告与匿名活跃度服务全链路单元测试（基于内存 SQLite）。
 * 许可证：GPL-3.0-or-later
 */

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import { describe, expect, it } from "vitest";
import { handleFetch } from "../src/index.js";
import { aggregateDaySummary } from "../src/stats.js";
import type { D1DatabaseLike, D1PreparedLike, Env } from "../src/types.js";

const MIGRATION_SQL = fs.readFileSync(
  path.resolve(import.meta.dirname, "../migrations/0001_init.sql"),
  "utf8",
);
const EXAMPLE_CATALOG = JSON.parse(
  fs.readFileSync(path.resolve(import.meta.dirname, "../catalog.example.json"), "utf8"),
);

/** 将 Node 内置 SQLite 包装为与 Cloudflare D1 语义一致的轻量测试适配器。 */
function createSqliteD1(failWrites = false): { db: D1DatabaseLike; raw: DatabaseSync } {
  const raw = new DatabaseSync(":memory:");
  raw.exec(MIGRATION_SQL);

  class Prepared implements D1PreparedLike {
    private params: SQLInputValue[] = [];
    constructor(private readonly query: string) {}

    bind(...values: unknown[]): D1PreparedLike {
      const next = new Prepared(this.query);
      next.params = values.map((v) => (v === undefined ? null : (v as SQLInputValue)));
      return next;
    }

    async first<T = Record<string, unknown>>(colName?: string): Promise<T | null> {
      const stmt = raw.prepare(this.query);
      const row = stmt.get(...this.params) as Record<string, unknown> | undefined;
      if (!row) return null;
      if (colName) return (row[colName] as T) ?? null;
      return row as T;
    }

    async all<T = Record<string, unknown>>(): Promise<{ results: T[] }> {
      const stmt = raw.prepare(this.query);
      const rows = stmt.all(...this.params) as T[];
      return { results: rows };
    }

    async run(): Promise<{ success: boolean }> {
      if (failWrites && /^\s*(INSERT|UPDATE|DELETE)/i.test(this.query)) {
        throw new Error("D1_FREE_TIER_WRITE_LIMIT");
      }
      const stmt = raw.prepare(this.query);
      stmt.run(...this.params);
      return { success: true };
    }
  }

  const db: D1DatabaseLike = {
    prepare(query: string) {
      return new Prepared(query);
    },
    async batch<T = unknown>(statements: D1PreparedLike[]): Promise<T[]> {
      const out: T[] = [];
      for (const s of statements) {
        out.push((await s.run()) as T);
      }
      return out;
    },
  };

  return { db, raw };
}

function generateTestKeyPair() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
  const spki = publicKey.export({ type: "spki", format: "der" });
  const rawPubB64 = spki.subarray(12).toString("base64");
  return { privateKey, rawPubB64 };
}

function signPayload(payloadObj: unknown, privateKey: crypto.KeyObject, keyId = "test-k1") {
  const payload = JSON.stringify(payloadObj);
  const sig = crypto.sign(null, Buffer.from(payload, "utf8"), privateKey).toString("base64");
  return { key_id: keyId, signature: sig, payload };
}

describe("otoha-update-server", () => {
  it("支持 Ed25519 验签发布多版本目录、拒绝篡改与旧序号回放，并支持 ETag 304", async () => {
    const { db } = createSqliteD1();
    const { privateKey, rawPubB64 } = generateTestKeyPair();
    const env: Env = {
      DB: db,
      ADMIN_API_TOKEN: "secret-admin-token-123456",
      TRUSTED_PUBLIC_KEYS_JSON: JSON.stringify({ "test-k1": rawPubB64 }),
    };

    // 未发布前返回 404
    const emptyRes = await handleFetch(new Request("https://update.otoha.test/v1/catalog"), env);
    expect(emptyRes.status).toBe(404);

    // 未带正确 Token 拒绝发布
    const env1 = signPayload(EXAMPLE_CATALOG, privateKey);
    const unauth = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        body: JSON.stringify(env1),
      }),
      env,
    );
    expect(unauth.status).toBe(401);

    // 篡改载荷后签名失败被拒
    const tampered = { ...env1, payload: env1.payload.replace("0.4.0", "0.4.9") };
    const badSig = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer secret-admin-token-123456" },
        body: JSON.stringify(tampered),
      }),
      env,
    );
    expect(badSig.status).toBe(400);

    // 正常发布多版本目录（含 3 个共存模型且唯一 preferred = otoha-20261202y）
    const pub = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer secret-admin-token-123456" },
        body: JSON.stringify(env1),
      }),
      env,
    );
    expect(pub.status).toBe(200);
    const pubJson = (await pub.json()) as { catalog_seq: number; preferred_model: string };
    expect(pubJson.catalog_seq).toBe(1);
    expect(pubJson.preferred_model).toBe("otoha-20261202y");

    // 重复提交相同 catalog_seq 被 409 防回放拦截
    const replay = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer secret-admin-token-123456" },
        body: JSON.stringify(env1),
      }),
      env,
    );
    expect(replay.status).toBe(409);

    // 标记两个 preferred=true 模型被校验器拦截
    const dupPref = structuredClone(EXAMPLE_CATALOG);
    dupPref.catalog_seq = 2;
    dupPref.models.releases[1].preferred = true;
    const dupRes = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer secret-admin-token-123456" },
        body: JSON.stringify(signPayload(dupPref, privateKey)),
      }),
      env,
    );
    expect(dupRes.status).toBe(400);

    // GET /v1/catalog 返回签名信封与 ETag，二次条件请求命中 304
    const getRes = await handleFetch(new Request("https://update.otoha.test/v1/catalog"), env);
    expect(getRes.status).toBe(200);
    const etag = getRes.headers.get("ETag");
    expect(etag).toBeTruthy();

    const notMod = await handleFetch(
      new Request("https://update.otoha.test/v1/catalog", {
        headers: { "If-None-Match": `W/${etag!}` },
      }),
      env,
    );
    expect(notMod.status).toBe(304);
    expect(notMod.headers.get("Cache-Control")).toContain("max-age=");
    expect(notMod.headers.get("ETag")).toBe(etag);

    // HEAD /v1/catalog 返回相同 ETag 与空正文
    const headRes = await handleFetch(
      new Request("https://update.otoha.test/v1/catalog", { method: "HEAD" }),
      env,
    );
    expect(headRes.status).toBe(200);
    expect(headRes.headers.get("ETag")).toBe(etag);
    expect(await headRes.text()).toBe("");
  });

  it("支持 feature_flags.short_lexicon_only 开关校验与原样签名透传，并拒绝非法阈值与未知开关", async () => {
    const { db } = createSqliteD1();
    const { privateKey, rawPubB64 } = generateTestKeyPair();
    const env: Env = {
      DB: db,
      ADMIN_API_TOKEN: "ff-admin-token",
      TRUSTED_PUBLIC_KEYS_JSON: JSON.stringify({ "test-k1": rawPubB64 }),
    };

    const putCatalog = (payloadObj: unknown) =>
      handleFetch(
        new Request("https://update.otoha.test/v1/admin/catalog", {
          method: "PUT",
          headers: { Authorization: "Bearer ff-admin-token" },
          body: JSON.stringify(signPayload(payloadObj, privateKey)),
        }),
        env,
      );

    // 越界 max_chars（0 / 5 / 小数）必须被 400 拦截
    for (const badMax of [0, 5, 2.5, "2"]) {
      const bad = structuredClone(EXAMPLE_CATALOG);
      bad.feature_flags = { short_lexicon_only: { enabled: true, max_chars: badMax } };
      expect((await putCatalog(bad)).status).toBe(400);
    }

    // 非法未知 feature_flags 键或非布尔 enabled 必须被 400 拦截
    const badKey = structuredClone(EXAMPLE_CATALOG);
    badKey.feature_flags = { unknown_flag: { enabled: true } };
    expect((await putCatalog(badKey)).status).toBe(400);

    const badBool = structuredClone(EXAMPLE_CATALOG);
    badBool.feature_flags = { short_lexicon_only: { enabled: "yes", max_chars: 2 } };
    expect((await putCatalog(badBool)).status).toBe(400);

    // 合法开关（enabled=true, max_chars=2）发布成功且 GET /v1/catalog 原样返回
    const valid = structuredClone(EXAMPLE_CATALOG);
    valid.catalog_seq = 10;
    valid.feature_flags = { short_lexicon_only: { enabled: true, max_chars: 2 } };
    expect((await putCatalog(valid)).status).toBe(200);

    const fetched = await handleFetch(new Request("https://update.otoha.test/v1/catalog"), env);
    expect(fetched.status).toBe(200);
    const envelope = (await fetched.json()) as { payload: string };
    const parsed = JSON.parse(envelope.payload) as {
      feature_flags?: { short_lexicon_only?: { enabled: boolean; max_chars?: number } };
    };
    expect(parsed.feature_flags?.short_lexicon_only).toEqual({ enabled: true, max_chars: 2 });

    // 允许省略 max_chars（由客户端默认 2 字）与后续关闭开关
    const validDefault = structuredClone(EXAMPLE_CATALOG);
    validDefault.catalog_seq = 11;
    validDefault.feature_flags = { short_lexicon_only: { enabled: false } };
    expect((await putCatalog(validDefault)).status).toBe(200);
  });

  it("支持 OpenPGP (GPG) 签名信封发布与指纹白名单拦截", async () => {
    const { db } = createSqliteD1();
    const trustedFpr = "0123456789ABCDEF0123456789ABCDEF01234567";
    const env: Env = {
      DB: db,
      ADMIN_API_TOKEN: "gpg-admin-token",
      TRUSTED_PGP_FINGERPRINTS_JSON: JSON.stringify([trustedFpr]),
    };

    const fakeArmor = [
      "-----BEGIN PGP SIGNATURE-----",
      "",
      "iHUEARYKAB0WIQQBI0VniavN7wEjRWeJq83vASNFZwUCZ1234AAKCRAB",
      "I0VniavN71234567890abcdefghijklmnopqrstuvwxyzABCDEFGHIJK",
      "=ABCD",
      "-----END PGP SIGNATURE-----",
    ].join("\n");

    // 未在白名单内的指纹被拒
    const badFprRes = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer gpg-admin-token" },
        body: JSON.stringify({
          sig_format: "openpgp",
          key_id: "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
          signature: fakeArmor,
          payload: JSON.stringify(EXAMPLE_CATALOG),
        }),
      }),
      env,
    );
    expect(badFprRes.status).toBe(400);

    // 合法白名单指纹 + 规范 PGP 签名块发布成功，GET /v1/catalog 原样透传 sig_format=openpgp
    const okRes = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer gpg-admin-token" },
        body: JSON.stringify({
          sig_format: "openpgp",
          key_id: trustedFpr.toLowerCase(),
          signature: fakeArmor,
          payload: JSON.stringify(EXAMPLE_CATALOG),
        }),
      }),
      env,
    );
    expect(okRes.status).toBe(200);

    const fetched = await handleFetch(new Request("https://update.otoha.test/v1/catalog"), env);
    expect(fetched.status).toBe(200);
    const body = (await fetched.json()) as { sig_format: string; key_id: string };
    expect(body.sig_format).toBe("openpgp");
    expect(body.key_id).toBe(trustedFpr);
  });

  it("严格校验遥测白名单，计算 DAU/WAU/MAU 与次日/7日群组留存，并支持写满降级", async () => {
    const { db } = createSqliteD1();
    const env: Env = {
      DB: db,
      ADMIN_API_TOKEN: "stats-secret",
    };

    const u1 = "11111111-1111-4111-8111-111111111111";
    const u2 = "22222222-2222-4222-8222-222222222222";
    const u3 = "33333333-3333-4333-8333-333333333333";

    // 超大体积心跳请求（含无 Content-Length 的流式分块传输）必须返回 413 防内存耗尽
    const oversized = await handleFetch(
      new Request("https://update.otoha.test/v1/telemetry/heartbeat", {
        method: "POST",
        body: JSON.stringify({ pad: "x".repeat(4096) }),
      }),
      env,
      new Date("2026-12-01T10:00:00Z"),
    );
    expect(oversized.status).toBe(413);

    const chunkedStream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode("{\"a\":\""));
        controller.enqueue(new TextEncoder().encode("y".repeat(3000)));
        controller.enqueue(new TextEncoder().encode("\"}"));
        controller.close();
      },
    });
    const chunkedOversized = await handleFetch(
      new Request("https://update.otoha.test/v1/telemetry/heartbeat", {
        method: "POST",
        body: chunkedStream,
        duplex: "half",
      } as RequestInit),
      env,
      new Date("2026-12-01T10:00:00Z"),
    );
    expect(chunkedOversized.status).toBe(413);

    // 多余字段（如疑似明文或 IP）必须被拒绝
    const badExtra = await handleFetch(
      new Request("https://update.otoha.test/v1/telemetry/heartbeat", {
        method: "POST",
        body: JSON.stringify({
          client_id: u1,
          os: "windows",
          arch: "x86_64",
          app_version: "0.4.0",
          model_id: "otoha-20261202y",
          channel: "stable",
          ip: "1.2.3.4",
        }),
      }),
      env,
      new Date("2026-12-01T10:00:00Z"),
    );
    expect(badExtra.status).toBe(400);

    const sendPing = (clientId: string, os: "windows" | "linux", dayIso: string, modelId = "otoha-20261202y") =>
      handleFetch(
        new Request("https://update.otoha.test/v1/telemetry/heartbeat", {
          method: "POST",
          body: JSON.stringify({
            client_id: clientId,
            os,
            arch: "x86_64",
            app_version: "0.4.0",
            model_id: modelId,
            channel: "stable",
          }),
        }),
        env,
        new Date(dayIso),
      );

    // 12-01：u1(windows), u2(linux) 首次活跃（同日重复发送应去重）
    expect((await sendPing(u1, "windows", "2026-12-01T08:00:00Z")).status).toBe(200);
    expect((await sendPing(u1, "windows", "2026-12-01T16:00:00Z")).status).toBe(200);
    expect((await sendPing(u2, "linux", "2026-12-01T09:00:00Z")).status).toBe(200);

    // 12-02：u1 次日留存，u3 新增
    expect((await sendPing(u1, "windows", "2026-12-02T10:00:00Z")).status).toBe(200);
    expect((await sendPing(u3, "windows", "2026-12-02T11:00:00Z", "otoha-20261129a-pro")).status).toBe(200);

    // 12-08：u2 第 7 日留存（相对于 12-01）
    expect((await sendPing(u2, "linux", "2026-12-08T10:00:00Z")).status).toBe(200);

    const sum02 = await aggregateDaySummary(db, "2026-12-02", "2026-12-03T01:00:00Z");
    expect(sum02.dau).toBe(2);
    expect(sum02.wau).toBe(3);
    expect(sum02.mau).toBe(3);
    expect(sum02.new_clients).toBe(1);
    expect(sum02.retention.d1_pct).toBe(50); // 12-01 群组 2 人中有 1 人在 12-02 留存
    expect(sum02.by_os).toEqual({ windows: 2 });
    expect(sum02.by_model).toEqual({ "otoha-20261202y": 1, "otoha-20261129a-pro": 1 });

    const sum08 = await aggregateDaySummary(db, "2026-12-08", "2026-12-09T01:00:00Z");
    expect(sum08.retention.d7_pct).toBe(50); // 12-01 群组 2 人中有 1 人在 12-08 留存

    // 管理查询接口
    const statsRes = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/stats?days=14", {
        headers: { Authorization: "Bearer stats-secret" },
      }),
      env,
      new Date("2026-12-08T12:00:00Z"),
    );
    expect(statsRes.status).toBe(200);
    const statsJson = (await statsRes.json()) as { today_live: { dau: number }; summaries: unknown[] };
    expect(statsJson.today_live.dau).toBe(1);
    expect(statsJson.summaries.length).toBe(2);

    // D1 写满时优雅降级返回 202
    const degradedDb = createSqliteD1(true).db;
    const degRes = await handleFetch(
      new Request("https://update.otoha.test/v1/telemetry/heartbeat", {
        method: "POST",
        body: JSON.stringify({
          client_id: u1,
          os: "windows",
          arch: "x86_64",
          app_version: "0.4.0",
          model_id: "otoha-20261202y",
          channel: "stable",
        }),
      }),
      { DB: degradedDb },
      new Date("2026-12-08T12:00:00Z"),
    );
    expect(degRes.status).toBe(202);
    const degJson = (await degRes.json()) as { recorded: boolean; degraded: boolean };
    expect(degJson.recorded).toBe(false);
    expect(degJson.degraded).toBe(true);
  });

  it("model_id 校验与客户端保持一致：拒绝尾随点、双点与 Windows 保留设备名", async () => {
    const { validateHeartbeatPayload } = await import("../src/validation.js");
    const base = {
      client_id: "11111111-1111-4111-8111-111111111111",
      os: "windows",
      arch: "x86_64",
      app_version: "0.4.2-rc.1",
      channel: "beta",
    };
    expect(validateHeartbeatPayload({ ...base, model_id: "otoha-20261205h-fix.1" }).ok).toBe(true);
    expect(validateHeartbeatPayload({ ...base, model_id: "none" }).ok).toBe(true);
    for (const bad of ["otoha.", "a..b", "CON", "nul.v1", "com1", "lpt9.pack"]) {
      expect(validateHeartbeatPayload({ ...base, model_id: bad }).ok).toBe(false);
    }
  });

  it("支持官方 lexicons (OLP) 与 rules (ORP) 目录校验，兼容不含扩展包的历史目录并拦截非法字段", async () => {
    const { validateCatalogPayload } = await import("../src/validation.js");

    // 1. 含 lexicons 与 rules 的示例目录校验通过
    const okRes = validateCatalogPayload(JSON.stringify(EXAMPLE_CATALOG));
    expect(okRes.ok).toBe(true);

    // 2. 向后兼容：缺省 lexicons 与 rules 的历史目录依然合法
    const legacy = structuredClone(EXAMPLE_CATALOG);
    delete legacy.lexicons;
    delete legacy.rules;
    expect(validateCatalogPayload(JSON.stringify(legacy)).ok).toBe(true);

    // 3. 拦截错误扩展名、越界体积、重复 ID 与未知 ORP 权限
    const badExt = structuredClone(EXAMPLE_CATALOG);
    badExt.lexicons.releases[0].filename = "bad.omp";
    expect(validateCatalogPayload(JSON.stringify(badExt)).ok).toBe(false);

    const badSize = structuredClone(EXAMPLE_CATALOG);
    badSize.rules.releases[0].size_bytes = 32 * 1024 * 1024;
    expect(validateCatalogPayload(JSON.stringify(badSize)).ok).toBe(false);

    const badPerm = structuredClone(EXAMPLE_CATALOG);
    badPerm.rules.releases[0].permissions = ["network_access"];
    expect(validateCatalogPayload(JSON.stringify(badPerm)).ok).toBe(false);

    const dupLex = structuredClone(EXAMPLE_CATALOG);
    dupLex.lexicons.releases.push(structuredClone(dupLex.lexicons.releases[0]));
    expect(validateCatalogPayload(JSON.stringify(dupLex)).ok).toBe(false);

    // 3.5 拦截非法/自引用 superseded_by、非布尔 deprecated/yanked 与非法公告过滤字段
    const badModelSup = structuredClone(EXAMPLE_CATALOG);
    badModelSup.models.releases[1].superseded_by = "../escape";
    expect(validateCatalogPayload(JSON.stringify(badModelSup)).ok).toBe(false);

    const selfModelSup = structuredClone(EXAMPLE_CATALOG);
    selfModelSup.models.releases[1].superseded_by = selfModelSup.models.releases[1].model_id;
    expect(validateCatalogPayload(JSON.stringify(selfModelSup)).ok).toBe(false);

    const selfLexSup = structuredClone(EXAMPLE_CATALOG);
    selfLexSup.lexicons.releases[0].superseded_by = selfLexSup.lexicons.releases[0].lexicon_id;
    expect(validateCatalogPayload(JSON.stringify(selfLexSup)).ok).toBe(false);

    const selfRuleSup = structuredClone(EXAMPLE_CATALOG);
    selfRuleSup.rules.releases[0].superseded_by = selfRuleSup.rules.releases[0].rule_id;
    expect(validateCatalogPayload(JSON.stringify(selfRuleSup)).ok).toBe(false);

    const badDepType = structuredClone(EXAMPLE_CATALOG);
    badDepType.models.releases[1].deprecated = "false";
    expect(validateCatalogPayload(JSON.stringify(badDepType)).ok).toBe(false);

    const badYankedType = structuredClone(EXAMPLE_CATALOG);
    badYankedType.apps.releases[0].yanked = "false";
    expect(validateCatalogPayload(JSON.stringify(badYankedType)).ok).toBe(false);

    const badAnnOs = structuredClone(EXAMPLE_CATALOG);
    badAnnOs.announcements[0].target_os = ["freebsd"];
    expect(validateCatalogPayload(JSON.stringify(badAnnOs)).ok).toBe(false);

    const badAnnVer = structuredClone(EXAMPLE_CATALOG);
    badAnnVer.announcements[0].min_app_version = "not-semver";
    expect(validateCatalogPayload(JSON.stringify(badAnnVer)).ok).toBe(false);

    // 4. 完整发布流程返回 lexicons_count 与 rules_count
    const { db } = createSqliteD1();
    const { privateKey, rawPubB64 } = generateTestKeyPair();
    const env: Env = {
      DB: db,
      ADMIN_API_TOKEN: "secret-pack-token",
      TRUSTED_PUBLIC_KEYS_JSON: JSON.stringify({ "test-k1": rawPubB64 }),
    };
    const signed = signPayload(EXAMPLE_CATALOG, privateKey);
    const pub = await handleFetch(
      new Request("https://update.otoha.test/v1/admin/catalog", {
        method: "PUT",
        headers: { Authorization: "Bearer secret-pack-token" },
        body: JSON.stringify(signed),
      }),
      env,
    );
    expect(pub.status).toBe(200);
    const pubJson = (await pub.json()) as { lexicons_count: number; rules_count: number };
    expect(pubJson.lexicons_count).toBe(1);
    expect(pubJson.rules_count).toBe(1);
  });
});
