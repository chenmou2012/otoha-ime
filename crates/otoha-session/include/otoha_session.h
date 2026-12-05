/* Otoha 跨平台前端共享纯计算核心库 C99 ABI 头文件（零 IO、零堆分配返回）。
 *
 * 供 Linux Fcitx5 (C++)、Windows Weasel/librime (C++) 与 macOS IMKit (Swift C Interop)
 * 静态链接复用，保证三端标点、引号、预编辑光标、文本工具、英文回合计数与 IPC 超时策略完全一致。
 *
 * 许可证：GPL-3.0-or-later
 */
#ifndef OTOHA_SESSION_H
#define OTOHA_SESSION_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ============================================================================
 * 1. 中文标点映射、成对引号状态机与 URL/主机协议冒号前缀识别
 * ============================================================================ */

/** 成对中文引号开闭状态（POD 布局，可按值嵌入各前端上下文）。 */
typedef struct OtohaQuoteState {
  bool double_open;
  bool single_open;
} OtohaQuoteState;

/** 中文标点态下 { / }（Shift+[ / Shift+]）映射样式。 */
typedef enum OtohaBracePunctMode {
  OTOHA_BRACE_PUNCT_CORNER = 0,        /**< 单直角引号「」 */
  OTOHA_BRACE_PUNCT_DOUBLE_CORNER = 1, /**< 双直角引号『』 */
  OTOHA_BRACE_PUNCT_HALFWIDTH = 2,     /**< 保持半角花括号 {} */
} OtohaBracePunctMode;

/** 将 ASCII 标点映射为对应中文全角标点并推进成对引号状态（默认 { / } -> 「 / 」）。
 *  返回写入 out_buf 的 UTF-8 字节数（不含末尾 NUL）；未命中映射返回 0。 */
size_t otoha_map_cn_punctuation(uint8_t ascii_ch, OtohaQuoteState *quotes,
                                char *out_buf, size_t out_cap);

/** 按指定花括号映射样式将 ASCII 标点映射为中文全角标点。 */
size_t otoha_map_cn_punctuation_ex(uint8_t ascii_ch, OtohaQuoteState *quotes,
                                   uint8_t brace_mode, char *out_buf, size_t out_cap);

/** 判断 ASCII 标点键是否属于可配置的一键顶屏标点集合（, . ; : ! ? \ ^）。 */
bool otoha_is_auto_commit_punct_key(uint8_t ascii_ch);

/** 追加刚上屏或透传的 ASCII 文本并截断至末尾 16 字节（遇到非字母数字/_/- 清空）。
 *  返回更新后的尾部长度（字节数）。 */
size_t otoha_record_recent_ascii_tail(char *tail_buf, size_t tail_len, size_t tail_cap,
                                      const char *committed, size_t committed_len);

/** 判断最近 ASCII 尾部是否命中常见协议前缀（http/https/ftp/ssh/localhost 等）。 */
bool otoha_is_protocol_colon_prefix(const char *tail, size_t tail_len);

/* ============================================================================
 * 2. 预编辑展示光标映射与 UTF-8 / UTF-16 文本辅助
 * ============================================================================ */

typedef struct OtohaPreeditCursorResult {
  size_t display_len;
  size_t mapped_cursor;
  bool used_display_tail;
} OtohaPreeditCursorResult;

/** 计算预编辑尾段的展示串与视觉光标字节偏移。 */
OtohaPreeditCursorResult otoha_compute_preedit_display_and_cursor(
    const char *tail, size_t tail_len,
    const char *display_tail, size_t display_tail_len,
    size_t rel_cursor,
    char *out_buf, size_t out_cap);

/** 将字节偏移向下对齐至合法 UTF-8 字符起始边界。 */
size_t otoha_clamp_utf8_boundary(const char *text, size_t text_len, size_t byte_limit);

