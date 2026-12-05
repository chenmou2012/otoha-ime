// Otoha 原生直连 Fcitx5 输入法引擎头文件（零 librime 依赖，零 fcitx5-rime 补丁）。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include "client_core.h"
#include "ipc_client.h"
#include "otoha_session.h"
#include "preedit_utils.h"

#include <fcitx-utils/event.h>
#include <fcitx/action.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addonmanager.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextproperty.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>

#include <cstdint>
#include <memory>
#include <string>
#include <vector>

namespace otoha::fcitx5_addon {

using otoha::LiveConfig;

/// 将 `OtohaStrView` 安全拷贝为 `std::string`（空视图返回空串）。
inline std::string viewToString(OtohaStrView v) {
  if (!v.ptr || v.len == 0) return {};
  return std::string(v.ptr, v.len);
}

/// 每个 InputContext 独立的会话与状态属性（核心交互状态托管于 `OtohaSessionFsm*`）。
class OtohaState : public fcitx::InputContextProperty {
 public:
  explicit OtohaState(uint64_t wire_id) : wire_id_(wire_id), fsm_(otoha_fsm_new()) {}
  ~OtohaState() override;

  bool needCopy() const override { return true; }
  void copyTo(fcitx::InputContextProperty* other) override {
    if (auto* dst = dynamic_cast<OtohaState*>(other)) {
      if (fsm_ && dst->fsm_) {
        otoha_fsm_set_ascii_mode(dst->fsm_, otoha_fsm_ascii_mode(fsm_));
        otoha_fsm_set_ascii_punct(dst->fsm_, otoha_fsm_ascii_punct(fsm_));
      }
    }
  }

  void cancelHintTimer();
  void clearComposition();

  uint64_t wire_id_ = 0;
  OtohaSessionFsm* fsm_ = nullptr;

  bool shift_pressed_alone_ = false;
  uint64_t shift_press_us_ = 0;
  fcitx::KeySym shift_sym_ = FcitxKey_None;
  bool pre_shift_escape_ = false;
  uint64_t pre_shift_press_us_ = 0;
  fcitx::KeySym pre_shift_sym_ = FcitxKey_None;

  // 按应用自动学习初始中英文态的会话跟踪字段（零明文，仅记应用标识与按键计数）
  std::string active_app_;
  uint64_t app_activated_us_ = 0;
  bool app_had_input_ = false;
  int pending_early_switch_ = 0;

  bool privacy_synced_ = false;
  bool last_sensitive_ = false;
  bool last_excluded_ = false;
  bool ctx_frozen_ = false;

  uint64_t hint_generation_ = 0;
  std::unique_ptr<fcitx::EventSourceTime> hint_timer_;
};

/// 原生直连 OtohaRuntime 的 Fcitx5 5.1+ 输入法引擎。
class OtohaEngine final : public fcitx::InputMethodEngineV2 {
 public:
  explicit OtohaEngine(fcitx::Instance* instance);
  ~OtohaEngine() override;

  void activate(const fcitx::InputMethodEntry& entry,
                fcitx::InputContextEvent& event) override;
  void deactivate(const fcitx::InputMethodEntry& entry,
                  fcitx::InputContextEvent& event) override;
  void reset(const fcitx::InputMethodEntry& entry,
             fcitx::InputContextEvent& event) override;
  void keyEvent(const fcitx::InputMethodEntry& entry,
                fcitx::KeyEvent& event) override;

  std::string subMode(const fcitx::InputMethodEntry& entry,
                      fcitx::InputContext& ic) override;
  std::string subModeLabelImpl(const fcitx::InputMethodEntry& entry,
                               fcitx::InputContext& ic) override;

  /// 由鼠标点击候选或快捷键触发的选词回调。
  void selectCandidateByIndex(fcitx::InputContext* ic, size_t global_index,
                              const std::string& trailing_punct = "",
                              bool punct_auto_commit = false);
  /// 对指定高亮候选执行原地遗忘（仅对带有自学习标记的候选生效，绝不误删系统词库词）。
  bool forgetCandidateByIndex(fcitx::InputContext* ic, OtohaState* st, size_t global_index);

