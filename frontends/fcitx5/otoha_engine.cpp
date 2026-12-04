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
#include <fcitx-utils/keysym.h>
#include <fcitx/globalconfig.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputmethodgroup.h>
#include <fcitx/inputmethodmanager.h>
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
  otoha::zeroize_string(recent_ascii_tail_);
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
  for (auto& p : confirmed_pieces_) {
    otoha::zeroize_string(p.text);
    otoha::zeroize_string(p.canonical_text);
    otoha::zeroize_string(p.preedit);
  }
  confirmed_pieces_.clear();
  for (auto& c : candidates_) {
    otoha::zeroize_string(c.text);
    otoha::zeroize_string(c.canonical_text);
    otoha::zeroize_string(c.comment);
    otoha::zeroize_string(c.preedit);
    otoha::zeroize_string(c.learned_pinyin_key);
    otoha::zeroize_string(c.learned_word);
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
          std::error_code ec;
          if (!cand.empty() && std::filesystem::exists(cand, ec)) {
            bin = cand;
            break;
          }
        }
        if (bin.empty()) return;
        pid_t pid = ::fork();
        if (pid == 0) {
          // 二次 fork 让控制面板进程脱离宿主父子关系，并关闭继承的文件描述符（含 IPC 套接字）。
          pid_t grand = ::fork();
          if (grand == 0) {
            ::setsid();
            long max_fd = ::sysconf(_SC_OPEN_MAX);
            if (max_fd < 0 || max_fd > 4096) max_fd = 4096;
            for (int fd = 3; fd < static_cast<int>(max_fd); ++fd) {
              ::close(fd);
            }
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
        const bool excl = cfg_.is_app_excluded(ic->program());
        syncPrivacy(*st, sens, excl);
        if (sens || excl) {
          st->quotes_.reset();
          st->shift_pressed_alone_ = false;
          st->pre_shift_escape_ = false;
          st->en_turn_chars_ = 0;
          st->en_turn_last_us_ = 0;
          st->pending_early_switch_ = 0;
          st->active_app_.clear();
          clearSession(ic, st, true);
        }
      }));

  // 当 Otoha 处于内部英文态（如按应用记忆自动切入英文）且 Fcitx5 自身占用了某侧 Shift 作为
  // Trigger/AltTrigger 时，在 PreInputMethod 阶段拦截一次短按 Shift 抬起，直接从「英」切回
  // 「音」（拼音），避免 Fcitx5 先切到 keyboard-us（En）导致用户多按一次甚至陷入 En ↔ 英 循环。
  watchers_.push_back(instance_->watchEvent(
      fcitx::EventType::InputContextKeyEvent, fcitx::EventWatcherPhase::PreInputMethod,
      [this](fcitx::Event& ev) {
        auto& key_ev = static_cast<fcitx::KeyEvent&>(ev);
        if (key_ev.filtered()) return;
        auto* ic = key_ev.inputContext();
        if (!ic || instance_->inputMethod(ic) != "otoha") return;
        auto* st = ic->propertyFor(&factory_);
        if (!st) return;
        if (!st->ascii_mode_ || isSensitive(ic) || cfg_.is_app_excluded(ic->program())) {
          st->pre_shift_escape_ = false;
          return;
        }
        const fcitx::Key key = key_ev.key();
        const fcitx::KeySym sym = key.sym();
        if (sym != FcitxKey_Shift_L && sym != FcitxKey_Shift_R) {
          if (!key_ev.isRelease()) {
            st->pre_shift_escape_ = false;
          }
          return;
        }
        if (!isShiftOwnedByFcitx5(sym)) {
          st->pre_shift_escape_ = false;
          return;
        }
        const bool other_mod = key.states().testAny(fcitx::KeyStates{
            fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
        if (!key_ev.isRelease()) {
          if (!other_mod) {
            st->pre_shift_escape_ = true;
            st->pre_shift_press_us_ = otoha::monotonic_us();
            st->pre_shift_sym_ = sym;
          } else {
            st->pre_shift_escape_ = false;
          }
          return;
        }
        if (st->pre_shift_escape_ && st->pre_shift_sym_ == sym) {
          st->pre_shift_escape_ = false;
          // 门限对齐 Fcitx5 默认 ModifierOnlyKeyTimeout（250ms），避免兼容旧版 5.1.7 头文件时引入新符号。
          if (otoha::monotonic_us() - st->pre_shift_press_us_ <= 250000ULL) {
            st->shift_pressed_alone_ = false;
            switchAsciiMode(ic, st, false, false);
            key_ev.filterAndAccept();
          }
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
  const auto prev_overrides = cfg_.app_mode_overrides;
  otoha::apply_config_json(cfg_, &config_version_, *static_cast<const J*>(json_obj), ver);
  if (cfg_.privacy_mode) {
    manual_app_modes_.clear();
  } else if (prev_overrides != cfg_.app_mode_overrides) {
    // 面板或 CLI 修改应用固定偏好后，立即清理对应应用的 10 分钟临时缓存使其马上生效。
    auto erase_matching = [&](const std::string& rule) {
      for (auto it = manual_app_modes_.begin(); it != manual_app_modes_.end();) {
        if (otoha::app_id_matches(rule, it->first)) {
          it = manual_app_modes_.erase(it);
        } else {
          ++it;
        }
      }
    };
    for (const auto& [app, mode] : cfg_.app_mode_overrides) {
      auto prev_it = prev_overrides.find(app);
      if (prev_it == prev_overrides.end() || prev_it->second != mode) {
        erase_matching(app);
      }
    }
    for (const auto& [app, _] : prev_overrides) {
      if (cfg_.app_mode_overrides.find(app) == cfg_.app_mode_overrides.end()) {
        erase_matching(app);
      }
    }
  }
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
    otoha::zeroize_string(st->recent_ascii_tail_);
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

void OtohaEngine::reportAppModeEvent(const std::string& app, bool sensitive, bool is_en,
                                     bool strong) {
  if (app.empty() || sensitive || cfg_.privacy_mode || !cfg_.auto_app_mode_enabled) {
    return;
  }
  if (cfg_.is_app_excluded(app) || !ipc_.is_connected()) {
    return;
  }
  J msg = {{"type", "app_mode_event"},
           {"app", app},
           {"mode", is_en ? "en" : "zh"},
           {"strong", strong}};
  if (!ipc_.send_only(msg.dump())) {
    onDisconnect();
  }
}

void OtohaEngine::flushEnTurnIfPending(OtohaState* st) {
  if (!st || st->en_turn_chars_ == 0) return;
  const uint32_t chars = st->en_turn_chars_;
  const bool strong = (st->pending_early_switch_ == 1);
  st->en_turn_chars_ = 0;
  st->en_turn_last_us_ = 0;
  if (chars >= 2 || (strong && chars >= 1)) {
    st->pending_early_switch_ = 0;
    st->app_had_input_ = true;
    reportAppModeEvent(st->active_app_, st->last_sensitive_, true, strong);
  }
}

bool OtohaEngine::isShiftOwnedByFcitx5(fcitx::KeySym sym) const {
  if ((sym != FcitxKey_Shift_L && sym != FcitxKey_Shift_R) || !instance_) {
    return false;
  }
  // 单输入法分组（仅含 otoha，无 keyboard-us 等其他输入法）时 Fcitx5 不会切出，仍由 Otoha 接管裸 Shift。
  if (instance_->inputMethodManager().currentGroup().inputMethodList().size() <= 1) {
    return false;
  }
  const auto& gcfg = instance_->globalConfig();
  const auto matches_list = [sym](const fcitx::KeyList& keys) {
    for (const auto& k : keys) {
      if (k.sym() == sym &&
          !k.states().testAny(fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt,
                                               fcitx::KeyState::Super})) {
        return true;
      }
    }
    return false;
  };
  return matches_list(gcfg.altTriggerKeys()) || matches_list(gcfg.triggerKeys()) ||
         matches_list(gcfg.activateKeys()) || matches_list(gcfg.deactivateKeys());
}

void OtohaEngine::switchAsciiMode(fcitx::InputContext* ic, OtohaState* st, bool new_ascii_mode,
                                  bool commit_raw) {
  if (!ic || !st) return;
  flushEnTurnIfPending(st);
  if (commit_raw && !st->raw_.empty()) {
    const std::string tail = st->raw_.substr(std::min(st->seg_start_, st->raw_.size()));
    const std::string commit_text = st->confirmed_.empty() ? st->raw_ : (st->confirmed_ + tail);
    clearSession(ic, st, true);
    ic->commitString(commit_text);
  }
  st->ascii_mode_ = new_ascii_mode;
  st->last_key_was_digit_ = false;
  st->quotes_.reset();
  otoha::zeroize_string(st->recent_ascii_tail_);
  const std::string app = st->active_app_.empty() ? ic->program() : st->active_app_;
  if (!app.empty() && !isSensitive(ic) && !cfg_.is_app_excluded(app)) {
    const uint64_t now = otoha::monotonic_us();
    if (!cfg_.privacy_mode) {
      manual_app_modes_[app] = {st->ascii_mode_, now};
    }
    if (!st->app_had_input_ && st->app_activated_us_ > 0 && now >= st->app_activated_us_ &&
        now - st->app_activated_us_ <= otoha::kEarlyAppModeSwitchWindowUs) {
      st->pending_early_switch_ = st->ascii_mode_ ? 1 : -1;
    }
  }
  ic->updateProperty(&factory_);
  ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
}

void OtohaEngine::applyAppInitialMode(fcitx::InputContext* ic, OtohaState* st,
                                      bool force_chinese) {
  if (!ic || !st) return;
  flushEnTurnIfPending(st);
  st->pre_shift_escape_ = false;
  if (!st->raw_.empty()) {
    clearSession(ic, st, true);
  }
  st->quotes_.reset();
  otoha::zeroize_string(st->recent_ascii_tail_);
  st->last_key_was_digit_ = false;

  (void)ensureSynced(false);
  const std::string app = ic->program();
  const bool sens = isSensitive(ic);
  const bool excl = !app.empty() && cfg_.is_app_excluded(app);
  syncPrivacy(*st, sens, excl);
  if (app.empty() || sens || excl) {
    st->active_app_.clear();
    st->app_activated_us_ = 0;
    st->app_had_input_ = false;
    st->pending_early_switch_ = 0;
    if (force_chinese && !sens && !excl && st->ascii_mode_) {
      st->ascii_mode_ = false;
      ic->updateProperty(&factory_);
      ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
    }
    return;
  }

  const uint64_t now = otoha::monotonic_us();
  st->active_app_ = app;
  st->app_activated_us_ = now;
  st->app_had_input_ = false;
  st->pending_early_switch_ = 0;

  bool has_target = false;
  bool target_ascii = false;

  if (force_chinese) {
    // 用户从外部输入法（如 keyboard-us）显式切入 Otoha，明确表示此刻要输入中文：
    // 强制进入拼音态并刷新 10 分钟手动记忆，彻底避免被旧记忆/英文偏好锁回「英」。
    has_target = true;
    target_ascii = false;
    if (!cfg_.privacy_mode) {
      manual_app_modes_[app] = {false, now};
    }
    st->pending_early_switch_ = -1;
  } else {
    // 窗口聚焦/应用切换优先级：10 分钟内手动切换 > 用户固定偏好 > 自动学习默认态 > 保持当前态
    if (!cfg_.privacy_mode) {
      auto manual_it = manual_app_modes_.find(app);
      if (manual_it != manual_app_modes_.end()) {
        if (now >= manual_it->second.updated_us &&
            now - manual_it->second.updated_us <= otoha::kManualAppModeRetentionUs) {
          target_ascii = manual_it->second.ascii_mode;
          has_target = true;
        } else {
          manual_app_modes_.erase(manual_it);
        }
      }
    }
    if (!has_target) {
      const std::string ov = cfg_.lookup_app_mode_override(app);
      if (!ov.empty()) {
        target_ascii = (ov == "en");
        has_target = true;
      }
    }
    if (!has_target && !cfg_.privacy_mode && cfg_.auto_app_mode_enabled && ipc_.is_connected()) {
      J req = {{"type", "app_mode_query"}, {"app", app}};
      std::string reply;
      if (ipc_.roundtrip(req.dump(), &reply, 20)) {
        try {
          J res = J::parse(reply);
          if (res.contains("mode") && res["mode"].is_string()) {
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
      } else {
        onDisconnect();
      }
    }
  }

  if (has_target && st->ascii_mode_ != target_ascii) {
    st->ascii_mode_ = target_ascii;
    ic->updateProperty(&factory_);
    ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
  }
}

void OtohaEngine::activate(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, &studio_action_);
  (void)ensureSynced(true);
  bool force_chinese = false;
  if (event.type() == fcitx::EventType::InputContextSwitchInputMethod) {
    const auto reason =
        static_cast<const fcitx::InputContextSwitchInputMethodEvent&>(event).reason();
    force_chinese = (reason == fcitx::InputMethodSwitchedReason::Trigger ||
                     reason == fcitx::InputMethodSwitchedReason::AltTrigger ||
                     reason == fcitx::InputMethodSwitchedReason::Activate ||
                     reason == fcitx::InputMethodSwitchedReason::Enumerate ||
                     reason == fcitx::InputMethodSwitchedReason::Other);
  }
  if (auto* st = ic->propertyFor(&factory_)) {
    syncPrivacy(*st, isSensitive(ic), cfg_.is_app_excluded(ic->program()));
    applyAppInitialMode(ic, st, force_chinese);
  }
}

void OtohaEngine::deactivate(const fcitx::InputMethodEntry& entry,
                             fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (ic) {
    if (auto* st = ic->propertyFor(&factory_)) {
      flushEnTurnIfPending(st);
      st->pre_shift_escape_ = false;
      st->active_app_.clear();
      st->app_activated_us_ = 0;
      st->app_had_input_ = false;
      st->pending_early_switch_ = 0;
      st->quotes_.reset();
    }
  }
  reset(entry, event);
}

void OtohaEngine::reset(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (st) {
    flushEnTurnIfPending(st);
    st->shift_pressed_alone_ = false;
    st->pre_shift_escape_ = false;
    st->quotes_.reset();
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
  const bool excl = cfg_.is_app_excluded(ic->program());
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

  std::string payload = msg.dump();
  std::string reply_line;
  const int timeout_ms =
      otoha::IpcClient::sync_timeout_ms_for_syllables(std::max<size_t>(2, tail.size() / 2));
  const bool ok = ipc_.roundtrip(payload, &reply_line, timeout_ms);
  otoha::zeroize_string(payload);
  if (!ok) {
    otoha::zeroize_string(reply_line);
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
      if (err == "private") {
        clearSession(ic, st, false);
      } else if (err == "no_model") {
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
    for (auto& old : st->candidates_) {
      otoha::zeroize_string(old.text);
      otoha::zeroize_string(old.canonical_text);
      otoha::zeroize_string(old.comment);
      otoha::zeroize_string(old.preedit);
      otoha::zeroize_string(old.learned_pinyin_key);
      otoha::zeroize_string(old.learned_word);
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
        if (item.contains("canonical_text") && item["canonical_text"].is_string()) {
          ci.canonical_text = item["canonical_text"].get<std::string>();
        }
        ci.comment = item.value("comment", "");
        ci.preedit = item.value("preedit", tail);
        ci.source = item.value("source", "otoha_lex");
        ci.start = item.value("start", st->seg_start_);
        ci.end = item.value("end", st->raw_.size());
        ci.underline_bytes = item.value("underline_bytes", size_t(0));
        if (item.contains("learned_pinyin_key") && item["learned_pinyin_key"].is_string()) {
          ci.learned_pinyin_key = item["learned_pinyin_key"].get<std::string>();
        }
        if (item.contains("learned_word") && item["learned_word"].is_string()) {
          ci.learned_word = item["learned_word"].get<std::string>();
        }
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
                                      bool punct_auto_commit, const ComposedItem& picked) {
  const std::string final_commit = text + trailing_punct;
  const bool base_private = isSensitive(ic) || cfg_.is_app_excluded(ic->program()) ||
                            cfg_.privacy_mode;
  bool stats_excluded = false;
  for (const auto& rule : cfg_.stats_excluded_apps) {
    if (otoha::app_id_matches(rule, ic->program())) {
      stats_excluded = true;
      break;
    }
  }
  const bool stats_blocked = base_private || stats_excluded;
  const size_t chars = otoha::utf8_count(text);
  const bool should_record = !text.empty() &&
                             (otoha::has_any_hanzi(text) || primary_source == "otoha_user" ||
                              primary_source == "otoha_tool");

  bool notified_backend = false;
  if (!base_private && cfg_.learning_enabled && !text.empty() && ipc_.is_connected()) {
    J pieces = J::array();
    auto push_piece = [&](const std::string& p_text, const std::string& p_canon,
                          const std::string& p_pre, const std::string& p_src, size_t p_idx) {
      J obj = {{"text", p_text},
               {"preedit", p_pre},
               {"source", p_src},
               {"candidate_index", p_idx}};
      if (!p_canon.empty()) obj["canonical_text"] = p_canon;
      pieces.push_back(std::move(obj));
    };
    for (const auto& piece : st->confirmed_pieces_) {
      push_piece(piece.text, piece.canonical_text, piece.preedit, piece.source,
                 piece.candidate_index);
    }
    push_piece(picked.text, picked.canonical_text, picked.preedit, picked.source, candidate_index);
    J learn_ev = {{"session", st->wire_id_},
                  {"pieces", std::move(pieces)},
                  {"input_scheme", cfg_.input_scheme}};
    if (!ic->program().empty()) learn_ev["app"] = ic->program();
    J learn_msg = {{"type", "commit_learn"}, {"event", std::move(learn_ev)}};
    std::string payload = learn_msg.dump();
    if (!ipc_.send_only(payload)) {
      otoha::zeroize_string(payload);
      onDisconnect();
    } else {
      otoha::zeroize_string(payload);
      notified_backend = true;
    }
  }

  if (!stats_blocked && cfg_.stats_enabled && should_record && ipc_.is_connected()) {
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
    if (!ipc_.send_only(msg.dump())) {
      onDisconnect();
    } else {
      notified_backend = true;
    }
  }

  if (!text.empty() && otoha::has_any_hanzi(text)) {
    const bool strong_zh = (st->pending_early_switch_ == -1);
    st->pending_early_switch_ = 0;
    st->app_had_input_ = true;
    reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
  }

  clearSession(ic, st, !notified_backend);
  ic->commitString(final_commit);
}

void OtohaEngine::reportAbortTelemetry(fcitx::InputContext* ic, OtohaState* st) {
  bool stats_excluded = false;
  for (const auto& rule : cfg_.stats_excluded_apps) {
    if (otoha::app_id_matches(rule, ic->program())) {
      stats_excluded = true;
      break;
    }
  }
  const bool blocked =
      isSensitive(ic) || cfg_.privacy_mode || cfg_.is_app_excluded(ic->program()) || stats_excluded;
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
    st->confirmed_pieces_.push_back({picked.text, picked.canonical_text, picked.preedit,
                                     picked.start, picked.end, picked.source, global_index});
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
                      punct_auto_commit, picked);
}

bool OtohaEngine::forgetCandidateByIndex(fcitx::InputContext* ic, OtohaState* st,
                                         size_t global_index) {
  if (!ic || !st || st->readonly_notice_ || global_index >= st->candidates_.size()) {
    return false;
  }
  const ComposedItem item = st->candidates_[global_index];
  if (item.learned_pinyin_key.empty() || item.learned_word.empty()) {
    return false;
  }
  if (!ensureSynced(true)) {
    return false;
  }
  if (isSensitive(ic) || cfg_.privacy_mode || cfg_.is_app_excluded(ic->program())) {
    return false;
  }
  J msg = {{"type", "forget_learned_entry"},
           {"pinyin_key", item.learned_pinyin_key},
           {"word", item.learned_word}};
  std::string payload = msg.dump();
  std::string reply;
  const bool ok = ipc_.roundtrip(payload, &reply, 400);
  otoha::zeroize_string(payload);
  if (!ok) {
    otoha::zeroize_string(reply);
    onDisconnect();
    return false;
  }
  bool succeeded = false;
  try {
    J res = J::parse(reply);
    succeeded = res.value("ok", false);
  } catch (...) {
    succeeded = false;
  }
  otoha::zeroize_string(reply);
  if (succeeded) {
    st->cycle_index_ = 0;
    composeAndRender(ic, st, false);
  }
  return succeeded;
}

}  // namespace otoha::fcitx5_addon

#ifdef FCITX_ADDON_FACTORY_V2_BACKWARDS
FCITX_ADDON_FACTORY_V2_BACKWARDS(otoha, otoha::fcitx5_addon::OtohaEngineFactory)
#else
FCITX_ADDON_FACTORY(otoha::fcitx5_addon::OtohaEngineFactory)
#endif
