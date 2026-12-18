// Fcitx5 薄壳键盘事件适配：隐私门控、裸 Shift 切换、键码翻译并委托至 otoha-session SessionFsm。
//
// 许可证：GPL-3.0-or-later
#include "otoha_engine.h"

#include <fcitx-utils/key.h>
#include <fcitx-utils/keysym.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputpanel.h>

#include <algorithm>

namespace otoha::fcitx5_addon {
namespace {

/// 将 Fcitx5 按键事件翻译为平台无关的 `OtohaFsmKeyEvent`。
OtohaFsmKeyEvent translateFcitxKey(const fcitx::KeyEvent& event) {
  const fcitx::Key key = event.key();
  const fcitx::KeySym sym = key.sym();

  OtohaFsmKeyEvent ev{};
  ev.key = OTOHA_FSM_KEY_OTHER;
  ev.ascii_ch = 0;
  ev.mods = 0;
  ev.now_us = otoha::monotonic_us();

  if (key.states().test(fcitx::KeyState::Shift)) ev.mods |= OTOHA_FSM_MOD_SHIFT;
  if (key.states().test(fcitx::KeyState::Ctrl)) ev.mods |= OTOHA_FSM_MOD_CTRL;
  if (key.states().test(fcitx::KeyState::Alt)) ev.mods |= OTOHA_FSM_MOD_ALT;
  if (key.states().test(fcitx::KeyState::Super)) ev.mods |= OTOHA_FSM_MOD_SUPER;
  // Fcitx5 的 event.key() 会归一化剥离 CapsLock 标志，必须通过 event.rawKey() 检测。
  if (event.rawKey().states().test(fcitx::KeyState::CapsLock)) {
    ev.mods |= OTOHA_FSM_MOD_CAPSLOCK;
  }

  if (sym == FcitxKey_BackSpace) {
    ev.key = OTOHA_FSM_KEY_BACKSPACE;
  } else if (sym == FcitxKey_Delete || sym == FcitxKey_KP_Delete) {
    ev.key = OTOHA_FSM_KEY_DELETE;
  } else if (sym == FcitxKey_Return || sym == FcitxKey_KP_Enter) {
    ev.key = OTOHA_FSM_KEY_RETURN;
  } else if (sym == FcitxKey_Escape) {
    ev.key = OTOHA_FSM_KEY_ESCAPE;
  } else if (sym == FcitxKey_space) {
    ev.key = OTOHA_FSM_KEY_SPACE;
  } else if (sym == FcitxKey_Tab) {
    ev.key = OTOHA_FSM_KEY_TAB;
  } else if (sym == FcitxKey_ISO_Left_Tab) {
    ev.key = OTOHA_FSM_KEY_ISO_LEFT_TAB;
  } else if (sym == FcitxKey_Left || sym == FcitxKey_KP_Left) {
    ev.key = OTOHA_FSM_KEY_LEFT;
  } else if (sym == FcitxKey_Right || sym == FcitxKey_KP_Right) {
    ev.key = OTOHA_FSM_KEY_RIGHT;
  } else if (sym == FcitxKey_Up || sym == FcitxKey_KP_Up) {
    ev.key = OTOHA_FSM_KEY_UP;
  } else if (sym == FcitxKey_Down || sym == FcitxKey_KP_Down) {
    ev.key = OTOHA_FSM_KEY_DOWN;
  } else if (sym == FcitxKey_Home || sym == FcitxKey_KP_Home) {
    ev.key = OTOHA_FSM_KEY_HOME;
  } else if (sym == FcitxKey_End || sym == FcitxKey_KP_End) {
    ev.key = OTOHA_FSM_KEY_END;
  } else if (sym == FcitxKey_Page_Up || sym == FcitxKey_KP_Page_Up) {
    ev.key = OTOHA_FSM_KEY_PAGE_UP;
  } else if (sym == FcitxKey_Page_Down || sym == FcitxKey_KP_Page_Down) {
    ev.key = OTOHA_FSM_KEY_PAGE_DOWN;
  } else if (sym == FcitxKey_Caps_Lock) {
    ev.key = OTOHA_FSM_KEY_CAPS_LOCK;
  } else if (sym >= FcitxKey_KP_0 && sym <= FcitxKey_KP_9) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_DIGIT;
    ev.ascii_ch = static_cast<uint8_t>('0' + (sym - FcitxKey_KP_0));
  } else if (sym == FcitxKey_KP_Add) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_ADD;
  } else if (sym == FcitxKey_KP_Subtract) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_SUB;
  } else if (sym == FcitxKey_KP_Multiply) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_MUL;
  } else if (sym == FcitxKey_KP_Divide) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_DIV;
  } else if (sym == FcitxKey_KP_Decimal) {
    ev.key = OTOHA_FSM_KEY_KEYPAD_DEC;
  } else if (sym >= 0x20 && sym < 0x7f) {
    ev.key = OTOHA_FSM_KEY_ASCII;
    ev.ascii_ch = static_cast<uint8_t>(sym);
  }
  return ev;
}

}  // namespace

