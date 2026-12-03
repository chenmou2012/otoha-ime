// Otoha 原生直连 Fcitx5 输入法引擎实现。
//
// 许可证：GPL-3.0-or-later
// 直接通过本地 Unix Domain Socket 与 otoha-runtime 通信，仅链接公开稳定的 Fcitx5Core API，
// 与用户既有的 fcitx5-rime 及其他输入法零冲突共存。
#include "otoha_engine.h"

#if __has_include(<nlohmann/json.hpp>)
#include <nlohmann/json.hpp>
#else
#include <json.hpp>
#endif

#include <fcitx-utils/capabilityflags.h>
#if __has_include(<fcitx-utils/eventloopinterface.h>)
#include <fcitx-utils/eventloopinterface.h>
#else
#include <fcitx-utils/event.h>
#endif
#include <fcitx-utils/key.h>
#include <fcitx-utils/keysym.h>
#include <fcitx-utils/textformatflags.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/statusarea.h>
#include <fcitx/text.h>
#include <fcitx/userinterfacemanager.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <type_traits>
#include <unordered_set>

namespace otoha::fcitx5_addon {
namespace {

using J = nlohmann::json;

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

/// 计算预编辑尾段的展示文本与视觉光标字节偏移。
///
/// - 光标位于编码末尾时，原样保留后端格式化后的预编辑（全拼分节撇号或双拼展开全拼）；
/// - 光标位于编码中部时，若展示文本与原始编码除插入的 `'` 外逐字符一致（全拼场景），
///   则精确映射光标到带撇号的对应位置；若为双拼展开文本等非等长展示，则临时展示原始编码串，
///   确保左右移光标、插入与删除时所见即所得。
std::pair<std::string, size_t> computePreeditDisplayAndCursor(const std::string& tail,
                                                              const std::string& display_tail,
                                                              size_t rel_cursor) {
  const size_t clamped = std::min(rel_cursor, tail.size());
  if (display_tail.empty()) {
    return {tail, clamped};
  }
  if (clamped == tail.size()) {
    return {display_tail, display_tail.size()};
  }
  size_t i = 0;
  size_t j = 0;
  size_t mapped_cursor = 0;
  bool cursor_recorded = false;
  while (i < tail.size() || j < display_tail.size()) {
    if (!cursor_recorded && i == clamped) {
      mapped_cursor = j;
      cursor_recorded = true;
    }
    if (j < display_tail.size() && display_tail[j] == '\'' &&
        (i >= tail.size() || tail[i] != '\'')) {
      ++j;
      continue;
    }
    if (i >= tail.size() || j >= display_tail.size() || tail[i] != display_tail[j]) {
      return {tail, clamped};
    }
    ++i;
    ++j;
  }
  if (!cursor_recorded) {
    mapped_cursor = j;
  }
  return {display_tail, mapped_cursor};
}

/// 按神经预测下划线字节数构造带分段下划线格式的 Fcitx5 Text。
fcitx::Text buildCandidateText(const std::string& text, size_t ul_bytes) {
  fcitx::Text out;
  size_t clamped = std::min(ul_bytes, text.size());
  while (clamped > 0 && clamped < text.size() &&
         (static_cast<unsigned char>(text[clamped]) & 0xC0) == 0x80) {
    --clamped;
  }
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
      : fcitx::CandidateWord(buildCandidateText(item.text, show_underline ? item.underline_bytes : 0)),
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

OtohaState::~OtohaState() {
  cancelHintTimer();
  clearComposition();
}

void OtohaState::cancelHintTimer() {
  hint_timer_.reset();
  ++hint_generation_;
}

void OtohaState::clearComposition() {
  cancelHintTimer();
  otoha::zeroize_string(raw_);
  otoha::zeroize_string(confirmed_);
  otoha::zeroize_string(display_preedit_);
  for (auto& p : confirmed_pieces_) otoha::zeroize_string(p.text);
  confirmed_pieces_.clear();
  for (auto& c : candidates_) {
    otoha::zeroize_string(c.text);
    otoha::zeroize_string(c.preedit);
  }
  candidates_.clear();
  seg_start_ = 0;
  cursor_ = 0;
  prev_syllable_cut_ = 0;
  has_prev_syllable_cut_ = false;
  readonly_notice_ = false;
  sentence_count_ = 0;
  cycle_index_ = 0;
  hint_eligible_ = false;
  hint_revealed_ = false;
  keystrokes_ = 0;
  backspaces_ = 0;
  tab_cycles_ = 0;
  saw_hint_shown_ = false;
}

OtohaEngine::OtohaEngine(fcitx::Instance* instance)
    : instance_(instance),
      factory_([this](fcitx::InputContext&) { return new OtohaState(next_wire_id_++); }) {
  instance_->inputContextManager().registerProperty("otohaState", &factory_);

  studio_action_.setShortText("打开 Otoha 控制面板");
  studio_action_.setIcon("otoha-studio");
  instance_->userInterfaceManager().registerAction("otoha-studio", &studio_action_);
  connections_.emplace_back(
      studio_action_.connect<fcitx::SimpleAction::Activated>([](fcitx::InputContext*) {
        const char* home = std::getenv("HOME");
        const std::string home_str = home ? home : "";
        std::string bin;
        for (const std::string& cand :
             {home_str.empty() ? std::string() : (home_str + "/.local/bin/otoha-studio"),
              std::string("/usr/bin/otoha-studio")}) {
          if (!cand.empty() && std::filesystem::exists(cand)) {
            bin = cand;
            break;
          }
        }
        if (bin.empty()) return;
        pid_t pid = ::fork();
        if (pid == 0) {
          // 二次 fork 让控制面板进程脱离宿主父子关系，避免 fcitx5 累积僵尸子进程。
          pid_t grand = ::fork();
          if (grand == 0) {
            ::setsid();
            ::execl(bin.c_str(), bin.c_str(), static_cast<char*>(nullptr));
            ::_exit(127);
          }
          ::_exit(0);
        } else if (pid > 0) {
          ::waitpid(pid, nullptr, 0);
        }
      }));

  // 监听密码框/敏感属性切换与失焦事件，确保零敏感缓存残留。
  watchers_.push_back(instance_->watchEvent(
      fcitx::EventType::InputContextCapabilityChanged, fcitx::EventWatcherPhase::Default,
      [this](fcitx::Event& ev) {
        auto* ic = static_cast<fcitx::InputContextEvent&>(ev).inputContext();
        if (!ic) return;
        auto* st = ic->propertyFor(&factory_);
        if (!st) return;
        const bool sens = isSensitive(ic);
        const bool excl = cfg_.excluded_apps.count(ic->program()) > 0;
        syncPrivacy(*st, sens, excl);
        if (sens || excl) {
          clearSession(ic, st, true);
        }
      }));

  // 前端加载时异步探测后台推理服务，离线则自动尝试拉起（失败超过 3 次发送系统通知），不阻塞 Fcitx5 事件循环。
  otoha::start_runtime_bootstrap_async();
}

OtohaEngine::~OtohaEngine() {
  watchers_.clear();
  connections_.clear();
  ipc_.disconnect(0);
}

bool OtohaEngine::isSensitive(fcitx::InputContext* ic) {
  return ic && ic->capabilityFlags().testAny(fcitx::CapabilityFlags{
                   fcitx::CapabilityFlag::Password, fcitx::CapabilityFlag::Sensitive});
}

void OtohaEngine::applyConfigJson(const void* json_obj, uint64_t ver) {
  otoha::apply_config_json(cfg_, &config_version_, *static_cast<const J*>(json_obj), ver);
}

void OtohaEngine::onDisconnect() {
  connected_synced_ = false;
  instance_->inputContextManager().foreach([this](fcitx::InputContext* ic) {
    if (auto* st = ic->propertyFor(&factory_)) {
      st->privacy_synced_ = false;
    }
    return true;
  });
}

bool OtohaEngine::ensureSynced(bool force_poll) {
  if (!ipc_.is_connected()) onDisconnect();
  if (!ipc_.ensure_connected()) return false;

  const uint64_t now = otoha::monotonic_us();
  if (!connected_synced_ || (force_poll && now - last_config_poll_us_ >= otoha::kConfigPollIntervalUs)) {
    std::string reply;
    if (!ipc_.roundtrip("{\"type\":\"get_config\"}", &reply, 20)) {
      onDisconnect();
      return false;
    }
    try {
      J g = J::parse(reply);
      if (g.contains("config")) {
        applyConfigJson(&g["config"], g.value("config_version", uint64_t(0)));
      }
      connected_synced_ = true;
      last_config_poll_us_ = now;
    } catch (...) {
      onDisconnect();
      return false;
    }
  }
  return true;
}

void OtohaEngine::syncPrivacy(OtohaState& st, bool sensitive, bool excluded) {
  if (st.privacy_synced_ && st.last_sensitive_ == sensitive && st.last_excluded_ == excluded) {
    return;
  }
  st.last_sensitive_ = sensitive;
  st.last_excluded_ = excluded;
  if (ipc_.is_connected()) {
    J msg = {{"type", "privacy"},
             {"session", st.wire_id_},
             {"sensitive", sensitive},
             {"excluded", excluded}};
    if (ipc_.send_only(msg.dump())) {
      st.privacy_synced_ = true;
    } else {
      onDisconnect();
    }
  } else {
    st.privacy_synced_ = false;
  }
}

void OtohaEngine::notifySessionClear(uint64_t wire_id) {
  if (ipc_.is_connected()) {
    J msg = {{"type", "session_clear"}, {"session", wire_id}};
    if (!ipc_.send_only(msg.dump())) onDisconnect();
  }
}

void OtohaEngine::clearSession(fcitx::InputContext* ic, OtohaState* st, bool send_clear) {
  if (st) {
    const bool had_raw = !st->raw_.empty();
    st->clearComposition();
    st->last_key_was_digit_ = false;
    if (send_clear && had_raw) {
      notifySessionClear(st->wire_id_);
    }
  }
  if (ic) {
    ic->inputPanel().reset();
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
  }
}

void OtohaEngine::activate(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, &studio_action_);
  (void)ensureSynced(true);
  if (auto* st = ic->propertyFor(&factory_)) {
    syncPrivacy(*st, isSensitive(ic), cfg_.excluded_apps.count(ic->program()) > 0);
  }
}

void OtohaEngine::deactivate(const fcitx::InputMethodEntry& entry,
                             fcitx::InputContextEvent& event) {
  reset(entry, event);
}

void OtohaEngine::reset(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (st) {
    st->shift_pressed_alone_ = false;
  }
  clearSession(ic, st, true);
}

std::string OtohaEngine::subMode(const fcitx::InputMethodEntry&, fcitx::InputContext& ic) {
  auto* st = ic.propertyFor(&factory_);
  if (st && st->ascii_mode_) return "英文";
  std::string label = otoha::scheme_display_name(cfg_.input_scheme);
  if (st && st->ascii_punct_) {
    label += " · 半角标点";
  }
  return label;
}

std::string OtohaEngine::subModeLabelImpl(const fcitx::InputMethodEntry&,
                                          fcitx::InputContext& ic) {
  auto* st = ic.propertyFor(&factory_);
  return (st && st->ascii_mode_) ? "英" : "音";
}

std::string OtohaEngine::mapPunctuation(OtohaState* st, char ch) const {
  switch (ch) {
    case ',':
      return "，";
    case '.':
      return "。";
    case '?':
      return "？";
    case '!':
      return "！";
    case ':':
      return "：";
    case ';':
      return "；";
    case '(':
      return "（";
    case ')':
      return "）";
    case '[':
      return "【";
    case ']':
      return "】";
    case '<':
      return "《";
    case '>':
      return "》";
    case '\\':
      return "、";
    case '^':
      return "……";
    case '_':
      return "——";
    case '$':
      return "￥";
    case '`':
      return "·";
    case '"': {
      const bool open = st ? !st->quote_double_open_ : true;
      if (st) st->quote_double_open_ = open;
      return open ? "“" : "”";
    }
    case '\'': {
      const bool open = st ? !st->quote_single_open_ : true;
      if (st) st->quote_single_open_ = open;
      return open ? "‘" : "’";
    }
    default:
      return {};
  }
}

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
      computePreeditDisplayAndCursor(tail, st->display_preedit_, clamped_cursor - seg_start);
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

void OtohaEngine::composeAndRender(fcitx::InputContext* ic, OtohaState* st,
                                   bool is_cycle_or_hint) {
  if (st->raw_.empty()) {
    clearSession(ic, st, true);
    return;
  }
  const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
  if (tail.empty()) {
    clearSession(ic, st, true);
    return;
  }

  if (!ensureSynced(false)) {
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
    return;
  }

  const bool sens = isSensitive(ic);
  const bool excl = cfg_.excluded_apps.count(ic->program()) > 0;
  syncPrivacy(*st, sens, excl);
  if (sens || excl) {
    clearSession(ic, st, true);
    return;
  }

  if (!is_cycle_or_hint) {
    st->cycle_index_ = 0;
    st->hint_revealed_ = false;
  }
  const bool allow_hint = st->hint_revealed_ || (cfg_.sentence_cycle_hint_delay_ms == 0);
  const uint64_t req_id = next_request_id_++;

  J msg = {{"type", "compose"},
           {"version", 1},
           {"session", st->wire_id_},
           {"request", req_id},
           {"raw", tail},
           {"seg_start", st->seg_start_},
           {"confirmed", st->confirmed_},
           {"full_raw", st->raw_},
           {"cycle_index", st->cycle_index_},
           {"allow_hint", allow_hint},
           {"client_config_version", config_version_}};
  if (!ic->program().empty()) {
    msg["app"] = ic->program();
  }

  std::string reply_line;
  const int timeout_ms =
      otoha::IpcClient::sync_timeout_ms_for_syllables(std::max<size_t>(2, tail.size() / 2));
  if (!ipc_.roundtrip(msg.dump(), &reply_line, timeout_ms)) {
    onDisconnect();
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
    return;
  }

  try {
    J res = J::parse(reply_line);
    otoha::zeroize_string(reply_line);
    if (res.value("version", 0) != 1 || res.value("request", uint64_t(0)) != req_id) {
      ipc_.disconnect(250000ULL);
      onDisconnect();
      showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
      return;
    }
    if (res.contains("config") && res["config"].is_object()) {
      applyConfigJson(&res["config"], res.value("config_version", uint64_t(0)));
    } else if (res.contains("config_version") && res["config_version"].is_number_unsigned()) {
      config_version_ = res["config_version"].get<uint64_t>();
    }
    if (res.contains("error") && !res["error"].is_null()) {
      const std::string err = res["error"].get<std::string>();
      if (err == "no_model") {
        showNotice(ic, st, otoha::kNoModelLabel, otoha::kNoModelComment);
      } else if (err == "lexicon_unavailable") {
        showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
      } else {
        st->candidates_.clear();
        st->readonly_notice_ = false;
        renderPanel(ic, st);
      }
      return;
    }

    st->readonly_notice_ = false;
    st->display_preedit_ = (res.contains("display_preedit") && res["display_preedit"].is_string())
                               ? res["display_preedit"].get<std::string>()
                               : tail;
    if (res.contains("prev_syllable_cut") && res["prev_syllable_cut"].is_number_unsigned()) {
      st->prev_syllable_cut_ = res["prev_syllable_cut"].get<size_t>();
      st->has_prev_syllable_cut_ = true;
    } else {
      st->prev_syllable_cut_ = 0;
      st->has_prev_syllable_cut_ = false;
    }
    st->candidates_.clear();
    if (res.contains("candidates") && res["candidates"].is_array()) {
      const auto& arr = res["candidates"];
      st->candidates_.reserve(arr.size());
      for (const auto& item : arr) {
        std::string text = item.value("text", "");
        if (text.empty()) continue;
        ComposedItem ci;
        ci.text = std::move(text);
        ci.comment = item.value("comment", "");
        ci.preedit = item.value("preedit", tail);
        ci.source = item.value("source", "otoha_lex");
        ci.start = item.value("start", st->seg_start_);
        ci.end = item.value("end", st->raw_.size());
        ci.underline_bytes = item.value("underline_bytes", size_t(0));
        st->candidates_.push_back(std::move(ci));
      }
    }

    st->sentence_count_ = res.value("sentence_count", size_t(0));
    st->hint_eligible_ = res.value("hint_eligible", false);
    st->hint_delay_ms_ =
        std::clamp(res.value("hint_delay_ms", cfg_.sentence_cycle_hint_delay_ms), 0, 2000);
    if (st->sentence_count_ >= 2 && !is_cycle_or_hint) {
      st->hint_revealed_ = st->hint_eligible_ && (st->hint_delay_ms_ == 0);
      if (st->hint_revealed_) st->saw_hint_shown_ = true;
    } else if (st->sentence_count_ < 2) {
      st->hint_eligible_ = false;
      st->hint_revealed_ = false;
    }

    renderPanel(ic, st);
    scheduleHintTimer(ic, st);
  } catch (...) {
    otoha::zeroize_string(reply_line);
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
  }
}

void OtohaEngine::commitWithTelemetry(fcitx::InputContext* ic, OtohaState* st,
                                      const std::string& text, const std::string& primary_source,
                                      size_t candidate_index, const std::string& trailing_punct,
                                      bool punct_auto_commit) {
  const std::string final_commit = text + trailing_punct;
  const bool blocked = isSensitive(ic) || cfg_.excluded_apps.count(ic->program()) > 0 ||
                       cfg_.stats_excluded_apps.count(ic->program()) > 0;
  const size_t chars = otoha::utf8_count(text);
  const bool should_record =
      !text.empty() &&
      (otoha::has_any_hanzi(text) || primary_source == "otoha_user" || primary_source == "otoha_tool");

  if (!blocked && cfg_.stats_enabled && should_record && ipc_.is_connected()) {
    J ev = {{"session", st->wire_id_},
            {"chars", chars},
            {"syllables", chars},
            {"source", primary_source},
            {"candidate_index", candidate_index},
            {"input_scheme", cfg_.input_scheme},
            {"keystrokes", st->keystrokes_},
            {"backspaces", st->backspaces_},
            {"aborts", 0},
            {"punct_auto_commit", punct_auto_commit},
            {"tab_cycles", st->tab_cycles_},
            {"tab_rescued", st->tab_cycles_ > 0 && primary_source == "otoha_alt"},
            {"hint_shown", st->saw_hint_shown_}};
    if (!ic->program().empty()) ev["app"] = ic->program();
    J msg = {{"type", "commit_stats"}, {"event", std::move(ev)}};
    if (!ipc_.send_only(msg.dump())) onDisconnect();
    clearSession(ic, st, false);
  } else {
    clearSession(ic, st, true);
  }

  ic->commitString(final_commit);
}

void OtohaEngine::reportAbortTelemetry(fcitx::InputContext* ic, OtohaState* st) {
  const bool blocked = isSensitive(ic) || cfg_.excluded_apps.count(ic->program()) > 0 ||
                       cfg_.stats_excluded_apps.count(ic->program()) > 0;
  if (!blocked && cfg_.stats_enabled && ipc_.is_connected()) {
    J ev = {{"session", st->wire_id_},
            {"keystrokes", st->keystrokes_},
            {"backspaces", st->backspaces_},
            {"aborts", 1},
            {"input_scheme", cfg_.input_scheme}};
    if (!ic->program().empty()) ev["app"] = ic->program();
    J msg = {{"type", "key_telemetry"}, {"event", std::move(ev)}};
    if (!ipc_.send_only(msg.dump())) onDisconnect();
  }
}

void OtohaEngine::selectCandidateByIndex(fcitx::InputContext* ic, size_t global_index,
                                         const std::string& trailing_punct,
                                         bool punct_auto_commit) {
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st || st->readonly_notice_ || global_index >= st->candidates_.size()) return;