  /// 供状态栏菜单查询当前上下文的中英文与标点模式，并触发一键切换。
  bool isAsciiModeFor(fcitx::InputContext* ic) const;
  bool isAsciiPunctFor(fcitx::InputContext* ic) const;
  void toggleAsciiModeFromUi(fcitx::InputContext* ic);
  void toggleAsciiPunct(fcitx::InputContext* ic, OtohaState* st);

 private:
  OtohaFsmConfig buildFsmConfig() const;
  void handleFsmOutcome(fcitx::InputContext* ic, OtohaState* st, const OtohaFsmOutcome& out);
  void applyDirectContextAction(fcitx::InputContext* ic, OtohaState* st, uint8_t action,
                                uint8_t ascii_ch);
  void commitFromFsm(fcitx::InputContext* ic, OtohaState* st);
  void reportEnTurnChars(OtohaState* st, uint32_t chars);

  void refreshStatusActions(fcitx::InputContext* ic);
  void applyConfigJson(const void* json_obj, uint64_t ver);
  void onDisconnect();
  bool ensureSynced(bool force_poll);
  void syncPrivacy(OtohaState& st, bool sensitive, bool excluded);
  void notifySessionClear(uint64_t wire_id);
  void clearSessionPanel(fcitx::InputContext* ic, OtohaState* st, bool send_clear);
  void clearSession(fcitx::InputContext* ic, OtohaState* st, bool send_clear);
  void composeAndRender(fcitx::InputContext* ic, OtohaState* st, bool is_cycle_or_hint);
  void renderPanel(fcitx::InputContext* ic, OtohaState* st);
  void showNotice(fcitx::InputContext* ic, OtohaState* st, const std::string& label,
                  const std::string& comment);
  void scheduleHintTimer(fcitx::InputContext* ic, OtohaState* st);
  void reportAbortTelemetry(fcitx::InputContext* ic, OtohaState* st, uint64_t keystrokes,
                            uint64_t backspaces);
  void applyAppInitialMode(fcitx::InputContext* ic, OtohaState* st, bool force_chinese = false);
  void switchAsciiMode(fcitx::InputContext* ic, OtohaState* st, bool new_ascii_mode,
                       bool commit_raw);
  bool isShiftOwnedByFcitx5(fcitx::KeySym sym) const;
  void flushEnTurnIfPending(OtohaState* st);
  void reportAppModeEvent(const std::string& app, bool sensitive, bool is_en, bool strong);
  void reportManualAppMode(const std::string& app, bool sensitive, bool is_en);
  bool isContextAllowed(fcitx::InputContext* ic) const;
  bool isTraceAllowed(fcitx::InputContext* ic) const;
  std::string extractSurroundingLeft(fcitx::InputContext* ic, bool* has_host) const;
  std::string extractSurroundingRight(fcitx::InputContext* ic) const;
  void sendTraceCommitFromFsm(fcitx::InputContext* ic, OtohaState* st, const char* commit_kind,
                              const OtohaFsmCommitView* cv, uint64_t override_ks = 0,
                              uint64_t override_bs = 0);
  void sendContextWarmup(fcitx::InputContext* ic, OtohaState* st);
  static bool isSensitive(fcitx::InputContext* ic);

  fcitx::Instance* instance_;
  fcitx::FactoryFor<OtohaState> factory_;
  fcitx::SimpleAction studio_action_;
  std::unique_ptr<fcitx::Action> mode_action_;
  std::unique_ptr<fcitx::Action> punct_action_;
  std::vector<fcitx::ScopedConnection> connections_;
  std::vector<std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>>> watchers_;

  otoha::IpcClient ipc_;
  OtohaContextStore* ctx_store_ = nullptr;
  bool connected_synced_ = false;
  bool has_config_snapshot_ = false;
  uint64_t config_version_ = 0;
  uint64_t last_config_poll_us_ = 0;
  uint64_t next_wire_id_ = 1;
  uint64_t next_request_id_ = 1;
  LiveConfig cfg_;
};

class OtohaEngineFactory final : public fcitx::AddonFactory {
 public:
  fcitx::AddonInstance* create(fcitx::AddonManager* manager) override {
    return new OtohaEngine(manager->instance());
  }
};

}  // namespace otoha::fcitx5_addon
