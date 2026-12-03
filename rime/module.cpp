// Otoha 跨平台 librime 接入插件（Linux fcitx5-rime 与 Windows 小狼毫共用）。
//
// 许可证：GPL-3.0-or-later
// 职责：将拼音切分、词库检索、神经排序、简繁转换、实用工具与自定义短语统一下沉至 otoha-runtime；
// 本模块负责键位转发、动态字母表切段、同步 compose IPC 候选渲染、下划线字节查询与零明文数值遥测。
// 当 otoha-runtime 离线时不做本地词库兜底，仅显式展示只读提示「OtohaRuntime 离线」。

#include "client_core.h"
#include "ipc_client.h"

#include <rime/candidate.h>
#include <rime/config.h>
#include <rime/context.h>
#include <rime/engine.h>
#include <rime/key_event.h>
#include <rime/menu.h>
#include <rime/processor.h>
#include <rime/registry.h>
#include <rime/schema.h>
#include <rime/segmentation.h>
#include <rime/segmentor.h>
#include <rime/service.h>
#include <rime/translation.h>
#include <rime/translator.h>
#include <rime_api.h>

#include <algorithm>
#include <cctype>
#include <mutex>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#ifndef XK_ISO_Left_Tab
#define XK_ISO_Left_Tab 0xfe20
#endif

#ifdef _WIN32
#define OTOHA_RIME_EXPORT extern "C" __declspec(dllexport)
#else
#define OTOHA_RIME_EXPORT extern "C" __attribute__((visibility("default")))
#endif

using J = nlohmann::json;

namespace {

using otoha::LiveConfig;
using otoha::has_any_hanzi;
using otoha::is_calc_char;
using otoha::is_hex_char;
using otoha::is_otoha_neural_source;
using otoha::is_readonly_notice_type;
using otoha::kConfigPollIntervalUs;
using otoha::kNoModelComment;
using otoha::kNoModelLabel;
using otoha::kNoModelType;
using otoha::kOfflineComment;
using otoha::kOfflineLabel;
using otoha::kOfflineType;
using otoha::utf8_count;
using otoha::utf8_first_char;
using otoha::utf8_last_char;

bool is_modifier_keycode(int kc) {
  return kc == XK_Shift_L || kc == XK_Shift_R || kc == XK_Control_L || kc == XK_Control_R ||
         kc == XK_Alt_L || kc == XK_Alt_R || kc == XK_Super_L || kc == XK_Super_R ||
         kc == XK_Meta_L || kc == XK_Meta_R || kc == XK_Caps_Lock || kc == XK_Num_Lock;
}

int match_cycle_key(const rime::KeyEvent& ev, const std::string& mode) {
  if (mode == "off" || ev.release() || ev.ctrl() || ev.alt() || ev.super()) return 0;
  const int kc = ev.keycode();
  if (mode == "tab") {
    if (kc == XK_ISO_Left_Tab) return -1;
    if (kc == XK_Tab) return ev.shift() ? -1 : 1;
  } else if (mode == "grave") {
    if (kc == XK_asciitilde) return -1;
    if (kc == XK_grave) return ev.shift() ? -1 : 1;
  }
  return 0;
}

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

  // 本轮上屏周期的纯数字按键遥测（绝不记录明文按键字符）
  uint64_t keystrokes = 0;
  uint64_t backspaces = 0;
  uint64_t tab_cycles = 0;
  bool saw_hint_shown = false;
  bool pending_punct_auto_commit = false;

  void reset_cycle() {
    cycle_raw.clear();
    cycle_confirmed.clear();
    cycle_seg_start = 0;
    cycle_sentence_count = 0;
    cycle_index = 0;
    cycle_refresh_pending = false;
    hint_eligible = false;
    hint_revealed = false;
    ++hint_generation;
  }

  void reset_telemetry() {
    keystrokes = 0;
    backspaces = 0;
    tab_cycles = 0;
    saw_hint_shown = false;
    pending_punct_auto_commit = false;
  }

  void clear_all() {
    for (auto& it : last_items) otoha::zeroize_string(it.text);
    last_items.clear();
    last_underline_count = 0;
    last_key_was_digit = false;
    last_prev_syllable_cut = 0;
    has_prev_syllable_cut = false;
    last_cut_seg_start = 0;
    otoha::zeroize_string(last_cut_raw);
    otoha::zeroize_string(cycle_raw);
    otoha::zeroize_string(cycle_confirmed);
    reset_cycle();
    reset_telemetry();
  }

  bool matches_cycle(const std::string& raw, size_t seg_start, const std::string& conf) const {
    return cycle_sentence_count >= 2 && cycle_raw == raw && cycle_seg_start == seg_start &&
           cycle_confirmed == conf;
  }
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
  LiveConfig cfg;
  std::unordered_map<uintptr_t, ContextState> contexts;

  void apply_config_json(const J& c, uint64_t ver) {
    otoha::apply_config_json(cfg, &config_version, c, ver);
  }

  void on_disconnect() {
    connected_synced = false;
    for (auto& [_, st] : contexts) st.privacy_synced = false;
  }

  bool ensure_synced(bool force_poll = false) {
    if (!ipc.is_connected()) on_disconnect();
    if (!ipc.ensure_connected()) return false;

    const uint64_t now = otoha::monotonic_us();
    // 配置变更会随每次 compose 响应自动下发，起句前仅需低频补查即可，避免连续输入频繁多做一次同步往返。
    if (!connected_synced || (force_poll && now - last_config_poll_us >= kConfigPollIntervalUs)) {
      std::string reply;
      if (!ipc.roundtrip("{\"type\":\"get_config\"}", &reply, 20)) {
        on_disconnect();
        return false;
      }
      try {
        J g = J::parse(reply);
        if (g.contains("config")) {
          apply_config_json(g["config"], g.value("config_version", uint64_t(0)));
        }
        connected_synced = true;
        last_config_poll_us = now;
      } catch (...) {
        on_disconnect();
        return false;
      }
    }
    return true;
  }