  const ComposedItem picked = st->candidates_[global_index];
  // 若选中前缀词组且后方仍有未确认编码，先锁定前半段再续解尾段。
  if (picked.end < st->raw_.size() && trailing_punct.empty()) {
    st->confirmed_pieces_.push_back(
        {picked.text, picked.start, picked.end, picked.source, global_index});
    st->confirmed_ += picked.text;
    st->seg_start_ = picked.end;
    st->cursor_ = st->raw_.size();
    st->cycle_index_ = 0;
    st->sentence_count_ = 0;
    composeAndRender(ic, st, false);
    return;
  }

  // 合并历史锁定段与当前选中项，归类主来源上报零明文遥测。
  std::string full_text = st->confirmed_ + picked.text;
  bool saw_user = (picked.source == "otoha_user");
  bool saw_tool = (picked.source == "otoha_tool" || picked.source == "otoha_emoji");
  bool saw_word = (picked.source == "otoha_word");
  bool saw_alt = (picked.source == "otoha_alt");
  bool saw_neural = otoha::is_otoha_neural_source(picked.source);
  for (const auto& piece : st->confirmed_pieces_) {
    if (piece.source == "otoha_user") saw_user = true;
    if (piece.source == "otoha_tool" || piece.source == "otoha_emoji") saw_tool = true;
    if (piece.source == "otoha_word") saw_word = true;
    if (piece.source == "otoha_alt") saw_alt = true;
    if (otoha::is_otoha_neural_source(piece.source)) saw_neural = true;
  }
  std::string primary_source = "otoha_lex";
  if (saw_user) {
    primary_source = "otoha_user";
  } else if (saw_tool) {
    primary_source = "otoha_tool";
  } else if (saw_word) {
    primary_source = "otoha_word";
  } else if (saw_alt) {
    primary_source = "otoha_alt";
  } else if (saw_neural) {
    primary_source = "otoha";
  }
  commitWithTelemetry(ic, st, full_text, primary_source, global_index, trailing_punct,
                      punct_auto_commit);
}

void OtohaEngine::keyEvent(const fcitx::InputMethodEntry&, fcitx::KeyEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st) return;

