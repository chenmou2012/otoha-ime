// XCB 32-bit ARGB 透明浮窗渲染后端（覆盖 X11 会话与 XWayland 应用）。
// 许可证：GPL-3.0-or-later
#include "xcb_backend.h"
#include "otoha_ui.h"

#include <xcb_public.h>
#include <fcitx-utils/eventloopinterface.h>
#include <fcitx-utils/log.h>
#include <xcb/xcb.h>
#include <xcb/xcb_ewmh.h>

#include <algorithm>
#include <cstring>
#include <ctime>
#include <vector>

namespace otoha::fcitx5_ui {

namespace {

xcb_visualid_t findArgb32Visual(xcb_screen_t* screen) {
  if (!screen) return XCB_NONE;
  xcb_depth_iterator_t depth_it = xcb_screen_allowed_depths_iterator(screen);
  for (; depth_it.rem; xcb_depth_next(&depth_it)) {
    if (depth_it.data->depth != 32) continue;
    xcb_visualtype_iterator_t vis_it = xcb_depth_visuals_iterator(depth_it.data);
    for (; vis_it.rem; xcb_visualtype_next(&vis_it)) {
      if (vis_it.data->_class == XCB_VISUAL_CLASS_TRUE_COLOR) {
        return vis_it.data->visual_id;
      }
    }
  }
  return XCB_NONE;
}

xcb_screen_t* screenAt(xcb_connection_t* conn, int screen_num) {
  const xcb_setup_t* setup = xcb_get_setup(conn);
  if (!setup) return nullptr;
  xcb_screen_iterator_t it = xcb_setup_roots_iterator(setup);
  for (int i = 0; it.rem; ++i, xcb_screen_next(&it)) {
    if (i == screen_num) return it.data;
  }
  return nullptr;
}

}  // namespace

struct XcbDisplayState {
  OtohaUI* parent = nullptr;
  std::string name;
  xcb_connection_t* conn = nullptr;
  xcb_screen_t* screen = nullptr;
  xcb_visualid_t visual = XCB_NONE;
  xcb_colormap_t colormap = XCB_NONE;
  xcb_window_t window = XCB_NONE;
  xcb_gcontext_t gc = XCB_NONE;
  bool mapped = false;
  uint32_t win_w = 0;
  uint32_t win_h = 0;
  int32_t last_cursor_x = 120;
  int32_t last_cursor_y = 120;
  int32_t last_cursor_h = 20;
  std::vector<uint8_t> pixel_buf;
  std::unique_ptr<fcitx::HandlerTableEntryBase> event_filter;
  std::unique_ptr<fcitx::EventSourceTime> frame_timer;

  bool isReady() const { return conn != nullptr && screen != nullptr && window != XCB_NONE; }

