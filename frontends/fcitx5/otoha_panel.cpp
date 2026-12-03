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

#include <algorithm>
#include <ctime>
#include <type_traits>

namespace otoha::fcitx5_addon {
namespace {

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
  OtohaCandidateWord(OtohaEngine* engine, size_t index, const ComposedItem& item,
                     bool show_underline)
      : fcitx::CandidateWord(
            buildCandidateText(item.text, show_underline ? item.underline_bytes : 0)),
        engine_(engine),
        index_(index) {
    attachComment(item.comment);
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
    // Fcitx5 5.1.8+ 提供独立 comment 字段；5.1.7 回退拼接到候选尾部显示
    if constexpr (std::is_constructible_v<fcitx::DisplayOnlyCandidateWord, fcitx::Text,
                                          fcitx::Text>) {
      this->Base::setComment(fcitx::Text(comment));
    } else {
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
  st->cancelHintTimer();
  st->candidates_.clear();
  st->sentence_count_ = 0;
  st->cycle_index_ = 0;
  st->hint_eligible_ = false;
  st->hint_revealed_ = false;
  st->readonly_notice_ = true;
  st->display_preedit_ = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
  st->prev_syllable_cut_ = 0;
  st->has_prev_syllable_cut_ = false;

  ComposedItem item;
  item.text = label;
  item.comment = comment;
  item.preedit = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
  item.source = "otoha_notice";
  item.start = st->seg_start_;
  item.end = st->raw_.size();
  item.underline_bytes = 0;
  st->candidates_.push_back(std::move(item));
  renderPanel(ic, st);
}

void OtohaEngine::scheduleHintTimer(fcitx::InputContext* ic, OtohaState* st) {
  st->cancelHintTimer();
  if (!st->hint_eligible_ || st->hint_revealed_ || st->hint_delay_ms_ <= 0 ||
      st->cycle_index_ != 0 || st->raw_.empty()) {
    return;
  }
  const uint64_t target_gen = st->hint_generation_;
  const uint64_t delay_us =
      static_cast<uint64_t>(std::clamp(st->hint_delay_ms_, 1, 2000)) * 1000ULL;
  auto ic_ref = ic->watch();
  st->hint_timer_ = instance_->eventLoop().addTimeEvent(
      CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + delay_us, 10000,
      [this, ic_ref, target_gen](fcitx::EventSourceTime*, uint64_t) {
        auto* target_ic = ic_ref.get();
        if (!target_ic) return true;
        auto* target_st = target_ic->propertyFor(&factory_);
        if (!target_st || target_st->hint_generation_ != target_gen) return true;
        if (target_st->raw_.empty() || !target_st->hint_eligible_ || target_st->hint_revealed_ ||
            target_st->cycle_index_ != 0) {
          return true;
        }
        target_st->hint_revealed_ = true;
        target_st->saw_hint_shown_ = true;
        composeAndRender(target_ic, target_st, true);
        return true;
      });
}

void OtohaEngine::renderPanel(fcitx::InputContext* ic, OtohaState* st) {
  auto& panel = ic->inputPanel();
  panel.reset();
  if (st->raw_.empty()) {
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    return;
  }

  const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
  const std::string tail = st->raw_.substr(seg_start);
  const size_t clamped_cursor = std::clamp(st->cursor_, seg_start, st->raw_.size());
  const auto [vis_tail, tail_cursor] =
      otoha::compute_preedit_display_and_cursor(tail, st->display_preedit_, clamped_cursor - seg_start);
  const bool use_inline =
      cfg_.inline_preedit && ic->capabilityFlags().test(fcitx::CapabilityFlag::Preedit);

  fcitx::Text preedit;
  if (!st->confirmed_.empty()) {
    preedit.append(st->confirmed_, fcitx::TextFormatFlag::NoFlag);
  }
  // 浮窗内固定展示时去除冗余整段下划线，仅在显式开启行内预编辑时保留下划线以区分正文。
  preedit.append(vis_tail,
                 use_inline ? fcitx::TextFormatFlag::Underline : fcitx::TextFormatFlag::NoFlag);
  preedit.setCursor(static_cast<int>(st->confirmed_.size() + tail_cursor));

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

  for (size_t i = 0; i < st->candidates_.size(); ++i) {
    if (st->readonly_notice_) {
      if constexpr (std::is_constructible_v<fcitx::DisplayOnlyCandidateWord, fcitx::Text,
                                            fcitx::Text>) {
        clist->append<fcitx::DisplayOnlyCandidateWord>(fcitx::Text(st->candidates_[i].text),
                                                       fcitx::Text(st->candidates_[i].comment));
      } else {
        fcitx::Text merged(st->candidates_[i].text);
        if (!st->candidates_[i].comment.empty()) {
          merged.append(" " + st->candidates_[i].comment, fcitx::TextFormatFlag::NoFlag);
        }
        clist->append<fcitx::DisplayOnlyCandidateWord>(std::move(merged));
      }
    } else {
      clist->append<OtohaCandidateWord>(this, i, st->candidates_[i], cfg_.candidate_underline);
    }
  }
  if (!clist->empty()) {
    clist->setGlobalCursorIndex(0);
    panel.setCandidateList(std::move(clist));
  }

  ic->updatePreedit();
  ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
}

}  // namespace otoha::fcitx5_addon