  void sync_privacy(ContextState& st, bool sensitive, bool excluded) {
    if (st.privacy_synced && st.last_sensitive == sensitive && st.last_excluded == excluded) return;
    st.last_sensitive = sensitive;
    st.last_excluded = excluded;
    if (ipc.is_connected()) {
      J msg = {{"type", "privacy"},
               {"session", st.wire_id},
               {"sensitive", sensitive},
               {"excluded", excluded}};
      if (ipc.send_only(msg.dump())) {
        st.privacy_synced = true;
      } else {
        on_disconnect();
      }
    } else {
      st.privacy_synced = false;
    }
  }

  void notify_session_clear(uint64_t wire_id) {
    if (ipc.is_connected()) {
      J msg = {{"type", "session_clear"}, {"session", wire_id}};
      if (!ipc.send_only(msg.dump())) on_disconnect();
    }
  }

  void erase_context(rime::Context* ctx) {
    if (!ctx) return;
    const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
    auto it = contexts.find(key);
    if (it == contexts.end()) return;
    it->second.commit_conn.disconnect();
    notify_session_clear(it->second.wire_id);
    it->second.clear_all();
    contexts.erase(it);
  }

  void prune_stale_contexts(uint64_t now_us, uintptr_t keep_key) {
    if (contexts.size() <= kContextPruneThreshold) return;
    for (auto it = contexts.begin(); it != contexts.end();) {
      if (it->first != keep_key && now_us > it->second.last_touched_us &&
          (now_us - it->second.last_touched_us) >= kContextStaleUs) {
        it->second.commit_conn.disconnect();
        notify_session_clear(it->second.wire_id);
        it->second.clear_all();
        it = contexts.erase(it);
      } else {
        ++it;
      }
    }
  }
};

GlobalRuntime g_rt;

bool is_otoha_schema(rime::Schema* schema) {
  if (!schema || !schema->config()) return false;
  bool enabled = false;
  schema->config()->GetBool("otoha/enabled", &enabled);
  return enabled;
}

void attach_commit_observer(rime::Engine* engine, ContextState& st) {
  if (!engine || !engine->context() || st.commit_conn.connected()) return;
  rime::Context* ctx = engine->context();
  const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
  st.commit_conn = ctx->commit_notifier().connect([engine, key](rime::Context* context) {
    try {
      std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
      auto it = g_rt.contexts.find(key);
      if (it == g_rt.contexts.end()) return;
      auto& cur = it->second;
      auto* schema = engine->schema();
      if (!is_otoha_schema(schema)) return;

      const std::string text = context->GetCommitText();
      const std::string app = context->get_property("client_app");
      const bool prop_sensitive = context->get_property("otoha_sensitive") == "1";
      const bool privacy_blocked = cur.sensitive || prop_sensitive ||
                                   g_rt.cfg.excluded_apps.count(app) > 0 ||
                                   g_rt.cfg.stats_excluded_apps.count(app) > 0;

      std::string source = "otoha_lex";
      size_t candidate_index = 0;
      std::string non_punct_text;
      bool saw_punct_seg = cur.pending_punct_auto_commit;
      bool saw_otoha_word = false;
      bool saw_otoha_alt = false;
      bool saw_otoha_any = false;
      bool saw_user = false;
      bool saw_tool = false;

      if (!context->composition().empty()) {
        for (const auto& seg : context->composition()) {
          if (seg.HasTag("punct")) {
            saw_punct_seg = true;
            continue;
          }
          if (auto c = seg.GetSelectedCandidate()) {
            const std::string t = rime::Candidate::GetGenuineCandidate(c)->type();
            if (t == "punct") {
              saw_punct_seg = true;
              continue;
            }
            if (is_readonly_notice_type(t)) continue;
            non_punct_text += c->text();
            candidate_index = seg.selected_index;
            if (t == "otoha_word") saw_otoha_word = true;
            if (t == "otoha_alt") saw_otoha_alt = true;
            if (is_otoha_neural_source(t)) saw_otoha_any = true;
            if (t == "otoha_user") saw_user = true;
            if (t == "otoha_tool" || t == "otoha_emoji") saw_tool = true;
          }
        }
        if (saw_user) {
          source = "otoha_user";
        } else if (saw_tool) {
          source = "otoha_tool";
        } else if (saw_otoha_word) {
          source = "otoha_word";
        } else if (saw_otoha_alt) {
          source = "otoha_alt";
        } else if (saw_otoha_any) {
          source = "otoha";
        }
      }

      const std::string& stat_text = non_punct_text.empty() ? text : non_punct_text;
      const size_t chars = utf8_count(stat_text);
      const bool should_record = !stat_text.empty() &&
                                 (has_any_hanzi(stat_text) || source == "otoha_user" ||
                                  source == "otoha_tool");

      if (!privacy_blocked && g_rt.cfg.stats_enabled && should_record && g_rt.ipc.is_connected()) {
        J stat_ev = {{"session", cur.wire_id},
                     {"chars", chars},
                     {"syllables", chars},
                     {"source", source},
                     {"candidate_index", candidate_index},
                     {"input_scheme", g_rt.cfg.input_scheme},
                     {"keystrokes", cur.keystrokes},
                     {"backspaces", cur.backspaces},
                     {"aborts", 0},
                     {"punct_auto_commit", saw_punct_seg},
                     {"tab_cycles", cur.tab_cycles},
                     {"tab_rescued", cur.tab_cycles > 0 && source == "otoha_alt"},
                     {"hint_shown", cur.saw_hint_shown}};
        if (!app.empty()) stat_ev["app"] = app;
        J msg = {{"type", "commit_stats"}, {"event", std::move(stat_ev)}};
        if (!g_rt.ipc.send_only(msg.dump())) g_rt.on_disconnect();
      } else {
        g_rt.notify_session_clear(cur.wire_id);
      }

      cur.clear_all();
    } catch (...) {
    }
  });
}