/** 将 UTF-8 字符串前 byte_len 字节转换为 UTF-16 码元个数。 */
size_t otoha_utf8_prefix_to_utf16_len(const char *text, size_t text_len, size_t byte_len);

/** 统计 UTF-8 字符串中的 Unicode 码点个数。 */
size_t otoha_utf8_count(const char *text, size_t text_len);

/** 提取 UTF-8 首字符并写入 out_buf，返回写入字节数。 */
size_t otoha_utf8_first_char(const char *text, size_t text_len, char *out_buf, size_t out_cap);

/** 提取 UTF-8 尾字符并写入 out_buf，返回写入字节数。 */
size_t otoha_utf8_last_char(const char *text, size_t text_len, char *out_buf, size_t out_cap);

/** 判断 UTF-8 字符串是否包含任意 CJK 汉字。 */
bool otoha_has_any_hanzi(const char *text, size_t text_len);

/* ============================================================================
 * 3. 应用 ID 归一化匹配、方案名与字符类别判断
 * ============================================================================ */

/** 跨平台应用标识归一化匹配（忽略大小写，兼容 .exe 后缀与 macOS Bundle ID 末段）。 */
bool otoha_app_id_matches(const char *rule, size_t rule_len, const char *app, size_t app_len);

bool otoha_is_calc_char(int32_t ch);
bool otoha_is_eq_symbol_panel(const char *raw, size_t raw_len);
bool otoha_is_hex_char(int32_t ch);
bool otoha_is_neural_source(const char *src, size_t src_len);
bool otoha_is_readonly_notice_type(const char *typ, size_t typ_len);

/** 归一化整句轮换键名，返回静态 NUL 结尾字符串："tab"、"grave" 或 "off"。 */
const char *otoha_normalize_cycle_key(const char *raw, size_t raw_len);

/** 返回内置输入方案 ID 对应的简体中文展示名（静态 NUL 结尾字符串）；未知方案返回 NULL。 */
const char *otoha_scheme_display_name(const char *scheme_id, size_t id_len);

/* ============================================================================
 * 4. 英文态回合计数状态机（按应用自动学习英文倾向）
 * ============================================================================ */

typedef enum OtohaEnTurnKeyKind {
  OTOHA_EN_KEY_PRINTABLE = 0,
  OTOHA_EN_KEY_RETURN = 1,
  OTOHA_EN_KEY_ESCAPE = 2,
  OTOHA_EN_KEY_SPACE = 3,
  OTOHA_EN_KEY_BACKSPACE = 4,
} OtohaEnTurnKeyKind;

typedef struct OtohaEnTurnState {
  uint32_t chars;
  uint64_t last_us;
} OtohaEnTurnState;

/** 在英文态收到非组合修饰键时推进回合状态；返回 true 表示应上报一次英文回合事件。 */
bool otoha_en_turn_on_key(OtohaEnTurnState *state, OtohaEnTurnKeyKind kind, uint64_t now_us);

/** 主动结算并清空英文回合计数；若此前已输入至少 1 个非空白字符则返回 true。 */
bool otoha_en_turn_flush(OtohaEnTurnState *state);

/* ============================================================================
 * 5. 三端统一的同步 IPC 防死锁安全阀与退避策略
 * ============================================================================ */

/** 计算 compose / forget 往返安全阀（毫秒）：默认 5000 ms，环境变量 OTOHA_SYNC_TIMEOUT_MS=0 表示无限等待。 */
int32_t otoha_ipc_compose_timeout_ms(const char *env_override, size_t env_len);

/** 计算 get_config / app_mode_query 往返安全阀（毫秒）：默认 2000 ms，环境变量为 0 表示无限等待。 */
int32_t otoha_ipc_config_timeout_ms(const char *env_override, size_t env_len);

/** 根据总安全阀计算单次写入超时（毫秒）：total <= 0 时返回 1000 ms，否则取 min(total, 1000 ms)。 */
int32_t otoha_ipc_write_timeout_ms(int32_t total_timeout_ms);

