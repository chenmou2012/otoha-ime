/**
 * Otoha 更新目录、公告与匿名活跃度服务核心数据结构。
 * 许可证：GPL-3.0-or-later
 */

export interface MirrorUrl {
  name: string;
  url: string;
  priority?: number;
  region?: string;
}

export interface BinaryAsset {
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface AppReleaseEntry {
  version: string;
  channel: "stable" | "beta";
  preferred: boolean;
  published_at: string;
  min_upgrade_from?: string | null;
  yanked?: boolean;
  security_fix?: boolean;
  notes_md: string;
  release_page_url?: string | null;
  linux_hint?: string | null;
  assets?: Record<string, BinaryAsset>;
}

export interface ModelMetrics {
  ob_challenge_p1?: number | null;
  ob_natural_p1?: number | null;
  pd_p1?: number | null;
  tp_p1?: number | null;
  p50_ms?: number | null;
}

export interface ModelReleaseEntry {
  model_id: string;
  display_name: string;
  version: string;
  track: "flagship" | "lite" | "beta";
  preferred: boolean;
  recommended_for_track?: boolean;
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  required_capabilities?: string[];
  deprecated?: boolean;
  superseded_by?: string | null;
  license: string;
  summary?: string;
  notes_md?: string;
  metrics?: ModelMetrics | null;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export type LexiconRole = "base" | "domain" | "patch" | "mapping";
export type LexiconLoadMode = "resident" | "paged";
export type OrpPermission =
  | "read_app_context"
  | "read_surrounding_text"
  | "read_clock"
  | "rewrite_commit";
export type OrpHook =
  | "on_init"
  | "on_segment"
  | "on_decode_bias"
  | "on_candidates"
  | "on_commit";

export interface LexiconReleaseEntry {
  lexicon_id: string;
  display_name: string;
  version: string;
  role: LexiconRole;
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  required_capabilities?: string[];
  domain_tags?: string[];
  entry_count?: number | null;
  recommended_load_mode?: LexiconLoadMode | null;
  deprecated?: boolean;
  superseded_by?: string | null;
  license: string;
  summary?: string;
  notes_md?: string;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface RuleReleaseEntry {
  rule_id: string;
  display_name: string;
  version: string;
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  rhai_api_version?: number;
  required_capabilities?: string[];
  permissions: OrpPermission[];
  hooks?: OrpHook[];
  deprecated?: boolean;
  superseded_by?: string | null;
  license: string;
  summary?: string;
  notes_md?: string;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface AnnouncementEntry {
  id: string;
  level: "info" | "warning" | "critical";
  title: string;
  body: string;
  action_label?: string | null;
  action_url?: string | null;
  target_os?: ("windows" | "linux" | "macos")[] | null;
  min_app_version?: string | null;
  max_app_version?: string | null;
  starts_at: string;
  expires_at?: string | null;
  dismissible: boolean;
}

export interface ShortLexiconOnlyFlag {
  /** 是否开启临时短词传统词库直出开关（<= max_chars 字跳过神经推理）。 */
  enabled: boolean;
  /** 远程下发的默认字数上限（合法范围 1~4，默认 2）。 */
  max_chars?: number;
}

export interface FeatureFlags {
  short_lexicon_only?: ShortLexiconOnlyFlag | null;
}

export interface CatalogPayload {
  schema_version: 1;
  catalog_seq: number;
  published_at: string;
  apps: {
    preferred_version: string;
    preferred_by_channel?: Record<string, string>;
    releases: AppReleaseEntry[];
  };
  models: {
    preferred_model_id: string;
    preferred_by_track?: Record<string, string>;
    releases: ModelReleaseEntry[];
  };
  lexicons?: {
    releases: LexiconReleaseEntry[];
  };
  rules?: {
    releases: RuleReleaseEntry[];
  };
  announcements: AnnouncementEntry[];
  feature_flags?: FeatureFlags;
}

export type SignatureFormat = "ed25519" | "openpgp";

export interface SignedCatalogEnvelope {
  sig_format?: SignatureFormat;
  key_id: string;
  signature: string;
  payload: string;
}

export interface HeartbeatPayload {
  client_id: string;
  os: "windows" | "linux" | "macos";
  arch: "x86_64" | "aarch64";
  app_version: string;
  model_id: string;
  channel: "stable" | "beta";
}

export interface DailySummaryRow {
  day: string;
  dau: number;
  wau: number;
  mau: number;
  new_clients: number;
  by_os: Record<string, number>;
  by_app: Record<string, number>;
  by_model: Record<string, number>;
  retention: {
    d1_pct: number | null;
    d7_pct: number | null;
    d30_pct: number | null;
  };
  computed_at: string;
}

/** 最小 D1 兼容接口，同时适配线上 Cloudflare D1 与本地 Vitest 内存 SQLite。 */
export interface D1PreparedLike {
  bind(...values: unknown[]): D1PreparedLike;
  first<T = Record<string, unknown>>(colName?: string): Promise<T | null>;
  all<T = Record<string, unknown>>(): Promise<{ results: T[] }>;
  run(): Promise<{ success: boolean }>;
}

export interface D1DatabaseLike {
  prepare(query: string): D1PreparedLike;
  batch<T = unknown>(statements: D1PreparedLike[]): Promise<T[]>;
}

export interface Env {
  DB: D1DatabaseLike;
  ADMIN_API_TOKEN?: string;
  TRUSTED_PUBLIC_KEYS_JSON?: string;
  TRUSTED_PGP_FINGERPRINTS_JSON?: string;
  CATALOG_CACHE_MAX_AGE?: string;
}
