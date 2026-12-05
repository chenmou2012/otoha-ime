// Otoha Windows 小狼毫（Weasel）键位处理器：Tab 轮换、以词定字、动态分号/标点/翻页与方向键。
//
// 许可证：GPL-3.0-or-later

#include "weasel_runtime.h"

#include <rime/key_event.h>
#include <rime/menu.h>
#include <rime/processor.h>

#include <algorithm>
#include <cctype>

#ifndef XK_ISO_Left_Tab
#define XK_ISO_Left_Tab 0xfe20
#endif

namespace otoha::weasel {
namespace {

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

/// 前置观察处理器：置于 ascii_composer 之前，仅同步隐私态、应用初始模式与英文回合计数，
/// 对所有按键一律返回 kNoop，确保 ascii_composer 完整观测 Shift 按下、组合键与抬起事件，
/// 避免 Shift+引号/冒号/大写字母等组合键被吞后误触发单按 Shift 切英文。
class OtohaPreProcessor : public rime::Processor {
 public:
  explicit OtohaPreProcessor(const rime::Ticket& t) : rime::Processor(t) {
    if (!engine_ || !engine_->context() || !is_otoha_schema(engine_->schema())) return;
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    tracked_ctx_ = ctx;
    if (!ctx->get_option("_no_learning")) ctx->set_option("_no_learning", true);
    (void)get_context_state(ctx, engine_);
  }

  ~OtohaPreProcessor() override {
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

    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    tracked_ctx_ = ctx;
    auto& st = get_context_state(ctx, engine_);
    st.pending_punct_auto_commit = false;

    // 密码框或排除应用直接短接透传并清零本地缓冲（与 Linux fcitx5-otoha 行为对齐）
    const std::string cur_app = ctx->get_property("client_app");
    const bool sens = st.sensitive || ctx->get_property("otoha_sensitive") == "1";
    const bool excl = !cur_app.empty() && g_rt.cfg.is_app_excluded(cur_app);
    if (sens || excl) {
      g_rt.sync_privacy(st, sens, excl);
      if (g_rt.ctx_store) {
        otoha_ctx_store_clear_session(g_rt.ctx_store, cur_app.data(), cur_app.size(), st.wire_id);
      }
      st.quotes.reset();
      st.en_turn = {};
      st.pending_early_switch = 0;
      st.active_app.clear();
      otoha::zeroize_string(st.recent_ascii_tail);
      if (!ctx->input().empty()) {
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
      }
      return rime::kNoop;
    }

    if (cur_app != st.active_app) {
      g_rt.apply_app_initial_mode(ctx, st);
    }
    if (is_modifier_keycode(kc)) return rime::kNoop;

    // 若上一轮组句经退格/删除清空了原始编码而未触发提交或 Esc，则复位前文冻结标志并通知后端清会话。
    if (ctx->input().empty() && st.ctx_frozen) {
      st.ctx_frozen = false;
      st.reset_cycle();
      st.reset_telemetry();
      g_rt.notify_session_clear(st.wire_id);
    }

    // 空预编辑态统一同步前文状态机（Enter 归档、裸 BackSpace 弹尾、方向/粘贴/全选删清草稿与英文直出）
    if (ctx->input().empty() && g_rt.is_context_allowed(cur_app, sens)) {
      if (auto* store = g_rt.ensure_ctx_store()) {
        const bool ctrl_only =
            key_event.ctrl() && !key_event.alt() && !key_event.super() && !key_event.shift();
        const bool has_alt_super = key_event.alt() || key_event.super();
        if (ctrl_only && (kc == 'a' || kc == 'A')) {
          st.saw_ctrl_a = true;
        } else {
          const bool was_ctrl_a = st.saw_ctrl_a;
          st.saw_ctrl_a = false;
          if (!has_alt_super && (kc == XK_Return || kc == XK_KP_Enter)) {
            otoha_ctx_store_on_enter(store, cur_app.data(), cur_app.size(), st.wire_id, 0);
          } else if (!has_alt_super && kc == XK_BackSpace) {
            if (key_event.ctrl() || was_ctrl_a) {
              otoha_ctx_store_on_cursor_break(store, cur_app.data(), cur_app.size(), st.wire_id,
                                              was_ctrl_a, 0);
            } else {
              otoha_ctx_store_on_bare_backspace(store, cur_app.data(), cur_app.size(), st.wire_id,
                                                0);
            }
          } else if (!has_alt_super &&
                     (kc == XK_Delete || kc == XK_KP_Delete || kc == XK_Left || kc == XK_KP_Left ||
                      kc == XK_Right || kc == XK_KP_Right || kc == XK_Up || kc == XK_KP_Up ||
                      kc == XK_Down || kc == XK_KP_Down || kc == XK_Home || kc == XK_KP_Home ||
                      kc == XK_End || kc == XK_KP_End || kc == XK_Page_Up ||
                      kc == XK_KP_Page_Up || kc == XK_Page_Down || kc == XK_KP_Page_Down)) {
            otoha_ctx_store_on_cursor_break(
                store, cur_app.data(), cur_app.size(), st.wire_id,
                (kc == XK_Delete || kc == XK_KP_Delete) && was_ctrl_a, 0);
          } else if ((ctrl_only && (kc == 'v' || kc == 'V' || kc == 'z' || kc == 'Z' || kc == 'x' ||
                                    kc == 'X' || kc == 'y' || kc == 'Y')) ||
                     (key_event.ctrl() && key_event.shift() && !has_alt_super &&
                      (kc == 'z' || kc == 'Z'))) {
            otoha_ctx_store_on_cursor_break(store, cur_app.data(), cur_app.size(), st.wire_id,
                                            false, 0);
          } else if ((ctx->get_option("ascii_mode") || key_event.caps()) && !key_event.ctrl() &&
                     !has_alt_super && kc >= 0x20 && kc < 0x7f) {
            const char ch = static_cast<char>(kc);
            otoha_ctx_store_on_commit(store, cur_app.data(), cur_app.size(), st.wire_id, &ch, 1,
                                      true, false, 0);
          }
        }
      }
    }

    // 英文模式下在 ascii_composer 返回 kRejected 之前观测纯英文回合计数，绝不拦截按键
    if (ctx->get_option("ascii_mode")) {
      st.last_key_was_digit = false;
      if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        if (kc == XK_Return || kc == XK_KP_Enter) {
          g_rt.flush_en_turn_if_pending(st);
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == XK_Escape) {
          otoha_en_turn_on_key(&st.en_turn, OTOHA_EN_KEY_ESCAPE, otoha::monotonic_us());
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == ' ') {
          otoha_en_turn_on_key(&st.en_turn, OTOHA_EN_KEY_SPACE, otoha::monotonic_us());
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == XK_BackSpace) {
          otoha_en_turn_on_key(&st.en_turn, OTOHA_EN_KEY_BACKSPACE, otoha::monotonic_us());
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc >= 0x21 && kc < 0x7f) {
          const uint32_t prev_chars = st.en_turn.chars;
          const bool should_report =
              otoha_en_turn_on_key(&st.en_turn, OTOHA_EN_KEY_PRINTABLE, otoha::monotonic_us());
          if (should_report) {
            const uint32_t flushed_chars =
                (st.en_turn.chars == 0) ? (prev_chars + 1) : prev_chars;
            const bool strong = (st.pending_early_switch == 1);
            if (flushed_chars >= 2 || (strong && flushed_chars >= 1)) {
              st.pending_early_switch = 0;
              st.app_had_input = true;
              g_rt.report_app_mode_event(st.active_app, st.sensitive || st.last_sensitive, true,
                                         strong);
            }
          }
        }
      }
    }
    return rime::kNoop;
  }

