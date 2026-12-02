/**
 * WebCrypto Ed25519 签名验证与恒定时间鉴权工具。
 * 许可证：GPL-3.0-or-later
 */

const TEXT_ENCODER = new TextEncoder();

export function base64ToBytes(b64: string): Uint8Array {
  const clean = b64.trim();
  const bin = atob(clean);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

/** 恒定时间字符串比对，防止 Bearer Token 时序侧信道泄露。 */
export function constantTimeEqual(a: string, b: string): boolean {
  const ab = TEXT_ENCODER.encode(a);
  const bb = TEXT_ENCODER.encode(b);
  const maxLen = Math.max(ab.length, bb.length);
  let diff = ab.length ^ bb.length;
  for (let i = 0; i < maxLen; i++) {
    diff |= (ab[i] ?? 0) ^ (bb[i] ?? 0);
  }
  return diff === 0;
}

/** 解析环境变量中配置的受信任公钥映射表（key_id -> 标准 Base64 32 字节公钥）。 */
export function parseTrustedPublicKeys(rawJson: string | undefined): Record<string, string> {
  if (!rawJson || !rawJson.trim()) {
    return {};
  }
  const parsed: unknown = JSON.parse(rawJson);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("TRUSTED_PUBLIC_KEYS_JSON 必须是 JSON 对象");
  }
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(parsed)) {
    if (typeof v === "string" && k.trim().length > 0 && v.trim().length > 0) {
      out[k.trim()] = v.trim();
    }
  }
  return out;
}

const PGP_FPR_RE = /^[0-9A-Fa-f]{40}$/;

/** 解析受信任的 OpenPGP 40 位主密钥指纹列表（统一转大写十六进制）。 */
export function parseTrustedPgpFingerprints(rawJson: string | undefined): Set<string> {
  if (!rawJson || !rawJson.trim()) {
    return new Set();
  }
  const parsed: unknown = JSON.parse(rawJson);
  if (!Array.isArray(parsed)) {
    throw new Error("TRUSTED_PGP_FINGERPRINTS_JSON 必须是 JSON 字符串数组");
  }
  const out = new Set<string>();
  for (const item of parsed) {
    if (typeof item === "string") {
      const cleaned = item.replace(/\s+/g, "").toUpperCase();
      if (PGP_FPR_RE.test(cleaned)) {
        out.add(cleaned);
      }
    }
  }
  return out;
}

/** 校验 ASCII Armored OpenPGP 分离签名块结构是否合法。 */
export function isValidArmoredPgpSignature(signature: string): boolean {
  const normalized = signature.replace(/\r\n/g, "\n").trim();
  if (normalized.length < 80 || normalized.length > 16384) {
    return false;
  }
  if (
    !normalized.startsWith("-----BEGIN PGP SIGNATURE-----\n") ||
    !normalized.endsWith("\n-----END PGP SIGNATURE-----")
  ) {
    return false;
  }
  // 防止多个拼接块注入
  const beginCount = (normalized.match(/-----BEGIN PGP SIGNATURE-----/g) ?? []).length;
  const endCount = (normalized.match(/-----END PGP SIGNATURE-----/g) ?? []).length;
  return beginCount === 1 && endCount === 1;
}

/** 使用 WebCrypto Ed25519 验证目录信封签名。 */
export async function verifyEd25519Signature(
  publicKeyBase64: string,
  payloadUtf8: string,
  signatureBase64: string,
): Promise<boolean> {
  let pubBytes: Uint8Array;
  let sigBytes: Uint8Array;
  try {
    pubBytes = base64ToBytes(publicKeyBase64);
    sigBytes = base64ToBytes(signatureBase64);
  } catch {
    return false;
  }
  if (pubBytes.length !== 32 || sigBytes.length !== 64) {
    return false;
  }
  try {
    const key = await crypto.subtle.importKey(
      "raw",
      pubBytes,
      { name: "Ed25519" },
      false,
      ["verify"],
    );
    return await crypto.subtle.verify(
      "Ed25519",
      key,
      sigBytes,
      TEXT_ENCODER.encode(payloadUtf8),
    );
  } catch {
    return false;
  }
}

/** 计算目录信封的强 ETag（用于 GET /v1/catalog 边缘条件缓存）。 */
export async function computeWeakEtag(seq: number, signature: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    TEXT_ENCODER.encode(`${seq}:${signature}`),
  );
  const hex = Array.from(new Uint8Array(digest))
    .slice(0, 8)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  return `"otoha-cat-${seq}-${hex}"`;
}