ContextState& get_context_state(rime::Context* ctx, rime::Engine* engine = nullptr) {
  const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
  const uint64_t now = otoha::monotonic_us();
  g_rt.prune_stale_contexts(now, key);
  auto& st = g_rt.contexts[key];
  if (st.wire_id == 0) st.wire_id = g_rt.next_wire++;
  st.last_touched_us = now;
  if (engine) attach_commit_observer(engine, st);
  return st;
}

/// 静态候选列表翻译器：直接封装 Rust 后端返回的已排序候选集合。
class VecTranslation : public rime::Translation {
 public:
  explicit VecTranslation(std::vector<rime::an<rime::Candidate>> cands)
      : cands_(std::move(cands)) {
    set_exhausted(cands_.empty());
  }

  bool Next() override {
    if (idx_ + 1 < cands_.size()) {
      ++idx_;
      return true;
    }
    set_exhausted(true);
    return false;
  }

  rime::an<rime::Candidate> Peek() override {
    return (idx_ < cands_.size()) ? cands_[idx_] : nullptr;
  }

 private:
  std::vector<rime::an<rime::Candidate>> cands_;
  size_t idx_ = 0;
};

/// 极薄键位处理器：负责 Tab 轮换、以词定字、动态分号/标点/翻页/方向键与纯数字按键计数。
class OtohaProcessor : public rime::Processor {
 public:
  explicit OtohaProcessor(const rime::Ticket& t) : rime::Processor(t) {
    if (!engine_ || !engine_->context() || !is_otoha_schema(engine_->schema())) return;
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    tracked_ctx_ = ctx;
    if (!ctx->get_option("_no_learning")) ctx->set_option("_no_learning", true);
    (void)get_context_state(ctx, engine_);
  }

  ~OtohaProcessor() override {
    if (tracked_ctx_) {
      std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
      g_rt.erase_context(tracked_ctx_);
      tracked_ctx_ = nullptr;
    }
  }

  rime::ProcessResult ProcessKeyEvent(const rime::KeyEvent& key_event) override {
    if (!engine_ || !engine_->context() || !is_otoha_schema(engine_->schema())) return rime::kNoop;
    if (key_event.release()) return rime::kNoop;
    const int kc = key_event.keycode();
    if (is_modifier_keycode(kc)) return rime::kNoop;

    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    tracked_ctx_ = ctx;
    auto& st = get_context_state(ctx, engine_);
    if (ctx->get_option("ascii_mode")) {
      st.last_key_was_digit = false;
      return rime::kNoop;
    }
    const std::string raw = ctx->input();

    // 在每次起句前轻刷新运行时配置（方案、分号键位、数字后半角标点等）。
    // 注意：绝不能在 ProcessKeyEvent 内部调用 ApplySchema，否则会立即销毁当前 Processor 并使
    // ConcreteEngine::ProcessKey 的处理器迭代器失效；每页候选数同步由外部 otoha_rime_sync_page_size 完成。
    if (raw.empty()) {
      (void)g_rt.ensure_synced(true);
      st.reset_cycle();
      st.reset_telemetry();
      if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        const bool is_digit = !key_event.shift() && ((kc >= '0' && kc <= '9') ||
                                                     (kc >= XK_KP_0 && kc <= XK_KP_9));
        if (is_digit) {
          st.last_key_was_digit = true;
          return rime::kNoop;
        }
        if (!ctx->get_option("ascii_punct") && st.last_key_was_digit && (kc == '.' || kc == ':')) {
          st.last_key_was_digit = false;
          if (g_rt.cfg.smart_number_punct) {
            engine_->CommitText(kc == '.' ? "." : ":");
          } else {
            engine_->CommitText(kc == '.' ? "。" : "：");
          }
          return rime::kAccepted;
        }
        st.last_key_was_digit = false;
        // 计算器触发：`=` 在空输入且启用计算器时进入表达式模式
        if (kc == '=' && g_rt.cfg.tools_calculator) {
          ctx->PushInput('=');
          return rime::kAccepted;
        }
        if (kc >= 'a' && kc <= 'z') {
          ++st.keystrokes;
        }
      } else {
        st.last_key_was_digit = false;
      }
      return rime::kNoop;
    }