/** 建连等待超时（毫秒）：默认 200 ms。 */
int32_t otoha_ipc_connect_timeout_ms(void);

/** 真实断连后的短退避冷却（微秒）：默认 250000 us（250 ms）。 */
uint64_t otoha_ipc_disconnect_cooldown_us(void);

/* ============================================================================
 * 6. 跨平台前端共享前文管理总结构体（256 槽两段缓冲 + 双源仲裁 + 三态机）
 * ============================================================================ */

typedef struct OtohaContextStore OtohaContextStore;

/** 分配并初始化 256 槽纯内存前文总结构体（尽力锁定内存页防换出）。 */
OtohaContextStore *otoha_ctx_store_new(void);

/** 物理擦除全部 256 槽与临时缓冲并释放前文总结构体。 */
void otoha_ctx_store_free(OtohaContextStore *store);

/** 返回计入系统休眠时间的单调毫秒时间戳（Linux CLOCK_BOOTTIME / Windows GetTickCount64）。 */
uint64_t otoha_ctx_store_now_ms(void);

/** 焦点切入（FocusIn / activateServer）：检查闲置过期并返回可异步预热的前文 UTF-8 字节数。 */
size_t otoha_ctx_store_focus_in(OtohaContextStore *store,
                                const char *app_id, size_t app_len,
                                uint64_t ic_scope, uint64_t now_ms,
                                char *out_buf, size_t out_cap);

/** 焦点切出（FocusOut / deactivateServer）：保留双段文本不清空，将 Exact 降级为 Loose。 */
void otoha_ctx_store_focus_out(OtohaContextStore *store,
                               const char *app_id, size_t app_len,
                               uint64_t ic_scope, uint64_t now_ms);

/** 整句起拼采样（仅在 seg_start==0 且 preedit 由空变非空首键调用）：
 *  执行双源仲裁与统一拼接，冻结本句快照并写入 out_buf，返回写入字节数（<= 512）。 */
size_t otoha_ctx_store_begin_sentence(OtohaContextStore *store,
                                      const char *app_id, size_t app_len,
                                      uint64_t ic_scope,
                                      bool has_host_ctx,
                                      const char *host_ctx, size_t host_len,
                                      uint64_t now_ms,
                                      char *out_buf, size_t out_cap);

/** 带诊断快照采集的整句起拼采样（仅当用户显式开启加密诊断语料采集时调用）。 */
size_t otoha_ctx_store_begin_sentence_traced(OtohaContextStore *store,
                                             const char *app_id, size_t app_len,
                                             uint64_t ic_scope,
                                             bool has_host_ctx,
                                             const char *host_ctx, size_t host_len,
                                             uint64_t now_ms,
                                             char *out_buf, size_t out_cap);

/** 最近一次起拼双源仲裁诊断快照（定长 POD，调用方栈上分配并由调用方清零）。 */
typedef struct OtohaContextTraceOut {
  bool valid;
  bool has_host_param;
  bool host_ever_echoed;
  uint8_t draft_state_before;
  uint8_t draft_state_after;
  uint8_t arbitration_rule;
  uint8_t bs_streak;
  uint8_t miss_streak;
  size_t host_surrounding_len;
  size_t ring_history_before_len;
  size_t ring_draft_before_len;
  size_t ring_history_after_len;
  size_t ring_draft_after_len;
  char host_surrounding_raw[512];
  char ring_history_before[224];
  char ring_draft_before[360];
  char ring_history_after[224];
  char ring_draft_after[360];
} OtohaContextTraceOut;

/** 读取最近一次由 otoha_ctx_store_begin_sentence_traced 捕获的仲裁快照。 */
bool otoha_ctx_store_read_last_trace(const OtohaContextStore *store, OtohaContextTraceOut *out);

/** 返回草稿三态对应的静态 NUL 结尾英文名称（"empty" / "loose" / "exact"）。 */
const char *otoha_draft_state_name(uint8_t state);

