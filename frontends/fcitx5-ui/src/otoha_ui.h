// Otoha Fcitx5 流畅候选框 UI 插件（继承 fcitx::UserInterface，桥接纯 Rust 渲染器与 Wayland/XCB）。
// 许可证：GPL-3.0-or-later
#pragma once

#include "otoha_ui_renderer.h"

#include <fcitx-utils/event.h>
#include <fcitx-utils/eventloopinterface.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addonmanager.h>
#include <fcitx/inputcontext.h>
#include <fcitx/instance.h>
#include <fcitx/userinterface.h>

#include <cstdint>
#include <ctime>
#include <memory>
#include <string>

namespace otoha::fcitx5_ui {

class WaylandBackend;
class XcbBackend;

enum class UiThemePref {
  Auto = 0,
  Dark = 1,
  Light = 2,
};

struct UiSettings {
  bool enabled = true;
  UiThemePref theme_pref = UiThemePref::Auto;
  bool studio_theme_light = false;
  float font_size_px = 17.5f;
  bool reduced_motion = false;

  uint8_t resolvedTheme() const {
    if (theme_pref == UiThemePref::Dark) return OTOHA_UI_THEME_DARK;
    if (theme_pref == UiThemePref::Light) return OTOHA_UI_THEME_LIGHT;
    return studio_theme_light ? OTOHA_UI_THEME_LIGHT : OTOHA_UI_THEME_DARK;
  }
};

uint64_t monotonicNowMs();

class OtohaUI final : public fcitx::UserInterface {
 public:
  explicit OtohaUI(fcitx::Instance* instance);
  ~OtohaUI() override;

  fcitx::Instance* instance() const { return instance_; }
  OtohaUiRenderer* renderer() const { return renderer_; }
  const UiSettings& settings() const { return settings_; }

  bool available() override;
  void suspend() override;
  void resume() override;
  void update(fcitx::UserInterfaceComponent component, fcitx::InputContext* ic) override;
  void reloadConfig() override;

  /// 由后端在指针/滚轮事件触发后回调：hit >= 0 选词，-2 上一页，-3 下一页。
  void handlePointerHit(int32_t hit);
  void handlePointerScroll(bool page_next);

  /// 后端可用性变化时通知 Fcitx5 UserInterfaceManager 重新仲裁（可无缝切回 classicui）。
  void notifyAvailabilityChanged();

  /// 向当前活跃输入上下文推送配置与缩放因子到 Rust 渲染器。
  void applyRendererConfig(float scale_factor, uint32_t max_logical_w = 0);

 private:
  bool reloadStudioPrefsIfChanged(bool force = false);
  bool pushSnapshotFromInputContext(fcitx::InputContext* ic, float scale_factor,
                                    uint32_t max_logical_w, bool& out_has_content);
  void hideAllBackends();

  fcitx::Instance* instance_ = nullptr;
  OtohaUiRenderer* renderer_ = nullptr;
  UiSettings settings_;
  bool initialized_ = false;
  bool suspended_ = true;
  uint64_t last_commit_ms_ = 0;
  std::string studio_prefs_path_;
  std::string last_display_;
  std::time_t studio_prefs_mtime_ = 0;
  bool studio_prefs_exists_ = false;

  fcitx::TrackableObjectReference<fcitx::InputContext> last_ic_;
  std::unique_ptr<fcitx::EventSourceTime> prefs_watch_timer_;
  std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> commit_handler_;
  std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> commit_cursor_handler_;

#ifdef OTOHA_UI_ENABLE_WAYLAND
  std::unique_ptr<WaylandBackend> wayland_;
#endif
#ifdef OTOHA_UI_ENABLE_XCB
  std::unique_ptr<XcbBackend> xcb_;
#endif
};

class OtohaUIFactory final : public fcitx::AddonFactory {
 public:
  fcitx::AddonInstance* create(fcitx::AddonManager* manager) override {
    return new OtohaUI(manager->instance());
  }
};

}  // namespace otoha::fcitx5_ui