    // 拦截离线或待机无模型只读提示项，防止用户误按空格或数字把提示文案上屏
    if (ctx->HasMenu()) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        if (is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
          if (kc == XK_space || (kc >= '1' && kc <= '9')) {
            return rime::kAccepted;
          }
        }
      }
    }

    // 统计纯数字按键遥测（含 Ctrl+BackSpace 按音节退格 / Enter 保留已锁定前缀 / Esc 放弃）
    if (kc == XK_BackSpace) {
      ++st.backspaces;
      if (key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        size_t pop_bytes = 1;
        if (ctx->caret_pos() == raw.size() && st.has_prev_syllable_cut && st.last_cut_raw == raw) {
          const size_t seg_start = std::min(st.last_cut_seg_start, raw.size());
          const size_t tail_len = raw.size() - seg_start;
          if (tail_len > 0 && st.last_prev_syllable_cut < tail_len) {
            pop_bytes = tail_len - st.last_prev_syllable_cut;
          }
        }
        ctx->PopInput(pop_bytes);
        return rime::kAccepted;
      }
      return rime::kNoop;
    }
    if ((kc == XK_Return || kc == XK_KP_Enter) && !key_event.ctrl() && !key_event.alt() &&
        !key_event.super() && !ctx->composition().empty()) {
      // 若前段已有锁定汉字（如先选词组后又键入英文尾段），与 Linux 一致输出「已锁定汉字 + 英文尾段」。
      std::string confirmed_prefix;
      size_t confirmed_end = 0;
      for (const auto& s : ctx->composition()) {
        if (s.status >= rime::Segment::kSelected) {
          if (auto c = s.GetSelectedCandidate()) {
            confirmed_prefix += c->text();
            confirmed_end = std::max(confirmed_end, s.end);
          }
        }
      }
      if (!confirmed_prefix.empty()) {
        const std::string tail = raw.substr(std::min(confirmed_end, raw.size()));
        const std::string final_text = confirmed_prefix + tail;
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
        engine_->CommitText(final_text);
        return rime::kAccepted;
      }
    }
    if (kc == XK_Escape) {
      const std::string app = ctx->get_property("client_app");
      const bool blocked = st.sensitive || ctx->get_property("otoha_sensitive") == "1" ||
                           g_rt.cfg.excluded_apps.count(app) > 0 ||
                           g_rt.cfg.stats_excluded_apps.count(app) > 0;
      if (!blocked && g_rt.cfg.stats_enabled && g_rt.ipc.is_connected()) {
        J ev = {{"session", st.wire_id},
                {"keystrokes", st.keystrokes},
                {"backspaces", st.backspaces},
                {"aborts", 1},
                {"input_scheme", g_rt.cfg.input_scheme}};
        if (!app.empty()) ev["app"] = app;
        J msg = {{"type", "key_telemetry"}, {"event", std::move(ev)}};
        if (!g_rt.ipc.send_only(msg.dump())) g_rt.on_disconnect();
      }
      g_rt.notify_session_clear(st.wire_id);
      st.clear_all();
      return rime::kNoop;
    }

    if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
      // 1. 计算器表达式内直接接收数字与运算符
      if (raw[0] == '=' && g_rt.cfg.tools_calculator && is_calc_char(kc)) {
        ctx->PushInput(static_cast<char>(kc));
        return rime::kAccepted;
      }
      // 2. Unicode `u+` 码位输入模式
      if (g_rt.cfg.tools_unicode) {
        if ((raw == "u" || raw == "U") && kc == '+') {
          ctx->PushInput('+');
          return rime::kAccepted;
        }
        if (raw.size() >= 2 && (raw[0] == 'u' || raw[0] == 'U') && raw[1] == '+' &&
            is_hex_char(kc)) {
          ctx->PushInput(static_cast<char>(std::tolower(kc)));
          return rime::kAccepted;
        }
      }
      // 3. 微软/搜狗/紫光/自定义双拼将 `;` 用作韵母键（仅在输入中推入，空输入仍出中文分号）
      if (kc == ';' && g_rt.cfg.scheme_uses_semicolon) {
        ++st.keystrokes;
        ctx->PushInput(';');
        return rime::kAccepted;
      }
      // 4. 编码字母统计
      if ((kc >= 'a' && kc <= 'z') || kc == '\'') {
        ++st.keystrokes;
        return rime::kNoop;
      }
    }

    if (!ctx->HasMenu() || ctx->composition().empty()) return rime::kNoop;
    auto& seg = ctx->composition().back();

    // 5. 动态逗号/句号翻页开关（开启时覆盖标点顶屏，关闭时交由 punctuator 顶屏）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        g_rt.cfg.comma_period_paging && (kc == ',' || kc == '.')) {
      const size_t page_size =
          std::max<size_t>(1, static_cast<size_t>(engine_->schema()->page_size()));
      if (kc == ',') {
        if (seg.selected_index >= page_size) {
          seg.selected_index = ((seg.selected_index / page_size) - 1) * page_size;
          ctx->update_notifier()(ctx);
        }
      } else if (seg.menu) {
        const size_t next_start = ((seg.selected_index / page_size) + 1) * page_size;
        if (seg.menu->Prepare(next_start + 1) > next_start) {
          seg.selected_index = next_start;
          ctx->update_notifier()(ctx);
        }
      }
      return rime::kAccepted;
    }

    // 6. 横排方向键选词（对齐 Linux fcitx5-otoha：横排时左右与上下键均可逐项切换候选；vertical 模式交由 Rime 处理）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        g_rt.cfg.candidate_nav_mode == "horizontal" &&
        (kc == XK_Left || kc == XK_KP_Left || kc == XK_Up || kc == XK_KP_Up ||
         kc == XK_Right || kc == XK_KP_Right || kc == XK_Down || kc == XK_KP_Down)) {
      if (kc == XK_Left || kc == XK_KP_Left || kc == XK_Up || kc == XK_KP_Up) {
        if (seg.selected_index > 0) {
          --seg.selected_index;
          ctx->update_notifier()(ctx);
        }
      } else if (seg.menu) {
        const size_t next_idx = seg.selected_index + 1;
        if (seg.menu->Prepare(next_idx + 1) > next_idx) {
          seg.selected_index = next_idx;
          ctx->update_notifier()(ctx);
        }
      }
      return rime::kAccepted;
    }

    // 7. 原生 `[` / `]` 以词定字（取高亮候选的首字或尾字直接上屏，零 Lua 依赖）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        g_rt.cfg.select_char_brackets && (kc == '[' || kc == ']')) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        const std::string t = rime::Candidate::GetGenuineCandidate(sel)->type();
        if (!is_readonly_notice_type(t) && !sel->text().empty()) {
          std::string picked = (kc == '[') ? utf8_first_char(sel->text()) : utf8_last_char(sel->text());
          if (!picked.empty()) {
            std::string prefix;
            for (const auto& s : ctx->composition()) {
              if (s.end <= seg.start) {
                if (auto c = s.GetSelectedCandidate()) prefix += c->text();
              }
            }
            const std::string final_text = prefix + picked;
            ctx->Clear();
            g_rt.notify_session_clear(st.wire_id);
            st.clear_all();
            engine_->CommitText(final_text);
            return rime::kAccepted;
          }
        }
      }
    }

    // 8. 标点一键顶屏控制（关闭总开关或未勾选该标点时，阻止在编码中直接顶屏）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        !ctx->get_option("ascii_punct") && kc >= 0x20 && kc < 0x7f) {
      std::string kstr(1, static_cast<char>(kc));
      static const std::unordered_set<std::string> kAutoKeys = {",", ".", ";", ":", "!", "?", "\\", "^"};
      if (kAutoKeys.count(kstr) > 0) {
        if (!g_rt.cfg.punct_auto_commit || g_rt.cfg.punct_auto_commit_keys.count(kstr) == 0) {
          return rime::kAccepted;
        }
        st.pending_punct_auto_commit = true;
        return rime::kNoop;
      }
    }

    // 8.5 组句中途输入大写字母 A–Z 或数字 0 时自动上屏当前高亮候选并直出该字符，防止被静默吞掉
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        ((kc >= 'A' && kc <= 'Z') || kc == '0')) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        if (!is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
          ctx->Commit();
          engine_->CommitText(std::string(1, static_cast<char>(kc)));
          st.last_key_was_digit = (kc == '0');
          return rime::kAccepted;
        }
      }
    }

    // 9. Tab / 反引号整句原地轮换
    if (ctx->caret_pos() != raw.size() || seg.end != raw.size() || seg.HasTag("punct")) {
      return rime::kNoop;
    }
    const int dir = match_cycle_key(key_event, g_rt.cfg.sentence_cycle_key);
    if (dir == 0) return rime::kNoop;

    std::string confirmed;
    for (const auto& s : ctx->composition()) {
      if (s.end <= seg.start) {
        if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
      }
    }
    if (!st.matches_cycle(raw, seg.start, confirmed)) return rime::kNoop;

    const size_t n = st.cycle_sentence_count;
    st.cycle_index = (dir > 0) ? ((st.cycle_index + 1) % n) : ((st.cycle_index + n - 1) % n);
    ++st.tab_cycles;
    st.cycle_refresh_pending = true;
    if (ctx->RefreshNonConfirmedComposition()) {
      return rime::kAccepted;
    }
    st.cycle_refresh_pending = false;
    return rime::kNoop;
  }

 private:
  rime::Context* tracked_ctx_ = nullptr;
};

