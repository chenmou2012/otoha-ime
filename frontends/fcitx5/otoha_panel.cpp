// Fcitx5 候选面板渲染、只读提示条、神经下划线词条与停手提示定时器。
//
// 许可证：GPL-3.0-or-later
#include "otoha_engine.h"

#include <fcitx-utils/capabilityflags.h>
#if __has_include(<fcitx-utils/eventloopinterface.h>)
#include <fcitx-utils/eventloopinterface.h>
#else
#include <fcitx-utils/event.h>
#endif
#include <fcitx-utils/textformatflags.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputpanel.h>
#include <fcitx/text.h>

#include <dlfcn.h>

#include <algorithm>
#include <ctime>
#include <type_traits>

namespace otoha::fcitx5_addon {
namespace {

/// 运行时动态探测 libFcitx5Core 是否导出 CandidateWord::setComment（Fcitx5 5.1.8+）。
[[maybe_unused]] bool trySetCandidateCommentRuntime(fcitx::CandidateWord* word,
                                                    const std::string& comment) {
  if (!word || comment.empty()) return false;
  using SetCommentFn = void (*)(fcitx::CandidateWord*, fcitx::Text);
  static const SetCommentFn fn = []() -> SetCommentFn {
    void* sym = ::dlsym(RTLD_DEFAULT, "_ZN5fcitx13CandidateWord10setCommentENS_4TextE");
    return reinterpret_cast<SetCommentFn>(sym);
  }();
  if (!fn) return false;
  fn(word, fcitx::Text(comment));
  return true;
}

/// 按神经预测下划线字节数构造带分段下划线格式的 Fcitx5 Text。
fcitx::Text buildCandidateText(const std::string& text, size_t ul_bytes) {
  fcitx::Text out;
  const size_t clamped = otoha::clamp_utf8_boundary(text, ul_bytes);
  if (clamped == 0) {
    out.append(text, fcitx::TextFormatFlag::NoFlag);
  } else if (clamped >= text.size()) {
    out.append(text, fcitx::TextFormatFlag::Underline);
  } else {
    out.append(text.substr(0, clamped), fcitx::TextFormatFlag::Underline);
    out.append(text.substr(clamped), fcitx::TextFormatFlag::NoFlag);
  }
  return out;
}

/// 支持神经下划线与鼠标点选的原生候选词条。
class OtohaCandidateWord final : public fcitx::CandidateWord {
 public:
  OtohaCandidateWord(OtohaEngine* engine, size_t index, const std::string& text,
                     const std::string& comment, size_t underline_bytes, bool show_underline)
      : fcitx::CandidateWord(buildCandidateText(text, show_underline ? underline_bytes : 0)),
        engine_(engine),
        index_(index) {
    attachComment(comment);
  }

  void select(fcitx::InputContext* ic) const override {
    if (engine_ && ic) {
      engine_->selectCandidateByIndex(ic, index_);
    }
  }

 private:
  template <typename Base = fcitx::CandidateWord>
  void attachComment(const std::string& comment) {
    if (comment.empty()) return;
    if constexpr (std::is_constructible_v<fcitx::DisplayOnlyCandidateWord, fcitx::Text,
                                          fcitx::Text>) {
      this->Base::setComment(fcitx::Text(comment));
    } else if (!trySetCandidateCommentRuntime(this, comment)) {
      fcitx::Text merged = this->text();
      merged.append(" " + comment, fcitx::TextFormatFlag::NoFlag);
      this->setText(std::move(merged));
    }
  }