  // 1. 密码框 / 排除应用即时透传并零化本地缓冲
  const bool sens = isSensitive(ic);
  const bool excl = cfg_.excluded_apps.count(ic->program()) > 0;
  if (sens || excl) {
    syncPrivacy(*st, sens, excl);
    if (!st->raw_.empty()) clearSession(ic, st, true);
    return;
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
        if (!st->raw_.empty()) {
          const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
          const std::string commit_text =
              st->confirmed_.empty() ? st->raw_ : (st->confirmed_ + tail);
          clearSession(ic, st, true);
          ic->commitString(commit_text);
        }
        st->ascii_mode_ = !st->ascii_mode_;
        st->last_key_was_digit_ = false;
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
    return;
  }

  // 2.5 Ctrl+. 快速切换中文/半角英文标点（对齐 Windows/Rime 端习惯）
  if (sym == FcitxKey_period && key.states().test(fcitx::KeyState::Ctrl) &&
      !key.states().testAny(
          fcitx::KeyStates{fcitx::KeyState::Alt, fcitx::KeyState::Super, fcitx::KeyState::Shift})) {
    st->ascii_punct_ = !st->ascii_punct_;
    st->last_key_was_digit_ = false;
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
  if (has_cas && !ctrl_only_bs) {
    st->last_key_was_digit_ = false;
    return;
  }

  // 3. 空输入态：数字后智能半角标点、启动编码、计算器或直接映射中文标点
  if (st->raw_.empty()) {
    (void)ensureSynced(true);
    if (cfg_.excluded_apps.count(ic->program()) > 0) {
      st->last_key_was_digit_ = false;
      syncPrivacy(*st, false, true);
      return;
    }
    const bool is_digit = !key.states().test(fcitx::KeyState::Shift) &&
                          ((sym >= FcitxKey_0 && sym <= FcitxKey_9) ||
                           (sym >= FcitxKey_KP_0 && sym <= FcitxKey_KP_9));
    if (is_digit) {
      st->last_key_was_digit_ = true;
      return;
    }
    if (!st->ascii_punct_ && cfg_.smart_number_punct && st->last_key_was_digit_ &&
        (sym == FcitxKey_period || sym == FcitxKey_colon)) {
      st->last_key_was_digit_ = false;
      ic->commitString(sym == FcitxKey_period ? "." : ":");
      event.filterAndAccept();
      return;
    }
    st->last_key_was_digit_ = false;
    if (sym == FcitxKey_equal && !key.states().test(fcitx::KeyState::Shift) &&
        cfg_.tools_calculator) {
      st->raw_.push_back('=');
      st->cursor_ = st->raw_.size();
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
    if (sym >= FcitxKey_a && sym <= FcitxKey_z && !key.states().test(fcitx::KeyState::Shift)) {
      st->raw_.push_back(static_cast<char>(sym));
      st->cursor_ = st->raw_.size();
      ++st->keystrokes_;
      composeAndRender(ic, st, false);
      event.filterAndAccept();
      return;
    }
    if (!st->ascii_punct_ && sym >= 0x20 && sym < 0x7f) {
      const std::string punct = mapPunctuation(st, static_cast<char>(sym));
      if (!punct.empty()) {
        ic->commitString(punct);
        event.filterAndAccept();
        return;
      }
    }
    return;
  }

  // 4. 组句中：Escape 放弃 / BackSpace（含 Ctrl+BackSpace 按音节退格与中部编辑） / Delete / Return 直出英文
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
      if (st->seg_start_ == st->raw_.size() && !st->confirmed_pieces_.empty()) {
        const auto last = st->confirmed_pieces_.back();
        st->confirmed_pieces_.pop_back();
        if (st->confirmed_.size() >= last.text.size()) {
          st->confirmed_.erase(st->confirmed_.size() - last.text.size());
        } else {
          st->confirmed_.clear();
        }
        st->seg_start_ = last.code_start;
        st->cursor_ = st->raw_.size();
      }
    } else if (!st->confirmed_pieces_.empty()) {
      const auto last = st->confirmed_pieces_.back();
      st->confirmed_pieces_.pop_back();
      if (st->confirmed_.size() >= last.text.size()) {
        st->confirmed_.erase(st->confirmed_.size() - last.text.size());
      } else {
        st->confirmed_.clear();
      }
      st->seg_start_ = last.code_start;
      st->cursor_ = std::min(last.code_end, st->raw_.size());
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
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    const size_t cur = std::clamp(st->cursor_, seg_start, st->raw_.size());
    if (cur < st->raw_.size()) {
      ++st->backspaces_;
      st->raw_.erase(cur, 1);
      st->cursor_ = std::min(cur, st->raw_.size());
      if (st->seg_start_ == st->raw_.size() && !st->confirmed_pieces_.empty()) {
        const auto last = st->confirmed_pieces_.back();
        st->confirmed_pieces_.pop_back();
        if (st->confirmed_.size() >= last.text.size()) {
          st->confirmed_.erase(st->confirmed_.size() - last.text.size());
        } else {
          st->confirmed_.clear();
        }
        st->seg_start_ = last.code_start;
        st->cursor_ = st->raw_.size();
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
    const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
    const std::string commit_text = st->confirmed_.empty() ? st->raw_ : (st->confirmed_ + tail);
    clearSession(ic, st, true);
    ic->commitString(commit_text);
    event.filterAndAccept();
    return;
  }

  // 4.5 竖排候选模式下，左右方向键与 Home/End 直接移动预编辑光标以便修改中间拼写
  const bool horiz = (cfg_.candidate_nav_mode != "vertical");
  if (!horiz) {
    const size_t seg_start = std::min(st->seg_start_, st->raw_.size());
    const size_t cur = std::clamp(st->cursor_, seg_start, st->raw_.size());
    if (sym == FcitxKey_Left || sym == FcitxKey_KP_Left) {
      if (cur > seg_start) {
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
      if (cur != seg_start) {
        st->cursor_ = seg_start;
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
        const std::string punct = mapPunctuation(st, ch);
        if (!punct.empty()) {
          static const std::unordered_set<std::string> kAutoKeys = {",", ".", ";", ":",
                                                                    "!", "?", "\\", "^"};
          const std::string kstr(1, ch);
          if (kAutoKeys.count(kstr) > 0) {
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
      event.filterAndAccept();
      return;
    }
  }

  // 组句期间吞掉未映射的其它字符，防止中途漏字打断编码
  event.filterAndAccept();
}

}  // namespace otoha::fcitx5_addon

#ifdef FCITX_ADDON_FACTORY_V2_BACKWARDS
FCITX_ADDON_FACTORY_V2_BACKWARDS(otoha, otoha::fcitx5_addon::OtohaEngineFactory)
#else
FCITX_ADDON_FACTORY(otoha::fcitx5_addon::OtohaEngineFactory)
#endif
