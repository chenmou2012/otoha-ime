// Fcitx5 键盘事件处理：模式切换、空输入标点、编辑与光标移动、选词翻页与顶屏逻辑。
//
// 许可证：GPL-3.0-or-later
#include "otoha_engine.h"

#include <fcitx-utils/key.h>
#include <fcitx-utils/keysym.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputpanel.h>

#include <algorithm>
#include <cctype>

namespace otoha::fcitx5_addon {
namespace {

int matchCycleKey(const fcitx::Key& key, const std::string& mode) {
  if (mode == "off") return 0;
  if (key.states().testAny(
          fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super})) {
    return 0;
  }
  const fcitx::KeySym sym = key.sym();
  if (mode == "tab") {
    if (sym == FcitxKey_ISO_Left_Tab) return -1;
    if (sym == FcitxKey_Tab) return key.states().test(fcitx::KeyState::Shift) ? -1 : 1;
  } else if (mode == "grave") {
    if (sym == FcitxKey_asciitilde) return -1;
    if (sym == FcitxKey_grave) return key.states().test(fcitx::KeyState::Shift) ? -1 : 1;
  }
  return 0;
}

/// 解析主键盘 1–9 或小键盘 KP_1–KP_9 对应的候选页内索引（0–8），非选词数字键返回 -1。
int matchCandidateDigitIndex(fcitx::KeySym sym) {
  if (sym >= FcitxKey_1 && sym <= FcitxKey_9) {
    return static_cast<int>(sym - FcitxKey_1);
  }
  if (sym >= FcitxKey_KP_1 && sym <= FcitxKey_KP_9) {
    return static_cast<int>(sym - FcitxKey_KP_1);
  }
  return -1;
}

/// 撤销最近一段已锁定汉字并恢复对应的编码起止与光标位置。
void popLastConfirmedPiece(OtohaState* st, bool cursor_to_piece_end) {
  if (st->confirmed_pieces_.empty()) return;
  const auto last = st->confirmed_pieces_.back();
  st->confirmed_pieces_.pop_back();
  if (st->confirmed_.size() >= last.text.size()) {
    st->confirmed_.erase(st->confirmed_.size() - last.text.size());
  } else {
    st->confirmed_.clear();
  }
  st->seg_start_ = last.code_start;
  st->cursor_ = cursor_to_piece_end ? std::min(last.code_end, st->raw_.size()) : st->raw_.size();
}

}  // namespace

