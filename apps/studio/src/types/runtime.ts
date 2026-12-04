/** 与 otoha-runtime IPC 严格对齐的 TypeScript 数据结构定义。 */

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

export interface FuzzyPinyinConfig {
  enabled: boolean;
  z_zh: boolean;
  c_ch: boolean;
  s_sh: boolean;
  n_l: boolean;
  r_l: boolean;
  f_h: boolean;
  an_ang: boolean;
  en_eng: boolean;
  in_ing: boolean;
  ian_iang: boolean;
  uan_uang: boolean;
}

export interface ToolsConfig {
  datetime: boolean;
  uuid: boolean;
  calculator: boolean;
  unicode: boolean;
  emoji: boolean;
}

export interface RuntimeConfig {
  enabled: boolean;
  active_model_id: string;
  input_scheme: string;
  fuzzy_pinyin: FuzzyPinyinConfig;
  beam_width: number;
  beam_prune_gap: number;
  beam_prune_gap_auto?: boolean;
  max_segmentation_paths: number;
  second_sentence_margin: number;
  second_sentence_margin_auto?: boolean;
  effective_beam_width?: number;
  model_recommended_beam_width?: number;
  effective_beam_prune_gap?: number;
  effective_second_sentence_margin?: number;
  max_word_candidates: number;
  partial_completion_enabled: boolean;
  abbr_pinyin_enabled: boolean;
  sentence_cycle_key: "tab" | "grave" | "off";
  sentence_cycle_diff_badge: boolean;
  sentence_cycle_hint_margin: number;
  sentence_cycle_hint_delay_ms: number;
  traditional_chinese: boolean;
  punct_auto_commit: boolean;
  punct_auto_commit_keys: string[];
  smart_number_punct: boolean;
  comma_period_paging: boolean;
  select_char_brackets: boolean;
  candidate_nav_mode: "horizontal" | "vertical";
  candidate_page_size: number;
  inline_preedit: boolean;
  candidate_underline: boolean;
  tools_enabled: ToolsConfig;
  stats_enabled: boolean;
  /** 是否启用本地用户输入习惯学习（仅存本机私有库，绝不联网）。 */
  learning_enabled: boolean;
  /** 全局隐私模式（严格无痕 ZDR）：不读不写学习库、禁写统计、清空并绕过跨会话缓存。 */
  privacy_mode: boolean;
  /** 是否按应用自动记忆初始中英文模式（零明文纯数值倾向，隐私模式下自动暂停读写）。 */
  auto_app_mode_enabled: boolean;
  /** 按应用手动固定的初始中英文模式（app_id -> "zh" | "en"）。 */
  app_mode_overrides: Record<string, "zh" | "en">;
  excluded_apps: string[];
  /** 仅排除本地打字统计的应用列表（照常使用中文输入）。 */
  stats_excluded_apps: string[];
  scheme_uses_semicolon: boolean;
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
  enabled: boolean;
  input_scheme: string;
  scheme_uses_semicolon: boolean;
  traditional_chinese: boolean;
  config_version: number;
  stats_enabled: boolean;
  learning_enabled?: boolean;
  privacy_mode?: boolean;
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

export interface KeyCapMeta {
  key: string;
  initial: string;
  finals: string[];
}

export interface SchemeMeta {
  id: string;
  name: string;
  kind: "full_pinyin" | "double_pinyin";
  description: string;
  uses_semicolon: boolean;
  zero_initial_hint: string;
  keymap: KeyCapMeta[];
}

export interface DoublePinyinDef {
  id: string;
  name: string;
  description: string;
  zero_initial_mode: "flypy_zrm" | "o_or_self_prefix" | "fixed_o";
  sh_key: string;
  ch_key: string;
  zh_key: string;
  /** 韵母文本（如 `"iu"`、`"iang"`、`"v"`）到按键字符数组的映射，与后端 `BTreeMap<String, Vec<char>>` 一致。 */
  finals: Record<string, string[]>;
}

export interface UserPhrase {
  id: string;
  code: string;
  text: string;
  weight: number;
  scheme_filter: string;
  enabled: boolean;
}

export interface LearnedEntry {
  pinyin_key: string;
  word: string;
  abbr_key: string;
  explicit_count: number;
  default_count: number;
  required_count: number;
  reject_count: number;
  consecutive_rejects: number;
  stage: "active" | "observing" | string;
  origin: "oov_segment" | "oov_correct" | "oov_pair" | "rare_lex" | string;
  created_at: number;
  updated_at: number;
}

export interface AppModeEntry {
  app: string;
  zh_score: number;
  en_score: number;
  en_ratio: number;
  learned_mode: "en" | "zh" | "neutral" | string;
  override_mode?: "en" | "zh" | null;
  effective_mode: "en" | "zh" | string;
  updated_at: number;
}

export interface LearningStatus {
  learning_enabled: boolean;
  privacy_mode: boolean;
  db_exists: boolean;
  db_bytes: number;
  phrase_count: number;
  active_count: number;
  observing_count: number;
  bigram_count: number;
  tombstone_count: number;
  db_path: string;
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