  OtohaEngine* engine_;
  size_t index_;
};

}  // namespace

void OtohaEngine::showNotice(fcitx::InputContext* ic, OtohaState* st, const std::string& label,
                             const std::string& comment) {
  if (!st || !st->fsm_) return;
  st->cancelHintTimer();
  otoha_fsm_apply_readonly_notice(st->fsm_, label.data(), label.size(), comment.data(),
                                  comment.size());
  renderPanel(ic, st);
}

void OtohaEngine::scheduleHintTimer(fcitx::InputContext* ic, OtohaState* st) {
  if (!st || !st->fsm_) return;
  st->cancelHintTimer();
  OtohaFsmStateSummary sum{};
  if (!otoha_fsm_state_summary(st->fsm_, &sum)) return;
  if (!sum.hint_eligible || sum.hint_revealed || sum.hint_delay_ms <= 0 || sum.cycle_index != 0 ||
      !sum.is_composing) {
    return;
  }
  const uint64_t target_gen = st->hint_generation_;
  const uint64_t delay_us =
      static_cast<uint64_t>(std::clamp(sum.hint_delay_ms, 1, 2000)) * 1000ULL;
  auto ic_ref = ic->watch();
  st->hint_timer_ = instance_->eventLoop().addTimeEvent(
      CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + delay_us, 10000,
      [this, ic_ref, target_gen](fcitx::EventSourceTime*, uint64_t) {
        auto* target_ic = ic_ref.get();
        if (!target_ic || instance_->inputMethod(target_ic) != "otoha") return true;
        auto* target_st = target_ic->propertyFor(&factory_);
        if (!target_st || !target_st->fsm_ || target_st->hint_generation_ != target_gen) {
          return true;
        }
        if (otoha_fsm_on_hint_timer_fired(target_st->fsm_)) {
          composeAndRender(target_ic, target_st, true);
        }
        return true;
      });
}

void OtohaEngine::renderPanel(fcitx::InputContext* ic, OtohaState* st) {
  auto& panel = ic->inputPanel();
  panel.reset();
  if (!st || !st->fsm_) {
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    return;
  }

  OtohaFsmStateSummary sum{};
  if (!otoha_fsm_state_summary(st->fsm_, &sum) || !sum.is_composing) {
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    return;
  }

  const std::string raw = viewToString(otoha_fsm_raw_view(st->fsm_));
  const std::string confirmed = viewToString(otoha_fsm_confirmed_view(st->fsm_));
  const std::string display_preedit = viewToString(otoha_fsm_display_preedit_view(st->fsm_));

  const size_t seg_start = std::min(sum.seg_start, raw.size());
  const std::string tail = raw.substr(seg_start);
  const size_t clamped_cursor = std::clamp(sum.cursor, seg_start, raw.size());
  const auto [vis_tail, tail_cursor] = otoha::compute_preedit_display_and_cursor(
      tail, display_preedit, clamped_cursor - seg_start);
  const bool use_inline =
      cfg_.inline_preedit && ic->capabilityFlags().test(fcitx::CapabilityFlag::Preedit);

  fcitx::Text preedit;
  if (!confirmed.empty()) {
    preedit.append(confirmed, fcitx::TextFormatFlag::NoFlag);
  }
  preedit.append(vis_tail,
                 use_inline ? fcitx::TextFormatFlag::Underline : fcitx::TextFormatFlag::NoFlag);
  preedit.setCursor(static_cast<int>(confirmed.size() + tail_cursor));

  if (use_inline) {
    panel.setClientPreedit(preedit);
  } else {
    panel.setPreedit(preedit);
  }

  auto clist = std::make_unique<fcitx::CommonCandidateList>();
  const int page_size = std::clamp(cfg_.candidate_page_size, 3, 9);
  clist->setPageSize(page_size);
  std::vector<std::string> labels;
  labels.reserve(static_cast<size_t>(page_size));
  for (int i = 1; i <= page_size; ++i) {
    labels.push_back(std::to_string(i) + " ");
  }
  clist->setLabels(labels);
  clist->setLayoutHint(cfg_.candidate_nav_mode == "vertical"
                           ? fcitx::CandidateLayoutHint::Vertical
                           : fcitx::CandidateLayoutHint::Horizontal);
  clist->setCursorPositionAfterPaging(fcitx::CursorPositionAfterPaging::ResetToFirst);

  for (size_t i = 0; i < sum.candidates_len; ++i) {
    OtohaFsmCandidateView cv{};
    if (!otoha_fsm_candidate_at(st->fsm_, i, &cv)) continue;
    const std::string text = viewToString(cv.text);
    const std::string comment = viewToString(cv.comment);
    if (sum.readonly_notice) {
      if constexpr (std::is_constructible_v<fcitx::DisplayOnlyCandidateWord, fcitx::Text,
                                            fcitx::Text>) {
        clist->append<fcitx::DisplayOnlyCandidateWord>(fcitx::Text(text), fcitx::Text(comment));
      } else {
        auto word = std::make_unique<fcitx::DisplayOnlyCandidateWord>(fcitx::Text(text));
        if (!comment.empty() && !trySetCandidateCommentRuntime(word.get(), comment)) {
          fcitx::Text merged(text);
          merged.append(" " + comment, fcitx::TextFormatFlag::NoFlag);
          word = std::make_unique<fcitx::DisplayOnlyCandidateWord>(std::move(merged));
        }
        clist->append(std::move(word));
      }
    } else {
      clist->append<OtohaCandidateWord>(this, i, text, comment, cv.underline_bytes,
                                        cfg_.candidate_underline);
    }
  }
  if (!clist->empty()) {
    const int total = clist->totalSize();
    const int sel = (total > 0) ? std::min<int>(static_cast<int>(sum.selected_idx), total - 1) : 0;
    const int page = (page_size > 0) ? (sel / page_size) : 0;
    clist->setPage(page);
    clist->setGlobalCursorIndex(sel);
    panel.setCandidateList(std::move(clist));
  }

  ic->updatePreedit();
  ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
}

}  // namespace otoha::fcitx5_addon