/** 返回双源仲裁规则对应的静态 NUL 结尾英文名称。 */
const char *otoha_arbitration_rule_name(uint8_t rule);

/** 读取当前句冻结前文快照（句内后续击键、分片确认、翻页、轮换全程复用）。 */
size_t otoha_ctx_store_get_frozen(const OtohaContextStore *store,
                                  const char *app_id, size_t app_len,
                                  uint64_t ic_scope,
                                  char *out_buf, size_t out_cap);

/** 记录最终上屏文本（繁体模式优先传简体 canonical_text）；触发 Loose 连续未命中安全阀。 */
void otoha_ctx_store_on_commit(OtohaContextStore *store,
                               const char *app_id, size_t app_len,
                               uint64_t ic_scope,
                               const char *committed, size_t committed_len,
                               bool was_top1, bool is_chinese_sentence,
                               uint64_t now_ms);

/** 非预编辑态裸 BackSpace：仅弹出 current_draft 末尾 1 个 UTF-8 字符并擦尾。 */
void otoha_ctx_store_on_bare_backspace(OtohaContextStore *store,
                                       const char *app_id, size_t app_len,
                                       uint64_t ic_scope, uint64_t now_ms);

/** Enter / Ctrl+Enter / Shift+Enter：有效汉字 >= 2 则归档至 submitted_history 并清空草稿。 */
void otoha_ctx_store_on_enter(OtohaContextStore *store,
                              const char *app_id, size_t app_len,
                              uint64_t ic_scope, uint64_t now_ms);

/** 方向键 / Home / End / 粘贴 / 撤销 / Ctrl+BackSpace / Ctrl+A+Del / 切出引擎：清空草稿保留历史。 */
void otoha_ctx_store_on_cursor_break(OtohaContextStore *store,
                                     const char *app_id, size_t app_len,
                                     uint64_t ic_scope,
                                     bool user_cleared_all, uint64_t now_ms);

/** 清除并物理擦除指定会话槽位（密码框 / 隐私排除应用切入时调用）。 */
void otoha_ctx_store_clear_session(OtohaContextStore *store,
                                   const char *app_id, size_t app_len,
                                   uint64_t ic_scope);

/** 全量物理擦除全部 256 槽及冻结快照（全局隐私模式开启或关闭上下文消歧总开关时调用）。 */
void otoha_ctx_store_clear_all(OtohaContextStore *store);

/* ============================================================================
 * 7. 跨平台前端共享核心交互状态机（SessionFsm，增量追加，向后兼容既有 C99 ABI）
 * ============================================================================ */

typedef struct OtohaSessionFsm OtohaSessionFsm;

/** 修饰键位掩码（与 Rust 侧 FSM_MOD_* 常量一致）。 */
#define OTOHA_FSM_MOD_SHIFT ((uint8_t)(1u << 0))
#define OTOHA_FSM_MOD_CTRL ((uint8_t)(1u << 1))
#define OTOHA_FSM_MOD_ALT ((uint8_t)(1u << 2))
#define OTOHA_FSM_MOD_SUPER ((uint8_t)(1u << 3))
#define OTOHA_FSM_MOD_CAPSLOCK ((uint8_t)(1u << 4))

typedef enum OtohaFsmCycleKey {
  OTOHA_FSM_CYCLE_OFF = 0,
  OTOHA_FSM_CYCLE_TAB = 1,
  OTOHA_FSM_CYCLE_GRAVE = 2,
} OtohaFsmCycleKey;

