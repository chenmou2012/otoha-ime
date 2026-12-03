// Otoha Windows 小狼毫（Weasel）全局运行态、会话上下文表、上屏遥测监听与分页同步。
//
// 许可证：GPL-3.0-or-later

#include "weasel_runtime.h"

#include <algorithm>

namespace otoha::weasel {

GlobalRuntime g_rt;

void ContextState::reset_cycle() {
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

void ContextState::reset_telemetry() {
  keystrokes = 0;
  backspaces = 0;
  tab_cycles = 0;
  saw_hint_shown = false;
  pending_punct_auto_commit = false;
}

void ContextState::clear_all() {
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

bool ContextState::matches_cycle(const std::string& raw, size_t seg_start,
                                 const std::string& conf) const {
  return cycle_sentence_count >= 2 && cycle_raw == raw && cycle_seg_start == seg_start &&
         cycle_confirmed == conf;
}

void GlobalRuntime::apply_config_json(const J& c, uint64_t ver) {
  otoha::apply_config_json(cfg, &config_version, c, ver);
}

void GlobalRuntime::on_disconnect() {
  connected_synced = false;
  for (auto& [_, st] : contexts) st.privacy_synced = false;
}

bool GlobalRuntime::ensure_synced(bool force_poll) {
  if (!ipc.is_connected()) on_disconnect();
  if (!ipc.ensure_connected()) return false;

  const uint64_t now = otoha::monotonic_us();
  // 配置变更会随每次 compose 响应自动下发，起句前仅需低频补查即可，避免连续输入频繁多做一次同步往返。
  if (!connected_synced ||
      (force_poll && now - last_config_poll_us >= otoha::kConfigPollIntervalUs)) {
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

void GlobalRuntime::sync_privacy(ContextState& st, bool sensitive, bool excluded) {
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

void GlobalRuntime::notify_session_clear(uint64_t wire_id) {
  if (ipc.is_connected()) {
    J msg = {{"type", "session_clear"}, {"session", wire_id}};
    if (!ipc.send_only(msg.dump())) on_disconnect();
  }
}

void GlobalRuntime::erase_context(rime::Context* ctx) {
  if (!ctx) return;
  const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
  auto it = contexts.find(key);
  if (it == contexts.end()) return;
  it->second.commit_conn.disconnect();
  notify_session_clear(it->second.wire_id);
  it->second.clear_all();
  contexts.erase(it);
}

void GlobalRuntime::prune_stale_contexts(uint64_t now_us, uintptr_t keep_key) {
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
            if (otoha::is_readonly_notice_type(t)) continue;
            non_punct_text += c->text();
            candidate_index = seg.selected_index;
            if (t == "otoha_word") saw_otoha_word = true;
            if (t == "otoha_alt") saw_otoha_alt = true;
            if (otoha::is_otoha_neural_source(t)) saw_otoha_any = true;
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
      const size_t chars = otoha::utf8_count(stat_text);
      const bool should_record = !stat_text.empty() &&
                                 (otoha::has_any_hanzi(stat_text) || source == "otoha_user" ||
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

ContextState& get_context_state(rime::Context* ctx, rime::Engine* engine) {
  const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
  const uint64_t now = otoha::monotonic_us();
  g_rt.prune_stale_contexts(now, key);
  auto& st = g_rt.contexts[key];
  if (st.wire_id == 0) st.wire_id = g_rt.next_wire++;
  st.last_touched_us = now;
  if (engine) attach_commit_observer(engine, st);
  return st;
}

size_t lookup_underline_bytes(const ContextState& st, const rime::an<rime::Candidate>& cand) {
  if (!cand || !g_rt.cfg.candidate_underline) return 0;
  const auto genuine = rime::Candidate::GetGenuineCandidate(cand);
  if (!genuine || !otoha::is_otoha_neural_source(genuine->type())) return 0;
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
    if (auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
        it != g_rt.contexts.end()) {
      it->second.last_key_was_digit = was_digit;
      it->second.sensitive = was_sensitive;
    }
  }
}

}  // namespace otoha::weasel
