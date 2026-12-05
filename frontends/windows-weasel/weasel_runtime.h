// Otoha Windows 小狼毫（Weasel）librime 插件共享运行态与组件注册声明。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include "client_core.h"
#include "ipc_client.h"
#include "otoha_session.h"
#include "preedit_utils.h"

#include <rime/candidate.h>
#include <rime/config.h>
#include <rime/context.h>
#include <rime/engine.h>
#include <rime/registry.h>
#include <rime/schema.h>
#include <rime/service.h>

#include <cstdint>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace otoha::weasel {

using J = nlohmann::json;

/// 携带规范拼音、简体原文与自学习遗忘键的 Rime 候选子类，跨多段组句供本地习惯学习与原地遗忘使用且不干扰预编辑展示。
class OtohaCandidate final : public rime::SimpleCandidate {
 public:
  OtohaCandidate(const std::string& type, size_t start, size_t end, const std::string& text,
                 const std::string& comment, std::string canonical_preedit,
                 std::string canonical_text, std::string learned_pinyin_key = "",
                 std::string learned_word = "", size_t underline_bytes = 0)
      : rime::SimpleCandidate(type, start, end, text, comment),
        canonical_preedit_(std::move(canonical_preedit)),
        canonical_text_(std::move(canonical_text)),
        learned_pinyin_key_(std::move(learned_pinyin_key)),
        learned_word_(std::move(learned_word)),
        underline_bytes_(underline_bytes) {}

  ~OtohaCandidate() override {
    otoha::zeroize_string(text_);
    otoha::zeroize_string(comment_);
    otoha::zeroize_string(preedit_);
    otoha::zeroize_string(canonical_preedit_);
    otoha::zeroize_string(canonical_text_);
    otoha::zeroize_string(learned_pinyin_key_);
    otoha::zeroize_string(learned_word_);
  }

  const std::string& canonical_preedit() const { return canonical_preedit_; }
  const std::string& canonical_text() const { return canonical_text_; }
  const std::string& learned_pinyin_key() const { return learned_pinyin_key_; }
  const std::string& learned_word() const { return learned_word_; }
  size_t underline_bytes() const { return underline_bytes_; }

 private:
  std::string canonical_preedit_;
  std::string canonical_text_;
  std::string learned_pinyin_key_;
  std::string learned_word_;
  size_t underline_bytes_ = 0;
};

struct RenderedItem {
  std::string text;
  size_t start = 0;
  size_t end = 0;
  size_t underline_bytes = 0;
};

struct ContextState {
  uint64_t wire_id = 0;
  uint64_t last_touched_us = 0;
  rime::connection commit_conn;
  rime::connection option_conn;
  bool sensitive = false;
  bool privacy_synced = false;
  bool last_sensitive = false;
  bool last_excluded = false;
  bool ctx_frozen = false;
  bool saw_ctrl_a = false;
  bool last_key_was_digit = false;
  otoha::QuoteState quotes;
  std::string recent_ascii_tail;

  // 按应用自动学习初始中英文态的会话跟踪字段（零明文）
  std::string active_app;
  uint64_t app_activated_us = 0;
  bool app_had_input = false;
  int pending_early_switch = 0;
  OtohaEnTurnState en_turn{};
  bool suppress_mode_observer = false;

  // 当前候选渲染缓存（供下划线查询、统一悬浮/行内预编辑、按音节退格与 Tab 整句轮换复用）
  std::vector<RenderedItem> last_items;
  size_t last_underline_count = 0;
  std::string last_display_preedit;
  size_t last_display_seg_start = 0;
  std::string last_display_raw;
  size_t last_prev_syllable_cut = 0;
  bool has_prev_syllable_cut = false;
  size_t last_cut_seg_start = 0;
  std::string last_cut_raw;
  std::string cycle_raw;
  std::string cycle_confirmed;
  size_t cycle_seg_start = 0;
  size_t cycle_sentence_count = 0;
  size_t cycle_index = 0;
  bool cycle_refresh_pending = false;

  // 低分差 `⇥` 轻提示防抖状态
  bool hint_eligible = false;
  bool hint_revealed = false;
  int hint_delay_ms = 400;
  uint64_t hint_generation = 0;
  int64_t hint_armed_at_us = 0;

  // 本轮上屏周期的纯数字按键遥测（不记录明文按键字符）
  uint64_t keystrokes = 0;
  uint64_t backspaces = 0;
  uint64_t tab_cycles = 0;
  bool saw_hint_shown = false;
  bool pending_punct_auto_commit = false;
  std::string pending_trailing_commit;

  ~ContextState() { clear_all(); }

  void reset_cycle();
  void reset_telemetry();
  void clear_all();
  bool matches_cycle(const std::string& raw, size_t seg_start, const std::string& conf) const;
};

struct GlobalRuntime {
  static constexpr size_t kContextPruneThreshold = 64;
  static constexpr uint64_t kContextStaleUs = 30ULL * 60ULL * 1000000ULL;

  // 保护全部共享状态与 IPC 连接（采用递归锁以兼容同线程 commit_notifier 回调重入）。
  std::recursive_mutex mu;
  bool initialized = false;
  otoha::IpcClient ipc;
  bool connected_synced = false;
  bool has_config_snapshot = false;
  uint64_t config_version = 0;
  uint64_t last_config_poll_us = 0;
  uint64_t next_wire = 1;
  uint64_t next_request = 1;
  otoha::LiveConfig cfg;
  OtohaContextStore* ctx_store = nullptr;
  std::unordered_map<uintptr_t, ContextState> contexts;
  uintptr_t applying_schema_ctx = 0;

  ~GlobalRuntime() {
    if (ctx_store) {
      otoha_ctx_store_free(ctx_store);
      ctx_store = nullptr;
    }
  }

  OtohaContextStore* ensure_ctx_store();
  bool is_context_allowed(const std::string& app, bool sensitive) const;
  void send_context_warmup(const std::string& app, uint64_t wire_id, bool sensitive);
  void apply_config_json(const J& c, uint64_t ver);
  void on_disconnect();
  bool ensure_synced(bool force_poll = false);
  void sync_privacy(ContextState& st, bool sensitive, bool excluded);
  void notify_session_clear(uint64_t wire_id);
  void report_app_mode_event(const std::string& app, bool sensitive, bool is_en, bool strong);
  void report_manual_app_mode(const std::string& app, bool sensitive, bool is_en);
  void flush_en_turn_if_pending(ContextState& st);
  void apply_app_initial_mode(rime::Context* ctx, ContextState& st);
  void handle_focus_out(ContextState& st);
  void erase_context(rime::Context* ctx);
  void prune_stale_contexts(uint64_t now_us, uintptr_t keep_key);
};

extern GlobalRuntime g_rt;

bool is_otoha_schema(rime::Schema* schema);
void attach_commit_observer(rime::Engine* engine, ContextState& st);
ContextState& get_context_state(rime::Context* ctx, rime::Engine* engine = nullptr);
size_t lookup_underline_bytes(const ContextState& st, const rime::an<rime::Candidate>& cand);
void sync_session_page_size_locked(const rime::an<rime::Session>& session);

/// 注册键位处理器、切段器与同步翻译器到 librime 组件表。
void register_otoha_processor(rime::Registry& registry);
void register_otoha_translators(rime::Registry& registry);

}  // namespace otoha::weasel
