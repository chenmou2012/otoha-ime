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

    // 密码框或排除应用直接短接透传并清零本地缓冲（与 Linux fcitx5-otoha 行为对齐）
    const std::string cur_app = ctx->get_property("client_app");
    const bool sens = st.sensitive || ctx->get_property("otoha_sensitive") == "1";
    const bool excl = !cur_app.empty() && g_rt.cfg.is_app_excluded(cur_app);
    if (sens || excl) {
      g_rt.sync_privacy(st, sens, excl);
      st.quotes.reset();
      st.en_turn_chars = 0;
      st.en_turn_last_us = 0;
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
    if (ctx->get_option("ascii_mode")) {
      st.last_key_was_digit = false;
      if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        if (kc == XK_Return || kc == XK_KP_Enter) {
          g_rt.flush_en_turn_if_pending(st);
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == XK_Escape) {
          st.en_turn_chars = 0;
          st.en_turn_last_us = 0;
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == ' ') {
          if (st.en_turn_chars > 0) {
            st.en_turn_last_us = otoha::monotonic_us();
          }
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc == XK_BackSpace) {
          if (st.en_turn_chars > 0) {
            --st.en_turn_chars;
            if (st.en_turn_chars == 0) st.en_turn_last_us = 0;
          }
          otoha::zeroize_string(st.recent_ascii_tail);
        } else if (kc >= 0x21 && kc < 0x7f) {
          const uint64_t now = otoha::monotonic_us();
          if (st.en_turn_chars > 0 && st.en_turn_last_us > 0 && now >= st.en_turn_last_us &&
              now - st.en_turn_last_us >= otoha::kEnTurnIdleGapUs) {
            g_rt.flush_en_turn_if_pending(st);
          }
          ++st.en_turn_chars;
          st.en_turn_last_us = now;
          if (st.en_turn_chars >= 24) {
            g_rt.flush_en_turn_if_pending(st);
          }
        }
      }
      return rime::kNoop;
    }
    const std::string raw = ctx->input();

    // 在每次起句前轻刷新运行时配置（方案、分号键位、数字与协议前缀半角标点等）。
    // 注意：不能在 ProcessKeyEvent 内部调用 ApplySchema，否则会销毁当前 Processor 并使
    // ConcreteEngine::ProcessKey 的处理器迭代器失效；每页候选数同步由 otoha_rime_sync_page_size 完成。
    if (raw.empty()) {
      (void)g_rt.ensure_synced(true);
      if (!cur_app.empty() && g_rt.cfg.is_app_excluded(cur_app)) {
        g_rt.sync_privacy(st, false, true);
        st.quotes.reset();
        st.active_app.clear();
        otoha::zeroize_string(st.recent_ascii_tail);
        return rime::kNoop;
      }
      st.reset_cycle();
      st.reset_telemetry();
      if (!key_event.ctrl() && !key_event.alt() && !key_event.super()) {
        const bool is_digit = !key_event.shift() && ((kc >= '0' && kc <= '9') ||
                                                     (kc >= XK_KP_0 && kc <= XK_KP_9));
        if (is_digit) {
          st.last_key_was_digit = true;
          const char digit_ch = (kc >= '0' && kc <= '9')
                                    ? static_cast<char>(kc)
                                    : static_cast<char>('0' + (kc - XK_KP_0));
          otoha::record_recent_ascii_tail(&st.recent_ascii_tail, std::string(1, digit_ch));
          return rime::kNoop;
        }
        if (!ctx->get_option("ascii_punct") &&
            ((st.last_key_was_digit && (kc == '.' || kc == ':')) ||
             (g_rt.cfg.smart_number_punct && kc == ':' &&
              otoha::is_protocol_colon_prefix(st.recent_ascii_tail)))) {
          st.last_key_was_digit = false;
          otoha::zeroize_string(st.recent_ascii_tail);
          if (g_rt.cfg.smart_number_punct) {
            engine_->CommitText(kc == '.' ? "." : ":");
          } else {
            engine_->CommitText(kc == '.' ? "。" : "：");
          }
          return rime::kAccepted;
        }
        st.last_key_was_digit = false;
        // 中文引号由共享 QuoteState 托管配对，确保失焦与切应用后自动复位为开引号。
        if (!ctx->get_option("ascii_punct") && (kc == '"' || kc == '\'')) {
          otoha::zeroize_string(st.recent_ascii_tail);
          engine_->CommitText(otoha::map_cn_punctuation(static_cast<char>(kc), &st.quotes));
          return rime::kAccepted;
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
          if (!ctx->get_option("ascii_punct") &&
              !otoha::map_cn_punctuation(ch, nullptr).empty()) {
            otoha::zeroize_string(st.recent_ascii_tail);
          } else {
            otoha::record_recent_ascii_tail(&st.recent_ascii_tail, std::string(1, ch));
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
                (kc == XK_Delete && !key_event.shift()) || kc == XK_Left || kc == XK_Right ||
                kc == XK_Home || kc == XK_End || (kc >= 'a' && kc <= 'z') || kc == '\'' ||
                (kc == ';' && g_rt.cfg.scheme_uses_semicolon);
            if (!allow_passthrough) {
              return rime::kAccepted;
            }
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
        if (otoha::has_any_hanzi(final_text)) {
          const bool strong_zh = (st.pending_early_switch == -1);
          st.pending_early_switch = 0;
          st.app_had_input = true;
          g_rt.report_app_mode_event(
              st.active_app, st.sensitive || ctx->get_property("otoha_sensitive") == "1", false,
              strong_zh);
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
      if (raw[0] == '=' && g_rt.cfg.tools_calculator && otoha::is_calc_char(kc)) {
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
            otoha::is_hex_char(kc)) {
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
      // 4. 编码字母统计（处于 `=` 计算器或 `u+` Unicode 模式下不把 `'` 交给拼写器）
      const bool in_tool_mode =
          raw[0] == '=' || (raw.size() >= 2 && (raw[0] == 'u' || raw[0] == 'U') && raw[1] == '+');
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
      if (auto sel = ctx->GetSelectedCandidate()) {
        auto genuine = rime::Candidate::GetGenuineCandidate(sel);
        if (auto* oc = dynamic_cast<const OtohaCandidate*>(genuine.get())) {
          const std::string app = ctx->get_property("client_app");
          if (g_rt.ensure_synced(true)) {
            const bool blocked = st.sensitive || ctx->get_property("otoha_sensitive") == "1" ||
                                 g_rt.cfg.privacy_mode || g_rt.cfg.is_app_excluded(app);
            if (!blocked && !oc->learned_pinyin_key().empty() && !oc->learned_word().empty()) {
              J msg = {{"type", "forget_learned_entry"},
                       {"pinyin_key", oc->learned_pinyin_key()},
                       {"word", oc->learned_word()}};
              std::string payload = msg.dump();
              std::string reply;
              const bool ok = g_rt.ipc.roundtrip(payload, &reply, 400);
              otoha::zeroize_string(payload);
              bool succeeded = false;
              if (ok) {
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
            }
          }
        }
      }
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
        const std::string t = rime::Candidate::GetGenuineCandidate(sel)->type();
        if (!otoha::is_readonly_notice_type(t) && !sel->text().empty()) {
          std::string picked = (kc == '[') ? otoha::utf8_first_char(sel->text())
                                           : otoha::utf8_last_char(sel->text());
          if (!picked.empty()) {
            std::string prefix;
            for (const auto& s : ctx->composition()) {
              if (s.end <= seg.start) {
                if (auto c = s.GetSelectedCandidate()) prefix += c->text();
              }
            }
            const std::string final_text = prefix + picked;
            if (otoha::has_any_hanzi(final_text)) {
              const bool strong_zh = (st.pending_early_switch == -1);
              st.pending_early_switch = 0;
              st.app_had_input = true;
              g_rt.report_app_mode_event(
                  st.active_app, st.sensitive || ctx->get_property("otoha_sensitive") == "1", false,
                  strong_zh);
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

    // 8. 标点一键顶屏控制（关闭总开关或未勾选该标点时，阻止在编码中直接顶屏；双引号由共享 QuoteState 接管配对）
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        !ctx->get_option("ascii_punct") && kc >= 0x20 && kc < 0x7f) {
      const char ch = static_cast<char>(kc);
      if (ch == '"') {
        if (auto sel = ctx->GetSelectedCandidate()) {
          if (!otoha::is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
            ctx->Commit();
            engine_->CommitText(otoha::map_cn_punctuation('"', &st.quotes));
            return rime::kAccepted;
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

    // 8.5 组句中途输入大写字母 A–Z 或数字 0（含小键盘 KP_0）时自动上屏当前高亮候选并直出该字符
    if (!key_event.ctrl() && !key_event.alt() && !key_event.super() &&
        ((kc >= 'A' && kc <= 'Z') || kc == '0' || kc == XK_KP_0)) {
      if (auto sel = ctx->GetSelectedCandidate()) {
        if (!otoha::is_readonly_notice_type(rime::Candidate::GetGenuineCandidate(sel)->type())) {
          const char out_ch = (kc == XK_KP_0) ? '0' : static_cast<char>(kc);
          ctx->Commit();
          engine_->CommitText(std::string(1, out_ch));
          st.last_key_was_digit = (out_ch == '0');
          otoha::record_recent_ascii_tail(&st.recent_ascii_tail, std::string(1, out_ch));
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

}  // namespace

void register_otoha_processor(rime::Registry& registry) {
  registry.Register("otoha_processor", new rime::Component<OtohaProcessor>);
}

}  // namespace otoha::weasel
