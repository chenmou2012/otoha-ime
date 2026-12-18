/**
 * 发布目录与官方模型清单强类型定义。
 * 数据来源：同目录下由 scripts/sync-catalog.mjs 同步生成的 releases.json。
 * 许可证：GPL-3.0-or-later
 */

import rawReleases from "./releases.json";

export interface MirrorLink {
  name: string;
  url: string;
  priority: number;
  region: string;
}

export interface PgpKeyEntry {
  role: string;
  fingerprint: string;
  label: string;
}

export interface ModelMetrics {
  ob_challenge_p1?: number | null;
  ob_natural_p1?: number | null;
  pd_p1?: number | null;
  tp_p1?: number | null;
  p50_ms?: number | null;
}

export interface ModelRelease {
  model_id: string;
  display_name: string;
  version: string;
  track: "flagship" | "lite" | string;
  preferred: boolean;
  recommended_for_track: boolean;
  deprecated?: boolean;
  superseded_by?: string | null;
  published_at: string;
  min_runtime_version: string;
  required_capabilities: string[];
  license: string;
  summary: string;
  metrics?: ModelMetrics | null;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorLink[];
}

export interface WindowsInstallerRelease {
  filename: string;
  size_bytes: number;
  sha256: string;
  sha256_url: string;
  mirrors: MirrorLink[];
}

export interface ReleasesManifest {
  catalog_seq: number;
  published_at: string;
  update_api_base: string;
  r2_mirror_base: string;
  pgp_keys: PgpKeyEntry[];
  app: {
    version: string;
    channel: string;
    published_at: string;
    notes: string;
    release_page_url: string;
    linux_aur_cmd: string;
    windows: WindowsInstallerRelease | null;
  };
  models: ModelRelease[];
}

export const releases = rawReleases as ReleasesManifest;

/** 按 MiB 格式化文件字节数（保留两位小数）。 */
export function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

/** 将 40 位 OpenPGP 指纹按每 4 位分组，提升核对可读性。 */
export function formatFingerprint(fpr: string): string {
  return fpr
    .replace(/\s+/g, "")
    .toUpperCase()
    .replace(/(.{4})/g, "$1 ")
    .trim();
}

/** 获取官方默认首选模型。 */
export function getPreferredModel(): ModelRelease {
  return releases.models.find((m) => m.preferred) ?? releases.models[0];
}