/// 动态字母表切段器：按活跃方案自动兼容全拼、双拼分号、隔音符、计算器与 Unicode 前缀。
class OtohaSegmentor : public rime::Segmentor {
 public:
  explicit OtohaSegmentor(const rime::Ticket& t) : rime::Segmentor(t) {}

  bool Proceed(rime::Segmentation* segmentation) override {
    if (!segmentation || !engine_ || !is_otoha_schema(engine_->schema())) return true;
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    const std::string& input = segmentation->input();
    const size_t j = segmentation->GetCurrentStartPosition();
    if (j >= input.size()) return true;

    size_t k = j;
    if (j == 0 && input[0] == '=' && g_rt.cfg.tools_calculator) {
      k = 1;
      while (k < input.size() && is_calc_char(static_cast<unsigned char>(input[k]))) ++k;
    } else if (j == 0 && input.size() >= 2 && (input[0] == 'u' || input[0] == 'U') &&
               input[1] == '+' && g_rt.cfg.tools_unicode) {
      k = 2;
      while (k < input.size() && is_hex_char(static_cast<unsigned char>(input[k]))) ++k;
    } else {
      for (; k < input.size(); ++k) {
        const char ch = input[k];
        const bool is_alpha = (ch >= 'a' && ch <= 'z');
        const bool is_delim = (k > j && ch == '\'');
        const bool is_semi = (k > j && ch == ';' && g_rt.cfg.scheme_uses_semicolon);
        if (!is_alpha && !is_delim && !is_semi) break;
      }
    }

    if (k > j) {
      rime::Segment seg(j, k);
      seg.tags.insert("otoha_abc");
      seg.tags.insert("abc");
      segmentation->AddSegment(seg);
    }
    return true;
  }
};

/// 极薄同步翻译器：将原始编码段直送 otoha-runtime `compose`；离线时显式返回只读离线提示。
class OtohaTranslator : public rime::Translator {
 public:
  explicit OtohaTranslator(const rime::Ticket& t) : rime::Translator(t) {}