void OtohaEngine::keyEvent(const fcitx::InputMethodEntry&, fcitx::KeyEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st) return;

  // 1. 密码框 / 排除应用即时透传并零化本地缓冲
  const bool sens = isSensitive(ic);
  const bool excl = cfg_.is_app_excluded(ic->program());
  if (sens || excl) {
    syncPrivacy(*st, sens, excl);
    st->quotes_.reset();
    st->shift_pressed_alone_ = false;
    st->en_turn_chars_ = 0;
    st->en_turn_last_us_ = 0;
    st->pending_early_switch_ = 0;
    st->active_app_.clear();
    otoha::zeroize_string(st->recent_ascii_tail_);
    if (!st->raw_.empty()) clearSession(ic, st, true);
    return;
  }

  // Wayland 共享 InputContext 切窗时未必先发 deactivate/activate，按键前同步当前应用初始态
  if (!event.isRelease() && ic->program() != st->active_app_) {
    st->shift_pressed_alone_ = false;
    applyAppInitialMode(ic, st);
  }

  const fcitx::Key key = event.key();
  const fcitx::KeySym sym = key.sym();

  // 2. 裸 Shift 短按切换中英文模式（超过 500ms 或组合键不触发）
  if (sym == FcitxKey_Shift_L || sym == FcitxKey_Shift_R) {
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
      if (otoha::monotonic_us() - st->shift_press_us_ <= 500000ULL) {
        flushEnTurnIfPending(st);
        if (!st->raw_.empty()) {
          const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
          const std::string commit_text =
              st->confirmed_.empty() ? st->raw_ : (st->confirmed_ + tail);
          clearSession(ic, st, true);
          ic->commitString(commit_text);
        }
        st->ascii_mode_ = !st->ascii_mode_;
        st->last_key_was_digit_ = false;
        st->quotes_.reset();
        otoha::zeroize_string(st->recent_ascii_tail_);
        if (!st->active_app_.empty()) {
          const uint64_t now = otoha::monotonic_us();
          if (!cfg_.privacy_mode) {
            manual_app_modes_[st->active_app_] = {st->ascii_mode_, now};
          }
          if (!st->app_had_input_ && st->app_activated_us_ > 0 && now >= st->app_activated_us_ &&
              now - st->app_activated_us_ <= otoha::kEarlyAppModeSwitchWindowUs) {
            st->pending_early_switch_ = st->ascii_mode_ ? 1 : -1;
          }
        }
        ic->updateProperty(&factory_);
        ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
        event.filterAndAccept();
      }
    }
    return;
  }

  if (!event.isRelease()) {
    st->shift_pressed_alone_ = false;
  }
  if (event.isRelease() || key.isModifier()) {
    return;
  }
  if (st->ascii_mode_) {
    st->last_key_was_digit_ = false;
    const bool en_has_cas = key.states().testAny(
        fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
    if (!en_has_cas) {
      if (sym == FcitxKey_Return || sym == FcitxKey_KP_Enter) {
        flushEnTurnIfPending(st);
        otoha::zeroize_string(st->recent_ascii_tail_);
      } else if (sym == FcitxKey_Escape) {
        st->en_turn_chars_ = 0;
        st->en_turn_last_us_ = 0;
        otoha::zeroize_string(st->recent_ascii_tail_);
      } else if (sym == FcitxKey_space) {
        if (st->en_turn_chars_ > 0) {
          st->en_turn_last_us_ = otoha::monotonic_us();
        }
        otoha::zeroize_string(st->recent_ascii_tail_);
      } else if (sym == FcitxKey_BackSpace) {
        if (st->en_turn_chars_ > 0) {
          --st->en_turn_chars_;
          if (st->en_turn_chars_ == 0) st->en_turn_last_us_ = 0;
        }
        otoha::zeroize_string(st->recent_ascii_tail_);
      } else if (sym >= 0x21 && sym < 0x7f) {
        const uint64_t now = otoha::monotonic_us();
        if (st->en_turn_chars_ > 0 && st->en_turn_last_us_ > 0 && now >= st->en_turn_last_us_ &&
            now - st->en_turn_last_us_ >= otoha::kEnTurnIdleGapUs) {
          flushEnTurnIfPending(st);
        }
        ++st->en_turn_chars_;
        st->en_turn_last_us_ = now;
        if (st->en_turn_chars_ >= 24) {
          flushEnTurnIfPending(st);
        }
      }
    }
    return;
  }

  // 2.5 Ctrl+. 快速切换中文/半角英文标点（对齐 Windows/macOS 端习惯）
  if (sym == FcitxKey_period && key.states().test(fcitx::KeyState::Ctrl) &&
      !key.states().testAny(
          fcitx::KeyStates{fcitx::KeyState::Alt, fcitx::KeyState::Super, fcitx::KeyState::Shift})) {
    st->ascii_punct_ = !st->ascii_punct_;
    st->last_key_was_digit_ = false;
    st->quotes_.reset();
    otoha::zeroize_string(st->recent_ascii_tail_);
    ic->updateProperty(&factory_);
    ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
    event.filterAndAccept();
    return;
  }

  const bool has_cas = key.states().testAny(
      fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
  const bool ctrl_only_bs =
      !st->raw_.empty() && sym == FcitxKey_BackSpace && key.states().test(fcitx::KeyState::Ctrl) &&
      !key.states().testAny(fcitx::KeyStates{fcitx::KeyState::Alt, fcitx::KeyState::Super});
  const bool ctrl_only_del =
      !st->raw_.empty() && (sym == FcitxKey_Delete || sym == FcitxKey_KP_Delete) &&
      key.states().test(fcitx::KeyState::Ctrl) &&
      !key.states().testAny(fcitx::KeyStates{fcitx::KeyState::Alt, fcitx::KeyState::Super});
  if (has_cas && !ctrl_only_bs && !ctrl_only_del) {
    st->last_key_was_digit_ = false;
    otoha::zeroize_string(st->recent_ascii_tail_);
    return;
  }

  // 3. 空输入态：数字与协议前缀智能半角标点、启动编码、计算器或直接映射中文标点
  if (st->raw_.empty()) {
    (void)ensureSynced(true);
    if (cfg_.is_app_excluded(ic->program())) {
      st->last_key_was_digit_ = false;
      st->active_app_.clear();
      otoha::zeroize_string(st->recent_ascii_tail_);
      syncPrivacy(*st, false, true);
      return;
    }
    const bool is_digit = !key.states().test(fcitx::KeyState::Shift) &&
                          ((sym >= FcitxKey_0 && sym <= FcitxKey_9) ||
                           (sym >= FcitxKey_KP_0 && sym <= FcitxKey_KP_9));
    if (is_digit) {
      st->last_key_was_digit_ = true;
      const char digit_ch = (sym >= FcitxKey_0 && sym <= FcitxKey_9)
                                ? static_cast<char>('0' + (sym - FcitxKey_0))
                                : static_cast<char>('0' + (sym - FcitxKey_KP_0));
      otoha::record_recent_ascii_tail(&st->recent_ascii_tail_, std::string(1, digit_ch));
      return;
    }
    if (!st->ascii_punct_ && cfg_.smart_number_punct &&
        ((st->last_key_was_digit_ && (sym == FcitxKey_period || sym == FcitxKey_colon)) ||
         (sym == FcitxKey_colon && otoha::is_protocol_colon_prefix(st->recent_ascii_tail_)))) {
      st->last_key_was_digit_ = false;
      otoha::zeroize_string(st->recent_ascii_tail_);
      ic->commitString(sym == FcitxKey_period ? "." : ":");
      event.filterAndAccept();
      return;
    }
    st->last_key_was_digit_ = false;
    if (sym == FcitxKey_equal && !key.states().test(fcitx::KeyState::Shift) &&
        cfg_.tools_calculator) {
      otoha::zeroize_string(st->recent_ascii_tail_);
      st->raw_.push_back('=');
      st->cursor_ = st->raw_.size();
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
    if (sym >= FcitxKey_a && sym <= FcitxKey_z && !key.states().test(fcitx::KeyState::Shift)) {
      otoha::zeroize_string(st->recent_ascii_tail_);
      st->raw_.push_back(static_cast<char>(sym));
      st->cursor_ = st->raw_.size();
      ++st->keystrokes_;
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
    if (!st->ascii_punct_ && sym >= 0x20 && sym < 0x7f) {
      const std::string punct = otoha::map_cn_punctuation(static_cast<char>(sym), &st->quotes_);
      if (!punct.empty()) {
        otoha::zeroize_string(st->recent_ascii_tail_);
        ic->commitString(punct);
        event.filterAndAccept();
        return;
      }
    }
    if (sym >= 0x20 && sym < 0x7f) {
      otoha::record_recent_ascii_tail(&st->recent_ascii_tail_,
                                      std::string(1, static_cast<char>(sym)));
    } else {
      otoha::zeroize_string(st->recent_ascii_tail_);
    }
    return;
  }

  // 4. 组句中：Escape / BackSpace（含 Ctrl+BackSpace 按音节退格与中部编辑） / Delete / Return
  if (sym == FcitxKey_Escape) {
    reportAbortTelemetry(ic, st);
    clearSession(ic, st, true);
    event.filterAndAccept();
    return;
  }

  if (sym == FcitxKey_BackSpace) {
    ++st->backspaces_;
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    const size_t cur = std::clamp(st->cursor_, seg_start, st->raw_.size());
    if (cur > seg_start) {
      if (ctrl_only_bs && cur == st->raw_.size()) {
        const size_t tail_len = st->raw_.size() - seg_start;
        const size_t next_tail =
            (st->has_prev_syllable_cut_ && st->prev_syllable_cut_ < tail_len)
                ? st->prev_syllable_cut_
                : (tail_len - 1);
        st->raw_.resize(seg_start + next_tail);
        st->cursor_ = st->raw_.size();
      } else {
        st->raw_.erase(cur - 1, 1);
        st->cursor_ = cur - 1;
      }
      if (st->seg_start_ == st->raw_.size()) {
        popLastConfirmedPiece(st, false);
      }
    } else if (!st->confirmed_pieces_.empty()) {
      popLastConfirmedPiece(st, true);
    }
    if (st->raw_.empty()) {
      clearSession(ic, st, true);
    } else {
      composeAndRender(ic, st, false);
    }
    event.filterAndAccept();
    return;
  }

  if (sym == FcitxKey_Delete || sym == FcitxKey_KP_Delete) {
    const bool forget_mod =
        (key.states().test(fcitx::KeyState::Ctrl) || key.states().test(fcitx::KeyState::Shift)) &&
        !key.states().testAny(fcitx::KeyStates{fcitx::KeyState::Alt, fcitx::KeyState::Super});
    if (forget_mod) {
      auto clist_base = ic->inputPanel().candidateList();
      auto* clist = dynamic_cast<fcitx::CommonCandidateList*>(clist_base.get());
      if (clist && !clist->empty() && !st->readonly_notice_) {
        const int cur_global = clist->globalCursorIndex();
        if (cur_global >= 0) {
          (void)forgetCandidateByIndex(ic, st, static_cast<size_t>(cur_global));
        }
      }
      event.filterAndAccept();
      return;
    }
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    const size_t cur = std::clamp(st->cursor_, seg_start, st->raw_.size());
    if (cur < st->raw_.size()) {
      ++st->backspaces_;
      st->raw_.erase(cur, 1);
      st->cursor_ = std::min(cur, st->raw_.size());
      if (st->seg_start_ == st->raw_.size()) {
        popLastConfirmedPiece(st, false);
      }
      if (st->raw_.empty()) {
        clearSession(ic, st, true);
      } else {
        composeAndRender(ic, st, false);
      }
    }
    event.filterAndAccept();
    return;
  }

  if (sym == FcitxKey_Return || sym == FcitxKey_KP_Enter) {
    const bool pure_raw_ascii = st->confirmed_.empty();
    const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
    const std::string commit_text = pure_raw_ascii ? st->raw_ : (st->confirmed_ + tail);
    if (!pure_raw_ascii && otoha::has_any_hanzi(commit_text)) {
      const bool strong_zh = (st->pending_early_switch_ == -1);
      st->pending_early_switch_ = 0;
      st->app_had_input_ = true;
      reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
    }
    clearSession(ic, st, true);
    if (pure_raw_ascii) {
      otoha::record_recent_ascii_tail(&st->recent_ascii_tail_, commit_text);
    }
    ic->commitString(commit_text);
    event.filterAndAccept();
    return;
  }

  // 4.5 竖排候选模式下，左右方向键与 Home/End 直接移动预编辑光标以便修改中间拼写
  const bool horiz = (cfg_.candidate_nav_mode != "vertical");
  if (!horiz) {
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    size_t min_cursor = seg_start;
    if (seg_start == 0 && !st->raw_.empty() && st->raw_[0] == '=') {
      min_cursor = 1;
    } else if (seg_start == 0 && st->raw_.size() >= 2 &&
               (st->raw_[0] == 'u' || st->raw_[0] == 'U') && st->raw_[1] == '+') {
      min_cursor = 2;
    }
    const size_t cur = std::clamp(st->cursor_, min_cursor, st->raw_.size());
    if (sym == FcitxKey_Left || sym == FcitxKey_KP_Left) {
      if (cur > min_cursor) {
        st->cursor_ = cur - 1;
        renderPanel(ic, st);
      }
      event.filterAndAccept();
      return;
    }
    if (sym == FcitxKey_Right || sym == FcitxKey_KP_Right) {
      if (cur < st->raw_.size()) {
        st->cursor_ = cur + 1;
        renderPanel(ic, st);
      }
      event.filterAndAccept();
      return;
    }
    if (sym == FcitxKey_Home || sym == FcitxKey_KP_Home) {
      if (cur != min_cursor) {
        st->cursor_ = min_cursor;
        renderPanel(ic, st);
      }
      event.filterAndAccept();
      return;
    }
    if (sym == FcitxKey_End || sym == FcitxKey_KP_End) {
      if (cur != st->raw_.size()) {
        st->cursor_ = st->raw_.size();
        renderPanel(ic, st);
      }
      event.filterAndAccept();
      return;
    }
  }

  // 5. 计算器与 Unicode `u+` 编码续写（均按当前光标位置插入）
  const auto insertAtCursor = [&](char ch) {
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    const size_t cur = std::clamp(st->cursor_, seg_start, st->raw_.size());
    st->raw_.insert(cur, 1, ch);
    st->cursor_ = cur + 1;
  };
  if (st->raw_[0] == '=' && cfg_.tools_calculator && sym >= 0x20 && sym < 0x7f &&
      otoha::is_calc_char(static_cast<int>(sym))) {
    insertAtCursor(static_cast<char>(sym));
    composeAndRender(ic, st, false);
    event.filterAndAccept();
    return;
  }
  if (cfg_.tools_unicode) {
    if ((st->raw_ == "u" || st->raw_ == "U") && sym == FcitxKey_plus) {
      insertAtCursor('+');
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
    if (st->raw_.size() >= 2 && (st->raw_[0] == 'u' || st->raw_[0] == 'U') && st->raw_[1] == '+' &&
        sym >= 0x20 && sym < 0x7f && otoha::is_hex_char(static_cast<int>(sym))) {
      insertAtCursor(static_cast<char>(std::tolower(static_cast<unsigned char>(sym))));
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
  }

  // 6. 双拼分号韵母键与常规编码字母（按当前光标位置插入）
  if (sym == FcitxKey_semicolon && !key.states().test(fcitx::KeyState::Shift) &&
      cfg_.scheme_uses_semicolon) {
    insertAtCursor(';');
    ++st->keystrokes_;
    composeAndRender(ic, st, false);
    event.filterAndAccept();
    return;
  }
  if ((sym >= FcitxKey_a && sym <= FcitxKey_z && !key.states().test(fcitx::KeyState::Shift)) ||
      (sym == FcitxKey_apostrophe && !key.states().test(fcitx::KeyState::Shift))) {
    insertAtCursor(static_cast<char>(sym));
    ++st->keystrokes_;
    composeAndRender(ic, st, false);
    event.filterAndAccept();
    return;
  }

  // 7. 离线或无模型只读提示态下拦截空格与数字键（含小键盘），防止提示文案误上屏
  if (st->readonly_notice_) {
    if (sym == FcitxKey_space || matchCandidateDigitIndex(sym) >= 0) {
      event.filterAndAccept();
      return;
    }
  }

  auto clist_base = ic->inputPanel().candidateList();
  auto* clist = dynamic_cast<fcitx::CommonCandidateList*>(clist_base.get());

  // 8. 空格首选、主/小键盘数字选词、翻页、方向键导航与以词定字
  if (clist && !clist->empty() && !st->readonly_notice_) {
    const int page_size = std::max(1, clist->pageSize());
    const int cur_page = std::max(0, clist->currentPage());
    const int cur_global = std::max(0, clist->globalCursorIndex());

    if (sym == FcitxKey_space) {
      selectCandidateByIndex(ic, static_cast<size_t>(cur_global));
      event.filterAndAccept();
      return;
    }

    const int digit_idx =
        !key.states().test(fcitx::KeyState::Shift) ? matchCandidateDigitIndex(sym) : -1;
    if (digit_idx >= 0) {
      if (digit_idx < clist->size()) {
        const size_t global_idx = static_cast<size_t>(cur_page * page_size + digit_idx);
        selectCandidateByIndex(ic, global_idx);
      }
      event.filterAndAccept();
      return;
    }

    if (sym == FcitxKey_KP_0) {
      selectCandidateByIndex(ic, static_cast<size_t>(cur_global), "0", false);
      st->last_key_was_digit_ = true;
      otoha::record_recent_ascii_tail(&st->recent_ascii_tail_, "0");
      event.filterAndAccept();
      return;
    }

    const bool page_prev = (sym == FcitxKey_Page_Up || sym == FcitxKey_minus ||
                            (cfg_.comma_period_paging && sym == FcitxKey_comma));
    const bool page_next = (sym == FcitxKey_Page_Down || sym == FcitxKey_equal ||
                            (cfg_.comma_period_paging && sym == FcitxKey_period));
    if (page_prev) {
      if (clist->hasPrev()) {
        clist->prev();
        ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
      }
      event.filterAndAccept();
      return;
    }
    if (page_next) {
      if (clist->hasNext()) {
        clist->next();
        ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
      }
      event.filterAndAccept();
      return;
    }

    if ((horiz && (sym == FcitxKey_Left || sym == FcitxKey_KP_Left || sym == FcitxKey_Up ||
                   sym == FcitxKey_KP_Up)) ||
        (!horiz && (sym == FcitxKey_Up || sym == FcitxKey_KP_Up))) {
      clist->prevCandidate();
      ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
      event.filterAndAccept();
      return;
    }
    if ((horiz && (sym == FcitxKey_Right || sym == FcitxKey_KP_Right || sym == FcitxKey_Down ||
                   sym == FcitxKey_KP_Down)) ||
        (!horiz && (sym == FcitxKey_Down || sym == FcitxKey_KP_Down))) {
      clist->nextCandidate();
      ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
      event.filterAndAccept();
      return;
    }

    // 原生 `[` / `]` 以词定字
    if (cfg_.select_char_brackets && !key.states().test(fcitx::KeyState::Shift) &&
        (sym == FcitxKey_bracketleft || sym == FcitxKey_bracketright)) {
      const size_t idx = static_cast<size_t>(cur_global);
      if (idx < st->candidates_.size() && !st->candidates_[idx].text.empty()) {
        const std::string picked_char = (sym == FcitxKey_bracketleft)
                                            ? otoha::utf8_first_char(st->candidates_[idx].text)
                                            : otoha::utf8_last_char(st->candidates_[idx].text);
        if (!picked_char.empty()) {
          const std::string final_text = st->confirmed_ + picked_char;
          if (otoha::has_any_hanzi(final_text)) {
            const bool strong_zh = (st->pending_early_switch_ == -1);
            st->pending_early_switch_ = 0;
            st->app_had_input_ = true;
            reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
          }
          clearSession(ic, st, true);
          ic->commitString(final_text);
          event.filterAndAccept();
          return;
        }
      }
    }

    // Tab / 反引号整句原地轮换
    const int cycle_dir = matchCycleKey(key, cfg_.sentence_cycle_key);
    if (cycle_dir != 0) {
      if (st->sentence_count_ >= 2) {
        const size_t n = st->sentence_count_;
        st->cycle_index_ =
            (cycle_dir > 0) ? ((st->cycle_index_ + 1) % n) : ((st->cycle_index_ + n - 1) % n);
        ++st->tab_cycles_;
        composeAndRender(ic, st, true);
      }
      event.filterAndAccept();
      return;
    }

    // 标点一键顶屏与未映射半角符号/大写字母自动顶屏（半角标点态下直接原样输出 ASCII 标点）
    if (sym >= 0x20 && sym < 0x7f) {
      const char ch = static_cast<char>(sym);
      if (!st->ascii_punct_) {
        const std::string punct = otoha::map_cn_punctuation(ch, &st->quotes_);
        if (!punct.empty()) {
          if (otoha::is_auto_commit_punct_key(ch)) {
            const std::string kstr(1, ch);
            if (!cfg_.punct_auto_commit || cfg_.punct_auto_commit_keys.count(kstr) == 0) {
              event.filterAndAccept();
              return;
            }
            selectCandidateByIndex(ic, static_cast<size_t>(cur_global), punct, true);
            event.filterAndAccept();
            return;
          }
          selectCandidateByIndex(ic, static_cast<size_t>(cur_global), punct, false);
          event.filterAndAccept();
          return;
        }
      }
      selectCandidateByIndex(ic, static_cast<size_t>(cur_global), std::string(1, ch), false);
      st->last_key_was_digit_ = (ch >= '0' && ch <= '9');
      otoha::record_recent_ascii_tail(&st->recent_ascii_tail_, std::string(1, ch));
      event.filterAndAccept();
      return;
    }
  }

  // 组句期间吞掉未映射的其它字符，防止中途漏字打断编码
  event.filterAndAccept();
}

}  // namespace otoha::fcitx5_addon
