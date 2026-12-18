// Wayland zwp_input_panel_v1 + wp_fractional_scale_v1 + wl_shm 双缓冲渲染后端。
// 许可证：GPL-3.0-or-later
#pragma once

#include <fcitx-utils/handlertable.h>
#include <fcitx/inputcontext.h>

#include <cstdint>
#include <memory>
#include <string>
#include <unordered_map>

struct wl_display;

namespace otoha::fcitx5_ui {

class OtohaUI;
struct WaylandDisplayState;

class WaylandBackend {
 public:
  explicit WaylandBackend(OtohaUI* parent);
  ~WaylandBackend();

  /// 至少有一个 Wayland 连接同时提供了 wl_compositor + wl_shm + zwp_input_panel_v1。
  bool hasAnyOverlaySupport() const;

  /// 判断指定 display（如 "wayland:" 或 "wayland:wayland-1"）是否支持本后端。
  bool supportsDisplay(const std::string& display) const;

  /// 获取指定 display 当前的分数缩放因子（缺省 1.0）。
  float scaleFactorForDisplay(const std::string& display) const;

  /// 为指定 display 触发重绘或隐藏。
  void present(const std::string& display, bool visible);
  void hideAll();

 private:
  WaylandDisplayState* resolveDisplay(const std::string& display) const;
  void onDisplayAdded(const std::string& name, wl_display* display);
  void onDisplayRemoved(const std::string& name);

  OtohaUI* parent_ = nullptr;
  std::unordered_map<std::string, std::unique_ptr<WaylandDisplayState>> displays_;
  std::unique_ptr<fcitx::HandlerTableEntryBase> created_cb_;
  std::unique_ptr<fcitx::HandlerTableEntryBase> closed_cb_;
};

}  // namespace otoha::fcitx5_ui