typedef enum OtohaFsmKeyCode {
  OTOHA_FSM_KEY_ASCII = 0,
  OTOHA_FSM_KEY_BACKSPACE = 1,
  OTOHA_FSM_KEY_DELETE = 2,
  OTOHA_FSM_KEY_RETURN = 3,
  OTOHA_FSM_KEY_ESCAPE = 4,
  OTOHA_FSM_KEY_SPACE = 5,
  OTOHA_FSM_KEY_TAB = 6,
  OTOHA_FSM_KEY_ISO_LEFT_TAB = 7,
  OTOHA_FSM_KEY_LEFT = 8,
  OTOHA_FSM_KEY_RIGHT = 9,
  OTOHA_FSM_KEY_UP = 10,
  OTOHA_FSM_KEY_DOWN = 11,
  OTOHA_FSM_KEY_HOME = 12,
  OTOHA_FSM_KEY_END = 13,
  OTOHA_FSM_KEY_PAGE_UP = 14,
  OTOHA_FSM_KEY_PAGE_DOWN = 15,
  OTOHA_FSM_KEY_CAPS_LOCK = 16,
  OTOHA_FSM_KEY_KEYPAD_DIGIT = 17,
  OTOHA_FSM_KEY_KEYPAD_ADD = 18,
  OTOHA_FSM_KEY_KEYPAD_SUB = 19,
  OTOHA_FSM_KEY_KEYPAD_MUL = 20,
  OTOHA_FSM_KEY_KEYPAD_DIV = 21,
  OTOHA_FSM_KEY_KEYPAD_DEC = 22,
  OTOHA_FSM_KEY_OTHER = 255,
} OtohaFsmKeyCode;

typedef enum OtohaFsmDirectCtxAction {
  OTOHA_FSM_DIRECT_CTX_NONE = 0,
  OTOHA_FSM_DIRECT_CTX_ENTER = 1,
  OTOHA_FSM_DIRECT_CTX_BARE_BACKSPACE = 2,
  OTOHA_FSM_DIRECT_CTX_CURSOR_BREAK = 3,
  OTOHA_FSM_DIRECT_CTX_CURSOR_BREAK_CLEARED_ALL = 4,
  OTOHA_FSM_DIRECT_CTX_COMMIT_ASCII = 5,
} OtohaFsmDirectCtxAction;

typedef enum OtohaFsmCommitKind {
  OTOHA_FSM_COMMIT_NONE = 0,
  OTOHA_FSM_COMMIT_CANDIDATE = 1,
  OTOHA_FSM_COMMIT_PUNCT_AUTO_COMMIT = 2,
  OTOHA_FSM_COMMIT_RAW_ASCII = 3,
  OTOHA_FSM_COMMIT_SELECT_CHAR = 4,
  OTOHA_FSM_COMMIT_PUNCT = 5,
  OTOHA_FSM_COMMIT_CAPSLOCK_RAW = 6,
} OtohaFsmCommitKind;

typedef struct OtohaStrView {
  const char *ptr;
  size_t len;
} OtohaStrView;

typedef struct OtohaFsmKeyEvent {
  uint8_t key;
  uint8_t ascii_ch;
  uint8_t mods;
  uint64_t now_us;
} OtohaFsmKeyEvent;

typedef struct OtohaFsmConfig {
  uint8_t page_size;
  bool horizontal_nav;
  bool comma_period_paging;
  bool select_char_brackets;
  bool punct_auto_commit;
  uint8_t punct_auto_commit_mask;
  bool smart_number_punct;
  bool tools_calculator;
  bool tools_unicode;
  bool scheme_uses_semicolon;
  uint8_t cycle_key;
  int32_t hint_delay_ms;
  uint8_t brace_punct_mode;
} OtohaFsmConfig;

typedef struct OtohaFsmOutcome {
  bool consumed;
  bool need_compose;
  bool is_cycle_or_hint;
  bool panel_changed;
  bool need_clear_panel;
  bool need_notify_session_clear;
  bool punct_mode_toggled;
  uint8_t commit_kind;
  bool aborted;
  bool has_forget;
  size_t forget_candidate_idx;
  uint8_t direct_ctx_action;
  uint8_t direct_ctx_ascii;
  uint32_t en_turn_report_chars;
} OtohaFsmOutcome;