  void initWindow(fcitx::AddonInstance* xcb_addon);
  void hide();
  void renderFrame();
  void scheduleFrame();
  void destroy();
  ~XcbDisplayState() { destroy(); }
};

void XcbDisplayState::initWindow(fcitx::AddonInstance* xcb_addon) {
  visual = findArgb32Visual(screen);
  if (visual == XCB_NONE) return;

  colormap = xcb_generate_id(conn);
  xcb_create_colormap(conn, XCB_COLORMAP_ALLOC_NONE, colormap, screen->root, visual);

  window = xcb_generate_id(conn);
  const uint32_t mask = XCB_CW_BACK_PIXEL | XCB_CW_BORDER_PIXEL | XCB_CW_OVERRIDE_REDIRECT |
                        XCB_CW_EVENT_MASK | XCB_CW_COLORMAP;
  const uint32_t values[5] = {
      0u,
      0u,
      1u,
      XCB_EVENT_MASK_EXPOSURE | XCB_EVENT_MASK_BUTTON_PRESS,
      colormap,
  };
  xcb_create_window(conn, 32, window, screen->root, -1000, -1000, 1, 1, 0,
                    XCB_WINDOW_CLASS_INPUT_OUTPUT, visual, mask, values);

  gc = xcb_generate_id(conn);
  xcb_create_gc(conn, gc, window, 0, nullptr);

  if (xcb_addon) {
    if (auto* ewmh = xcb_addon->call<fcitx::IXCBModule::ewmh>(name)) {
      xcb_atom_t wtype = ewmh->_NET_WM_WINDOW_TYPE_POPUP_MENU;
      xcb_ewmh_set_wm_window_type(ewmh, window, 1, &wtype);
      xcb_atom_t states[3] = {
          ewmh->_NET_WM_STATE_ABOVE,
          ewmh->_NET_WM_STATE_SKIP_TASKBAR,
          ewmh->_NET_WM_STATE_SKIP_PAGER,
      };
      xcb_ewmh_set_wm_state(ewmh, window, 3, states);
    }

    event_filter = xcb_addon->call<fcitx::IXCBModule::addEventFilter>(
        name, [this](xcb_connection_t*, xcb_generic_event_t* ev) -> bool {
          if (!ev || !mapped) return false;
          const uint8_t type = ev->response_type & ~0x80u;
          if (type == XCB_BUTTON_PRESS) {
            auto* bp = reinterpret_cast<xcb_button_press_event_t*>(ev);
            if (bp->event != window) return false;
            if (bp->detail == 1 && parent && parent->renderer()) {
              const int32_t hit = otoha_ui_hit_test(parent->renderer(),
                                                    static_cast<float>(bp->event_x),
                                                    static_cast<float>(bp->event_y));
              if (hit != -1) parent->handlePointerHit(hit);
            } else if (bp->detail == 4 && parent) {
              parent->handlePointerScroll(false);
            } else if (bp->detail == 5 && parent) {
              parent->handlePointerScroll(true);
            }
            return true;
          }
          if (type == XCB_EXPOSE) {
            auto* ex = reinterpret_cast<xcb_expose_event_t*>(ev);
            if (ex->window == window) {
              renderFrame();
              return true;
            }
          }
          return false;
        });
  }
  xcb_flush(conn);
}

void XcbDisplayState::hide() {
  frame_timer.reset();
  if (mapped && conn && window != XCB_NONE) {
    xcb_unmap_window(conn, window);
    xcb_flush(conn);
  }
  mapped = false;
}

void XcbDisplayState::scheduleFrame() {
  if (!parent || !parent->instance() || frame_timer) return;
  frame_timer = parent->instance()->eventLoop().addTimeEvent(
      CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + 8333ULL, 2000ULL,
      [this](fcitx::EventSourceTime*, uint64_t) {
        frame_timer.reset();
        if (mapped) renderFrame();
        return true;
      });
}

void XcbDisplayState::renderFrame() {
  if (!isReady() || !parent || !parent->renderer()) return;
  const uint64_t now_ms = monotonicNowMs();
  const OtohaUiFrameMetrics m = otoha_ui_measure(parent->renderer(), now_ms);
  if (m.visible == 0 || m.buffer_w == 0 || m.buffer_h == 0) {
    hide();
    return;
  }

  const uint32_t w = m.buffer_w;
  const uint32_t h = m.buffer_h;
  const int32_t scr_w = static_cast<int32_t>(screen->width_in_pixels);
  const int32_t scr_h = static_cast<int32_t>(screen->height_in_pixels);

  int32_t x = last_cursor_x - m.anchor_offset_x;
  int32_t y = last_cursor_y + std::max(last_cursor_h, 16) + 4 - m.anchor_offset_y;
  if (x + static_cast<int32_t>(w) > scr_w) {
    x = std::max(0, scr_w - static_cast<int32_t>(w));
  }
  if (x < 0) x = 0;
  if (y + static_cast<int32_t>(h) > scr_h) {
    y = std::max(0, last_cursor_y - static_cast<int32_t>(h) + m.anchor_offset_y - 4);
  }

  const uint32_t cfg_vals[4] = {
      static_cast<uint32_t>(x),
      static_cast<uint32_t>(y),
      w,
      h,
  };
  xcb_configure_window(
      conn, window,
      XCB_CONFIG_WINDOW_X | XCB_CONFIG_WINDOW_Y | XCB_CONFIG_WINDOW_WIDTH | XCB_CONFIG_WINDOW_HEIGHT,
      cfg_vals);
  win_w = w;
  win_h = h;

  if (!mapped) {
    xcb_map_window(conn, window);
    const uint32_t stack_above = XCB_STACK_MODE_ABOVE;
    xcb_configure_window(conn, window, XCB_CONFIG_WINDOW_STACK_MODE, &stack_above);
    mapped = true;
  }

  const uint32_t stride = w * 4u;
  pixel_buf.resize(static_cast<size_t>(stride) * h);
  const bool needs_more =
      otoha_ui_render_bgra(parent->renderer(), now_ms, pixel_buf.data(), w, h, stride);

  // 分条带上传避免单次大包超过 X11 maximum_request_length
  const uint32_t max_rows = std::max(1u, 65536u / std::max(stride, 1u));
  for (uint32_t row = 0; row < h; row += max_rows) {
    const uint32_t chunk_h = std::min(max_rows, h - row);
    xcb_put_image(conn, XCB_IMAGE_FORMAT_Z_PIXMAP, window, gc, static_cast<uint16_t>(w),
                  static_cast<uint16_t>(chunk_h), 0, static_cast<int16_t>(row), 0, 32,
                  chunk_h * stride, pixel_buf.data() + static_cast<size_t>(row) * stride);
  }
  xcb_flush(conn);

  if (needs_more) {
    scheduleFrame();
  }
}

void XcbDisplayState::destroy() {
  frame_timer.reset();
  event_filter.reset();
  if (conn) {
    if (gc != XCB_NONE) {
      xcb_free_gc(conn, gc);
      gc = XCB_NONE;
    }
    if (window != XCB_NONE) {
      xcb_destroy_window(conn, window);
      window = XCB_NONE;
    }
    if (colormap != XCB_NONE) {
      xcb_free_colormap(conn, colormap);
      colormap = XCB_NONE;
    }
    xcb_flush(conn);
  }
  mapped = false;
}

XcbBackend::XcbBackend(OtohaUI* parent) : parent_(parent) {
  // 构造函数内禁止传 forceLoad=true（Fcitx5 loadAddons 不可重入）；xcb 已通过 OptionalDependencies 预先加载
  auto* xcb_addon = parent_->instance()->addonManager().addon("xcb", false);
  if (!xcb_addon) return;

  created_cb_ = xcb_addon->call<fcitx::IXCBModule::addConnectionCreatedCallback>(
      [this](const std::string& name, xcb_connection_t* conn, int screen, fcitx::FocusGroup*) {
        onDisplayAdded(name, conn, screen);
      });
  closed_cb_ = xcb_addon->call<fcitx::IXCBModule::addConnectionClosedCallback>(
      [this](const std::string& name, xcb_connection_t*) { onDisplayRemoved(name); });
}

XcbBackend::~XcbBackend() {
  hideAll();
  displays_.clear();
}

void XcbBackend::onDisplayAdded(const std::string& name, xcb_connection_t* conn, int screen_num) {
  if (!conn) return;
  auto* scr = screenAt(conn, screen_num);
  if (!scr) return;
  auto st = std::make_unique<XcbDisplayState>();
  st->parent = parent_;
  st->name = name;
  st->conn = conn;
  st->screen = scr;
  auto* xcb_addon = parent_->instance()->addonManager().addon("xcb", false);
  st->initWindow(xcb_addon);
  const bool ok = st->isReady();
  FCITX_INFO() << "otohaui: XCB display '" << name
               << "' argb32=" << (ok ? "available" : "unavailable");
  if (ok) {
    displays_[name] = std::move(st);
    if (parent_) parent_->notifyAvailabilityChanged();
  }
}

void XcbBackend::onDisplayRemoved(const std::string& name) {
  displays_.erase(name);
  if (parent_) parent_->notifyAvailabilityChanged();
}

XcbDisplayState* XcbBackend::resolveDisplay(const std::string& display) const {
  std::string key = display;
  if (key.rfind("x11:", 0) == 0) {
    key = key.substr(4);
  }
  auto it = displays_.find(key);
  if (it != displays_.end()) return it->second.get();
  if (!displays_.empty()) return displays_.begin()->second.get();
  return nullptr;
}

bool XcbBackend::hasAnySupport() const { return !displays_.empty(); }

bool XcbBackend::supportsDisplay(const std::string& display) const {
  if (display.rfind("x11:", 0) != 0) return false;
  return resolveDisplay(display) != nullptr;
}

float XcbBackend::scaleFactorForDisplay(const std::string&) const { return 1.0f; }

void XcbBackend::present(const std::string& display, fcitx::InputContext* ic, bool visible) {
  auto* st = resolveDisplay(display);
  if (!st || !st->isReady()) return;
  if (!visible) {
    st->hide();
    return;
  }
  if (ic) {
    const auto rect = ic->cursorRect();
    if (rect.left() != 0 || rect.top() != 0 || rect.height() != 0) {
      st->last_cursor_x = rect.left();
      st->last_cursor_y = rect.top();
      st->last_cursor_h = rect.height();
    }
  }
  st->renderFrame();
}

void XcbBackend::hideAll() {
  for (auto& [_, st] : displays_) {
    st->hide();
  }
}

}  // namespace otoha::fcitx5_ui