 private:
  rime::Context* tracked_ctx_ = nullptr;
};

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

    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    tracked_ctx_ = ctx;
    auto& st = get_context_state(ctx, engine_);
    st.pending_punct_auto_commit = false;

    // 密码框或排除应用直接短接透传并清零本地缓冲（防御旧版未配置 otoha_pre_processor 的用户方案）
    const std::string cur_app = ctx->get_property("client_app");
    const bool sens = st.sensitive || ctx->get_property("otoha_sensitive") == "1";
    const bool excl = !cur_app.empty() && g_rt.cfg.is_app_excluded(cur_app);
    if (sens || excl) {
      g_rt.sync_privacy(st, sens, excl);
      if (g_rt.ctx_store) {
        otoha_ctx_store_clear_session(g_rt.ctx_store, cur_app.data(), cur_app.size(), st.wire_id);
      }
      st.quotes.reset();
      st.en_turn = {};
      st.pending_early_switch = 0;
      st.active_app.clear();
      otoha::zeroize_string(st.recent_ascii_tail);
      if (!ctx->input().empty()) {
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
      }
      return rime::kNoop;
    }

    if (cur_app != st.active_app) {
      g_rt.apply_app_initial_mode(ctx, st);
    }
    auto collect_confirmed_pieces = [&]() -> J {
      J pieces = J::array();
      for (const auto& s : ctx->composition()) {
        if (s.status >= rime::Segment::kSelected) {
          if (auto c = s.GetSelectedCandidate()) {
            auto genuine = rime::Candidate::GetGenuineCandidate(c);
            const std::string t = genuine->type();
            if (t == "punct" || otoha::is_readonly_notice_type(t)) continue;
            if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine)) {
              J obj = {{"text", c->text()},
                       {"preedit", oc->canonical_preedit()},
                       {"source", t},
                       {"candidate_index", s.selected_index}};
              if (!oc->canonical_text().empty()) obj["canonical_text"] = oc->canonical_text();
              pieces.push_back(std::move(obj));
            }
          }
        }
      }
      return pieces;
    };

    // 组句中途按下 CapsLock：提交当前已键入编码并清空会话，同时放行给系统切换大写锁定（与 Linux/macOS 对齐）。
    if (kc == XK_Caps_Lock) {
      const std::string caps_raw = ctx->input();
      if (!caps_raw.empty()) {
        std::string confirmed_prefix;
        std::string confirmed_canonical;
        size_t confirmed_end = 0;
        for (const auto& s : ctx->composition()) {
          if (s.status >= rime::Segment::kSelected) {
            if (auto c = s.GetSelectedCandidate()) {
              confirmed_prefix += c->text();
              auto genuine = rime::Candidate::GetGenuineCandidate(c);
              if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine);
                  oc && !oc->canonical_text().empty()) {
                confirmed_canonical += oc->canonical_text();
              } else {
                confirmed_canonical += c->text();
              }
              confirmed_end = std::max(confirmed_end, s.end);
            }
          }
        }
        const std::string tail = caps_raw.substr(std::min(confirmed_end, caps_raw.size()));
        const std::string final_text = confirmed_prefix + tail;
        const std::string canonical_text =
            confirmed_prefix.empty() ? final_text : (confirmed_canonical + tail);
        if (g_rt.is_context_allowed(cur_app, sens) && !final_text.empty()) {
          if (auto* store = g_rt.ensure_ctx_store()) {
            otoha_ctx_store_on_commit(store, cur_app.data(), cur_app.size(), st.wire_id,
                                      canonical_text.data(), canonical_text.size(), false,
                                      otoha::has_any_hanzi(final_text), 0);
          }
        }
        // CapsLock 提交未上屏内容时同步收尾输入追踪回合，与 Enter/Linux/macOS 行为对齐。
        if (!sens && !g_rt.cfg.privacy_mode && !g_rt.cfg.is_stats_excluded(cur_app) &&
            g_rt.cfg.trace_capture_active && g_rt.ipc.is_connected() && !final_text.empty()) {
          J tr_ev = {{"session", st.wire_id},
                     {"input_scheme", g_rt.cfg.input_scheme},
                     {"commit_kind", "raw_ascii"},
                     {"committed_text", final_text},
                     {"pieces", collect_confirmed_pieces()},
                     {"was_top1", false},
                     {"keystrokes", st.keystrokes},
                     {"backspaces", st.backspaces},
                     {"tab_cycles", st.tab_cycles},
                     {"tab_rescued", false}};
          if (!cur_app.empty()) tr_ev["app"] = cur_app;
          if (canonical_text != final_text) tr_ev["canonical_text"] = canonical_text;
          std::string payload = J{{"type", "trace_commit"}, {"event", std::move(tr_ev)}}.dump();
          if (!g_rt.ipc.send_only(payload)) g_rt.on_disconnect();
          otoha::zeroize_string(payload);
        }
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
        engine_->CommitText(final_text);
      }
      return rime::kNoop;
    }
    if (is_modifier_keycode(kc)) return rime::kNoop;
    if (ctx->get_option("ascii_mode")) {
      return rime::kNoop;
    }
    const std::string raw = ctx->input();

    // 在每次起句前轻刷新运行时配置（方案、分号键位、数字与协议前缀半角标点等）。
    // 注意：不能在 ProcessKeyEvent 内部调用 ApplySchema，否则会销毁当前 Processor 并使
    // ConcreteEngine::ProcessKey 的处理器迭代器失效；每页候选数同步由 otoha_rime_sync_page_size 完成。
    if (raw.empty()) {
      // 大写锁定激活时直通字母与标点，与 Linux fcitx5-otoha 保持一致（前文状态已由 OtohaPreProcessor 同步）。
      if (key_event.caps() && !key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        st.last_key_was_digit = false;
        otoha::zeroize_string(st.recent_ascii_tail);
        if (kc >= 0x20 && kc < 0x7f) {
          engine_->CommitText(std::string(1, static_cast<char>(kc)));
          return rime::kAccepted;
        }
        return rime::kNoop;
      }
      (void)g_rt.ensure_synced(true);
      if (!cur_app.empty() && g_rt.cfg.is_app_excluded(cur_app)) {
        if (g_rt.ctx_store) {
          otoha_ctx_store_clear_session(g_rt.ctx_store, cur_app.data(), cur_app.size(), st.wire_id);
        }
        g_rt.sync_privacy(st, false, true);
        st.quotes.reset();
        st.active_app.clear();
        otoha::zeroize_string(st.recent_ascii_tail);
        return rime::kNoop;
      }
      if (st.ctx_frozen) {
        st.ctx_frozen = false;
        g_rt.notify_session_clear(st.wire_id);
      }
      st.reset_cycle();
      st.reset_telemetry();
      if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        auto record_direct_commit = [&](const std::string& committed) {
          if (committed.empty() || !g_rt.is_context_allowed(cur_app, sens)) return;
          if (auto* store = g_rt.ensure_ctx_store()) {
            otoha_ctx_store_on_commit(store, cur_app.data(), cur_app.size(), st.wire_id,
                                      committed.data(), committed.size(), true, false, 0);
          }
        };
        const bool is_digit = !key_event.shift() && ((kc >= '0' && kc <= '9') ||
                                                     (kc >= XK_KP_0 && kc <= XK_KP_9));
        if (is_digit) {
          st.last_key_was_digit = true;
          const char digit_ch = (kc >= '0' && kc <= '9')
                                    ? static_cast<char>(kc)
                                    : static_cast<char>('0' + (kc - XK_KP_0));
          const std::string digit_str(1, digit_ch);
          otoha::record_recent_ascii_tail(&st.recent_ascii_tail, digit_str);
          record_direct_commit(digit_str);
          return rime::kNoop;
        }
        if (!ctx->get_option("ascii_punct") &&
            ((st.last_key_was_digit && (kc == '.' || kc == ':')) ||
             (g_rt.cfg.smart_number_punct && kc == ':' &&
              otoha::is_protocol_colon_prefix(st.recent_ascii_tail)))) {
          st.last_key_was_digit = false;
          otoha::zeroize_string(st.recent_ascii_tail);
          const std::string committed = g_rt.cfg.smart_number_punct
                                            ? (kc == '.' ? "." : ":")
                                            : (kc == '.' ? "。" : "：");
          record_direct_commit(committed);
          engine_->CommitText(committed);
          return rime::kAccepted;
        }
        st.last_key_was_digit = false;
        // 中文引号由共享 QuoteState 托管配对，`{`/`}` 按配置映射为直角引号「」/『』或透传半角。
        if (!ctx->get_option("ascii_punct") &&
            (kc == '"' || kc == '\'' || kc == '{' || kc == '}')) {
          const std::string committed = otoha::map_cn_punctuation_with_brace_mode(
              static_cast<char>(kc), &st.quotes, g_rt.cfg.brace_punct_mode);
          if (!committed.empty()) {
            otoha::zeroize_string(st.recent_ascii_tail);
            record_direct_commit(committed);
            engine_->CommitText(committed);
            return rime::kAccepted;
          }
        }
        // 计算器触发：`=` 在空输入且启用计算器时进入表达式模式
        if (kc == '=' && g_rt.cfg.tools_calculator) {
          otoha::zeroize_string(st.recent_ascii_tail);
          ctx->PushInput('=');
          return rime::kAccepted;
        }
        if (kc >= 'a' && kc <= 'z') {
          otoha::zeroize_string(st.recent_ascii_tail);
          ++st.keystrokes;
          return rime::kNoop;
        }
        if (kc >= 0x20 && kc < 0x7f) {
          const char ch = static_cast<char>(kc);
          const bool ascii_punct = ctx->get_option("ascii_punct");
          const bool handled_by_punctuator =
              (!ascii_punct && std::ispunct(static_cast<unsigned char>(ch)) != 0) ||
              (ch == ' ' && ctx->get_option("full_shape"));
          if (!ascii_punct &&
              !otoha::map_cn_punctuation_with_brace_mode(ch, nullptr, g_rt.cfg.brace_punct_mode)
                   .empty()) {
            otoha::zeroize_string(st.recent_ascii_tail);
          } else {
            const std::string ascii_str(1, ch);
            otoha::record_recent_ascii_tail(&st.recent_ascii_tail, ascii_str);
            // 若该符号将由 Rime punctuator 提交并触发 commit_notifier，不在此重复写入前文池。
            if (!handled_by_punctuator) {
              record_direct_commit(ascii_str);
            }
          }
        } else {
          otoha::zeroize_string(st.recent_ascii_tail);
        }
      } else {
        st.last_key_was_digit = false;
        otoha::zeroize_string(st.recent_ascii_tail);
      }
      return rime::kNoop;
    }

    // 拦截离线或待机无模型只读提示项，防止空格、数字、标点、翻页键或 Ctrl+Enter 误把只读提示文案上屏，
    // 同时放行宿主应用修饰快捷键与编辑光标移动键。
    if (ctx->HasMenu()) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        if (otoha::is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
          if (key_event.ctrl() || key_event.alt() || key_event.super()) {
            if (kc == XK_Return || kc == XK_KP_Enter ||
                ((kc == XK_Delete || kc == XK_KP_Delete) && key_event.ctrl() &&
                 !key_event.alt() && !key_event.super())) {
              return rime::kAccepted;
            }
            if (!(kc == XK_BackSpace && key_event.ctrl() && !key_event.alt() &&
                  !key_event.super())) {
              return rime::kNoop;
            }
          } else {
            const bool allow_passthrough =
                kc == XK_Escape || kc == XK_Return || kc == XK_KP_Enter || kc == XK_BackSpace ||
                ((kc == XK_Delete || kc == XK_KP_Delete) && !key_event.shift()) ||
                kc == XK_Left || kc == XK_KP_Left || kc == XK_Right || kc == XK_KP_Right ||
                kc == XK_Home || kc == XK_KP_Home || kc == XK_End || kc == XK_KP_End ||
                (kc >= 'a' && kc <= 'z') || kc == '\'' ||
                (kc == ';' && g_rt.cfg.scheme_uses_semicolon);
            if (!allow_passthrough) {
              return rime::kAccepted;
            }
          }
        }
      }
    }

    // 统计纯数字按键遥测（含 Shift+BackSpace 原地遗忘、Ctrl+BackSpace 按音节退格 / Delete 计数 / Enter 保留已锁定前缀 / Esc 放弃）
    auto try_forget_selected_learned = [&]() -> bool {
      if (!ctx->HasMenu()) return false;
      auto sel = ctx->GetSelectedCandidate();
      if (!sel) return false;
      auto genuine = rime::Candidate::GetGenuineCandidate(sel);
      auto* oc = dynamic_cast<const OtohaCandidate*>(genuine.get());
      if (!oc || oc->learned_pinyin_key().empty() || oc->learned_word().empty()) {
        return false;
      }
      const std::string app = ctx->get_property("client_app");
      if (!g_rt.ensure_synced(true)) return true;
      const bool blocked = st.sensitive || ctx->get_property("otoha_sensitive") == "1" ||
                           g_rt.cfg.privacy_mode || g_rt.cfg.is_app_excluded(app);
      if (blocked) return true;
      J msg = {{"type", "forget_learned_entry"},
               {"pinyin_key", oc->learned_pinyin_key()},
               {"word", oc->learned_word()}};
      std::string payload = msg.dump();
      std::string reply;
      const otoha::IpcStatus fst =
          g_rt.ipc.roundtrip_ex(payload, &reply, otoha::IpcClient::default_sync_timeout_ms());
      otoha::zeroize_string(payload);
      bool succeeded = false;
      if (fst == otoha::IpcStatus::Ok) {
        try {
          J res = J::parse(reply);
          succeeded = res.value("ok", false);
        } catch (...) {
          succeeded = false;
        }
      } else {
        g_rt.on_disconnect();
      }
      otoha::zeroize_string(reply);
      if (succeeded) {
        st.reset_cycle();
        (void)ctx->RefreshNonConfirmedComposition();
      }
      return true;
    };

    if (kc == XK_BackSpace) {
      // Shift+BackSpace：仅当高亮候选为自学习词条时原地遗忘，否则平滑退化为普通退格（与 Linux/macOS 对齐）。
      if (key_event.shift() && !key_event.ctrl() && !key_event.alt() && !key_event.super() &&
          try_forget_selected_learned()) {
        return rime::kAccepted;
      }
      ++st.backspaces;
      if (key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        // 光标位于段首且存在已锁定前段时，退回 Rime 默认回退整段行为，不误删已锁定段原始编码。
        if (!ctx->composition().empty() && ctx->composition().size() > 1 &&
            ctx->caret_pos() <= ctx->composition().back().start) {
          return rime::kNoop;
        }
        size_t pop_bytes = 1;
        if (ctx->caret_pos() == raw.size() && st.has_prev_syllable_cut && st.last_cut_raw == raw) {
          const size_t seg_start = std::min(st.last_cut_seg_start, raw.size());
          const size_t tail_len = raw.size() - seg_start;
          if (tail_len > 0 && st.last_prev_syllable_cut < tail_len) {
            pop_bytes = tail_len - st.last_prev_syllable_cut;
          }
        }
        ctx->PopInput(pop_bytes);
        if (ctx->input().empty()) {
          g_rt.notify_session_clear(st.wire_id);
          st.clear_all();
        }
        return rime::kAccepted;
      }
      return rime::kNoop;
    }
    if ((kc == XK_Delete || kc == XK_KP_Delete) && !key_event.ctrl() && !key_event.shift() &&
        !key_event.alt() && !key_event.super()) {
      if (ctx->caret_pos() < raw.size()) {
        ++st.backspaces;
      }
      return rime::kNoop;
    }
    if ((kc == XK_Return || kc == XK_KP_Enter) && !key_event.ctrl() && !key_event.alt() &&
        !key_event.super() && !ctx->composition().empty()) {
      // 若前段已有锁定汉字（如先选词组后又键入英文尾段），与 Linux 一致输出「已锁定汉字 + 英文尾段」。
      std::string confirmed_prefix;
      std::string confirmed_canonical;
      size_t confirmed_end = 0;
      for (const auto& s : ctx->composition()) {
        if (s.status >= rime::Segment::kSelected) {
          if (auto c = s.GetSelectedCandidate()) {
            confirmed_prefix += c->text();
            auto genuine = rime::Candidate::GetGenuineCandidate(c);
            if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine);
                oc && !oc->canonical_text().empty()) {
              confirmed_canonical += oc->canonical_text();
            } else {
              confirmed_canonical += c->text();
            }
            confirmed_end = std::max(confirmed_end, s.end);
          }
        }
      }
      if (!confirmed_prefix.empty()) {
        const std::string tail = raw.substr(std::min(confirmed_end, raw.size()));
        const std::string final_text = confirmed_prefix + tail;
        const std::string canonical_text = confirmed_canonical + tail;
        const bool has_hanzi = otoha::has_any_hanzi(final_text);
        if (has_hanzi) {
          const bool strong_zh = (st.pending_early_switch == -1);
          st.pending_early_switch = 0;
          st.app_had_input = true;
          g_rt.report_app_mode_event(
              st.active_app, st.sensitive || ctx->get_property("otoha_sensitive") == "1", false,
              strong_zh);
        }
        if (g_rt.is_context_allowed(cur_app, sens) && !final_text.empty()) {
          if (auto* store = g_rt.ensure_ctx_store()) {
            otoha_ctx_store_on_commit(store, cur_app.data(), cur_app.size(), st.wire_id,
                                      canonical_text.data(), canonical_text.size(), false,
                                      has_hanzi, 0);
          }
        }
        if (!sens && !g_rt.cfg.privacy_mode && !g_rt.cfg.is_stats_excluded(cur_app) &&
            g_rt.cfg.trace_capture_active && g_rt.ipc.is_connected()) {
          J tr_ev = {{"session", st.wire_id},
                     {"input_scheme", g_rt.cfg.input_scheme},
                     {"commit_kind", "raw_ascii"},
                     {"committed_text", final_text},
                     {"pieces", collect_confirmed_pieces()},
                     {"was_top1", false},
                     {"keystrokes", st.keystrokes},
                     {"backspaces", st.backspaces},
                     {"tab_cycles", st.tab_cycles},
                     {"tab_rescued", false}};
          if (!cur_app.empty()) tr_ev["app"] = cur_app;
          if (canonical_text != final_text) tr_ev["canonical_text"] = canonical_text;
          std::string payload = J{{"type", "trace_commit"}, {"event", std::move(tr_ev)}}.dump();
          if (!g_rt.ipc.send_only(payload)) g_rt.on_disconnect();
          otoha::zeroize_string(payload);
        }
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
        st.clear_all();
        engine_->CommitText(final_text);
        return rime::kAccepted;
      }
    }
    if (kc == XK_Escape) {
      const std::string app = ctx->get_property("client_app");
      bool stats_excluded = false;
      for (const auto& rule : g_rt.cfg.stats_excluded_apps) {
        if (otoha::app_id_matches(rule, app)) {
          stats_excluded = true;
          break;
        }
      }
      const bool blocked = st.sensitive || ctx->get_property("otoha_sensitive") == "1" ||
                           g_rt.cfg.privacy_mode || g_rt.cfg.is_app_excluded(app) ||
                           stats_excluded;
      if (!blocked && g_rt.cfg.trace_capture_active && g_rt.ipc.is_connected()) {
        J tr_ev = {{"session", st.wire_id},
                   {"input_scheme", g_rt.cfg.input_scheme},
                   {"commit_kind", "abort"},
                   {"committed_text", ""},
                   {"pieces", collect_confirmed_pieces()},
                   {"was_top1", false},
                   {"keystrokes", st.keystrokes},
                   {"backspaces", st.backspaces},
                   {"tab_cycles", st.tab_cycles},
                   {"tab_rescued", false}};
        if (!app.empty()) tr_ev["app"] = app;
        std::string payload = J{{"type", "trace_commit"}, {"event", std::move(tr_ev)}}.dump();
        if (!g_rt.ipc.send_only(payload)) g_rt.on_disconnect();
        otoha::zeroize_string(payload);
      }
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

    const bool in_calc_mode = (raw[0] == '=' && g_rt.cfg.tools_calculator);
    const bool in_unicode_mode =
        (g_rt.cfg.tools_unicode && raw.size() >= 2 && (raw[0] == 'u' || raw[0] == 'U') &&
         raw[1] == '+');
    const bool in_tool_mode = in_calc_mode || in_unicode_mode;
    // 工具模式下限制光标不得越过 `=` 或 `u+` 前缀（对齐 Linux/macOS 的 min_cursor 钳制）
    if (in_tool_mode && !key_event.alt() && !key_event.super()) {
      const size_t min_cursor = in_calc_mode ? 1 : 2;
      if (kc == XK_Home || kc == XK_KP_Home) {
        if (ctx->caret_pos() != min_cursor) {
          ctx->set_caret_pos(min_cursor);
        }
        return rime::kAccepted;
      }
      if ((kc == XK_Left || kc == XK_KP_Left) && ctx->caret_pos() <= min_cursor &&
          (key_event.ctrl() || g_rt.cfg.candidate_nav_mode != "horizontal")) {
        return rime::kAccepted;
      }
    }

    if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
      auto map_numpad_calc = [](int code) -> char {
        if (code >= XK_KP_0 && code <= XK_KP_9) {
          return static_cast<char>('0' + (code - XK_KP_0));
        }
        switch (code) {
          case XK_KP_Add: return '+';
          case XK_KP_Subtract: return '-';
          case XK_KP_Multiply: return '*';
          case XK_KP_Divide: return '/';
          case XK_KP_Decimal: return '.';
          default: return '\0';
        }
      };
      // 1. `=` 工具/计算器模式内直接接收数字、字母与运算符（符号快选面板中放行 1-9 选词与 -/= 翻页）
      if (in_calc_mode) {
        const bool in_sym_panel = otoha::is_eq_symbol_panel(raw);
        const bool is_panel_select_or_page =
            in_sym_panel &&
            ((kc >= '1' && kc <= '9') || (kc >= XK_KP_1 && kc <= XK_KP_9) ||
             (!key_event.shift() && (kc == '-' || kc == '=')));
        if (!is_panel_select_or_page) {
          char calc_ch = map_numpad_calc(kc);
          if (calc_ch == '\0' && otoha::is_calc_char(kc)) {
            calc_ch = static_cast<char>(kc);
          }
          if (calc_ch != '\0') {
            ctx->PushInput(calc_ch);
            return rime::kAccepted;
          }
        }
      }
      // 2. Unicode `u+` 码位输入模式（兼容小键盘数字与 `+`，仅允许光标在末尾触发）
      if (g_rt.cfg.tools_unicode) {
        if ((raw == "u" || raw == "U") && ctx->caret_pos() == raw.size() &&
            (kc == '+' || kc == XK_KP_Add)) {
          ctx->PushInput('+');
          return rime::kAccepted;
        }
        if (in_unicode_mode) {
          char hex_ch = (kc >= XK_KP_0 && kc <= XK_KP_9)
                            ? static_cast<char>('0' + (kc - XK_KP_0))
                            : '\0';
          if (hex_ch == '\0' && otoha::is_hex_char(kc)) {
            hex_ch = static_cast<char>(std::tolower(kc));
          }
          if (hex_ch != '\0') {
            ctx->PushInput(hex_ch);
            return rime::kAccepted;
          }
        }
      }
      // 3. 微软/搜狗/紫光/自定义双拼将 `;` 用作韵母键（工具模式下屏蔽）
      if (!in_tool_mode && kc == ';' && g_rt.cfg.scheme_uses_semicolon) {
        ++st.keystrokes;
        ctx->PushInput(';');
        return rime::kAccepted;
      }
      // 4. 编码字母统计（处于 `=` 计算器或 `u+` Unicode 模式下不把 `'` 交给拼写器）
      if ((kc >= 'a' && kc <= 'z') || (!in_tool_mode && kc == '\'')) {
        ++st.keystrokes;
        return rime::kNoop;
      }
    }

    if (!ctx->HasMenu() || ctx->composition().empty()) return rime::kNoop;
    auto& seg = ctx->composition().back();

    // 4.5 候选栏原地快捷键遗忘：Ctrl+Delete / Shift+Delete 删除高亮自学习词条并当场重刷候选（绝不误删系统词库词）
    if ((kc == XK_Delete || kc == XK_KP_Delete) &&
        (key_event.ctrl() || key_event.shift()) && !key_event.alt() && !key_event.super()) {
      (void)try_forget_selected_learned();
      return rime::kAccepted;
    }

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
        auto genuine = rime::Candidate::GetGenuineCandidate(sel);
        const std::string t = genuine->type();
        if (!otoha::is_readonly_notice_type(t) && !sel->text().empty()) {
          std::string picked = (kc == '[') ? otoha::utf8_first_char(sel->text())
                                           : otoha::utf8_last_char(sel->text());
          if (!picked.empty()) {
            std::string canonical_picked = picked;
            if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine);
                oc && !oc->canonical_text().empty()) {
              const std::string cp = (kc == '[') ? otoha::utf8_first_char(oc->canonical_text())
                                                 : otoha::utf8_last_char(oc->canonical_text());
              if (!cp.empty()) canonical_picked = cp;
            }
            std::string prefix;
            std::string canonical_prefix;
            for (const auto& s : ctx->composition()) {
              if (s.end <= seg.start) {
                if (auto c = s.GetSelectedCandidate()) {
                  prefix += c->text();
                  auto g = rime::Candidate::GetGenuineCandidate(c);
                  if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(g);
                      oc && !oc->canonical_text().empty()) {
                    canonical_prefix += oc->canonical_text();
                  } else {
                    canonical_prefix += c->text();
                  }
                }
              }
            }
            const std::string final_text = prefix + picked;
            const std::string canonical_text = canonical_prefix + canonical_picked;
            const bool has_hanzi = otoha::has_any_hanzi(final_text);
            if (has_hanzi) {
              const bool strong_zh = (st.pending_early_switch == -1);
              st.pending_early_switch = 0;
              st.app_had_input = true;
              g_rt.report_app_mode_event(
                  st.active_app, st.sensitive || ctx->get_property("otoha_sensitive") == "1", false,
                  strong_zh);
            }
            if (g_rt.is_context_allowed(cur_app, sens) && !final_text.empty()) {
              if (auto* store = g_rt.ensure_ctx_store()) {
                otoha_ctx_store_on_commit(store, cur_app.data(), cur_app.size(), st.wire_id,
                                          canonical_text.data(), canonical_text.size(), false,
                                          has_hanzi, 0);
              }
            }
            if (!sens && !g_rt.cfg.privacy_mode && !g_rt.cfg.is_stats_excluded(cur_app) &&
                g_rt.cfg.trace_capture_active && g_rt.ipc.is_connected()) {
              J pieces = collect_confirmed_pieces();
              if (auto oc = std::dynamic_pointer_cast<OtohaCandidate>(genuine)) {
                J obj = {{"text", sel->text()},
                         {"preedit", oc->canonical_preedit()},
                         {"source", genuine->type()},
                         {"candidate_index", seg.selected_index}};
                if (!oc->canonical_text().empty()) obj["canonical_text"] = oc->canonical_text();
                pieces.push_back(std::move(obj));
              }
              J tr_ev = {{"session", st.wire_id},
                         {"input_scheme", g_rt.cfg.input_scheme},
                         {"commit_kind", "candidate"},
                         {"committed_text", final_text},
                         {"pieces", std::move(pieces)},
                         {"candidate_index", seg.selected_index},
                         {"was_top1", false},
                         {"keystrokes", st.keystrokes},
                         {"backspaces", st.backspaces},
                         {"tab_cycles", st.tab_cycles},
                         {"tab_rescued", false}};
              if (!cur_app.empty()) tr_ev["app"] = cur_app;
              if (canonical_text != final_text) tr_ev["canonical_text"] = canonical_text;
              std::string payload = J{{"type", "trace_commit"}, {"event", std::move(tr_ev)}}.dump();
              if (!g_rt.ipc.send_only(payload)) g_rt.on_disconnect();
              otoha::zeroize_string(payload);
            }
            ctx->Clear();
            g_rt.notify_session_clear(st.wire_id);
            st.clear_all();
            engine_->CommitText(final_text);
            return rime::kAccepted;
          }
        }
      }
    }

    // 7.5 Tab / 反引号整句原地轮换：组句期间始终吞掉已配置的轮换键，避免漏焦或误出 `·`
    const int cycle_dir = match_cycle_key(key_event, g_rt.cfg.sentence_cycle_key);
    if (cycle_dir != 0) {
      if (ctx->caret_pos() == raw.size() && seg.end == raw.size() && !seg.HasTag("punct")) {
        std::string confirmed;
        for (const auto& s : ctx->composition()) {
          if (s.end <= seg.start) {
            if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
          }
        }
        if (st.matches_cycle(raw, seg.start, confirmed)) {
          const size_t n = st.cycle_sentence_count;
          st.cycle_index =
              (cycle_dir > 0) ? ((st.cycle_index + 1) % n) : ((st.cycle_index + n - 1) % n);
          ++st.tab_cycles;
          st.cycle_refresh_pending = true;
          if (!ctx->RefreshNonConfirmedComposition()) {
            st.cycle_refresh_pending = false;
          }
        }
      }
      return rime::kAccepted;
    }

    // 8. 标点一键顶屏控制（含半角标点态自动顶屏；中文双引号由共享 QuoteState 接管配对）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() && kc >= 0x20 && kc < 0x7f) {
      const char ch = static_cast<char>(kc);
      if (ctx->get_option("ascii_punct")) {
        // 半角标点态保留 `-`/`=` 交给 key_binder 翻页，其余 ASCII 标点均顶屏当前候选并直出半角符号。
        if (std::ispunct(static_cast<unsigned char>(ch)) != 0 && ch != '-' && ch != '=') {
          if (auto sel = ctx->GetSelectedCandidate()) {
            if (!otoha::is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
              const std::string trailing(1, ch);
              st.pending_punct_auto_commit = true;
              st.pending_trailing_commit = trailing;
              ctx->Commit();
              otoha::zeroize_string(st.pending_trailing_commit);
              engine_->CommitText(trailing);
              st.last_key_was_digit = false;
              otoha::record_recent_ascii_tail(&st.recent_ascii_tail, trailing);
              return rime::kAccepted;
            }
          }
        }
      } else {
        if (ch == '"' || ch == '{' || ch == '}') {
          const std::string q = otoha::map_cn_punctuation_with_brace_mode(
              ch, ch == '"' ? &st.quotes : nullptr, g_rt.cfg.brace_punct_mode);
          if (!q.empty()) {
            if (auto sel = ctx->GetSelectedCandidate()) {
              if (!otoha::is_readonly_notice_type(
                      rime::Candidate::GetGenuineCandidate(sel)->type())) {
                st.pending_punct_auto_commit = true;
                st.pending_trailing_commit = q;
                ctx->Commit();
                otoha::zeroize_string(st.pending_trailing_commit);
                engine_->CommitText(q);
                return rime::kAccepted;
              }
            }
          }
        }
        if (otoha::is_auto_commit_punct_key(ch)) {
          const std::string kstr(1, ch);
          if (!g_rt.cfg.punct_auto_commit || g_rt.cfg.punct_auto_commit_keys.count(kstr) == 0) {
            return rime::kAccepted;
          }
          st.pending_punct_auto_commit = true;
          return rime::kNoop;
        }
      }
    }

    // 8.5 组句中途输入大写字母 A–Z 或数字 0（含小键盘 KP_0）时自动上屏当前高亮候选并直出该字符
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        ((kc >= 'A' && kc <= 'Z') || kc == '0' || kc == XK_KP_0)) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        if (!otoha::is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
          const char out_ch = (kc == XK_KP_0) ? '0' : static_cast<char>(kc);
          const std::string trailing(1, out_ch);
          st.pending_trailing_commit = trailing;
          ctx->Commit();
          otoha::zeroize_string(st.pending_trailing_commit);
          engine_->CommitText(trailing);
          st.last_key_was_digit = (out_ch == '0');
          otoha::record_recent_ascii_tail(&st.recent_ascii_tail, trailing);
          return rime::kAccepted;
        }
      }
    }

    return rime::kNoop;
  }

 private:
  rime::Context* tracked_ctx_ = nullptr;
};

}  // namespace

void register_otoha_processor(rime::Registry& registry) {
  registry.Register("otoha_pre_processor", new rime::Component<OtohaPreProcessor>);
  registry.Register("otoha_processor", new rime::Component<OtohaProcessor>);
}

}  // namespace otoha::weasel