typedef struct OtohaFsmComposeReq {
  size_t cycle_index;
  bool allow_hint;
} OtohaFsmComposeReq;

typedef struct OtohaFsmCandidateInput {
  const char *text;
  size_t text_len;
  const char *canonical_text;
  size_t canonical_text_len;
  const char *comment;
  size_t comment_len;
  const char *preedit;
  size_t preedit_len;
  const char *source;
  size_t source_len;
  size_t start;
  size_t end;
  size_t underline_bytes;
  const char *learned_pinyin_key;
  size_t learned_pinyin_key_len;
  const char *learned_word;
  size_t learned_word_len;
} OtohaFsmCandidateInput;

typedef struct OtohaFsmCandidateView {
  OtohaStrView text;
  OtohaStrView canonical_text;
  OtohaStrView comment;
  OtohaStrView preedit;
  OtohaStrView source;
  size_t start;
  size_t end;
  size_t underline_bytes;
  OtohaStrView learned_pinyin_key;
  OtohaStrView learned_word;
} OtohaFsmCandidateView;

typedef struct OtohaFsmPieceView {
  OtohaStrView text;
  OtohaStrView canonical_text;
  OtohaStrView preedit;
  OtohaStrView source;
  size_t code_start;
  size_t code_end;
  size_t candidate_index;
} OtohaFsmPieceView;

typedef struct OtohaFsmStateSummary {
  bool is_composing;
  bool readonly_notice;
  bool ascii_mode;
  bool ascii_punct;
  size_t seg_start;
  size_t cursor;
  size_t selected_idx;
  size_t page_size;
  size_t sentence_count;
  size_t cycle_index;
  bool hint_eligible;
  bool hint_revealed;
  int32_t hint_delay_ms;
  uint64_t keystrokes;
  uint64_t backspaces;
  uint64_t tab_cycles;
  bool saw_hint_shown;
  uint64_t last_abort_keystrokes;
  uint64_t last_abort_backspaces;
  size_t candidates_len;
  size_t confirmed_pieces_len;
} OtohaFsmStateSummary;

typedef struct OtohaFsmCommitView {
  uint8_t kind;
  OtohaStrView body_text;
  OtohaStrView commit_text;
  OtohaStrView canonical_text;
  OtohaStrView trailing_punct;
  OtohaStrView primary_source;
  bool has_candidate_index;
  size_t candidate_index;
  bool was_top1;
  bool punct_auto_commit;
  bool pure_raw_ascii;
  uint64_t keystrokes;
  uint64_t backspaces;
  uint64_t tab_cycles;
  bool saw_hint_shown;
  size_t pieces_len;
  bool has_picked;
} OtohaFsmCommitView;

/** 分配并初始化单个输入上下文的核心交互状态机。 */
OtohaSessionFsm *otoha_fsm_new(void);

/** 物理擦除所有敏感字符串缓冲并释放状态机。 */
void otoha_fsm_free(OtohaSessionFsm *fsm);

/** 返回 ASCII 标点字符在 punct_auto_commit_mask 中对应的位掩码（不在集合内返回 0）。 */
uint8_t otoha_fsm_auto_commit_punct_bit(uint8_t ascii_ch);

void otoha_fsm_clear_composition(OtohaSessionFsm *fsm);
bool otoha_fsm_clear_session(OtohaSessionFsm *fsm);
bool otoha_fsm_clear_privacy_and_quotes(OtohaSessionFsm *fsm);
void otoha_fsm_reset_quotes(OtohaSessionFsm *fsm);
void otoha_fsm_reset_saw_ctrl_a(OtohaSessionFsm *fsm);

bool otoha_fsm_ascii_mode(const OtohaSessionFsm *fsm);
void otoha_fsm_set_ascii_mode(OtohaSessionFsm *fsm, bool ascii_mode);
bool otoha_fsm_ascii_punct(const OtohaSessionFsm *fsm);
void otoha_fsm_set_ascii_punct(OtohaSessionFsm *fsm, bool ascii_punct);