  rime::an<rime::Translation> Query(const std::string& input,
                                    const rime::Segment& segment) override {
    if (!engine_ || !engine_->context() || !is_otoha_schema(engine_->schema())) return nullptr;
    if (!segment.HasTag("otoha_abc") || input.empty()) return nullptr;

    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    auto& st = get_context_state(ctx, engine_);
    st.last_items.clear();
    st.last_underline_count = 0;

    const std::string& full_raw = ctx->input();
    const std::string app = ctx->get_property("client_app");
    const bool prop_sensitive = ctx->get_property("otoha_sensitive") == "1";
    const bool is_sensitive = st.sensitive || prop_sensitive;
    if (is_sensitive) {
      g_rt.sync_privacy(st, true, false);
      st.clear_all();
      return nullptr;
    }

    if (!g_rt.ensure_synced(false)) {
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }

    const bool is_excluded = g_rt.cfg.excluded_apps.count(app) > 0;
    g_rt.sync_privacy(st, false, is_excluded);
    if (is_excluded) {
      st.clear_all();
      return nullptr;
    }

    std::string confirmed;
    for (const auto& s : ctx->composition()) {
      if (s.end <= segment.start) {
        if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
      }
    }

    const bool is_cycle_refresh = st.cycle_refresh_pending;
    st.cycle_refresh_pending = false;
    size_t req_cycle_idx = 0;
    bool req_allow_hint = (g_rt.cfg.sentence_cycle_hint_delay_ms == 0);
    if (is_cycle_refresh && st.matches_cycle(full_raw, segment.start, confirmed)) {
      req_cycle_idx = st.cycle_index;
      req_allow_hint = st.hint_revealed || req_allow_hint;
    } else {
      st.cycle_index = 0;
      st.hint_revealed = false;
    }

    const uint64_t req_id = g_rt.next_request++;
    J msg = {{"type", "compose"},
             {"version", 1},
             {"session", st.wire_id},
             {"request", req_id},
             {"raw", input},
             {"seg_start", segment.start},
             {"confirmed", confirmed},
             {"full_raw", full_raw},
             {"cycle_index", req_cycle_idx},
             {"allow_hint", req_allow_hint},
             {"client_config_version", g_rt.config_version}};
    if (!app.empty()) msg["app"] = app;

    std::string reply_line;
    const int timeout_ms = otoha::IpcClient::sync_timeout_ms_for_syllables(
        std::max<size_t>(2, input.size() / 2));
    if (!g_rt.ipc.roundtrip(msg.dump(), &reply_line, timeout_ms)) {
      g_rt.on_disconnect();
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }

    try {
      J res = J::parse(reply_line);
      otoha::zeroize_string(reply_line);
      if (res.value("version", 0) != 1 || res.value("request", uint64_t(0)) != req_id) {
        g_rt.ipc.disconnect(250000ULL);
        g_rt.on_disconnect();
        st.reset_cycle();
        return build_offline_translation(segment, input);
      }
      if (res.contains("config") && res["config"].is_object()) {
        g_rt.apply_config_json(res["config"], res.value("config_version", uint64_t(0)));
      } else if (res.contains("config_version") && res["config_version"].is_number_unsigned()) {
        g_rt.config_version = res["config_version"].get<uint64_t>();
      }
      if (res.contains("error") && !res["error"].is_null()) {
        const std::string err = res["error"].get<std::string>();
        if (err == "no_model") {
          st.reset_cycle();
          return build_notice_translation(segment, input, kNoModelType, kNoModelLabel,
                                          kNoModelComment);
        }
        if (err == "lexicon_unavailable") {
          return build_offline_translation(segment, input);
        }
        st.reset_cycle();
        return nullptr;
      }

      const size_t scount = res.value("sentence_count", size_t(0));
      const bool hint_ok = res.value("hint_eligible", false);
      const int hint_delay = std::clamp(
          res.value("hint_delay_ms", g_rt.cfg.sentence_cycle_hint_delay_ms), 0, 2000);
      if (scount >= 2) {
        st.cycle_raw = full_raw;
        st.cycle_confirmed = confirmed;
        st.cycle_seg_start = segment.start;
        st.cycle_sentence_count = scount;
        st.hint_eligible = hint_ok;
        st.hint_delay_ms = hint_delay;
        if (!is_cycle_refresh) {
          st.hint_revealed = hint_ok && (hint_delay == 0);
          ++st.hint_generation;
        }
        if (st.hint_revealed) st.saw_hint_shown = true;
      } else {
        st.reset_cycle();
      }

      const std::string display_preedit =
          (res.contains("display_preedit") && res["display_preedit"].is_string() &&
           !res["display_preedit"].get_ref<const std::string&>().empty())
              ? res["display_preedit"].get<std::string>()
              : input;

      if (res.contains("prev_syllable_cut") && res["prev_syllable_cut"].is_number_unsigned()) {
        st.last_prev_syllable_cut = res["prev_syllable_cut"].get<size_t>();
        st.has_prev_syllable_cut = true;
        st.last_cut_seg_start = segment.start;
        st.last_cut_raw = full_raw;
      } else {
        st.last_prev_syllable_cut = 0;
        st.has_prev_syllable_cut = false;
        st.last_cut_seg_start = 0;
        otoha::zeroize_string(st.last_cut_raw);
      }

      // 悬浮窗编码行统一使用 display_preedit（全拼切分原串、双拼展示全拼展开），清空分段 prompt。
      for (auto& seg_mut : ctx->composition()) {
        if (seg_mut.start == segment.start && seg_mut.end == segment.end) {
          seg_mut.prompt.clear();
        }
      }

      std::vector<rime::an<rime::Candidate>> cands;
      if (res.contains("candidates") && res["candidates"].is_array()) {
        const auto& arr = res["candidates"];
        cands.reserve(arr.size());
        st.last_items.reserve(arr.size());
        double quality = 1e6;
        for (const auto& item : arr) {
          std::string text = item.value("text", "");
          if (text.empty()) continue;
          std::string comment = item.value("comment", "");
          std::string source = item.value("source", "otoha_lex");
          const size_t c_start = item.value("start", segment.start);
          const size_t c_end = item.value("end", segment.end);
          const size_t ul_bytes = item.value("underline_bytes", size_t(0));
          auto cand = rime::New<rime::SimpleCandidate>(source, c_start, c_end, text, comment);
          cand->set_preedit(display_preedit);
          cand->set_quality(quality);
          quality -= 1.0;
          cands.push_back(std::move(cand));
          st.last_items.push_back({std::move(text), c_start, c_end, ul_bytes});
          if (ul_bytes > 0) ++st.last_underline_count;
        }
      }
      if (cands.empty()) return nullptr;
      return rime::New<VecTranslation>(std::move(cands));
    } catch (...) {
      otoha::zeroize_string(reply_line);
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }
  }

 private:
  static rime::an<rime::Translation> build_notice_translation(const rime::Segment& segment,
                                                              const std::string& input,
                                                              const char* type,
                                                              const char* label,
                                                              const char* comment) {
    auto cand = rime::New<rime::SimpleCandidate>(type, segment.start, segment.end, label, comment);
    cand->set_preedit(input);
    cand->set_quality(1e6);
    std::vector<rime::an<rime::Candidate>> one;
    one.push_back(std::move(cand));
    return rime::New<VecTranslation>(std::move(one));
  }

  static rime::an<rime::Translation> build_offline_translation(const rime::Segment& segment,
                                                               const std::string& input) {
    return build_notice_translation(segment, input, kOfflineType, kOfflineLabel, kOfflineComment);
  }
};

