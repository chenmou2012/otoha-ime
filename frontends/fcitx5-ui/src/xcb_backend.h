// XCB 32-bit ARGB 透明浮窗后端（覆盖 X11 会话与 XWayland 应用）。
// 许可证：GPL-3.0-or-later
#pragma once

#include <fcitx-utils/handlertable.h>
#include <fcitx/inputcontext.h>

#include <memory>
#include <string>
#include <unordered_map>

struct xcb_connection_t;

namespace otoha::fcitx5_ui {

class OtohaUI;
struct XcbDisplayState;

class XcbBackend {
 public:
  explicit XcbBackend(OtohaUI* parent);
  ~XcbBackend();

  bool hasAnySupport() const;
  bool supportsDisplay(const std::string& display) const;
  float scaleFactorForDisplay(const std::string& display) const;
  uint32_t maxLogicalWidthForDisplay(const std::string& display) const;

  void present(const std::string& display, fcitx::InputContext* ic, bool visible,
               bool freeze_pos = false);
  void hideAll();

 private:
  XcbDisplayState* resolveDisplay(const std::string& display) const;
  void onDisplayAdded(const std::string& name, xcb_connection_t* conn, int screen);
  void onDisplayRemoved(const std::string& name);

  OtohaUI* parent_ = nullptr;
  std::unordered_map<std::string, std::unique_ptr<XcbDisplayState>> displays_;
  std::unique_ptr<fcitx::HandlerTableEntryBase> created_cb_;
  std::unique_ptr<fcitx::HandlerTableEntryBase> closed_cb_;
};

}  // namespace otoha::fcitx5_ui
