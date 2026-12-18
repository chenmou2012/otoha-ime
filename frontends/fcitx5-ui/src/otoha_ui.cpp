// Otoha Fcitx5 流畅候选框主控制器：桥接 Fcitx5 InputPanel、StudioUiPrefs 热同步与双后端调度。
// 许可证：GPL-3.0-or-later
#include "otoha_ui.h"

#ifdef OTOHA_UI_ENABLE_WAYLAND
#include "wayland_backend.h"
#endif
#ifdef OTOHA_UI_ENABLE_XCB
#include "xcb_backend.h"
#endif
#ifdef OTOHA_UI_ENABLE_NOTIFICATIONITEM
#include <notificationitem_public.h>
#endif

#include <fcitx-utils/log.h>
#include <fcitx-utils/textformatflags.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputpanel.h>
#include <fcitx/userinterfacemanager.h>

#include <sys/stat.h>

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <fstream>
#include <optional>
#include <sstream>
#include <vector>

namespace otoha::fcitx5_ui {

uint64_t monotonicNowMs() {
  struct timespec ts{};
  ::clock_gettime(CLOCK_MONOTONIC, &ts);
  return static_cast<uint64_t>(ts.tv_sec) * 1000ULL +
         static_cast<uint64_t>(ts.tv_nsec) / 1000000ULL;
}

namespace {

std::string resolveStudioUiPrefsPath() {
  if (const char* xdg = std::getenv("XDG_CONFIG_HOME"); xdg && *xdg) {
    return std::string(xdg) + "/otoha/studio_ui.json";
  }
  if (const char* home = std::getenv("HOME"); home && *home) {
    return std::string(home) + "/.config/otoha/studio_ui.json";
  }
  return {};
}

/// 展平 fcitx::Text 并提取第一段带 Underline 标记的 UTF-8 字节区间（用于绘制神经预测下划线）。
void flattenTextWithUnderline(const fcitx::Text& text, std::string& out_str,
                              size_t& out_ul_start, size_t& out_ul_end) {
  out_str.clear();
  out_ul_start = 0;
  out_ul_end = 0;
  bool found_ul = false;
  for (size_t i = 0; i < text.size(); ++i) {
    const size_t seg_start = out_str.size();
    out_str += text.stringAt(i);
    const size_t seg_end = out_str.size();
    if (text.formatAt(i).test(fcitx::TextFormatFlag::Underline)) {
      if (!found_ul) {
        out_ul_start = seg_start;
        out_ul_end = seg_end;
        found_ul = true;
      } else if (seg_start == out_ul_end) {
        out_ul_end = seg_end;
      }
    }
  }
}

/// 零依赖提取扁平 JSON 键对应的值起点（用于读取 studio_ui.json 顶层标量偏好）。
std::optional<size_t> findJsonScalarValuePos(const std::string& raw, const std::string& key) {
  const std::string needle = "\"" + key + "\"";
  size_t pos = 0;
  while ((pos = raw.find(needle, pos)) != std::string::npos) {
    size_t p = pos + needle.size();
    while (p < raw.size() && std::isspace(static_cast<unsigned char>(raw[p]))) ++p;
    if (p < raw.size() && raw[p] == ':') {
      ++p;
      while (p < raw.size() && std::isspace(static_cast<unsigned char>(raw[p]))) ++p;
      if (p < raw.size()) return p;
    }
    pos += needle.size();
  }
  return std::nullopt;
}

std::optional<std::string> parseJsonStringField(const std::string& raw, const std::string& key) {
  auto pos = findJsonScalarValuePos(raw, key);
  if (!pos || raw[*pos] != '"') return std::nullopt;
  size_t i = *pos + 1;
  std::string out;
  while (i < raw.size() && raw[i] != '"') {
    if (raw[i] == '\\' && i + 1 < raw.size()) ++i;
    out.push_back(raw[i++]);
  }
  return (i < raw.size() && raw[i] == '"') ? std::optional<std::string>(out) : std::nullopt;
}

std::optional<bool> parseJsonBoolField(const std::string& raw, const std::string& key) {
  auto pos = findJsonScalarValuePos(raw, key);
  if (!pos) return std::nullopt;
  if (raw.compare(*pos, 4, "true") == 0) return true;
  if (raw.compare(*pos, 5, "false") == 0) return false;
  return std::nullopt;
}

std::optional<float> parseJsonFloatField(const std::string& raw, const std::string& key) {
  auto pos = findJsonScalarValuePos(raw, key);
  if (!pos) return std::nullopt;
  char* end = nullptr;
  const float val = std::strtof(raw.c_str() + *pos, &end);
  if (end == raw.c_str() + *pos) return std::nullopt;
  return val;
}

}  // namespace

OtohaUI::OtohaUI(fcitx::Instance* instance)
    : instance_(instance),
      renderer_(otoha_ui_new()),
      studio_prefs_path_(resolveStudioUiPrefsPath()) {
  reloadStudioPrefsIfChanged(true);

#ifdef OTOHA_UI_ENABLE_WAYLAND
  wayland_ = std::make_unique<WaylandBackend>(this);
#endif
#ifdef OTOHA_UI_ENABLE_XCB
  xcb_ = std::make_unique<XcbBackend>(this);
#endif
  initialized_ = true;

  // 轻量 2 秒周期 stat() 监听 studio_ui.json 变更，保证 Studio 切主题或一键回退经典 UI 秒生效
  prefs_watch_timer_ = instance_->eventLoop().addTimeEvent(
      CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + 2000000ULL, 200000ULL,
      [this](fcitx::EventSourceTime* ev, uint64_t) {
        const bool was_enabled = settings_.enabled;
        if (reloadStudioPrefsIfChanged(false)) {
          if (was_enabled != settings_.enabled) {
            notifyAvailabilityChanged();
          } else if (!suspended_ && last_ic_.isValid()) {
            update(fcitx::UserInterfaceComponent::InputPanel, last_ic_.get());
          }
        }
        ev->setNextInterval(2000000ULL);
        ev->setOneShot();
        return true;
      });
}

OtohaUI::~OtohaUI() {
  prefs_watch_timer_.reset();
  hideAllBackends();
#ifdef OTOHA_UI_ENABLE_WAYLAND
  wayland_.reset();
#endif
#ifdef OTOHA_UI_ENABLE_XCB
  xcb_.reset();
#endif
  if (renderer_) {
    otoha_ui_free(renderer_);
    renderer_ = nullptr;
  }
}

bool OtohaUI::reloadStudioPrefsIfChanged(bool force) {
  if (studio_prefs_path_.empty()) return false;
  struct stat st{};
  const bool exists = (::stat(studio_prefs_path_.c_str(), &st) == 0);
  if (!exists) {
    if (!force && !studio_prefs_exists_) return false;
    studio_prefs_exists_ = false;
    studio_prefs_mtime_ = 0;
    settings_ = UiSettings{};
    return true;
  }
  if (!force && studio_prefs_exists_ && st.st_mtime == studio_prefs_mtime_) {
    return false;
  }
  studio_prefs_exists_ = true;
  studio_prefs_mtime_ = st.st_mtime;

  try {
    std::ifstream in(studio_prefs_path_);
    if (!in.is_open()) return false;
    std::ostringstream ss;
    ss << in.rdbuf();
    const std::string raw = ss.str();

    UiSettings next;
    if (auto theme = parseJsonStringField(raw, "theme")) {
      next.studio_theme_light = (*theme == "light");
    }
    if (auto en = parseJsonBoolField(raw, "fcitx5_fluent_ui_enabled")) {
      next.enabled = *en;
    }
    if (auto pref = parseJsonStringField(raw, "fcitx5_fluent_ui_theme")) {
      if (*pref == "dark") next.theme_pref = UiThemePref::Dark;
      else if (*pref == "light") next.theme_pref = UiThemePref::Light;
      else next.theme_pref = UiThemePref::Auto;
    }
    if (auto fs = parseJsonFloatField(raw, "fcitx5_fluent_ui_font_size")) {
      next.font_size_px = std::clamp(*fs, 11.0f, 28.0f);
    }
    if (auto rm = parseJsonBoolField(raw, "fcitx5_fluent_ui_reduced_motion")) {
      next.reduced_motion = *rm;
    }
    settings_ = next;
    return true;
  } catch (...) {
    return false;
  }
}

void OtohaUI::reloadConfig() {
  const bool was_enabled = settings_.enabled;
  reloadStudioPrefsIfChanged(true);
  if (was_enabled != settings_.enabled) {
    notifyAvailabilityChanged();
  }
}

bool OtohaUI::available() {
  reloadStudioPrefsIfChanged(false);
  if (!settings_.enabled) return false;
  bool any_backend = false;
#ifdef OTOHA_UI_ENABLE_WAYLAND
  if (wayland_ && wayland_->hasAnyOverlaySupport()) any_backend = true;
#endif
#ifdef OTOHA_UI_ENABLE_XCB
  if (xcb_ && xcb_->hasAnySupport()) any_backend = true;
#endif
  return any_backend;
}

void OtohaUI::notifyAvailabilityChanged() {
  if (initialized_ && instance_) {
    instance_->userInterfaceManager().updateAvailability();
  }
}

void OtohaUI::resume() {
  suspended_ = false;
  FCITX_INFO() << "otohaui: Fluent 2 animated candidate UI resumed";
#ifdef OTOHA_UI_ENABLE_NOTIFICATIONITEM
  // notificationitem 为 OnDemand=True，在 loadAddons 完成后的 resume() 中按需加载并启用托盘图标
  if (auto* ni = instance_->addonManager().addon("notificationitem", true)) {
    ni->call<fcitx::INotificationItem::enable>();
  }
#endif
}

void OtohaUI::suspend() {
  suspended_ = true;
  last_ic_.unwatch();
  last_display_.clear();
  if (renderer_) {
    otoha_ui_reset_immediate(renderer_);
  }
  hideAllBackends();
  FCITX_INFO() << "otohaui: Fluent 2 animated candidate UI suspended";
#ifdef OTOHA_UI_ENABLE_NOTIFICATIONITEM
  if (auto* ni = instance_->addonManager().addon("notificationitem", false)) {
    ni->call<fcitx::INotificationItem::disable>();
  }
#endif
}

void OtohaUI::hideAllBackends() {
#ifdef OTOHA_UI_ENABLE_WAYLAND
  if (wayland_) wayland_->hideAll();
#endif
#ifdef OTOHA_UI_ENABLE_XCB
  if (xcb_) xcb_->hideAll();
#endif
}

void OtohaUI::applyRendererConfig(float scale_factor, bool layout_vertical) {
  if (!renderer_) return;
  OtohaUiConfig cfg{};
  cfg.theme = settings_.resolvedTheme();
  cfg.layout_vertical = layout_vertical ? 1 : 0;
  cfg.reduced_motion = settings_.reduced_motion ? 1 : 0;
  cfg.show_preedit = 1;
  cfg.font_size_px = settings_.font_size_px;
  cfg.scale_factor = std::clamp(scale_factor, 0.75f, 4.0f);
  otoha_ui_set_config(renderer_, &cfg);
}

bool OtohaUI::pushSnapshotFromInputContext(fcitx::InputContext* ic, float scale_factor) {
  if (!renderer_) return false;
  const uint64_t now_ms = monotonicNowMs();

  if (!ic) {
    OtohaUiSnapshotInput empty{};
    empty.visible = 0;
    otoha_ui_update_snapshot(renderer_, &empty, now_ms);
    return otoha_ui_measure(renderer_, now_ms).visible != 0;
  }

  const auto& panel = ic->inputPanel();
  const std::string preedit_str = panel.preedit().toString();
  const int32_t preedit_cursor = panel.preedit().cursor();
  const std::string aux_up_str = panel.auxUp().toString();
  const std::string aux_down_str = panel.auxDown().toString();

  auto clist = panel.candidateList();
  bool layout_vertical = false;
  bool has_prev = false;
  bool has_next = false;
  int32_t cursor_idx = -1;

  struct CandOwned {
    std::string label;
    std::string text;
    std::string comment;
    size_t ul_start = 0;
    size_t ul_end = 0;
  };
  std::vector<CandOwned> owned;
  std::vector<OtohaUiCandidateInput> ffi_cands;

  if (clist && !clist->empty()) {
    layout_vertical = (clist->layoutHint() == fcitx::CandidateLayoutHint::Vertical);
    cursor_idx = clist->cursorIndex();
    if (auto* pageable = clist->toPageable()) {
      has_prev = pageable->hasPrev();
      has_next = pageable->hasNext();
    }
    const int n = std::min(clist->size(), 32);
    owned.reserve(static_cast<size_t>(n));
    ffi_cands.reserve(static_cast<size_t>(n));
    for (int i = 0; i < n; ++i) {
      const auto& word = clist->candidate(i);
      if (word.isPlaceHolder()) continue;
      CandOwned item;
      item.label = clist->label(i).toString();
      flattenTextWithUnderline(word.text(), item.text, item.ul_start, item.ul_end);
      item.comment = word.comment().toString();
      owned.push_back(std::move(item));
    }
    for (const auto& item : owned) {
      ffi_cands.push_back(OtohaUiCandidateInput{
          .label_ptr = item.label.data(),
          .label_len = item.label.size(),
          .text_ptr = item.text.data(),
          .text_len = item.text.size(),
          .comment_ptr = item.comment.data(),
          .comment_len = item.comment.size(),
          .underline_start = item.ul_start,
          .underline_end = item.ul_end,
      });
    }
  }

  last_layout_vertical_ = layout_vertical;
  applyRendererConfig(scale_factor, layout_vertical);

  const bool visible =
      !preedit_str.empty() || !aux_up_str.empty() || !aux_down_str.empty() || !ffi_cands.empty();

  OtohaUiSnapshotInput snap{};
  snap.preedit_ptr = preedit_str.data();
  snap.preedit_len = preedit_str.size();
  snap.preedit_cursor = preedit_str.empty() ? -1 : preedit_cursor;
  snap.aux_up_ptr = aux_up_str.data();
  snap.aux_up_len = aux_up_str.size();
  snap.aux_down_ptr = aux_down_str.data();
  snap.aux_down_len = aux_down_str.size();
  snap.candidates = ffi_cands.empty() ? nullptr : ffi_cands.data();
  snap.candidate_count = ffi_cands.size();
  snap.cursor_index = cursor_idx;
  snap.has_prev_page = has_prev ? 1 : 0;
  snap.has_next_page = has_next ? 1 : 0;
  snap.visible = visible ? 1 : 0;

  otoha_ui_update_snapshot(renderer_, &snap, now_ms);
  return otoha_ui_measure(renderer_, now_ms).visible != 0;
}

void OtohaUI::update(fcitx::UserInterfaceComponent component, fcitx::InputContext* ic) {
  if (suspended_ || component != fcitx::UserInterfaceComponent::InputPanel) {
    return;
  }

  reloadStudioPrefsIfChanged(false);
  if (!settings_.enabled) {
    if (renderer_) otoha_ui_reset_immediate(renderer_);
    hideAllBackends();
    notifyAvailabilityChanged();
    return;
  }

  if (!ic) {
    last_ic_.unwatch();
    const bool still_drawing = pushSnapshotFromInputContext(nullptr, 1.0f);
    if (!still_drawing) {
      hideAllBackends();
      return;
    }
    // 失焦触发 75ms 极短淡出时沿原显示后端把退场帧播完并自动收尾销毁
    if (!last_display_.empty()) {
#ifdef OTOHA_UI_ENABLE_WAYLAND
      if (wayland_ && wayland_->supportsDisplay(last_display_)) {
        wayland_->present(last_display_, true);
        return;
      }
#endif
#ifdef OTOHA_UI_ENABLE_XCB
      if (xcb_ && xcb_->supportsDisplay(last_display_)) {
        xcb_->present(last_display_, nullptr, true);
        return;
      }
#endif
    }
    hideAllBackends();
    return;
  }

  last_ic_ = ic->watch();
  const std::string display = ic->display();
  last_display_ = display;

#ifdef OTOHA_UI_ENABLE_WAYLAND
  if (wayland_ && wayland_->supportsDisplay(display)) {
#ifdef OTOHA_UI_ENABLE_XCB
    if (xcb_) xcb_->hideAll();
#endif
    const float scale = wayland_->scaleFactorForDisplay(display);
    const bool visible = pushSnapshotFromInputContext(ic, scale);
    wayland_->present(display, visible);
    return;
  }
#endif

#ifdef OTOHA_UI_ENABLE_XCB
  if (xcb_ && xcb_->supportsDisplay(display)) {
#ifdef OTOHA_UI_ENABLE_WAYLAND
    if (wayland_) wayland_->hideAll();
#endif
    const float scale = xcb_->scaleFactorForDisplay(display);
    const bool visible = pushSnapshotFromInputContext(ic, scale);
    xcb_->present(display, ic, visible);
    return;
  }
#endif

  hideAllBackends();
}

void OtohaUI::handlePointerHit(int32_t hit) {
  auto* ic = last_ic_.get();
  if (!ic) return;
  auto clist = ic->inputPanel().candidateList();
  if (!clist || clist->empty()) return;

  if (hit == -2 || hit == -3) {
    handlePointerScroll(hit == -3);
    return;
  }
  if (hit >= 0 && hit < clist->size()) {
    clist->candidate(hit).select(ic);
  }
}

void OtohaUI::handlePointerScroll(bool page_next) {
  auto* ic = last_ic_.get();
  if (!ic) return;
  auto clist = ic->inputPanel().candidateList();
  if (!clist) return;
  auto* pageable = clist->toPageable();
  if (!pageable) return;
  if (page_next && pageable->hasNext()) {
    pageable->next();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
  } else if (!page_next && pageable->hasPrev()) {
    pageable->prev();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
  }
}

}  // namespace otoha::fcitx5_ui

#ifdef FCITX_ADDON_FACTORY_V2_BACKWARDS
FCITX_ADDON_FACTORY_V2_BACKWARDS(otohaui, otoha::fcitx5_ui::OtohaUIFactory)
#else
FCITX_ADDON_FACTORY(otoha::fcitx5_ui::OtohaUIFactory);
#endif