size_t lookup_underline_bytes(const ContextState& st, const rime::an<rime::Candidate>& cand) {
  if (!cand || !g_rt.cfg.candidate_underline) return 0;
  const auto genuine = rime::Candidate::GetGenuineCandidate(cand);
  if (!genuine || !is_otoha_neural_source(genuine->type())) return 0;
  const std::string& text = cand->text();
  const size_t start = cand->start();
  const size_t end = cand->end();
  for (const auto& item : st.last_items) {
    if (item.text == text && item.start == start && item.end == end) {
      return std::min(item.underline_bytes, text.size());
    }
  }
  return text.size();
}

/// 将 UTF-8 字符串前 `byte_len` 字节转换为 UTF-16 码元个数（供 Windows DirectWrite SetUnderline 精准定位）。
size_t utf8_prefix_to_utf16_len(const std::string& s, size_t byte_len) {
  const size_t limit = std::min(byte_len, s.size());
  size_t i = 0;
  size_t u16 = 0;
  while (i < limit) {
    const unsigned char c = static_cast<unsigned char>(s[i]);
    if (c < 0x80) {
      i += 1;
      u16 += 1;
    } else if ((c & 0xE0) == 0xC0) {
      i += 2;
      u16 += 1;
    } else if ((c & 0xF0) == 0xE0) {
      i += 3;
      u16 += 1;
    } else if ((c & 0xF8) == 0xF0) {
      i += 4;
      u16 += 2;
    } else {
      i += 1;
      u16 += 1;
    }
  }
  return u16;
}

/// 在 RimeProcessKey 外部安全同步当前会话 Schema 的每页候选数量。
/// ApplySchema 会重建 Engine 内全部 Processor（触发旧 OtohaProcessor 析构并重置 ContextState），
/// 因此必须在 ProcessKey 调用栈之外执行，并在重建后恢复用户的中英文、全半角与数字前导状态。
void sync_session_page_size_locked(const rime::an<rime::Session>& session) {
  if (!session) return;
  auto* ctx = session->context();
  if (!ctx || !ctx->input().empty() || !is_otoha_schema(session->schema())) return;
  if (!g_rt.ensure_synced(true)) return;
  const int desired = std::clamp(g_rt.cfg.candidate_page_size, 3, 9);
  auto* sc = session->schema();
  if (!sc || !sc->config() || sc->page_size() == desired) return;
  const bool was_ascii = ctx->get_option("ascii_mode");
  const bool was_full = ctx->get_option("full_shape");
  const bool was_apunct = ctx->get_option("ascii_punct");
  bool was_digit = false;
  bool was_sensitive = false;
  if (auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx)); it != g_rt.contexts.end()) {
    was_digit = it->second.last_key_was_digit;
    was_sensitive = it->second.sensitive;
  }
  sc->config()->SetInt("menu/page_size", desired);
  session->ApplySchema(new rime::Schema(sc->schema_id()));
  ctx = session->context();
  if (ctx) {
    ctx->set_option("ascii_mode", was_ascii);
    ctx->set_option("full_shape", was_full);
    ctx->set_option("ascii_punct", was_apunct);
    if (auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx)); it != g_rt.contexts.end()) {
      it->second.last_key_was_digit = was_digit;
      it->second.sensitive = was_sensitive;
    }
  }
}

}  // namespace

static void rime_otoha_initialize() {
  std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
  if (g_rt.initialized) return;
  auto& r = rime::Registry::instance();
  r.Register("otoha_processor", new rime::Component<OtohaProcessor>);
  r.Register("otoha_segmentor", new rime::Component<OtohaSegmentor>);
  r.Register("otoha_translator", new rime::Component<OtohaTranslator>);
  g_rt.initialized = true;
  // 前端模块加载时异步探测本地推理守护进程；若未运行则在后台自动尝试拉起（失败超过 3 次发送系统通知），
  // 既避免首键冷启动延迟，又与 Otoha Studio 窗口生命周期解耦。
  otoha::start_runtime_bootstrap_async();
}

static void rime_otoha_finalize() {
  std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
  for (auto& [_, st] : g_rt.contexts) {
    st.commit_conn.disconnect();
    st.clear_all();
  }
  g_rt.contexts.clear();
  g_rt.ipc.disconnect(0);
  g_rt.connected_synced = false;
  g_rt.initialized = false;
}

RIME_REGISTER_MODULE(otoha)

/// 轻量 C ABI 导出：供 Windows Weasel 直接查询当前候选页每项的神经下划线 UTF-16 长度。
OTOHA_RIME_EXPORT size_t otoha_rime_page_underlines_utf16(uintptr_t id, size_t offset, size_t count,
                                                          size_t* out_utf16_lens) noexcept {
  if (!out_utf16_lens || count == 0) return 0;
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    const size_t n = std::min<size_t>(count, 64);
    for (size_t i = 0; i < n; ++i) out_utf16_lens[i] = 0;
    auto session = rime::Service::instance().GetSession(id);
    if (!session) return 0;
    auto* sc = session->schema();
    if (!is_otoha_schema(sc)) return 0;
    bool underline_enabled = true;
    if (sc && sc->config()) {
      sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
    }
    if (!underline_enabled || !g_rt.cfg.candidate_underline) return n;
    auto* ctx = session->context();
    if (!ctx || ctx->composition().empty()) return n;
    auto menu = ctx->composition().back().menu;
    if (!menu) return n;
    auto& st = get_context_state(ctx, nullptr);
    for (size_t i = 0; i < n; ++i) {
      if (auto c = menu->GetCandidateAt(offset + i)) {
        const size_t ul_bytes = lookup_underline_bytes(st, c);
        if (ul_bytes > 0) {
          out_utf16_lens[i] = utf8_prefix_to_utf16_len(c->text(), ul_bytes);
        }
      }
    }
    return n;
  } catch (...) {
    return 0;
  }
}

