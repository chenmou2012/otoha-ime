/** 与 otoha-runtime IPC 严格对齐的 TypeScript 数据结构定义。
 *
 * 跨端协议核心结构由 `crates/otoha-protocol` 经 `ts-rs` 单一事实源导出至 `./generated`，
 * 本文件直接重导出并补充 Studio 视图与聚合快照所需的只读响应类型。
 */

export {
  TRACE_CONSENT_MANIFEST_VERSION,
  type AppModeEntry,
  type BracePunctMode,
  type ConfigPatch,
  type DoublePinyinDef,
  type FuzzyPinyinConfig,
  type KeyCapMeta,
  type LearnedEntry,
  type LearningStatus,
  type RuntimeConfig,
  type SchemeMeta,
  type ToolsConfig,
  type TraceCaptureConfig,
  type TraceCaptureConfigPatch,
  type TraceKeyInfo,
  type TraceStatus,
  type UpdaterConfig,
  type UpdaterConfigPatch,
  type UserPhrase,
  type ZeroInitialMode,
} from "./generated";

import type { ConfigPatch, LearningStatus } from "./generated";

/** 配置增量补丁别名（与后端 `ConfigPatch` 严格一致）。 */
export type RuntimeConfigPatch = ConfigPatch;

export interface LexiconInfo {
  loaded: boolean;
  path: string;
  size_bytes: number;
  sha256_prefix: string;
  syllables: number;
  single_chars: number;
  phrases_2_4: number;
  s2t_entries: number;
  emoji_entries: number;
}

export interface StatusPayload {
  runtime_version?: string;
  model_ready: boolean;
  lexicon_ready?: boolean;
  lexicon?: LexiconInfo | null;
  model_id: string;
  display_name?: string;
  spec_version?: string;
  min_runtime_version?: string;
  model_version: string;
  vocabulary_version: string;
  format_version: number;
  step: number;
  inference_backend?: "native" | "ort" | string;
  enabled: boolean;
  input_scheme: string;
  scheme_uses_semicolon: boolean;
  traditional_chinese: boolean;
  config_version: number;
  stats_enabled: boolean;
  learning_enabled?: boolean;
  privacy_mode?: boolean;
  trace_capture_active?: boolean;
  auto_app_mode_enabled?: boolean;
  learning?: LearningStatus | null;
  partial_completion_enabled: boolean;
  abbr_pinyin_enabled: boolean;
  sentence_cycle_key: "tab" | "grave" | "off";
  sentence_cycle_diff_badge: boolean;
  sentence_cycle_hint_margin: number;
  sentence_cycle_hint_delay_ms: number;
}

export interface ModelInfo {
  id: string;
  path: string;
  spec_version: string;
  display_name: string;
  min_runtime_version: string;
  compatible: boolean;
  incompatibility_reason?: string | null;
  required_capabilities: string[];
  license: string;
  lexicon_sha256_prefix: string;
  format_version: number;
  checkpoint_sha256: string;
  step: number;
  size_bytes: number;
  active: boolean;
  valid: boolean;
  /** 模型来源：user（用户目录）或 bundled（随安装包内置只读）。 */
  source?: "user" | "bundled" | string;
  /** 是否为只读内置模型。 */
  read_only?: boolean;
}

export type StatsRange = "today" | "7d" | "30d" | "all";

export interface StatsOverview {
  commits_total: number;
  chars_total: number;
  syllables_total: number;
  keystrokes_total: number;
  backspaces_total: number;
  aborts_total: number;
  punct_commits_total: number;
  active_seconds: number;
  cpm: number;
  kpm: number;
  peak_cpm: number;
  peak_kpm: number;
  avg_code_length: number;
  backspace_rate_pct: number;
  abort_rate_pct: number;
  punct_commit_rate_pct: number;
  top1_hit_rate_pct: number;
  neural_assist_rate_pct: number;
  avg_margin: number;
  hint_shown_total: number;
  tab_cycles_total: number;
  tab_rescues_total: number;
  tab_rescue_rate_pct: number;
  predict_calls: number;
  cache_hits: number;
  cache_hit_rate_pct: number;
  multipath_calls: number;
  multipath_rate_pct: number;
  avg_latency_ms: number;
  p50_latency_ms: number;
  p90_latency_ms: number;
  p95_latency_ms: number;
  p99_latency_ms: number;
  beam_steps_total: number;
  beam_steps_pruned: number;
  beam_pruned_pct: number;
  active_days: number;
  streak_days: number;
}

export interface SourceBreakdown {
  otoha_top1: number;
  otoha_alt: number;
  otoha_word: number;
  user_phrase: number;
  utility: number;
  rime_fallback: number;
}

export interface DailyPoint {
  day: string;
  chars: number;
  commits: number;
  cpm: number;
  top1_hit_rate_pct: number;
  avg_latency_ms: number;
}

export interface HourlyPoint {
  hour: number;
  chars: number;
  commits: number;
}

export interface ModelStatsRow {
  model_id: string;
  commits: number;
  chars: number;
  top1_hit_rate_pct: number;
  neural_assist_rate_pct: number;
  avg_margin: number;
  p50_latency_ms: number;
  p95_latency_ms: number;
}

export interface SchemeStatsRow {
  scheme: string;
  commits: number;
  chars: number;
  cpm: number;
  kpm: number;
  avg_code_length: number;
  top1_hit_rate_pct: number;
}

export interface StatsReport {
  range: StatsRange;
  overview: StatsOverview;
  sources: SourceBreakdown;
  latency_histogram: number[];
  margin_histogram: number[];
  length_histogram: number[];
  daily: DailyPoint[];
  hourly: HourlyPoint[];
  models: ModelStatsRow[];
  schemes: SchemeStatsRow[];
}

export interface DiagnosticCheck {
  id: string;
  title: string;
  status: "ok" | "warn" | "error";
  detail: string;
  hint: string;
}

export interface DiagnosticsReport {
  ok: boolean;
  runtime_online?: boolean;
  lexicon: LexiconInfo | null;
  checks: DiagnosticCheck[];
}

export interface InstalledLexiconPack {
  lexicon_id: string;
  display_name: string;
  version: string;
  role: "base" | "domain" | "patch" | "mapping" | string;
  description: string;
  author: string;
  license: string;
  min_runtime_version: string;
  recommended_load_mode: "resident" | "paged" | string;
  domain_tags: string[];
  size_bytes: number;
  path: string;
  enabled: boolean;
  order_index: number | null;
  valid: boolean;
  error?: string | null;
}

export interface OrpSettingDef {
  key: string;
  type: "bool" | "int" | "float" | "string" | "enum" | string;
  default: unknown;
  min?: number | null;
  max?: number | null;
  options: string[];
  label: string;
  description: string;
}

export interface InstalledRuleScriptHealth {
  script_id: string;
  enabled: boolean;
  tripped: boolean;
  trip_reason?: string | null;
}

export interface InstalledRulePack {
  rule_id: string;
  display_name: string;
  version: string;
  description: string;
  author: string;
  license: string;
  min_runtime_version: string;
  rhai_api_version: number;
  permissions: string[];
  settings: OrpSettingDef[];
  effective_settings: Record<string, unknown>;
  script_count: number;
  size_bytes: number;
  path: string;
  enabled: boolean;
  order_index: number | null;
  valid: boolean;
  error?: string | null;
  health: InstalledRuleScriptHealth[];
}