OtohaFsmConfig OtohaEngine::buildFsmConfig() const {
  OtohaFsmConfig fcfg{};
  fcfg.page_size = static_cast<uint8_t>(std::clamp(cfg_.candidate_page_size, 3, 9));
  fcfg.horizontal_nav = (cfg_.candidate_nav_mode != "vertical");
  fcfg.comma_period_paging = cfg_.comma_period_paging;
  fcfg.select_char_brackets = cfg_.select_char_brackets;
  fcfg.punct_auto_commit = cfg_.punct_auto_commit;
  uint8_t mask = 0;
  for (const auto& k : cfg_.punct_auto_commit_keys) {
    if (k.size() == 1) {
      mask |= otoha_fsm_auto_commit_punct_bit(static_cast<uint8_t>(k[0]));
    }
  }
  fcfg.punct_auto_commit_mask = mask;
  fcfg.smart_number_punct = cfg_.smart_number_punct;
  fcfg.tools_calculator = cfg_.tools_calculator;
  fcfg.tools_unicode = cfg_.tools_unicode;
  fcfg.scheme_uses_semicolon = cfg_.scheme_uses_semicolon;
  if (cfg_.sentence_cycle_key == "off") {
    fcfg.cycle_key = OTOHA_FSM_CYCLE_OFF;
  } else if (cfg_.sentence_cycle_key == "grave") {
    fcfg.cycle_key = OTOHA_FSM_CYCLE_GRAVE;
  } else {
    fcfg.cycle_key = OTOHA_FSM_CYCLE_TAB;
  }
  fcfg.hint_delay_ms = cfg_.sentence_cycle_hint_delay_ms;
  fcfg.brace_punct_mode = cfg_.brace_punct_mode;
  return fcfg;
}

void OtohaEngine::applyDirectContextAction(fcitx::InputContext* ic, OtohaState* st, uint8_t action,
                                           uint8_t ascii_ch) {
  if (!st || !isContextAllowed(ic) || action == OTOHA_FSM_DIRECT_CTX_NONE) {
    return;
  }
  const std::string app = ic->program();
  switch (action) {
    case OTOHA_FSM_DIRECT_CTX_ENTER:
      otoha_ctx_store_on_enter(ctx_store_, app.data(), app.size(), st->wire_id_, 0);
      break;
    case OTOHA_FSM_DIRECT_CTX_BARE_BACKSPACE:
      otoha_ctx_store_on_bare_backspace(ctx_store_, app.data(), app.size(), st->wire_id_, 0);
      break;
    case OTOHA_FSM_DIRECT_CTX_CURSOR_BREAK:
      otoha_ctx_store_on_cursor_break(ctx_store_, app.data(), app.size(), st->wire_id_, false, 0);
      break;
    case OTOHA_FSM_DIRECT_CTX_CURSOR_BREAK_CLEARED_ALL:
      otoha_ctx_store_on_cursor_break(ctx_store_, app.data(), app.size(), st->wire_id_, true, 0);
      break;
    case OTOHA_FSM_DIRECT_CTX_COMMIT_ASCII: {
      const char ch = static_cast<char>(ascii_ch);
      otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_, &ch, 1, true,
                                false, 0);
      break;
    }
    default:
      break;
  }
}

void OtohaEngine::handleFsmOutcome(fcitx::InputContext* ic, OtohaState* st,
                                   const OtohaFsmOutcome& out) {
  if (!ic || !st || !st->fsm_) return;

  if (out.en_turn_report_chars > 0) {
    reportEnTurnChars(st, out.en_turn_report_chars);
  }

  if (out.punct_mode_toggled) {
    ic->updateProperty(&factory_);
    refreshStatusActions(ic);
    ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
  }

  if (out.direct_ctx_action != OTOHA_FSM_DIRECT_CTX_NONE) {
    applyDirectContextAction(ic, st, out.direct_ctx_action, out.direct_ctx_ascii);
  }

  if (out.aborted) {
    OtohaFsmStateSummary sum{};
    if (otoha_fsm_state_summary(st->fsm_, &sum)) {
      reportAbortTelemetry(ic, st, sum.last_abort_keystrokes, sum.last_abort_backspaces);
    }
    clearSessionPanel(ic, st, out.need_notify_session_clear);
    return;
  }

  if (out.has_forget) {
    (void)forgetCandidateByIndex(ic, st, out.forget_candidate_idx);
    return;
  }

  if (out.commit_kind != OTOHA_FSM_COMMIT_NONE) {
    commitFromFsm(ic, st);
    return;
  }

  if (out.need_compose) {
    composeAndRender(ic, st, out.is_cycle_or_hint);
    return;
  }

  if (out.panel_changed) {
    renderPanel(ic, st);
    return;
  }

  if (out.need_clear_panel) {
    clearSessionPanel(ic, st, out.need_notify_session_clear);
  }
}