/// 轻量 C ABI 导出：窗口失焦时清理会话缓存与数字后标点状态，保持与 Linux 端一致的零残留行为。
OTOHA_RIME_EXPORT void otoha_rime_focus_out(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session) return;
    auto* ctx = session->context();
    if (!ctx) return;
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it != g_rt.contexts.end()) {
      g_rt.notify_session_clear(it->second.wire_id);
      it->second.clear_all();
    }
  } catch (...) {
  }
}

/// 轻量 C ABI 导出：在 RimeProcessKey 外部热同步每页候选数（供 Windows Weasel 按键前与聚焦时调用）。
OTOHA_RIME_EXPORT void otoha_rime_sync_page_size(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    sync_session_page_size_locked(rime::Service::instance().GetSession(id));
  } catch (...) {
  }
}

OTOHA_RIME_EXPORT const char* otoha_rime_call(uintptr_t id, const char* message) noexcept {
  static thread_local std::string reply;
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    J arg = J::parse(message);
    const auto op = arg.at("op").get<std::string>();
    J out = {{"ok", true}};
    if (op == "initialize") {
      // 放宽至 librime 1.x 主版本兼容，避免滚动升级导致无谓拒载
      const std::string ver(rime_get_api()->get_version());
      if (ver.rfind("1.", 0) != 0) throw std::runtime_error("librime ABI 不兼容");
      rime_otoha_initialize();
    } else if (op == "finalize") {
      rime_otoha_finalize();
    } else {
      auto session = rime::Service::instance().GetSession(id);
      if (!session) throw std::runtime_error("会话不可用");
      auto* ctx = session->context();
      auto& st = get_context_state(ctx, nullptr);
      if (op == "set_privacy") {
        const bool sensitive = arg.value("sensitive", false);
        st.sensitive = sensitive;
        ctx->set_property("otoha_sensitive", sensitive ? "1" : "0");
        if (sensitive) {
          g_rt.sync_privacy(st, true, false);
          st.clear_all();
        } else {
          sync_session_page_size_locked(session);
        }
      } else if (op == "focus_out") {
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
      } else if (op == "hint_state") {
        const bool pending = st.hint_eligible && !st.hint_revealed && st.hint_delay_ms > 0 &&
                             st.cycle_index == 0 && !ctx->input().empty() &&
                             ctx->caret_pos() == ctx->input().size();
        out = {{"ok", true},
               {"pending", pending},
               {"delay_ms", st.hint_delay_ms},
               {"generation", st.hint_generation}};
      } else if (op == "reveal_hint") {
        const uint64_t req_gen = arg.value("generation", uint64_t(0));
        bool revealed = false;
        if (st.hint_eligible && !st.hint_revealed && st.hint_generation == req_gen &&
            st.cycle_index == 0 && !ctx->input().empty() &&
            ctx->caret_pos() == ctx->input().size() && !ctx->composition().empty()) {
          const auto& last_seg = ctx->composition().back();
          if (last_seg.end == ctx->input().size() && !last_seg.HasTag("punct")) {
            std::string confirmed;
            for (const auto& s : ctx->composition()) {
              if (s.end <= last_seg.start) {
                if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
              }
            }
            if (st.matches_cycle(ctx->input(), last_seg.start, confirmed)) {
              st.hint_revealed = true;
              st.saw_hint_shown = true;
              st.cycle_refresh_pending = true;
              if (ctx->RefreshNonConfirmedComposition()) {
                revealed = true;
              } else {
                st.hint_revealed = false;
                st.cycle_refresh_pending = false;
              }
            }
          }
        }
        out = {{"ok", true}, {"revealed", revealed}};
      } else if (op == "underline_count") {
        out["count"] = st.last_underline_count;
      } else if (op == "page_underlines") {
        const size_t offset = arg.value("offset", size_t(0));
        const size_t count = std::min<size_t>(arg.value("count", size_t(0)), 64);
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        J flags = J::array();
        J underline_bytes = J::array();
        auto menu = (!ctx->composition().empty()) ? ctx->composition().back().menu : nullptr;
        for (size_t i = 0; i < count; ++i) {
          size_t ul_bytes = 0;
          if (underline_enabled && menu) {
            if (auto c = menu->GetCandidateAt(offset + i)) {
              ul_bytes = lookup_underline_bytes(st, c);
            }
          }
          flags.push_back(ul_bytes > 0);
          underline_bytes.push_back(ul_bytes);
        }
        out["flags"] = std::move(flags);
        out["underline_bytes"] = std::move(underline_bytes);
      } else if (op == "is_neural") {
        const size_t index = arg.value("index", size_t(0));
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        size_t ul_bytes = 0;
        if (underline_enabled && !ctx->composition().empty() && ctx->composition().back().menu) {
          if (auto c = ctx->composition().back().menu->GetCandidateAt(index)) {
            ul_bytes = lookup_underline_bytes(st, c);
          }
        }
        out["neural"] = (ul_bytes > 0);
        out["underline_bytes"] = ul_bytes;
      } else if (op == "selection") {
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        auto c = ctx->GetSelectedCandidate();
        const int index = arg.value("index", -1);
        if (index >= 0 && !ctx->composition().empty() && ctx->composition().back().menu) {
          c = ctx->composition().back().menu->GetCandidateAt(index);
        }
        if (c) {
          out = {{"text", c->text()},
                 {"source", rime::Candidate::GetGenuineCandidate(c)->type()},
                 {"comment", c->comment()},
                 {"start", c->start()},
                 {"end", c->end()},
                 {"underline_bytes", underline_enabled ? lookup_underline_bytes(st, c) : size_t(0)}};
        }
      } else {
        throw std::runtime_error("未知模块操作");
      }
    }
    reply = out.dump();
  } catch (const std::exception&) {
    reply = "{\"ok\":false}";
  }
  return reply.c_str();
}
