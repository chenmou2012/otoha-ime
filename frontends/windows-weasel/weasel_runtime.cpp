// Otoha Windows 小狼毫（Weasel）全局运行态、会话上下文表、上屏遥测监听与分页同步。
//
// 许可证：GPL-3.0-or-later

#include "weasel_runtime.h"

#include <algorithm>

namespace otoha::weasel {

GlobalRuntime g_rt;

void ContextState::reset_cycle() {
  otoha::zeroize_string(cycle_raw);
  otoha::zeroize_string(cycle_confirmed);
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
  otoha::zeroize_string(pending_trailing_commit);
}

void ContextState::clear_all() {
  for (auto& it : last_items) otoha::zeroize_string(it.text);
  last_items.clear();
  last_underline_count = 0;
  otoha::zeroize_string(last_display_preedit);
  last_display_seg_start = 0;
  otoha::zeroize_string(last_display_raw);
  last_key_was_digit = false;
  otoha::zeroize_string(recent_ascii_tail);
  last_prev_syllable_cut = 0;
  has_prev_syllable_cut = false;
  last_cut_seg_start = 0;
  otoha::zeroize_string(last_cut_raw);
  otoha::zeroize_string(cycle_raw);
  otoha::zeroize_string(cycle_confirmed);
  ctx_frozen = false;
  reset_cycle();
  reset_telemetry();
}

bool ContextState::matches_cycle(const std::string& raw, size_t seg_start,
                                 const std::string& conf) const {
  return cycle_sentence_count >= 2 && cycle_raw == raw && cycle_seg_start == seg_start &&
         cycle_confirmed == conf;
}

OtohaContextStore* GlobalRuntime::ensure_ctx_store() {
  if (!ctx_store) {
    ctx_store = otoha_ctx_store_new();
  }
  return ctx_store;
}

bool GlobalRuntime::is_context_allowed(const std::string& app, bool sensitive) const {
  if (!cfg.context_disambiguation_enabled || cfg.privacy_mode || sensitive) {
    return false;
  }
  if (!app.empty() && cfg.is_app_excluded(app)) {
    return false;
  }
  return true;
}

void GlobalRuntime::send_context_warmup(const std::string& app, uint64_t wire_id, bool sensitive) {
  if (!is_context_allowed(app, sensitive) || !ipc.is_connected()) {
    return;
  }
  auto* store = ensure_ctx_store();
  if (!store) return;
  char buf[512];
  const size_t n =
      otoha_ctx_store_focus_in(store, app.data(), app.size(), wire_id, 0, buf, sizeof(buf));
  if (n == 0) return;
  std::string ctx(buf, n);
  std::fill_n(buf, n, '\0');
  J msg = {{"type", "context_warmup"},
           {"session", wire_id},
           {"context_before_cursor", ctx}};
  if (!app.empty()) msg["app"] = app;
  otoha::zeroize_string(ctx);
  std::string payload = msg.dump();
  if (ipc.send_only_ex(payload) != otoha::IpcStatus::Ok) {
    on_disconnect();
  }
  otoha::zeroize_string(payload);
}

void GlobalRuntime::apply_config_json(const J& c, uint64_t ver) {
  const bool prev_priv = cfg.privacy_mode;
  const bool prev_ctx = cfg.context_disambiguation_enabled;
  otoha::apply_config_json(cfg, &config_version, c, ver);
  has_config_snapshot = true;
  if (ctx_store &&
      ((cfg.privacy_mode && !prev_priv) || (!cfg.context_disambiguation_enabled && prev_ctx))) {
    otoha_ctx_store_clear_all(ctx_store);
  }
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
    const otoha::IpcStatus st = ipc.roundtrip_ex(
        "{\"type\":\"get_config\"}", &reply, otoha::IpcClient::config_sync_timeout_ms());
    if (st == otoha::IpcStatus::TimedOut) {
      // 超时时传输层已关闭旧连接（0ms 冷却），先复位同步状态再立即重建连接以保证后续 privacy 同步。
      on_disconnect();
      last_config_poll_us = now;
      return has_config_snapshot && ipc.ensure_connected();
    }
    if (st != otoha::IpcStatus::Ok) {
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

void GlobalRuntime::report_app_mode_event(const std::string& app, bool sensitive, bool is_en,
                                          bool strong) {
  if (app.empty() || sensitive || cfg.privacy_mode || !cfg.auto_app_mode_enabled) return;
  if (cfg.is_app_excluded(app) || !ipc.is_connected()) return;
  J msg = {{"type", "app_mode_event"},
           {"app", app},
           {"mode", is_en ? "en" : "zh"},
           {"strong", strong}};
  if (ipc.send_only_ex(msg.dump()) != otoha::IpcStatus::Ok) {
    on_disconnect();
  }
}

void GlobalRuntime::report_manual_app_mode(const std::string& app, bool sensitive, bool is_en) {
  if (app.empty() || sensitive || cfg.privacy_mode || cfg.is_app_excluded(app)) return;
  if (!ipc.is_connected()) return;
  J msg = {{"type", "app_mode_manual"}, {"app", app}, {"mode", is_en ? "en" : "zh"}};
  if (ipc.send_only_ex(msg.dump()) != otoha::IpcStatus::Ok) {
    on_disconnect();
  }
}

void GlobalRuntime::flush_en_turn_if_pending(ContextState& st) {
  if (st.en_turn.chars == 0) return;
  const uint32_t chars = st.en_turn.chars;
  const bool strong = (st.pending_early_switch == 1);
  otoha_en_turn_flush(&st.en_turn);
  if (chars >= 2 || (strong && chars >= 1)) {
    st.pending_early_switch = 0;
    st.app_had_input = true;
    report_app_mode_event(st.active_app, st.sensitive || st.last_sensitive, true, strong);
  }
}

void GlobalRuntime::apply_app_initial_mode(rime::Context* ctx, ContextState& st) {
  if (!ctx) return;
  flush_en_turn_if_pending(st);
  if (!ctx->input().empty()) {
    ctx->Clear();
    notify_session_clear(st.wire_id);
    st.clear_all();
  }
  st.quotes.reset();
  otoha::zeroize_string(st.recent_ascii_tail);
  st.last_key_was_digit = false;

  (void)ensure_synced(false);
  const std::string prev_app = st.active_app;
  const std::string app = ctx->get_property("client_app");
  if (ctx_store && !prev_app.empty() && prev_app != app) {
    otoha_ctx_store_focus_out(ctx_store, prev_app.data(), prev_app.size(), st.wire_id, 0);
  }
  const bool prop_sensitive = ctx->get_property("otoha_sensitive") == "1";
  const bool sens = st.sensitive || prop_sensitive;
  const bool excl = !app.empty() && cfg.is_app_excluded(app);
  sync_privacy(st, sens, excl);
  if (app.empty() || sens || excl) {
    if (ctx_store && (sens || excl)) {
      otoha_ctx_store_clear_session(ctx_store, app.data(), app.size(), st.wire_id);
    }
    st.active_app.clear();
    st.app_activated_us = 0;
    st.app_had_input = false;
    st.pending_early_switch = 0;
    return;
  }

  const uint64_t now = otoha::monotonic_us();
  st.active_app = app;
  st.app_activated_us = now;
  st.app_had_input = false;
  st.pending_early_switch = 0;

  bool has_target = false;
  bool target_ascii = false;
  if (ipc.is_connected()) {
    J req = {{"type", "app_mode_query"}, {"app", app}};
    std::string reply;
    const otoha::IpcStatus qst =
        ipc.roundtrip_ex(req.dump(), &reply, otoha::IpcClient::config_sync_timeout_ms());
    if (qst == otoha::IpcStatus::Ok) {
      try {
        J res = J::parse(reply);
        const std::string src = res.value("source", "");
        if (src == "default" && !cfg.auto_app_mode_enabled) {
          // 关闭自动学习且无 10 分钟手动留存/固定覆写时，保持当前态。
        } else if (res.contains("mode") && res["mode"].is_string()) {
          const std::string mode = res["mode"].get<std::string>();
          if (mode == "en") {
            target_ascii = true;
            has_target = true;
          } else if (mode == "zh") {
            target_ascii = false;
            has_target = true;
          }
        }
      } catch (...) {
      }
    } else if (qst != otoha::IpcStatus::Ok) {
      on_disconnect();
    }
  }
  if (!has_target) {
    const std::string ov = cfg.lookup_app_mode_override(app);
    if (!ov.empty()) {
      target_ascii = (ov == "en");
      has_target = true;
    }
  }

  if (has_target && ctx->get_option("ascii_mode") != target_ascii) {
    struct BoolGuard {
      bool* flag;
      ~BoolGuard() { *flag = false; }
    };
    st.suppress_mode_observer = true;
    BoolGuard restore_flag{&st.suppress_mode_observer};
    ctx->set_option("ascii_mode", target_ascii);
  }
  send_context_warmup(app, st.wire_id, sens);
}

void GlobalRuntime::handle_focus_out(ContextState& st) {
  flush_en_turn_if_pending(st);
  if (ctx_store && !st.active_app.empty()) {
    otoha_ctx_store_focus_out(ctx_store, st.active_app.data(), st.active_app.size(), st.wire_id, 0);
  }
  if (st.ctx_frozen || !st.last_items.empty()) {
    notify_session_clear(st.wire_id);
  }
  st.saw_ctrl_a = false;
  st.quotes.reset();
  st.active_app.clear();
  st.app_activated_us = 0;
  st.app_had_input = false;
  st.pending_early_switch = 0;
  st.clear_all();
}

void GlobalRuntime::erase_context(rime::Context* ctx) {
  if (!ctx) return;
  const uintptr_t key = reinterpret_cast<uintptr_t>(ctx);
  auto it = contexts.find(key);
  if (it == contexts.end()) return;
  flush_en_turn_if_pending(it->second);
  it->second.commit_conn.disconnect();
  it->second.option_conn.disconnect();
  if (applying_schema_ctx != key) {
    notify_session_clear(it->second.wire_id);
  }
  it->second.clear_all();
  contexts.erase(it);
}

void GlobalRuntime::prune_stale_contexts(uint64_t now_us, uintptr_t keep_key) {
  if (contexts.size() <= kContextPruneThreshold) return;
  for (auto it = contexts.begin(); it != contexts.end();) {
    if (it->first != keep_key && now_us > it->second.last_touched_us &&
        (now_us - it->second.last_touched_us) >= kContextStaleUs) {
      flush_en_turn_if_pending(it->second);
      it->second.commit_conn.disconnect();
      it->second.option_conn.disconnect();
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
      const bool base_private = cur.sensitive || prop_sensitive || g_rt.cfg.privacy_mode ||
                                g_rt.cfg.is_app_excluded(app);
      bool stats_excluded = false;
      for (const auto& rule : g_rt.cfg.stats_excluded_apps) {
        if (otoha::app_id_matches(rule, app)) {
          stats_excluded = true;
          break;
        }
      }
      const bool stats_blocked = base_private || stats_excluded;

      std::string source = "otoha_lex";
      size_t candidate_index = 0;
      size_t non_punct_segs = 0;
      std::string non_punct_text;
      std::string ctx_canonical_commit;
      bool saw_punct_seg = cur.pending_punct_auto_commit;
      bool saw_otoha_word = false;
      bool saw_otoha_alt = false;
      bool saw_otoha_any = false;
      bool saw_user = false;
      bool saw_tool = false;
      J learn_pieces = J::array();
      J trace_pieces = J::array();
      const bool collect_learn = !base_private && g_rt.cfg.learning_enabled;
      const bool collect_trace = !stats_blocked && g_rt.cfg.trace_capture_active;

      if (!context->composition().empty()) {
        for (const auto& seg : context->composition()) {
          if (seg.HasTag("punct")) {
            saw_punct_seg = true;
            if (auto c = seg.GetSelectedCandidate()) {
              ctx_canonical_commit += c->text();
            }
            continue;
          }
          if (auto c = seg.GetSelectedCandidate()) {
            auto genuine = rime::Candidate::GetGenuineCandidate(c);
            const std::string t = genuine->type();
            if (t == "punct") {
              saw_punct_seg = true;
              ctx_canonical_commit += c->text();
              continue;
            }
            if (otoha::is_readonly_notice_type(t)) continue;
            ++non_punct_segs;
            non_punct_text += c->text();
            if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine);
                oc && !oc->canonical_text().empty()) {
              ctx_canonical_commit += oc->canonical_text();
            } else {
              ctx_canonical_commit += c->text();
            }
            candidate_index = seg.selected_index;
            if (t == "otoha_word") saw_otoha_word = true;
            if (t == "otoha_alt") saw_otoha_alt = true;
            if (otoha::is_otoha_neural_source(t)) saw_otoha_any = true;
            if (t == "otoha_user") saw_user = true;
            if (t == "otoha_tool" || t == "otoha_emoji") saw_tool = true;
            if (collect_learn || collect_trace) {
              if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine)) {
                J obj = {{"text", c->text()},
                         {"preedit", oc->canonical_preedit()},
                         {"source", t},
                         {"candidate_index", seg.selected_index}};
                if (!oc->canonical_text().empty()) {
                  obj["canonical_text"] = oc->canonical_text();
                }
                if (collect_learn && collect_trace) {
                  trace_pieces.push_back(obj);
                  learn_pieces.push_back(std::move(obj));
                } else if (collect_learn) {
                  learn_pieces.push_back(std::move(obj));
                } else {
                  trace_pieces.push_back(std::move(obj));
                }
              }
            }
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

      const std::string trailing_commit = cur.pending_trailing_commit;
      const std::string full_committed_text = text + trailing_commit;
      if (!ctx_canonical_commit.empty()) {
        ctx_canonical_commit += trailing_commit;
      }
      const std::string& stat_text = non_punct_text.empty() ? text : non_punct_text;
      const size_t chars = otoha::utf8_count(stat_text);
      const bool should_record = !stat_text.empty() &&
                                 (otoha::has_any_hanzi(stat_text) || source == "otoha_user" ||
                                  source == "otoha_tool");

      const bool is_standalone_punct = saw_punct_seg && non_punct_text.empty();
      const bool trace_allowed = !is_standalone_punct && g_rt.cfg.trace_capture_active &&
                                 !stats_blocked && g_rt.ipc.is_connected() &&
                                 !full_committed_text.empty();
      bool notified_backend = false;
      if (collect_learn && !learn_pieces.empty() && g_rt.ipc.is_connected()) {
        J learn_ev = {{"session", cur.wire_id},
                      {"pieces", std::move(learn_pieces)},
                      {"input_scheme", g_rt.cfg.input_scheme}};
        if (!app.empty()) learn_ev["app"] = app;
        J learn_msg = {{"type", "commit_learn"}, {"event", std::move(learn_ev)}};
        std::string payload = learn_msg.dump();
        if (!g_rt.ipc.send_only(payload)) {
          otoha::zeroize_string(payload);
          g_rt.on_disconnect();
        } else {
          otoha::zeroize_string(payload);
          notified_backend = true;
        }
      }

      if (!stats_blocked && g_rt.cfg.stats_enabled && should_record && g_rt.ipc.is_connected()) {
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
                     {"tab_rescued", cur.tab_cycles > 0 && saw_otoha_alt},
                     {"hint_shown", cur.saw_hint_shown}};
        if (!app.empty()) stat_ev["app"] = app;
        J msg = {{"type", "commit_stats"}, {"event", std::move(stat_ev)}};
        if (!g_rt.ipc.send_only(msg.dump())) {
          g_rt.on_disconnect();
        } else {
          notified_backend = true;
        }
      }

      if (trace_allowed) {
        const bool is_raw = non_punct_text.empty() && !otoha::has_any_hanzi(stat_text);
        const bool was_top1 =
            !is_raw && non_punct_segs <= 1 && (candidate_index == 0 && cur.tab_cycles == 0);
        const char* kind = is_raw ? "raw_ascii"
                                  : (saw_punct_seg ? "punct_auto_commit" : "candidate");
        J tr_ev = {{"session", cur.wire_id},
                   {"input_scheme", g_rt.cfg.input_scheme},
                   {"commit_kind", kind},
                   {"committed_text", full_committed_text},
                   {"pieces", std::move(trace_pieces)},
                   {"was_top1", was_top1},
                   {"keystrokes", cur.keystrokes},
                   {"backspaces", cur.backspaces},
                   {"tab_cycles", cur.tab_cycles},
                   {"tab_rescued", !is_raw && cur.tab_cycles > 0 && saw_otoha_alt}};
        if (!is_raw) tr_ev["candidate_index"] = candidate_index;
        if (!app.empty()) tr_ev["app"] = app;
        if (!ctx_canonical_commit.empty() && ctx_canonical_commit != full_committed_text) {
          tr_ev["canonical_text"] = ctx_canonical_commit;
        }
        J tr_msg = {{"type", "trace_commit"}, {"event", std::move(tr_ev)}};
        std::string payload = tr_msg.dump();
        if (!g_rt.ipc.send_only(payload)) {
          g_rt.on_disconnect();
        }
        otoha::zeroize_string(payload);
      }

      if (!notified_backend) {
        g_rt.notify_session_clear(cur.wire_id);
      }

      const bool has_hanzi = !stat_text.empty() && otoha::has_any_hanzi(stat_text);
      const bool pure_raw_ascii =
          !is_standalone_punct && non_punct_text.empty() && !text.empty() && !has_hanzi;
      if (has_hanzi) {
        const bool strong_zh = (cur.pending_early_switch == -1);
        cur.pending_early_switch = 0;
        cur.app_had_input = true;
        g_rt.report_app_mode_event(cur.active_app, cur.sensitive || prop_sensitive, false,
                                   strong_zh);
      }

      if (g_rt.is_context_allowed(app, cur.sensitive || prop_sensitive) &&
          !full_committed_text.empty()) {
        if (auto* store = g_rt.ensure_ctx_store()) {
          const std::string& to_store =
              ctx_canonical_commit.empty() ? full_committed_text : ctx_canonical_commit;
          const bool was_top1 =
              !pure_raw_ascii && non_punct_segs <= 1 && (candidate_index == 0 && cur.tab_cycles == 0);
          otoha_ctx_store_on_commit(store, app.data(), app.size(), cur.wire_id, to_store.data(),
                                    to_store.size(), was_top1, has_hanzi, 0);
        }
      }
      otoha::zeroize_string(ctx_canonical_commit);

      cur.clear_all();
      if (pure_raw_ascii) {
        otoha::record_recent_ascii_tail(&cur.recent_ascii_tail, text);
      }
    } catch (...) {
    }
  });
  if (!st.option_conn.connected()) {
    st.option_conn = ctx->option_update_notifier().connect(
        [engine, key](rime::Context* context, const std::string& option) {
          if (option != "ascii_mode" && option != "ascii_punct") return;
          try {
            std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
            if (g_rt.applying_schema_ctx == key) return;
            auto it = g_rt.contexts.find(key);
            if (it == g_rt.contexts.end()) return;
            auto& cur = it->second;
            if (cur.suppress_mode_observer || !is_otoha_schema(engine->schema())) return;
            if (option == "ascii_punct") {
              cur.quotes.reset();
              otoha::zeroize_string(cur.recent_ascii_tail);
              cur.last_key_was_digit = false;
              return;
            }
            // 同窗口内临时按 Shift 切英文再切回中文（如输入「“Word”」）不复位引号配对状态，
            // 仅在失焦、切应用、切半角标点或进入敏感/排除应用时复位。
            g_rt.flush_en_turn_if_pending(cur);
            otoha::zeroize_string(cur.recent_ascii_tail);
            cur.last_key_was_digit = false;
            const bool prop_sensitive = context->get_property("otoha_sensitive") == "1";
            const std::string app =
                cur.active_app.empty() ? context->get_property("client_app") : cur.active_app;
            if (!app.empty() && !cur.sensitive && !prop_sensitive &&
                !g_rt.cfg.is_app_excluded(app)) {
              const bool now_ascii = context->get_option("ascii_mode");
              const uint64_t now = otoha::monotonic_us();
              g_rt.report_manual_app_mode(app, false, now_ascii);
              if (!cur.app_had_input && cur.app_activated_us > 0 && now >= cur.app_activated_us &&
                  now - cur.app_activated_us <= otoha::kEarlyAppModeSwitchWindowUs) {
                cur.pending_early_switch = now_ascii ? 1 : -1;
              }
            }
          } catch (...) {
          }
        });
  }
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
  if (const auto* oc = dynamic_cast<const OtohaCandidate*>(genuine.get())) {
    return std::min(oc->underline_bytes(), text.size());
  }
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
  if (!sc || !sc->config()) return;
  if (sc->page_size() == desired) {
    auto& st = get_context_state(ctx, nullptr);
    if (ctx->get_property("client_app") != st.active_app) {
      g_rt.apply_app_initial_mode(ctx, st);
    }
    return;
  }
  const bool was_ascii = ctx->get_option("ascii_mode");
  const bool was_full = ctx->get_option("full_shape");
  const bool was_apunct = ctx->get_option("ascii_punct");
  uint64_t was_wire_id = 0;
  bool was_digit = false;
  bool was_sensitive = false;
  std::string was_active_app;
  uint64_t was_activated_us = 0;
  bool was_had_input = false;
  int was_pending_early = 0;
  otoha::QuoteState was_quotes;
  std::string was_tail;
  if (auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx)); it != g_rt.contexts.end()) {
    // 先刷新待上报英文回合再快照，防止 ApplySchema 内部 erase_context 二次改变 was_had_input/was_pending_early
    g_rt.flush_en_turn_if_pending(it->second);
    was_wire_id = it->second.wire_id;
    was_digit = it->second.last_key_was_digit;
    was_sensitive = it->second.sensitive;
    was_active_app = it->second.active_app;
    was_activated_us = it->second.app_activated_us;
    was_had_input = it->second.app_had_input;
    was_pending_early = it->second.pending_early_switch;
    was_quotes = it->second.quotes;
    was_tail = it->second.recent_ascii_tail;
  }
  struct SchemaApplyGuard {
    uintptr_t* slot;
    ~SchemaApplyGuard() { *slot = 0; }
  };
  g_rt.applying_schema_ctx = reinterpret_cast<uintptr_t>(ctx);
  SchemaApplyGuard apply_guard{&g_rt.applying_schema_ctx};
  sc->config()->SetInt("menu/page_size", desired);
  session->ApplySchema(new rime::Schema(sc->schema_id()));
  ctx = session->context();
  if (ctx) {
    g_rt.applying_schema_ctx = reinterpret_cast<uintptr_t>(ctx);
    ctx->set_option("ascii_mode", was_ascii);
    ctx->set_option("full_shape", was_full);
    ctx->set_option("ascii_punct", was_apunct);
    g_rt.applying_schema_ctx = 0;
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it != g_rt.contexts.end()) {
      // 保留既有 wire_id，避免 ApplySchema 重建 ContextState 后让 SessionContextStore 槽位失联。
      if (was_wire_id != 0) {
        it->second.wire_id = was_wire_id;
      }
      it->second.last_key_was_digit = was_digit;
      it->second.sensitive = was_sensitive;
      it->second.active_app = was_active_app;
      it->second.app_activated_us = was_activated_us;
      it->second.app_had_input = was_had_input;
      it->second.pending_early_switch = was_pending_early;
      it->second.quotes = was_quotes;
      it->second.recent_ascii_tail = was_tail;
      if (ctx->get_property("client_app") != it->second.active_app) {
        g_rt.apply_app_initial_mode(ctx, it->second);
      }
    }
  }
  otoha::zeroize_string(was_tail);
}

}  // namespace otoha::weasel
