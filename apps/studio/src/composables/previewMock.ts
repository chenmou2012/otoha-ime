/**
 * 浏览器本地预览专用有状态 Mock 层（仅当 `VITE_STUDIO_PREVIEW_MOCK === "1"` 且非 Tauri 宿主时启用）。
 * 正式 Tauri 构建不设置该环境变量，Vite 编译期静态消除本模块，零字节进入生产包。
 */

import type { StudioSnapshotPayload } from "./useApi";
import type {
  AppModeEntry,
  DiagnosticsReport,
  DoublePinyinDef,
  InstalledLexiconPack,
  InstalledRulePack,
  InstalledSaePatch,
  KeyCapMeta,
  LearnedEntry,
  LearningStatus,
  LexiconInfo,
  ModelInfo,
  RuntimeConfig,
  RuntimeConfigPatch,
  SchemeMeta,
  StatsRange,
  StatsReport,
  StatusPayload,
  TraceStatus,
  UserPhrase,
} from "../types/runtime";
import type { ServiceStatusSnapshot } from "../types/dashboard";
import type {
  AnnouncementEntry,
  CatalogPayload,
  ConsentSubmission,
  HeartbeatPayload,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "../types/updater";

const PREVIEW_VERSION = "0.5.0-rc.2";

const FLYPY_KEYMAP: KeyCapMeta[] = [
  { key: "q", initial: "q", finals: ["iu"] },
  { key: "w", initial: "w", finals: ["ei"] },
  { key: "e", initial: "", finals: ["e"] },
  { key: "r", initial: "r", finals: ["uan"] },
  { key: "t", initial: "t", finals: ["ue", "ve"] },
  { key: "y", initial: "y", finals: ["un"] },
  { key: "u", initial: "sh", finals: ["u"] },
  { key: "i", initial: "ch", finals: ["i"] },
  { key: "o", initial: "", finals: ["o", "uo"] },
  { key: "p", initial: "p", finals: ["ie"] },
  { key: "a", initial: "", finals: ["a"] },
  { key: "s", initial: "s", finals: ["iong", "ong"] },
  { key: "d", initial: "d", finals: ["ai"] },
  { key: "f", initial: "f", finals: ["en"] },
  { key: "g", initial: "g", finals: ["eng"] },
  { key: "h", initial: "h", finals: ["ang"] },
  { key: "j", initial: "j", finals: ["an"] },
  { key: "k", initial: "k", finals: ["ing", "uai"] },
  { key: "l", initial: "l", finals: ["iang", "uang"] },
  { key: "z", initial: "z", finals: ["ou"] },
  { key: "x", initial: "x", finals: ["ia", "ua"] },
  { key: "c", initial: "c", finals: ["ao"] },
  { key: "v", initial: "zh", finals: ["ui", "v"] },
  { key: "b", initial: "b", finals: ["in"] },
  { key: "n", initial: "n", finals: ["iao"] },
  { key: "m", initial: "m", finals: ["ian"] },
];

const MSPY_KEYMAP: KeyCapMeta[] = [
  ...FLYPY_KEYMAP.filter((k) => k.key !== "k" && k.key !== "l"),
  { key: "k", initial: "k", finals: ["ao"] },
  { key: "l", initial: "l", finals: ["ai"] },
  { key: ";", initial: "", finals: ["ing"] },
];

const mockLexiconInfo: LexiconInfo = {
  loaded: true,
  path: "/home/demo/.local/share/otoha/models/otoha-v2-flash-1217-w4dec-i8.omp#lexicon",
  size_bytes: 7_842_304,
  sha256_prefix: "a4f8c19e",
  syllables: 416,
  single_chars: 14_820,
  phrases_2_4: 342_510,
  s2t_entries: 4_812,
  emoji_entries: 1_940,
};

let configVersion = 12;

const mockConfig: RuntimeConfig = {
  enabled: true,
  active_model_id: "otoha-v2-flash-1217-w4dec-i8",
  input_scheme: "flypy",
  double_pinyin_preedit_mode: "expanded",
  beam_width: 0,
  beam_prune_gap: 5.5,
  beam_prune_gap_auto: true,
  max_segmentation_paths: 4,
  second_sentence_margin: 1.8,
  second_sentence_margin_auto: true,
  decoding_defaults_migrated: true,
  effective_beam_width: 4,
  model_recommended_beam_width: 4,
  effective_beam_prune_gap: 5.5,
  effective_second_sentence_margin: 1.8,
  max_word_candidates: 7,
  partial_completion_enabled: true,
  abbr_pinyin_enabled: true,
  sentence_cycle_key: "tab",
  sentence_cycle_diff_badge: true,
  sentence_cycle_hint_margin: 1.4,
  sentence_cycle_hint_delay_ms: 120,
  traditional_chinese: false,
  punct_auto_commit: true,
  punct_auto_commit_keys: [",", ".", "?", "!", ";", ":"],
  smart_number_punct: true,
  comma_period_paging: false,
  select_char_brackets: true,
  brace_punct_mode: "corner",
  candidate_nav_mode: "horizontal",
  candidate_page_size: 7,
  inline_preedit: true,
  candidate_underline: true,
  tools_enabled: {
    datetime: true,
    uuid: true,
    calculator: true,
    unicode: true,
    emoji: true,
    lunar: true,
    converter: true,
    random: false,
    symbols: true,
  },
  stats_enabled: true,
  learning_enabled: true,
  context_disambiguation_enabled: true,
  privacy_mode: false,
  auto_app_mode_enabled: true,
  app_mode_overrides: {
    "Alacritty": "en",
    "code": "en",
    "wechat": "zh",
  },
  excluded_apps: ["keepassxc", "bitwarden"],
  stats_excluded_apps: ["obsidian-vault"],
  scheme_uses_semicolon: false,
  trace_capture_active: false,
  trace_capture: {
    enabled: false,
    recipient_public_key: "",
    recipient_fingerprint: "",
    recipient_uid: "",
    recipient_key_alg: "",
    consented_at: null,
    consent_manifest_version: 1,
    max_disk_mib: 200,
    record_intermediate_composes: false,
    blocked_keywords: ["password", "sk-"],
  },
  enabled_lexicon_packs: ["olp-base-modern", "olp-domain-dev-tech", "olp-domain-acg"],
  enabled_rule_packs: ["orp-code-identifiers", "orp-smart-spacing"],
  rule_pack_settings: {
    "orp-code-identifiers": {
      boost_camel_case: true,
      max_candidates: 3,
    },
    "orp-smart-spacing": {
      cjk_latin_space: false,
    },
  },
  active_sae_patches: {
    "otoha-v2-flash-1217-w4dec-i8": "sae-dev-precision-v1",
  },
  updater: {
    consent_decided: true,
    update_check_enabled: true,
    telemetry_enabled: false,
    auto_update_model: true,
    auto_update_packs: true,
    model_update_scope: "current_track",
    auto_download_app_update: false,
    channel: "beta",
    pinned_model_id: null,
    custom_endpoint: null,
  },
};

const mockModels: ModelInfo[] = [
  {
    id: "otoha-v2-flash-1217-w4dec-i8",
    path: "/home/demo/.local/share/otoha/models/otoha-v2-flash-1217-w4dec-i8.omp",
    spec_version: "2.0",
    display_name: "Otoha V2 Flash 1217 (W4Dec+I8)",
    min_runtime_version: "0.5.0-rc.1",
    compatible: true,
    incompatibility_reason: null,
    required_capabilities: ["omp_v2", "ctx_kv", "w4dec", "sae_patch"],
    license: "Apache-2.0",
    lexicon_sha256_prefix: "a4f8c19e",
    format_version: 2,
    checkpoint_sha256: "8f3c92b1e4d07a52a81c4f09d6e231ab9c77f012e4b3c8d1",
    step: 80_000,
    size_bytes: 54_812_672,
    active: true,
    valid: true,
    source: "user",
    read_only: false,
  },
  {
    id: "otoha-v2-pro-1215-w4dec-i8",
    path: "/home/demo/.local/share/otoha/models/otoha-v2-pro-1215-w4dec-i8.omp",
    spec_version: "2.0",
    display_name: "Otoha V2 Pro 1215 (W4Dec+I8)",
    min_runtime_version: "0.5.0-rc.1",
    compatible: true,
    incompatibility_reason: null,
    required_capabilities: ["omp_v2", "ctx_kv", "w4dec", "sae_patch"],
    license: "Apache-2.0",
    lexicon_sha256_prefix: "a4f8c19e",
    format_version: 2,
    checkpoint_sha256: "2d7e41a0c98b11fe72a4b009c8d55e12a0f981bc7e4120ad",
    step: 145_000,
    size_bytes: 121_480_192,
    active: false,
    valid: true,
    source: "user",
    read_only: false,
  },
];

let mockSaePatches: InstalledSaePatch[] = [
  {
    patch_id: "sae-dev-precision-v1",
    model_id: "otoha-v2-flash-1217-w4dec-i8",
    patch_name: "编程术语与技术文档消歧增强（JumpReLU）",
    checkpoint_sha256: "8f3c92b1e4d07a52a81c4f09d6e231ab9c77f012e4b3c8d1",
    source: "external",
    active: true,
    sites: ["dec_l3_resid", "dec_l4_resid", "ctx_l2_resid"],
    total_features: 18,
    size_bytes: 98_304,
    edits_json: JSON.stringify([
      { site: "dec_l3_resid", feature: 412, scale: 1.45, note: "技术名词同音消歧" },
      { site: "dec_l4_resid", feature: 1089, scale: 1.3, note: "中英混输连贯性" },
    ]),
    imported_at: "2026-12-18T06:20:00Z",
  },
  {
    patch_id: "sae-colloquial-chat",
    model_id: "otoha-v2-flash-1217-w4dec-i8",
    patch_name: "日常聊天口语与网络热词偏好",
    checkpoint_sha256: "8f3c92b1e4d07a52a81c4f09d6e231ab9c77f012e4b3c8d1",
    source: "external",
    active: false,
    sites: ["dec_l3_resid", "dec_l4_resid"],
    total_features: 12,
    size_bytes: 67_584,
    edits_json: null,
    imported_at: "2026-12-17T19:45:00Z",
  },
];

let mockLexiconPacks: InstalledLexiconPack[] = [
  {
    lexicon_id: "olp-base-modern",
    display_name: "现代汉语基础增强底包",
    version: "1.2.0",
    role: "base",
    description: "覆盖高频口语、新闻书面语、现代科技与日常短语，补全全拼加权词图频率。",
    author: "Otoha Official",
    license: "CC-BY-SA-4.0",
    min_runtime_version: "0.5.0-rc.1",
    recommended_load_mode: "resident",
    domain_tags: ["通用", "口语", "现代汉语"],
    size_bytes: 9_642_000,
    path: "/home/demo/.local/share/otoha/lexicons/olp-base-modern.olp",
    enabled: true,
    order_index: 0,
    valid: true,
    error: null,
  },
  {
    lexicon_id: "olp-domain-dev-tech",
    display_name: "计算机与软件工程专业词库",
    version: "1.1.0",
    role: "domain",
    description: "涵盖系统编程、机器学习、前端工程与常见开源项目译名。",
    author: "Otoha Official",
    license: "Apache-2.0",
    min_runtime_version: "0.5.0-rc.1",
    recommended_load_mode: "resident",
    domain_tags: ["编程", "AI", "Linux"],
    size_bytes: 2_318_400,
    path: "/home/demo/.local/share/otoha/lexicons/olp-domain-dev-tech.olp",
    enabled: true,
    order_index: 1,
    valid: true,
    error: null,
  },
  {
    lexicon_id: "olp-domain-acg",
    display_name: "二次元与游戏常用词库",
    version: "1.0.3",
    role: "domain",
    description: "收录动漫作品、声优、常见游戏术语及社区高频表达。",
    author: "Otoha Community",
    license: "CC-BY-4.0",
    min_runtime_version: "0.5.0-rc.1",
    recommended_load_mode: "paged",
    domain_tags: ["ACG", "游戏"],
    size_bytes: 3_124_000,
    path: "/home/demo/.local/share/otoha/lexicons/olp-domain-acg.olp",
    enabled: true,
    order_index: 2,
    valid: true,
    error: null,
  },
];

let mockRulePacks: InstalledRulePack[] = [
  {
    rule_id: "orp-code-identifiers",
    display_name: "代码标识符与驼峰候选助手",
    version: "1.0.0",
    description: "在编辑器场景下对常见技术缩写、驼峰命名与下划线词组提供候选提权。",
    author: "Otoha Official",
    license: "Apache-2.0",
    min_runtime_version: "0.5.0-rc.1",
    rhai_api_version: 1,
    permissions: ["candidate_rank", "context_read"],
    settings: [
      {
        key: "boost_camel_case",
        type: "bool",
        default: true,
        options: [],
        label: "提权驼峰标识符",
        description: "检测到混合大小写技术词时提升至前三位候选",
      },
      {
        key: "max_candidates",
        type: "int",
        default: 3,
        min: 1,
        max: 5,
        options: [],
        label: "最大注入候选数",
        description: "单次候选列表最多插入的规则候选条数",
      },
    ],
    effective_settings: { boost_camel_case: true, max_candidates: 3 },
    script_count: 2,
    size_bytes: 42_100,
    path: "/home/demo/.local/share/otoha/rules/orp-code-identifiers.orp",
    enabled: true,
    order_index: 0,
    valid: true,
    error: null,
    health: [
      { script_id: "camel_boost.rhai", enabled: true, tripped: false, trip_reason: null },
      { script_id: "tech_alias.rhai", enabled: true, tripped: false, trip_reason: null },
    ],
  },
  {
    rule_id: "orp-smart-spacing",
    display_name: "中英文排版与符号微调",
    version: "1.0.1",
    description: "可选在中英文边界自动补空格，并统一书名号与直角引号输出习惯。",
    author: "Otoha Official",
    license: "Apache-2.0",
    min_runtime_version: "0.5.0-rc.1",
    rhai_api_version: 1,
    permissions: ["commit_transform"],
    settings: [
      {
        key: "cjk_latin_space",
        type: "bool",
        default: false,
        options: [],
        label: "中英文之间自动加空格",
        description: "上屏文本在中文字与 ASCII 字母/数字相邻时自动插入半角空格",
      },
    ],
    effective_settings: { cjk_latin_space: false },
    script_count: 1,
    size_bytes: 18_432,
    path: "/home/demo/.local/share/otoha/rules/orp-smart-spacing.orp",
    enabled: true,
    order_index: 1,
    valid: true,
    error: null,
    health: [
      { script_id: "spacing.rhai", enabled: true, tripped: false, trip_reason: null },
    ],
  },
];

const mockSchemes: SchemeMeta[] = [
  {
    id: "full_pinyin",
    name: "全拼（加权词图）",
    kind: "full_pinyin",
    description: "标准全拼输入，支持简码、简全混拼与加权词图 Viterbi Top-K 切分",
    uses_semicolon: false,
    zero_initial_hint: "标准全拼，无需零声母规则",
    keymap: [],
  },
  {
    id: "flypy",
    name: "小鹤双拼",
    kind: "double_pinyin",
    description: "紧凑均衡、重码率低的流行双拼方案，无需占用分号键",
    uses_semicolon: false,
    zero_initial_hint: "单字母韵母双写（aa/ee/oo），双字母原样，三字母首字+韵母键",
    keymap: FLYPY_KEYMAP,
  },
  {
    id: "zrm",
    name: "自然码双拼",
    kind: "double_pinyin",
    description: "经典自然码布局，左右手交替顺滑，与小鹤双拼相近",
    uses_semicolon: false,
    zero_initial_hint: "单字母双写，双字母原样，三字母首字+韵母键",
    keymap: FLYPY_KEYMAP,
  },
  {
    id: "mspy",
    name: "微软双拼",
    kind: "double_pinyin",
    description: "Windows 原生微软双拼布局，分号键 `;` 映射韵母 ing",
    uses_semicolon: true,
    zero_initial_hint: "零声母统一以 O 作为引导键（如 oa / oang）",
    keymap: MSPY_KEYMAP,
  },
  {
    id: "sogou",
    name: "搜狗双拼",
    kind: "double_pinyin",
    description: "兼容搜狗输入法默认双拼键位，分号键映射 ing",
    uses_semicolon: true,
    zero_initial_hint: "零声母统一以 O 作为引导键",
    keymap: MSPY_KEYMAP,
  },
  {
    id: "abc",
    name: "智能 ABC 双拼",
    kind: "double_pinyin",
    description: "传统智能 ABC 双拼布局，零声母采用 O 引导",
    uses_semicolon: false,
    zero_initial_hint: "零声母统一以 O 作为引导键",
    keymap: FLYPY_KEYMAP,
  },
  {
    id: "ziguang",
    name: "紫光双拼",
    kind: "double_pinyin",
    description: "紫光华宇双拼键位，分号键映射韵母",
    uses_semicolon: true,
    zero_initial_hint: "零声母以 O 引导",
    keymap: MSPY_KEYMAP,
  },
  {
    id: "jiajia",
    name: "拼音加加双拼",
    kind: "double_pinyin",
    description: "拼音加加双拼键位，兼顾自然码习惯",
    uses_semicolon: false,
    zero_initial_hint: "单字母双写，双字母原样",
    keymap: FLYPY_KEYMAP,
  },
  {
    id: "custom",
    name: "自定义双拼",
    kind: "double_pinyin",
    description: "按个人手指习惯自由编排声母与韵母键位",
    uses_semicolon: false,
    zero_initial_hint: "随自定义定义生效",
    keymap: FLYPY_KEYMAP,
  },
];

let mockCustomKeymap: DoublePinyinDef = {
  id: "custom",
  name: "我的自定义双拼",
  description: "基于小鹤双拼微调的个人方案",
  zero_initial_mode: "flypy_zrm",
  sh_key: "u",
  ch_key: "i",
  zh_key: "v",
  finals: {
    iu: ["q"],
    ei: ["w"],
    uan: ["r"],
    ue: ["t"],
    ve: ["t"],
    un: ["y"],
    uo: ["o"],
    ie: ["p"],
    ong: ["s"],
    iong: ["s"],
    ai: ["d"],
    en: ["f"],
    eng: ["g"],
    ang: ["h"],
    an: ["j"],
    ing: ["k"],
    uai: ["k"],
    iang: ["l"],
    uang: ["l"],
    ou: ["z"],
    ia: ["x"],
    ua: ["x"],
    ao: ["c"],
    ui: ["v"],
    in: ["b"],
    iao: ["n"],
    ian: ["m"],
  },
};

let mockPhrases: UserPhrase[] = [
  { id: "p1", code: "otoha", text: "Otoha 音羽输入法", weight: 200, scheme_filter: "all", enabled: true },
  { id: "p2", code: "mail", text: "dev@madoromi.dev", weight: 150, scheme_filter: "all", enabled: true },
  { id: "p3", code: "shrug", text: "¯\\_(ツ)_/¯", weight: 120, scheme_filter: "all", enabled: true },
  { id: "p4", code: "dt", text: "$datetime", weight: 100, scheme_filter: "all", enabled: true },
  { id: "p5", code: "sae", text: "稀疏自编码器（SAE）", weight: 100, scheme_filter: "flypy", enabled: false },
];

let mockLearnedEntries: LearnedEntry[] = [
  {
    pinyin_key: "yin'yu",
    word: "音羽",
    abbr_key: "yy",
    explicit_count: 14,
    default_count: 42,
    required_count: 2,
    reject_count: 0,
    consecutive_rejects: 0,
    stage: "active",
    origin: "explicit",
    created_at: 1796900000,
    updated_at: 1797570000,
  },
  {
    pinyin_key: "tui'li'yin'qing",
    word: "推理引擎",
    abbr_key: "tlyq",
    explicit_count: 6,
    default_count: 19,
    required_count: 2,
    reject_count: 0,
    consecutive_rejects: 0,
    stage: "active",
    origin: "explicit",
    created_at: 1797100000,
    updated_at: 1797550000,
  },
  {
    pinyin_key: "te'zheng'bu'ding",
    word: "特征补丁",
    abbr_key: "tzbd",
    explicit_count: 4,
    default_count: 7,
    required_count: 2,
    reject_count: 1,
    consecutive_rejects: 0,
    stage: "active",
    origin: "explicit",
    created_at: 1797300000,
    updated_at: 1797540000,
  },
  {
    pinyin_key: "dong'xiao'ti'xi",
    word: "动效体系",
    abbr_key: "dxtx",
    explicit_count: 1,
    default_count: 0,
    required_count: 2,
    reject_count: 0,
    consecutive_rejects: 0,
    stage: "observing",
    origin: "explicit",
    created_at: 1797568000,
    updated_at: 1797568000,
  },
];

let mockAppModes: AppModeEntry[] = [
  {
    app: "Alacritty",
    zh_score: 4.2,
    en_score: 91.8,
    en_ratio: 0.956,
    learned_mode: "en",
    override_mode: "en",
    effective_mode: "en",
    updated_at: 1797571000,
  },
  {
    app: "code",
    zh_score: 28.5,
    en_score: 112.0,
    en_ratio: 0.797,
    learned_mode: "en",
    override_mode: "en",
    effective_mode: "en",
    updated_at: 1797570500,
  },
  {
    app: "wechat",
    zh_score: 184.0,
    en_score: 12.4,
    en_ratio: 0.063,
    learned_mode: "zh",
    override_mode: "zh",
    effective_mode: "zh",
    updated_at: 1797569000,
  },
  {
    app: "firefox",
    zh_score: 64.0,
    en_score: 36.0,
    en_ratio: 0.36,
    learned_mode: "zh",
    override_mode: undefined,
    effective_mode: "zh",
    updated_at: 1797565000,
  },
];

let mockAnnouncements: AnnouncementEntry[] = [
  {
    id: "ann-v050-rc1-sae",
    level: "info",
    title: "Otoha v0.5.0-rc.1 已发布：支持 OMP v2.0、OLP/ORP 扩展包与 SAE 特征补丁",
    body: "Flash 1217（W4Dec+I8）已设为默认推荐模型，并同步开放稀疏 JumpReLU 特征补丁接口，可在「推理引擎」直接按模型挂载体验。",
    action_label: "查看更新说明",
    action_url: "https://otoha.madoromi.dev/releases",
    target_os: ["linux"],
    min_app_version: "0.5.0-rc.1",
    max_app_version: null,
    starts_at: "2026-12-17T00:00:00Z",
    expires_at: null,
    dismissible: true,
  },
];

const mockCatalog: CatalogPayload = {
  schema_version: 2,
  catalog_seq: 7,
  published_at: "2026-12-18T05:30:00Z",
  apps: {
    preferred_version: PREVIEW_VERSION,
    preferred_by_channel: { stable: "0.4.2", beta: PREVIEW_VERSION },
    releases: [
      {
        version: PREVIEW_VERSION,
        channel: "beta",
        preferred: true,
        published_at: "2026-12-18T05:00:00Z",
        min_upgrade_from: null,
        yanked: false,
        security_fix: false,
        notes_md: "- 全新 OMP v2.0 与 OLP/ORP 扩展包管理\n- 新增单模型绑定 SAE 稀疏特征补丁\n- 升级 Otoha Studio 为 Magpie × CLI Proxy API 视觉体系",
        release_page_url: "https://github.com/sakura-madoromi/otoha-ime/releases/tag/v0.5.0-rc.1",
        linux_hint: "curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh",
        assets: {},
      },
    ],
  },
  models: {
    preferred_model_id: "otoha-v2-flash-1217-w4dec-i8",
    preferred_by_track: {
      lite: "otoha-v2-flash-1217-w4dec-i8",
      flagship: "otoha-v2-pro-1215-w4dec-i8",
    },
    releases: [
      {
        model_id: "otoha-v2-flash-1217-w4dec-i8",
        display_name: "Otoha V2 Flash 1217 (W4Dec+I8)",
        version: "2026.12.17",
        track: "lite",
        preferred: true,
        recommended_for_track: true,
        published_at: "2026-12-17T18:00:00Z",
        min_runtime_version: "0.5.0-rc.1",
        required_capabilities: ["omp_v2", "ctx_kv", "w4dec"],
        deprecated: false,
        superseded_by: null,
        license: "Apache-2.0",
        summary: "默认推荐轻量主力模型：38M 上下文感知架构，单核 CPU P50 约 11.8ms。",
        notes_md: "推荐绝大多数日常桌面用户使用。",
        metrics: { ob_challenge_p1: 93.4, ob_natural_p1: 96.8, pd_p1: 95.1, tp_p1: 94.7, p50_ms: 11.8 },
        filename: "otoha-v2-flash-1217-w4dec-i8.omp",
        size_bytes: 54_812_672,
        sha256: "8f3c92b1e4d07a52a81c4f09d6e231ab9c77f012e4b3c8d1",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/models/otoha-v2-flash-1217-w4dec-i8.omp" }],
      },
      {
        model_id: "otoha-v2-pro-1215-w4dec-i8",
        display_name: "Otoha V2 Pro 1215 (W4Dec+I8)",
        version: "2026.12.15",
        track: "flagship",
        preferred: false,
        recommended_for_track: true,
        published_at: "2026-12-15T22:00:00Z",
        min_runtime_version: "0.5.0-rc.1",
        required_capabilities: ["omp_v2", "ctx_kv", "w4dec"],
        deprecated: false,
        superseded_by: null,
        license: "Apache-2.0",
        summary: "100M 旗舰上下文模型，长难句与专业领域消歧准确率最高。",
        notes_md: "适合高性能桌面 CPU。",
        metrics: { ob_challenge_p1: 95.6, ob_natural_p1: 97.7, pd_p1: 96.5, tp_p1: 96.1, p50_ms: 21.4 },
        filename: "otoha-v2-pro-1215-w4dec-i8.omp",
        size_bytes: 121_480_192,
        sha256: "2d7e41a0c98b11fe72a4b009c8d55e12a0f981bc7e4120ad",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/models/otoha-v2-pro-1215-w4dec-i8.omp" }],
      },
      {
        model_id: "otoha-v2-1209-int8",
        display_name: "Otoha V2 1209 (已退役)",
        version: "2026.12.09",
        track: "lite",
        preferred: false,
        recommended_for_track: false,
        published_at: "2026-12-09T14:00:00Z",
        min_runtime_version: "0.4.0",
        required_capabilities: ["omp_v1"],
        deprecated: true,
        superseded_by: "otoha-v2-flash-1217-w4dec-i8",
        license: "Apache-2.0",
        summary: "早期 V2 架构快照，已由 Flash 1217 全面替代。",
        notes_md: "仅保留历史归档。",
        metrics: { ob_challenge_p1: 90.2, ob_natural_p1: 94.9, p50_ms: 14.5 },
        filename: "otoha-v2-1209-int8.omp",
        size_bytes: 62_914_560,
        sha256: "00112233445566778899aabbccddeeff0011223344556677",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/models/otoha-v2-1209-int8.omp" }],
      },
    ],
  },
  lexicons: {
    releases: [
      {
        lexicon_id: "olp-base-modern",
        display_name: "现代汉语基础增强底包",
        version: "1.2.0",
        role: "base",
        domain_tags: ["通用", "口语"],
        published_at: "2026-12-17T12:00:00Z",
        min_runtime_version: "0.5.0-rc.1",
        required_capabilities: ["olp_v1"],
        deprecated: false,
        license: "CC-BY-SA-4.0",
        summary: "默认推荐底包，显著增强全拼简码与常见词组召回。",
        notes_md: "",
        filename: "olp-base-modern-1.2.0.olp",
        size_bytes: 9_642_000,
        sha256: "aa11bb22",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/lexicons/olp-base-modern.olp" }],
      },
      {
        lexicon_id: "olp-domain-medicine",
        display_name: "临床医学与药学词库",
        version: "1.0.0",
        role: "domain",
        domain_tags: ["医学", "药学", "科研"],
        published_at: "2026-12-17T12:00:00Z",
        min_runtime_version: "0.5.0-rc.1",
        required_capabilities: ["olp_v1"],
        deprecated: false,
        license: "CC-BY-4.0",
        summary: "收录疾病名称、解剖学术语、常见药品名与医学缩写。",
        notes_md: "",
        filename: "olp-domain-medicine-1.0.0.olp",
        size_bytes: 4_194_304,
        sha256: "cc33dd44",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/lexicons/olp-domain-medicine.olp" }],
      },
    ],
  },
  rules: {
    releases: [
      {
        rule_id: "orp-latex-math",
        display_name: "LaTeX 数学符号速输规则包",
        version: "1.0.0",
        rhai_api_version: 1,
        permissions: ["candidate_rank"],
        published_at: "2026-12-17T15:00:00Z",
        min_runtime_version: "0.5.0-rc.1",
        required_capabilities: ["orp_v1"],
        deprecated: false,
        license: "MIT",
        summary: "输入希腊字母与常用运算符拼音时附带 Unicode / LaTeX 候选。",
        notes_md: "",
        filename: "orp-latex-math-1.0.0.orp",
        size_bytes: 28_672,
        sha256: "ee55ff66",
        mirrors: [{ name: "Cloudflare R2", url: "https://dl.otoha.madoromi.dev/rules/orp-latex-math.orp" }],
      },
    ],
  },
  announcements: mockAnnouncements,
  feature_flags: null,
};

let mockTelemetryClientId: string | null = "preview-anon-7f3a-9c12";

const mockServiceStatus: ServiceStatusSnapshot = {
  platform: "linux",
  manager: "systemd-user",
  runtime_online: true,
  runtime_service_installed: true,
  runtime_service_enabled: true,
  background_updater_active: true,
  update_poll_interval_secs: 21600,
  runtime_bin: "/home/demo/.otoha/current/bin/otoha-runtime",
  ctl_bin: "/home/demo/.otoha/current/bin/otoha-ctl",
};

function buildLearningStatus(): LearningStatus {
  const activeCount = mockLearnedEntries.filter((e) => e.stage === "active").length;
  const observingCount = mockLearnedEntries.filter((e) => e.stage === "observing").length;
  return {
    learning_enabled: mockConfig.learning_enabled,
    privacy_mode: mockConfig.privacy_mode,
    db_exists: true,
    db_bytes: 184_320,
    phrase_count: mockLearnedEntries.length,
    active_count: activeCount,
    observing_count: observingCount,
    bigram_count: 612,
    tombstone_count: 5,
    db_path: "/home/demo/.local/share/otoha/user_learning.sqlite3",
  };
}

function buildStatus(): StatusPayload {
  const activeModel = mockModels.find((m) => m.id === mockConfig.active_model_id) ?? mockModels[0];
  const activeScheme = mockSchemes.find((s) => s.id === mockConfig.input_scheme);
  return {
    runtime_version: PREVIEW_VERSION,
    model_ready: true,
    lexicon_ready: true,
    lexicon: mockLexiconInfo,
    model_id: activeModel.id,
    display_name: activeModel.display_name,
    spec_version: activeModel.spec_version,
    min_runtime_version: activeModel.min_runtime_version,
    model_version: "2026.12.17",
    vocabulary_version: "2026.12.16",
    format_version: activeModel.format_version,
    step: activeModel.step,
    enabled: mockConfig.enabled,
    input_scheme: mockConfig.input_scheme,
    scheme_uses_semicolon: activeScheme?.uses_semicolon ?? false,
    traditional_chinese: mockConfig.traditional_chinese,
    config_version: configVersion,
    stats_enabled: mockConfig.stats_enabled,
    learning_enabled: mockConfig.learning_enabled,
    privacy_mode: mockConfig.privacy_mode,
    trace_capture_active: mockConfig.trace_capture_active,
    auto_app_mode_enabled: mockConfig.auto_app_mode_enabled,
    learning: buildLearningStatus(),
    partial_completion_enabled: mockConfig.partial_completion_enabled,
    abbr_pinyin_enabled: mockConfig.abbr_pinyin_enabled,
    sentence_cycle_key: mockConfig.sentence_cycle_key,
    sentence_cycle_diff_badge: mockConfig.sentence_cycle_diff_badge,
    sentence_cycle_hint_margin: mockConfig.sentence_cycle_hint_margin,
    sentence_cycle_hint_delay_ms: mockConfig.sentence_cycle_hint_delay_ms,
  };
}

function buildUpdaterState(): UpdaterStateSnapshot {
  return {
    app_version: PREVIEW_VERSION,
    os: "linux",
    arch: "x86_64",
    can_auto_update_app: false,
    background_poller_active: mockConfig.updater.update_check_enabled,
    poll_interval_secs: 21600,
    endpoint_configured: true,
    effective_endpoint: mockConfig.updater.custom_endpoint || "https://api.otoha.madoromi.dev",
    checking: false,
    busy_task: null,
    last_checked_at: "2026-12-18T08:05:00Z",
    last_error: null,
    verified_sig_format: "openpgp-detached-ed25519",
    verified_key_id: "F91C 7A24 8E10 4B2D",
    verified_catalog_seq: 7,
    settings: {
      consent_decided: mockConfig.updater.consent_decided,
      update_check_enabled: mockConfig.updater.update_check_enabled,
      telemetry_enabled: mockConfig.updater.telemetry_enabled,
      client_id: mockTelemetryClientId,
      last_telemetry_utc_day: null,
      auto_update_model: mockConfig.updater.auto_update_model,
      auto_update_packs: mockConfig.updater.auto_update_packs,
      model_update_scope: mockConfig.updater.model_update_scope,
      auto_download_app_update: mockConfig.updater.auto_download_app_update,
      channel: mockConfig.updater.channel,
      pinned_model_id: mockConfig.updater.pinned_model_id,
      previous_model_id: "otoha-v2-pro-1215-w4dec-i8",
      last_auto_updated_model_id: "otoha-v2-flash-1217-w4dec-i8",
      custom_endpoint: mockConfig.updater.custom_endpoint,
    },
    app_update_available: false,
    preferred_app_release: mockCatalog.apps.releases[0],
    staged_app_update: null,
    catalog: mockCatalog,
    active_announcements: mockAnnouncements,
    all_matching_announcements: mockAnnouncements,
  };
}

function buildHeartbeat(): HeartbeatPayload {
  return {
    client_id: mockTelemetryClientId ?? "disabled",
    os: "linux",
    arch: "x86_64",
    app_version: PREVIEW_VERSION,
    model_id: mockConfig.active_model_id,
    channel: mockConfig.updater.channel,
  };
}

function buildStats(range: StatsRange): StatsReport {
  const mult = range === "today" ? 0.16 : range === "7d" ? 1 : range === "30d" ? 3.8 : 9.4;
  const charsTotal = Math.round(28_420 * mult);
  const commitsTotal = Math.round(4_310 * mult);
  const keystrokesTotal = Math.round(62_510 * mult);
  const predictCalls = Math.round(11_840 * mult);
  const cacheHits = Math.round(predictCalls * 0.34);

  const daysCount = range === "today" ? 1 : range === "7d" ? 7 : 14;
  const daily = Array.from({ length: daysCount }, (_, i) => {
    const dayNum = 18 - (daysCount - 1 - i);
    const wave = 0.78 + ((i * 37) % 10) * 0.045;
    return {
      day: `2026-12-${String(Math.max(1, dayNum)).padStart(2, "0")}`,
      chars: Math.round((charsTotal / daysCount) * wave),
      commits: Math.round((commitsTotal / daysCount) * wave),
      cpm: Number((92 + ((i * 13) % 16)).toFixed(1)),
      top1_hit_rate_pct: Number((93.8 + ((i * 7) % 4) * 0.45).toFixed(1)),
      avg_latency_ms: Number((11.4 + ((i * 5) % 4) * 0.4).toFixed(1)),
    };
  });

  const hourlyWeights = [
    0.1, 0.05, 0.02, 0.01, 0.0, 0.02, 0.08, 0.22,
    0.55, 0.88, 1.0, 0.92, 0.58, 0.65, 0.94, 1.0,
    0.96, 0.78, 0.62, 0.74, 0.86, 0.91, 0.68, 0.32,
  ];
  const hourly = hourlyWeights.map((w, hour) => ({
    hour,
    chars: Math.round(charsTotal * 0.085 * w),
    commits: Math.round(commitsTotal * 0.085 * w),
  }));

  return {
    range,
    overview: {
      commits_total: commitsTotal,
      chars_total: charsTotal,
      syllables_total: Math.round(charsTotal * 1.04),
      keystrokes_total: keystrokesTotal,
      backspaces_total: Math.round(keystrokesTotal * 0.048),
      aborts_total: Math.round(commitsTotal * 0.021),
      punct_commits_total: Math.round(commitsTotal * 0.24),
      active_seconds: Math.round(charsTotal / 1.62),
      cpm: 97.4,
      kpm: 214.2,
      peak_cpm: 146.8,
      peak_kpm: 322.0,
      avg_code_length: 2.19,
      backspace_rate_pct: 4.8,
      abort_rate_pct: 2.1,
      punct_commit_rate_pct: 24.0,
      top1_hit_rate_pct: 94.6,
      neural_assist_rate_pct: 89.2,
      avg_margin: 2.64,
      hint_shown_total: Math.round(commitsTotal * 0.14),
      tab_cycles_total: Math.round(commitsTotal * 0.052),
      tab_rescues_total: Math.round(commitsTotal * 0.041),
      tab_rescue_rate_pct: 78.8,
      predict_calls: predictCalls,
      cache_hits: cacheHits,
      cache_hit_rate_pct: 34.0,
      multipath_calls: Math.round(predictCalls * 0.12),
      multipath_rate_pct: 12.0,
      avg_latency_ms: 12.1,
      p50_latency_ms: 11.4,
      p90_latency_ms: 16.8,
      p95_latency_ms: 19.2,
      p99_latency_ms: 26.5,
      beam_steps_total: Math.round(predictCalls * 6.4),
      beam_steps_pruned: Math.round(predictCalls * 3.1),
      beam_pruned_pct: 48.4,
      active_days: range === "today" ? 1 : range === "7d" ? 7 : range === "30d" ? 26 : 64,
      streak_days: 12,
    },
    sources: {
      otoha_top1: Math.round(commitsTotal * 0.78),
      otoha_alt: Math.round(commitsTotal * 0.07),
      otoha_word: Math.round(commitsTotal * 0.08),
      user_phrase: Math.round(commitsTotal * 0.04),
      utility: Math.round(commitsTotal * 0.02),
      rime_fallback: Math.round(commitsTotal * 0.01),
    },
    latency_histogram: [120, 840, 2910, 4120, 2150, 980, 420, 190, 82, 28],
    margin_histogram: [180, 420, 890, 1340, 1820, 2240, 1960, 1420, 980, 590],
    length_histogram: [410, 860, 720, 680, 540, 420, 310, 210, 110, 50],
    daily,
    hourly,
    models: [
      {
        model_id: "otoha-v2-flash-1217-w4dec-i8",
        commits: Math.round(commitsTotal * 0.74),
        chars: Math.round(charsTotal * 0.74),
        top1_hit_rate_pct: 94.5,
        neural_assist_rate_pct: 89.4,
        avg_margin: 2.61,
        p50_latency_ms: 11.2,
        p95_latency_ms: 18.4,
      },
      {
        model_id: "otoha-v2-pro-1215-w4dec-i8",
        commits: Math.round(commitsTotal * 0.26),
        chars: Math.round(charsTotal * 0.26),
        top1_hit_rate_pct: 95.8,
        neural_assist_rate_pct: 91.1,
        avg_margin: 2.84,
        p50_latency_ms: 20.6,
        p95_latency_ms: 31.8,
      },
    ],
    schemes: [
      {
        scheme: "flypy",
        commits: Math.round(commitsTotal * 0.82),
        chars: Math.round(charsTotal * 0.82),
        cpm: 101.2,
        kpm: 210.4,
        avg_code_length: 2.08,
        top1_hit_rate_pct: 94.9,
      },
      {
        scheme: "full_pinyin",
        commits: Math.round(commitsTotal * 0.18),
        chars: Math.round(charsTotal * 0.18),
        cpm: 84.6,
        kpm: 245.1,
        avg_code_length: 2.89,
        top1_hit_rate_pct: 93.4,
      },
    ],
  };
}

function buildDiagnostics(): DiagnosticsReport {
  return {
    ok: true,
    runtime_online: true,
    lexicon: mockLexiconInfo,
    checks: [
      {
        id: "uds_socket",
        title: "本地 Unix Domain Socket 守护通道",
        status: "ok",
        detail: "已连接 /run/user/1000/otoha-runtime.sock（往返延迟 0.4ms）",
        hint: "",
      },
      {
        id: "omp_model",
        title: "OMP v2.0 神经网络推理模型",
        status: "ok",
        detail: "Otoha V2 Flash 1217 (W4Dec+I8) 已常驻内存，SIMD AVX2 加速已启用",
        hint: "",
      },
      {
        id: "sae_patch",
        title: "稀疏 JumpReLU SAE 特征补丁",
        status: "ok",
        detail: "当前挂载 1 份补丁（18 个特征，3 个解码注入位点）",
        hint: "",
      },
      {
        id: "fcitx5_addon",
        title: "Fcitx5 输入法前端插件",
        status: "ok",
        detail: "fcitx5-otoha v0.5.0 已注册且在线（Wayland 文本输入协议 v3）",
        hint: "",
      },
      {
        id: "olp_layers",
        title: "OLP 扩展词库叠加栈",
        status: "ok",
        detail: "3 个词库包已按优先级加载，无冲突项",
        hint: "",
      },
      {
        id: "orp_sandbox",
        title: "ORP Rhai 规则沙箱健康度",
        status: "ok",
        detail: "2 个规则包（3 份脚本）全部正常运行，0 次熔断",
        hint: "",
      },
      {
        id: "trace_disk",
        title: "OpenPGP 诊断采集与隐私隔离",
        status: "warn",
        detail: "当前运行于浏览器预览模拟环境（Mock Preview）",
        hint: "切换至真实 Tauri 桌面客户端后将读取本机 systemd 用户服务与实际硬件状态。",
      },
    ],
  };
}

function buildTraceStatus(): TraceStatus {
  return {
    enabled: mockConfig.trace_capture.enabled,
    active: mockConfig.trace_capture_active,
    paused_by_privacy: mockConfig.privacy_mode && mockConfig.trace_capture.enabled,
    recipient_fingerprint: mockConfig.trace_capture.recipient_fingerprint,
    recipient_uid: mockConfig.trace_capture.recipient_uid,
    recipient_key_alg: mockConfig.trace_capture.recipient_key_alg,
    consented_at: mockConfig.trace_capture.consented_at,
    consent_manifest_version: 1,
    max_disk_mib: mockConfig.trace_capture.max_disk_mib,
    record_intermediate_composes: mockConfig.trace_capture.record_intermediate_composes,
    blocked_keyword_count: mockConfig.trace_capture.blocked_keywords.length,
    buffered_records: 0,
    buffered_bytes: 0,
    blocked_by_keyword_total: 0,
    dropped_queue_full_total: 0,
    written_records_total: 0,
    disk_files: 0,
    disk_bytes: 0,
    storage_dir: "/home/demo/.local/share/otoha/encrypted_traces",
    last_flush_at: null,
    last_error: null,
  };
}

function applyConfigPatch(patch: RuntimeConfigPatch) {
  configVersion += 1;
  if (patch.tools_enabled) {
    mockConfig.tools_enabled = { ...mockConfig.tools_enabled, ...patch.tools_enabled };
  }
  if (patch.updater) {
    mockConfig.updater = { ...mockConfig.updater, ...patch.updater };
  }
  if (patch.trace_capture) {
    const tc = patch.trace_capture;
    if (tc.enabled !== undefined) mockConfig.trace_capture.enabled = tc.enabled;
    if (tc.max_disk_mib !== undefined) mockConfig.trace_capture.max_disk_mib = tc.max_disk_mib;
    if (tc.record_intermediate_composes !== undefined) {
      mockConfig.trace_capture.record_intermediate_composes = tc.record_intermediate_composes;
    }
    if (tc.blocked_keywords !== undefined) {
      mockConfig.trace_capture.blocked_keywords = [...tc.blocked_keywords];
    }
  }

  const { tools_enabled: _t, updater: _u, trace_capture: _tc, ...rest } = patch;
  Object.assign(mockConfig, rest);

  if (patch.beam_width !== undefined) {
    mockConfig.effective_beam_width =
      patch.beam_width === 0 ? mockConfig.model_recommended_beam_width : patch.beam_width;
  }
  if (patch.beam_prune_gap !== undefined) {
    mockConfig.effective_beam_prune_gap = patch.beam_prune_gap;
  }
  if (patch.second_sentence_margin !== undefined) {
    mockConfig.effective_second_sentence_margin = patch.second_sentence_margin;
  }
  if (patch.input_scheme !== undefined) {
    const sc = mockSchemes.find((s) => s.id === patch.input_scheme);
    mockConfig.scheme_uses_semicolon = sc?.uses_semicolon ?? false;
  }
  if (patch.enabled_lexicon_packs) {
    const order = patch.enabled_lexicon_packs;
    mockLexiconPacks = mockLexiconPacks.map((p) => {
      const idx = order.indexOf(p.lexicon_id);
      return { ...p, enabled: idx >= 0, order_index: idx >= 0 ? idx : null };
    });
  }
  if (patch.enabled_rule_packs) {
    const order = patch.enabled_rule_packs;
    mockRulePacks = mockRulePacks.map((p) => {
      const idx = order.indexOf(p.rule_id);
      return { ...p, enabled: idx >= 0, order_index: idx >= 0 ? idx : null };
    });
  }
  if (patch.rule_pack_settings) {
    mockRulePacks = mockRulePacks.map((p) => ({
      ...p,
      effective_settings: {
        ...p.effective_settings,
        ...(patch.rule_pack_settings?.[p.rule_id] ?? {}),
      },
    }));
  }
  mockConfig.trace_capture_active = !mockConfig.privacy_mode && mockConfig.trace_capture.enabled;
}

function buildSnapshot(): StudioSnapshotPayload {
  return {
    ok: true,
    runtime_online: true,
    studio_version: PREVIEW_VERSION,
    status: buildStatus(),
    config: {
      config_version: configVersion,
      config: structuredClone(mockConfig),
      model_id: mockConfig.active_model_id,
    },
    models: {
      active_model_id: mockConfig.active_model_id,
      models: structuredClone(mockModels),
    },
    sae_patches: { ok: true, patches: structuredClone(mockSaePatches) },
    lexicon_packs: { ok: true, packs: structuredClone(mockLexiconPacks) },
    rule_packs: { ok: true, packs: structuredClone(mockRulePacks) },
    schemes: {
      ok: true,
      active_scheme: mockConfig.input_scheme,
      schemes: structuredClone(mockSchemes),
    },
    service: structuredClone(mockServiceStatus),
    updater: buildUpdaterState(),
    telemetry_preview: buildHeartbeat(),
    learning: buildLearningStatus(),
  };
}

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  // 模拟本地 UDS 轻微异步节奏（~12ms），便于观察过渡动效
  await new Promise((r) => setTimeout(r, 12));

  switch (cmd) {
    case "get_studio_snapshot":
      return buildSnapshot() as T;
    case "get_status":
      return buildStatus() as T;
    case "get_config":
      return {
        config_version: configVersion,
        config: structuredClone(mockConfig),
        model_id: mockConfig.active_model_id,
      } as T;
    case "update_config": {
      applyConfigPatch((args?.patch ?? {}) as RuntimeConfigPatch);
      return {
        ok: true,
        config_version: configVersion,
        config: structuredClone(mockConfig),
      } as T;
    }
    case "list_models":
      return {
        active_model_id: mockConfig.active_model_id,
        models: structuredClone(mockModels),
      } as T;
    case "switch_model": {
      const modelId = String(args?.modelId ?? "");
      const target = mockModels.find((m) => m.id === modelId);
      if (!target) return { ok: false, error: "未找到目标模型" } as T;
      mockConfig.active_model_id = modelId;
      for (const m of mockModels) m.active = m.id === modelId;
      return { ok: true, model_id: modelId } as T;
    }
    case "import_model":
      return { ok: true, model_id: mockConfig.active_model_id, auto_activated: false } as T;
    case "list_sae_patches": {
      const mid = args?.modelId ? String(args.modelId) : null;
      const list = mid ? mockSaePatches.filter((p) => p.model_id === mid) : mockSaePatches;
      return { ok: true, patches: structuredClone(list) } as T;
    }
    case "activate_sae_patch": {
      const mid = String(args?.modelId ?? "");
      const pid = args?.patchId ? String(args.patchId) : null;
      mockSaePatches = mockSaePatches.map((p) =>
        p.model_id === mid ? { ...p, active: pid !== null && p.patch_id === pid } : p,
      );
      mockConfig.active_sae_patches[mid] = pid ?? "__none__";
      return {
        ok: true,
        model_id: mid,
        active_patch_id: pid,
        patches: structuredClone(mockSaePatches),
      } as T;
    }
    case "remove_sae_patch": {
      const mid = String(args?.modelId ?? "");
      const pid = String(args?.patchId ?? "");
      mockSaePatches = mockSaePatches.filter((p) => !(p.model_id === mid && p.patch_id === pid));
      return { ok: true, removed: true, patches: structuredClone(mockSaePatches) } as T;
    }
    case "list_lexicon_packs":
      return { ok: true, packs: structuredClone(mockLexiconPacks) } as T;
    case "download_lexicon_pack": {
      const lid = String(args?.lexiconId ?? "");
      const rel = mockCatalog.lexicons?.releases.find((r) => r.lexicon_id === lid);
      if (rel && !mockLexiconPacks.some((p) => p.lexicon_id === lid)) {
        mockLexiconPacks.push({
          lexicon_id: rel.lexicon_id,
          display_name: rel.display_name,
          version: rel.version,
          role: rel.role,
          description: rel.summary,
          author: "Otoha Official",
          license: rel.license,
          min_runtime_version: rel.min_runtime_version,
          recommended_load_mode: "paged",
          domain_tags: rel.domain_tags,
          size_bytes: rel.size_bytes,
          path: `/home/demo/.local/share/otoha/lexicons/${rel.filename}`,
          enabled: true,
          order_index: mockLexiconPacks.length,
          valid: true,
          error: null,
        });
        mockConfig.enabled_lexicon_packs.push(lid);
      }
      return { ok: true, lexicon_id: lid, version: rel?.version ?? "1.0.0", enabled: true } as T;
    }
    case "remove_lexicon_pack": {
      const lid = String(args?.lexiconId ?? "");
      mockLexiconPacks = mockLexiconPacks.filter((p) => p.lexicon_id !== lid);
      mockConfig.enabled_lexicon_packs = mockConfig.enabled_lexicon_packs.filter((id) => id !== lid);
      return { ok: true, lexicon_id: lid, removed: true } as T;
    }
    case "list_rule_packs":
      return { ok: true, packs: structuredClone(mockRulePacks) } as T;
    case "download_rule_pack": {
      const rid = String(args?.ruleId ?? "");
      const rel = mockCatalog.rules?.releases.find((r) => r.rule_id === rid);
      if (rel && !mockRulePacks.some((p) => p.rule_id === rid)) {
        mockRulePacks.push({
          rule_id: rel.rule_id,
          display_name: rel.display_name,
          version: rel.version,
          description: rel.summary,
          author: "Otoha Official",
          license: rel.license,
          min_runtime_version: rel.min_runtime_version,
          rhai_api_version: rel.rhai_api_version,
          permissions: rel.permissions,
          settings: [],
          effective_settings: {},
          script_count: 1,
          size_bytes: rel.size_bytes,
          path: `/home/demo/.local/share/otoha/rules/${rel.filename}`,
          enabled: true,
          order_index: mockRulePacks.length,
          valid: true,
          error: null,
          health: [{ script_id: "main.rhai", enabled: true, tripped: false, trip_reason: null }],
        });
        mockConfig.enabled_rule_packs.push(rid);
      }
      return { ok: true, rule_id: rid, version: rel?.version ?? "1.0.0", enabled: true } as T;
    }
    case "remove_rule_pack": {
      const rid = String(args?.ruleId ?? "");
      mockRulePacks = mockRulePacks.filter((p) => p.rule_id !== rid);
      mockConfig.enabled_rule_packs = mockConfig.enabled_rule_packs.filter((id) => id !== rid);
      return { ok: true, rule_id: rid, removed: true } as T;
    }
    case "list_schemes":
      return {
        ok: true,
        active_scheme: mockConfig.input_scheme,
        schemes: structuredClone(mockSchemes),
      } as T;
    case "get_custom_keymap":
      return { ok: true, keymap: structuredClone(mockCustomKeymap) } as T;
    case "save_custom_keymap":
      mockCustomKeymap = structuredClone(args?.keymap as DoublePinyinDef);
      return { ok: true, keymap: structuredClone(mockCustomKeymap) } as T;
    case "get_user_phrases":
      return { ok: true, phrases: structuredClone(mockPhrases) } as T;
    case "save_user_phrases":
      mockPhrases = structuredClone((args?.phrases ?? []) as UserPhrase[]);
      return { ok: true, phrases: structuredClone(mockPhrases) } as T;
    case "import_user_phrases":
      return { ok: true, imported_count: 1, phrases: structuredClone(mockPhrases) } as T;
    case "get_stats":
      return { report: buildStats((args?.range as StatsRange) || "7d") } as T;
    case "export_stats":
      return {
        ok: true,
        format: String(args?.format ?? "json"),
        content: JSON.stringify(buildStats((args?.range as StatsRange) || "7d"), null, 2),
      } as T;
    case "reset_stats":
      return { ok: true } as T;
    case "get_learning_status":
      return { ok: true, status: buildLearningStatus() } as T;
    case "list_learned_entries": {
      const q = String(args?.query ?? "").trim().toLowerCase();
      const filtered = q
        ? mockLearnedEntries.filter(
            (e) =>
              e.word.toLowerCase().includes(q) ||
              e.pinyin_key.toLowerCase().includes(q) ||
              e.abbr_key.toLowerCase().includes(q),
          )
        : mockLearnedEntries;
      return {
        ok: true,
        privacy_mode: mockConfig.privacy_mode,
        total: filtered.length,
        entries: structuredClone(filtered),
      } as T;
    }
    case "forget_learned_entry": {
      const pk = String(args?.pinyinKey ?? "");
      const word = String(args?.word ?? "");
      mockLearnedEntries = mockLearnedEntries.filter(
        (e) => !(e.pinyin_key === pk && e.word === word),
      );
      return { ok: true, removed: true } as T;
    }
    case "clear_learning_data":
      mockLearnedEntries = [];
      return { ok: true, include_stats: Boolean(args?.includeStats) } as T;
    case "list_app_modes":
      return {
        ok: true,
        privacy_mode: mockConfig.privacy_mode,
        auto_app_mode_enabled: mockConfig.auto_app_mode_enabled,
        entries: structuredClone(mockAppModes),
      } as T;
    case "set_app_mode_override": {
      const app = String(args?.targetApp ?? "");
      const mode = String(args?.mode ?? "auto") as "auto" | "zh" | "en";
      const existing = mockAppModes.find((e) => e.app === app);
      if (mode === "auto") {
        delete mockConfig.app_mode_overrides[app];
        if (existing) {
          existing.override_mode = undefined;
          existing.effective_mode = existing.learned_mode === "en" ? "en" : "zh";
        }
      } else {
        mockConfig.app_mode_overrides[app] = mode;
        if (existing) {
          existing.override_mode = mode;
          existing.effective_mode = mode;
        } else {
          mockAppModes.push({
            app,
            zh_score: 0,
            en_score: 0,
            en_ratio: mode === "en" ? 1 : 0,
            learned_mode: "neutral",
            override_mode: mode,
            effective_mode: mode,
            updated_at: Math.floor(Date.now() / 1000),
          });
        }
      }
      return { ok: true, app, mode, config: structuredClone(mockConfig) } as T;
    }
    case "reset_app_mode": {
      const targetApp = args?.targetApp ? String(args.targetApp) : null;
      if (targetApp) {
        mockAppModes = mockAppModes.filter((e) => e.app !== targetApp);
      } else {
        mockAppModes = mockAppModes.filter((e) => Boolean(e.override_mode));
      }
      return { ok: true, removed: true } as T;
    }
    case "run_diagnostics":
      return buildDiagnostics() as T;
    case "restart_worker":
      return { ok: true, message: "模拟预览环境：已刷新本地推理服务状态" } as T;
    case "load_studio_ui_prefs":
      return null as T;
    case "save_studio_ui_prefs":
      return { ok: true } as T;
    case "refresh_tray":
      return undefined as T;
    case "get_updater_state":
    case "check_updates_now":
      return buildUpdaterState() as T;
    case "submit_network_consent": {
      const c = args?.consent as ConsentSubmission;
      mockConfig.updater.consent_decided = true;
      mockConfig.updater.update_check_enabled = c.update_check_enabled;
      mockConfig.updater.telemetry_enabled = c.telemetry_enabled;
      return buildUpdaterState() as T;
    }
    case "update_updater_settings": {
      const p = (args?.patch ?? {}) as UpdaterSettingsPatch;
      mockConfig.updater = { ...mockConfig.updater, ...p };
      return buildUpdaterState() as T;
    }
    case "reset_telemetry_id":
      mockTelemetryClientId = `preview-anon-${Math.random().toString(16).slice(2, 6)}-${Math.random().toString(16).slice(2, 6)}`;
      return buildUpdaterState() as T;
    case "preview_telemetry_payload":
      return buildHeartbeat() as T;
    case "dismiss_announcement": {
      const id = String(args?.id ?? "");
      mockAnnouncements = mockAnnouncements.filter((a) => a.id !== id);
      return buildUpdaterState() as T;
    }
    case "rollback_previous_model":
    case "unpin_model":
    case "download_and_install_model":
    case "download_app_update":
      return buildUpdaterState() as T;
    case "apply_app_update":
      return { ok: true, message: "模拟预览环境不执行实际安装" } as T;
    case "open_external_url":
      if (typeof window !== "undefined" && args?.url) {
        window.open(String(args.url), "_blank", "noopener,noreferrer");
      }
      return { ok: true } as T;
    case "get_trace_status":
    case "flush_trace_now":
    case "clear_trace_data":
      return { ok: true, status: buildTraceStatus() } as T;
    case "open_trace_dir":
    case "open_share_card_dir":
      return { ok: true, dir: "/home/demo/.local/share/otoha" } as T;
    case "save_share_card_file":
      return {
        ok: true,
        path: `/home/demo/Pictures/${String(args?.filename ?? "otoha-share.png")}`,
        dir: "/home/demo/Pictures",
      } as T;
    default:
      return { ok: true } as T;
  }
}
