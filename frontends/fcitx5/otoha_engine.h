// Otoha 原生直连 Fcitx5 输入法引擎头文件（零 librime 依赖，零 fcitx5-rime 补丁）。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include "client_core.h"
#include "ipc_client.h"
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
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace otoha::fcitx5_addon {

using otoha::LiveConfig;

/// 后端单条候选镜像（用于下划线渲染、部分上屏、习惯学习与零明文遥测归类）。
struct ComposedItem {
  std::string text;
  std::string canonical_text;
  std::string comment;
  std::string preedit;
  std::string source;
  size_t start = 0;
  size_t end = 0;
  size_t underline_bytes = 0;
  std::string learned_pinyin_key;
  std::string learned_word;
};

/// 部分选词锁定片段（支持分段续写、退格回撤与本地习惯学习）。
struct ConfirmedPiece {
  std::string text;
  std::string canonical_text;
  std::string preedit;
  size_t code_start = 0;
  size_t code_end = 0;
  std::string source;
  size_t candidate_index = 0;
};

/// 每个 InputContext 独立的会话与状态属性。
class OtohaState : public fcitx::InputContextProperty {
 public:
  explicit OtohaState(uint64_t wire_id) : wire_id_(wire_id) {}
  ~OtohaState() override;

  bool needCopy() const override { return true; }
  void copyTo(fcitx::InputContextProperty* other) override {
    if (auto* dst = dynamic_cast<OtohaState*>(other)) {
      dst->ascii_mode_ = ascii_mode_;
      dst->ascii_punct_ = ascii_punct_;
    }
  }

  void cancelHintTimer();
  void clearComposition();

  uint64_t wire_id_ = 0;
  bool ascii_mode_ = false;
  bool ascii_punct_ = false;
  bool shift_pressed_alone_ = false;
  uint64_t shift_press_us_ = 0;
  fcitx::KeySym shift_sym_ = FcitxKey_None;
  bool pre_shift_escape_ = false;
  uint64_t pre_shift_press_us_ = 0;
  fcitx::KeySym pre_shift_sym_ = FcitxKey_None;
  otoha::QuoteState quotes_;
  bool last_key_was_digit_ = false;
  std::string recent_ascii_tail_;

  // 按应用自动学习初始中英文态的会话跟踪字段（零明文，仅记应用标识与按键计数）
  std::string active_app_;
  uint64_t app_activated_us_ = 0;
  bool app_had_input_ = false;
  int pending_early_switch_ = 0;
  uint32_t en_turn_chars_ = 0;
  uint64_t en_turn_last_us_ = 0;

  bool privacy_synced_ = false;
  bool last_sensitive_ = false;
  bool last_excluded_ = false;

  std::string raw_;
  size_t seg_start_ = 0;
  size_t cursor_ = 0;
  std::string confirmed_;
  std::string display_preedit_;
  size_t prev_syllable_cut_ = 0;
  bool has_prev_syllable_cut_ = false;
  std::vector<ConfirmedPiece> confirmed_pieces_;
  std::vector<ComposedItem> candidates_;
  bool readonly_notice_ = false;

  size_t sentence_count_ = 0;
  size_t cycle_index_ = 0;
  bool hint_eligible_ = false;
  bool hint_revealed_ = false;
  int hint_delay_ms_ = 400;
  uint64_t hint_generation_ = 0;
  std::unique_ptr<fcitx::EventSourceTime> hint_timer_;

  // 纯数字按键遥测（不保存任何明文字符）
  uint64_t keystrokes_ = 0;
  uint64_t backspaces_ = 0;
  uint64_t tab_cycles_ = 0;
  bool saw_hint_shown_ = false;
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

 private:
  void applyConfigJson(const void* json_obj, uint64_t ver);
  void onDisconnect();
  bool ensureSynced(bool force_poll);
  void syncPrivacy(OtohaState& st, bool sensitive, bool excluded);
  void notifySessionClear(uint64_t wire_id);
  void clearSession(fcitx::InputContext* ic, OtohaState* st, bool send_clear);
  void composeAndRender(fcitx::InputContext* ic, OtohaState* st, bool is_cycle_or_hint);
  void renderPanel(fcitx::InputContext* ic, OtohaState* st);
  void showNotice(fcitx::InputContext* ic, OtohaState* st, const std::string& label,
                  const std::string& comment);
  void scheduleHintTimer(fcitx::InputContext* ic, OtohaState* st);
  void commitWithTelemetry(fcitx::InputContext* ic, OtohaState* st,
                           const std::string& text, const std::string& primary_source,
                           size_t candidate_index, const std::string& trailing_punct,
                           bool punct_auto_commit, const ComposedItem& picked);
  void reportAbortTelemetry(fcitx::InputContext* ic, OtohaState* st);
  void applyAppInitialMode(fcitx::InputContext* ic, OtohaState* st, bool force_chinese = false);
  void switchAsciiMode(fcitx::InputContext* ic, OtohaState* st, bool new_ascii_mode,
                       bool commit_raw);
  bool isShiftOwnedByFcitx5(fcitx::KeySym sym) const;
  void flushEnTurnIfPending(OtohaState* st);
  void reportAppModeEvent(const std::string& app, bool sensitive, bool is_en, bool strong);
  static bool isSensitive(fcitx::InputContext* ic);

  struct ManualAppMode {
    bool ascii_mode = false;
    uint64_t updated_us = 0;
  };

  fcitx::Instance* instance_;
  fcitx::FactoryFor<OtohaState> factory_;
  fcitx::SimpleAction studio_action_;
  std::vector<fcitx::ScopedConnection> connections_;
  std::vector<std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>>> watchers_;

  otoha::IpcClient ipc_;
  bool connected_synced_ = false;
  uint64_t config_version_ = 0;
  uint64_t last_config_poll_us_ = 0;
  uint64_t next_wire_id_ = 1;
  uint64_t next_request_id_ = 1;
  LiveConfig cfg_;
  std::unordered_map<std::string, ManualAppMode> manual_app_modes_;
};

class OtohaEngineFactory final : public fcitx::AddonFactory {
 public:
  fcitx::AddonInstance* create(fcitx::AddonManager* manager) override {
    return new OtohaEngine(manager->instance());
  }
};

}  // namespace otoha::fcitx5_addon
