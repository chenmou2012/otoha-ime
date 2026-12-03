// Otoha 原生直连 Fcitx5 输入法引擎核心实现：生命周期、IPC 配置同步、组句与零明文上屏遥测。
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
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/statusarea.h>
#include <fcitx/userinterfacemanager.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <cstdlib>
#include <filesystem>

namespace otoha::fcitx5_addon {

using J = nlohmann::json;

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
          while (::waitpid(pid, nullptr, 0) < 0 && errno == EINTR) {
          }
        }
      }));

  // 监听密码框/敏感属性切换与失焦事件，确保不留敏感缓存。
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
  if (!connected_synced_ ||
      (force_poll && now - last_config_poll_us_ >= otoha::kConfigPollIntervalUs)) {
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
  const bool should_record = !text.empty() &&
                             (otoha::has_any_hanzi(text) || primary_source == "otoha_user" ||
                              primary_source == "otoha_tool");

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

}  // namespace otoha::fcitx5_addon

#ifdef FCITX_ADDON_FACTORY_V2_BACKWARDS
FCITX_ADDON_FACTORY_V2_BACKWARDS(otoha, otoha::fcitx5_addon::OtohaEngineFactory)
#else
FCITX_ADDON_FACTORY(otoha::fcitx5_addon::OtohaEngineFactory)
#endif
