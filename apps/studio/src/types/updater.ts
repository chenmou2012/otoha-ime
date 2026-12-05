/** 与 crates/otoha-ctl/src/updater/types.rs 严格对齐的更新、多版本目录与遥测类型定义。 */

export interface MirrorUrl {
  name: string;
  url: string;
  priority?: number | null;
  region?: string | null;
}

export interface BinaryAsset {
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface AppReleaseEntry {
  version: string;
  channel: "stable" | "beta" | string;
  preferred: boolean;
  published_at: string;
  min_upgrade_from?: string | null;
  yanked: boolean;
  security_fix: boolean;
  notes_md: string;
  release_page_url?: string | null;
  linux_hint?: string | null;
  assets: Record<string, BinaryAsset>;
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
  track: "flagship" | "lite" | "beta" | string;
  preferred: boolean;
  recommended_for_track: boolean;
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  required_capabilities: string[];
  deprecated: boolean;
  superseded_by?: string | null;
  license: string;
  summary: string;
  notes_md: string;
  metrics?: ModelMetrics | null;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface LexiconReleaseEntry {
  lexicon_id: string;
  display_name: string;
  version: string;
  role: "base" | "domain" | "patch" | "mapping" | string;
  domain_tags: string[];
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  required_capabilities: string[];
  deprecated: boolean;
  superseded_by?: string | null;
  license: string;
  summary: string;
  notes_md: string;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface RuleReleaseEntry {
  rule_id: string;
  display_name: string;
  version: string;
  rhai_api_version: number;
  permissions: string[];
  published_at: string;
  min_runtime_version: string;
  max_runtime_version?: string | null;
  required_capabilities: string[];
  deprecated: boolean;
  superseded_by?: string | null;
  license: string;
  summary: string;
  notes_md: string;
  filename: string;
  size_bytes: number;
  sha256: string;
  mirrors: MirrorUrl[];
}

export interface AnnouncementEntry {
  id: string;
  level: "info" | "warning" | "critical" | string;
  title: string;
  body: string;
  action_label?: string | null;
  action_url?: string | null;
  target_os?: string[] | null;
  min_app_version?: string | null;
  max_app_version?: string | null;
  starts_at: string;
  expires_at?: string | null;
  dismissible: boolean;
}

export interface ShortLexiconOnlyFlag {
  enabled: boolean;
  max_chars?: number;
}

export interface CatalogFeatureFlags {
  short_lexicon_only?: ShortLexiconOnlyFlag | null;
}

export interface CatalogPayload {
  schema_version: number;
  catalog_seq: number;
  published_at: string;
  apps: {
    preferred_version: string;
    preferred_by_channel: Record<string, string>;
    releases: AppReleaseEntry[];
  };
  models: {
    preferred_model_id: string;
    preferred_by_track: Record<string, string>;
    releases: ModelReleaseEntry[];
  };
  lexicons?: {
    releases: LexiconReleaseEntry[];
  };
  rules?: {
    releases: RuleReleaseEntry[];
  };
  announcements: AnnouncementEntry[];
  feature_flags?: CatalogFeatureFlags;
}

export interface HeartbeatPayload {
  client_id: string;
  os: string;
  arch: string;
  app_version: string;
  model_id: string;
  channel: string;
}

export interface StagedAppUpdate {
  version: string;
  filename: string;
  path: string;
  sha256: string;
  size_bytes: number;
  staged_at: string;
}

export interface UpdateProgressEvent {
  kind: "app" | "model" | "lexicon" | "rule" | string;
  target_id: string;
  stage: "downloading" | "verifying" | "importing" | "done" | "error" | string;
  mirror_name: string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  message: string;
}

export interface UpdaterSettingsView {
  consent_decided: boolean;
  update_check_enabled: boolean;
  telemetry_enabled: boolean;
  client_id: string | null;
  last_telemetry_utc_day: string | null;
  auto_update_model: boolean;
  auto_update_packs: boolean;
  model_update_scope: "preferred" | "current_track" | string;
  auto_download_app_update: boolean;
  channel: "stable" | "beta" | string;
  pinned_model_id: string | null;
  previous_model_id: string | null;
  last_auto_updated_model_id: string | null;
  custom_endpoint: string | null;
}

export interface ConsentSubmission {
  update_check_enabled: boolean;
  telemetry_enabled: boolean;
  auto_update_model?: boolean;
}

export interface UpdaterSettingsPatch {
  update_check_enabled?: boolean;
  telemetry_enabled?: boolean;
  auto_update_model?: boolean;
  auto_update_packs?: boolean;
  model_update_scope?: "preferred" | "current_track";
  auto_download_app_update?: boolean;
  channel?: "stable" | "beta";
  custom_endpoint?: string;
}

export interface UpdaterStateSnapshot {
  app_version: string;
  os: "windows" | "linux" | "macos" | string;
  arch: string;
  can_auto_update_app: boolean;
  can_uninstall_from_studio: boolean;
  endpoint_configured: boolean;
  effective_endpoint: string;
  checking: boolean;
  busy_task: string | null;
  last_checked_at: string | null;
  last_error: string | null;
  verified_sig_format: string | null;
  verified_key_id: string | null;
  verified_catalog_seq: number;
  settings: UpdaterSettingsView;
  app_update_available: boolean;
  preferred_app_release: AppReleaseEntry | null;
  staged_app_update: StagedAppUpdate | null;
  catalog: CatalogPayload | null;
  active_announcements: AnnouncementEntry[];
  all_matching_announcements: AnnouncementEntry[];
}
