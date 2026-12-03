// Otoha Windows 小狼毫（Weasel）librime 插件共享运行态与组件注册声明。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include "client_core.h"
#include "ipc_client.h"
#include "preedit_utils.h"

#include <rime/candidate.h>
#include <rime/config.h>
#include <rime/context.h>
#include <rime/engine.h>
#include <rime/registry.h>
#include <rime/schema.h>
#include <rime/service.h>

#include <cstdint>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace otoha::weasel {

using J = nlohmann::json;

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
  bool sensitive = false;
  bool privacy_synced = false;
  bool last_sensitive = false;
  bool last_excluded = false;
  bool last_key_was_digit = false;

  // 当前候选渲染缓存（供下划线查询、按音节退格与 Tab 整句轮换复用）
  std::vector<RenderedItem> last_items;
  size_t last_underline_count = 0;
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

  // 本轮上屏周期的纯数字按键遥测（不记录明文按键字符）
  uint64_t keystrokes = 0;
  uint64_t backspaces = 0;
  uint64_t tab_cycles = 0;
  bool saw_hint_shown = false;
  bool pending_punct_auto_commit = false;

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
  uint64_t config_version = 0;
  uint64_t last_config_poll_us = 0;
  uint64_t next_wire = 1;
  uint64_t next_request = 1;
  otoha::LiveConfig cfg;
  std::unordered_map<uintptr_t, ContextState> contexts;

  void apply_config_json(const J& c, uint64_t ver);
  void on_disconnect();
  bool ensure_synced(bool force_poll = false);
  void sync_privacy(ContextState& st, bool sensitive, bool excluded);
  void notify_session_clear(uint64_t wire_id);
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