void OtohaEngine::keyEvent(const fcitx::InputMethodEntry&, fcitx::KeyEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st || !st->fsm_) return;

  // 1. 密码框 / 排除应用即时透传并零化本地缓冲
  const bool sens = isSensitive(ic);
  const bool excl = cfg_.is_app_excluded(ic->program());
  if (sens || excl) {
    syncPrivacy(*st, sens, excl);
    if (ctx_store_) {
      if (!st->active_app_.empty() && st->active_app_ != ic->program()) {
        otoha_ctx_store_focus_out(ctx_store_, st->active_app_.data(), st->active_app_.size(),
                                  st->wire_id_, 0);
      }
      const std::string app = ic->program();
      otoha_ctx_store_clear_session(ctx_store_, app.data(), app.size(), st->wire_id_);
    }
    st->shift_pressed_alone_ = false;
    st->pre_shift_escape_ = false;
    st->pending_early_switch_ = 0;
    st->active_app_.clear();
    const bool had_raw = otoha_fsm_clear_privacy_and_quotes(st->fsm_);
    st->cancelHintTimer();
    st->ctx_frozen_ = false;
    if (had_raw) {
      clearSessionPanel(ic, st, true);
    }
    return;
  }

  // Wayland 共享 InputContext 切窗时未必先发 deactivate/activate，按键前同步当前应用初始态
  if (!event.isRelease() && ic->program() != st->active_app_) {
    st->shift_pressed_alone_ = false;
    applyAppInitialMode(ic, st);
  }

  const fcitx::Key key = event.key();
  const fcitx::KeySym sym = key.sym();

  // 2. 裸 Shift 短按切换中英文模式（若该侧 Shift 已被 Fcitx5 占用，交由框架与 PreInputMethod 管理）
  if (sym == FcitxKey_Shift_L || sym == FcitxKey_Shift_R) {
    if (isShiftOwnedByFcitx5(sym)) {
      st->shift_pressed_alone_ = false;
      return;
    }
    const bool other_mod = key.states().testAny(
        fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
    if (!event.isRelease()) {
      if (!other_mod) {
        st->shift_pressed_alone_ = true;
        st->shift_press_us_ = otoha::monotonic_us();
        st->shift_sym_ = sym;
      } else {
        st->shift_pressed_alone_ = false;
      }
      return;
    }
    if (st->shift_pressed_alone_ && st->shift_sym_ == sym) {
      st->shift_pressed_alone_ = false;
      const uint64_t now = otoha::monotonic_us();
      if (now >= st->shift_press_us_ && (now - st->shift_press_us_) <= 500000ULL) {
        switchAsciiMode(ic, st, !otoha_fsm_ascii_mode(st->fsm_), true);
        event.filterAndAccept();
      }
    }
    return;
  }

  if (!event.isRelease()) {
    st->shift_pressed_alone_ = false;
  }

  if (sym != FcitxKey_Caps_Lock && (event.isRelease() || key.isModifier())) {
    return;
  }
  if (sym == FcitxKey_Caps_Lock && event.isRelease()) {
    return;
  }

  // 3. 空输入非修饰态按键前刷新最新后端配置并重检应用排除名单
  OtohaFsmStateSummary sum{};
  (void)otoha_fsm_state_summary(st->fsm_, &sum);
  const bool has_cas = key.states().testAny(
      fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
  const bool capslock_on = event.rawKey().states().test(fcitx::KeyState::CapsLock);
  if (!sum.is_composing && !sum.ascii_mode && !has_cas && !capslock_on &&
      sym != FcitxKey_Caps_Lock) {
    (void)ensureSynced(true);
    if (cfg_.is_app_excluded(ic->program())) {
      if (ctx_store_) {
        const std::string app = ic->program();
        otoha_ctx_store_clear_session(ctx_store_, app.data(), app.size(), st->wire_id_);
      }
      st->active_app_.clear();
      (void)otoha_fsm_clear_privacy_and_quotes(st->fsm_);
      st->cancelHintTimer();
      st->ctx_frozen_ = false;
      syncPrivacy(*st, false, true);
      return;
    }
  }

  // 若宿主面板游标被外部操作修改过，先同步到状态机
  if (sum.is_composing && !sum.readonly_notice) {
    auto clist_base = ic->inputPanel().candidateList();
    if (auto* clist = dynamic_cast<fcitx::CommonCandidateList*>(clist_base.get())) {
      const int cur = clist->globalCursorIndex();
      if (cur >= 0) {
        otoha_fsm_set_selected_idx(st->fsm_, static_cast<size_t>(cur));
      }
    }
  }

  // 4. 委托核心交互状态机并执行返回的宿主动作
  const OtohaFsmKeyEvent fsm_ev = translateFcitxKey(event);
  const OtohaFsmConfig fsm_cfg = buildFsmConfig();
  const OtohaFsmOutcome out = otoha_fsm_on_key(st->fsm_, fsm_ev, &fsm_cfg);
  handleFsmOutcome(ic, st, out);
  if (out.consumed) {
    event.filterAndAccept();
  }
}

}  // namespace otoha::fcitx5_addon