OtohaFsmOutcome otoha_fsm_switch_ascii_mode(OtohaSessionFsm *fsm, bool new_ascii_mode,
                                            bool commit_raw);
void otoha_fsm_toggle_ascii_punct(OtohaSessionFsm *fsm);
uint32_t otoha_fsm_flush_en_turn_chars(OtohaSessionFsm *fsm);
void otoha_fsm_set_selected_idx(OtohaSessionFsm *fsm, size_t idx);
void otoha_fsm_on_forget_succeeded(OtohaSessionFsm *fsm);

/** 核心按键处理入口：推进交互状态并返回扁平 POD 动作结果。 */
OtohaFsmOutcome otoha_fsm_on_key(OtohaSessionFsm *fsm, OtohaFsmKeyEvent ev,
                                 const OtohaFsmConfig *cfg);

/** 选中指定全局索引的候选（支持鼠标点选、快捷键或标点顶屏）。 */
OtohaFsmOutcome otoha_fsm_select_candidate(OtohaSessionFsm *fsm, size_t global_index,
                                           const char *trailing_punct, size_t trailing_len,
                                           bool punct_auto_commit);

/** 发起 compose 前准备请求参数（非轮换/提示刷新时重置 cycle_index 与 hint_revealed）。 */
OtohaFsmComposeReq otoha_fsm_prepare_compose(OtohaSessionFsm *fsm, bool is_cycle_or_hint,
                                             const OtohaFsmConfig *cfg);

/** 应用后端 compose 响应；返回 true 表示应启动停手提示定时器。 */
bool otoha_fsm_apply_compose_response(OtohaSessionFsm *fsm,
                                      bool has_display_preedit,
                                      const char *display_preedit, size_t display_preedit_len,
                                      bool has_prev_syllable_cut, size_t prev_syllable_cut,
                                      const OtohaFsmCandidateInput *candidates,
                                      size_t candidates_len,
                                      size_t sentence_count,
                                      bool hint_eligible, int32_t hint_delay_ms,
                                      bool is_cycle_or_hint,
                                      const OtohaFsmConfig *cfg);

/** 进入离线/繁忙/无模型只读提示态。 */
void otoha_fsm_apply_readonly_notice(OtohaSessionFsm *fsm,
                                     const char *label, size_t label_len,
                                     const char *comment, size_t comment_len);

/** 停手提示定时器到期回调；返回 true 时前端应触发一次轮换/提示刷新 compose。 */
bool otoha_fsm_on_hint_timer_fired(OtohaSessionFsm *fsm);

bool otoha_fsm_state_summary(const OtohaSessionFsm *fsm, OtohaFsmStateSummary *out);
OtohaStrView otoha_fsm_raw_view(const OtohaSessionFsm *fsm);
OtohaStrView otoha_fsm_tail_view(const OtohaSessionFsm *fsm);
OtohaStrView otoha_fsm_confirmed_view(const OtohaSessionFsm *fsm);
OtohaStrView otoha_fsm_display_preedit_view(const OtohaSessionFsm *fsm);
bool otoha_fsm_candidate_at(const OtohaSessionFsm *fsm, size_t idx, OtohaFsmCandidateView *out);
bool otoha_fsm_confirmed_piece_at(const OtohaSessionFsm *fsm, size_t idx, OtohaFsmPieceView *out);
bool otoha_fsm_last_commit(const OtohaSessionFsm *fsm, OtohaFsmCommitView *out);
bool otoha_fsm_last_commit_piece_at(const OtohaSessionFsm *fsm, size_t idx, OtohaFsmPieceView *out);
bool otoha_fsm_last_commit_picked(const OtohaSessionFsm *fsm, OtohaFsmCandidateView *out);

#ifdef __cplusplus
}
#endif

#endif /* OTOHA_SESSION_H */
