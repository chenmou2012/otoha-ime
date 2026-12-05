// Otoha Windows 定制小狼毫（Weasel）librime 模块入口与 C ABI 导出。
//
// 许可证：GPL-3.0-or-later
// 职责：注册 otoha 模块组件，向独立版 WeaselServer 暴露下划线 UTF-16 长度查询、
// 失焦清理、热同步分页大小与控制调用入口。

#include "weasel_runtime.h"

#include <rime/menu.h>
#include <rime_api.h>

#include <algorithm>
#include <cstring>
#include <stdexcept>

#ifdef _WIN32
#define OTOHA_RIME_EXPORT extern "C" __declspec(dllexport)
#else
#define OTOHA_RIME_EXPORT extern "C" __attribute__((visibility("default")))
#endif

using otoha::weasel::J;
using otoha::weasel::g_rt;
using otoha::weasel::get_context_state;
using otoha::weasel::is_otoha_schema;
using otoha::weasel::lookup_underline_bytes;
using otoha::weasel::register_otoha_processor;
using otoha::weasel::register_otoha_translators;
using otoha::weasel::sync_session_page_size_locked;

static void rime_otoha_initialize() {
  std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
  if (g_rt.initialized) return;
  auto& r = rime::Registry::instance();
  register_otoha_processor(r);
  register_otoha_translators(r);
  g_rt.initialized = true;
  // 前端模块加载时异步探测本地推理守护进程；若未运行则在后台自动尝试拉起（失败超过 3 次发送系统通知），
  // 既避免首键冷启动延迟，又与 Otoha Studio 窗口生命周期解耦。
  otoha::start_runtime_bootstrap_async();
}

static void rime_otoha_finalize() {
  std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
  for (auto& [_, st] : g_rt.contexts) {
    g_rt.flush_en_turn_if_pending(st);
    st.commit_conn.disconnect();
    st.option_conn.disconnect();
    st.clear_all();
  }
  g_rt.contexts.clear();
  if (g_rt.ctx_store) {
    otoha_ctx_store_clear_all(g_rt.ctx_store);
  }
  g_rt.ipc.disconnect(0);
  g_rt.connected_synced = false;
  g_rt.initialized = false;
}

RIME_REGISTER_MODULE(otoha)

/// 轻量 C ABI 导出：供 Windows Weasel 直接查询当前候选页每项的神经下划线 UTF-16 长度。
OTOHA_RIME_EXPORT size_t otoha_rime_page_underlines_utf16(uintptr_t id, size_t offset, size_t count,
                                                          size_t* out_utf16_lens) noexcept {
  if (!out_utf16_lens || count == 0) return 0;
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    const size_t n = std::min<size_t>(count, 64);
    for (size_t i = 0; i < n; ++i) out_utf16_lens[i] = 0;
    auto session = rime::Service::instance().GetSession(id);
    if (!session) return 0;
    auto* sc = session->schema();
    if (!is_otoha_schema(sc)) return 0;
    bool underline_enabled = true;
    if (sc && sc->config()) {
      sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
    }
    if (!underline_enabled || !g_rt.cfg.candidate_underline) return n;
    auto* ctx = session->context();
    if (!ctx || ctx->composition().empty()) return n;
    auto menu = ctx->composition().back().menu;
    if (!menu) return n;
    auto& st = get_context_state(ctx, nullptr);
    for (size_t i = 0; i < n; ++i) {
      if (auto c = menu->GetCandidateAt(offset + i)) {
        const size_t ul_bytes = lookup_underline_bytes(st, c);
        if (ul_bytes > 0) {
          out_utf16_lens[i] = otoha::utf8_prefix_to_utf16_len(c->text(), ul_bytes);
        }
      }
    }
    return n;
  } catch (...) {
    return 0;
  }
}

/// 轻量 C ABI 导出：窗口失焦时清理会话缓存与数字后标点状态，保持与 Linux 端一致的零残留行为。
OTOHA_RIME_EXPORT void otoha_rime_focus_out(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session) return;
    auto* ctx = session->context();
    if (!ctx) return;
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it != g_rt.contexts.end()) {
      g_rt.handle_focus_out(it->second);
    }
  } catch (...) {
  }
}

/// 轻量 C ABI 导出：在 RimeProcessKey 外部热同步每页候选数（供 Windows Weasel 按键前与聚焦时调用）。
OTOHA_RIME_EXPORT void otoha_rime_sync_page_size(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    sync_session_page_size_locked(rime::Service::instance().GetSession(id));
  } catch (...) {
  }
}

/// 轻量 C ABI 导出：检查当前页是否存在离线/无模型只读提示项，供 Weasel 鼠标点选拦截使用。
OTOHA_RIME_EXPORT int otoha_rime_is_readonly_notice(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session || !is_otoha_schema(session->schema())) return 0;
    auto* ctx = session->context();
    if (!ctx || !ctx->HasMenu()) return 0;
    if (auto sel = ctx->GetSelectedCandidate()) {
      const std::string t = rime::Candidate::GetGenuineCandidate(sel)->type();
      if (otoha::is_readonly_notice_type(t)) return 1;
    }
    const auto& seg = ctx->composition().back();
    if (seg.menu) {
      if (auto c0 = seg.menu->GetCandidateAt(0)) {
        const std::string t = rime::Candidate::GetGenuineCandidate(c0)->type();
        if (otoha::is_readonly_notice_type(t)) return 1;
      }
    }
    return 0;
  } catch (...) {
    return 0;
  }
}

/// 轻量 C ABI 导出：同步 TSF 密码框/敏感控件状态至会话属性与 OtohaRuntime 隐私门控。
OTOHA_RIME_EXPORT void otoha_rime_set_sensitive(uintptr_t id, int sensitive) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session) return;
    auto* ctx = session->context();
    if (!ctx) return;
    auto& st = get_context_state(ctx, nullptr);
    const bool is_sens = (sensitive != 0);
    st.sensitive = is_sens;
    ctx->set_property("otoha_sensitive", is_sens ? "1" : "0");
    if (is_sens) {
      g_rt.sync_privacy(st, true, false);
      if (g_rt.ctx_store) {
        const std::string app = ctx->get_property("client_app");
        otoha_ctx_store_clear_session(g_rt.ctx_store, app.data(), app.size(), st.wire_id);
      }
      if (!ctx->input().empty()) {
        ctx->Clear();
        g_rt.notify_session_clear(st.wire_id);
      }
      st.quotes.reset();
      st.en_turn = OtohaEnTurnState{0, 0};
      st.pending_early_switch = 0;
      st.active_app.clear();
      st.clear_all();
    } else {
      const bool excl = g_rt.cfg.is_app_excluded(ctx->get_property("client_app"));
      g_rt.sync_privacy(st, false, excl);
    }
  } catch (...) {
  }
}

/// 轻量 C ABI 导出：查询当前 Otoha 候选栏方向配置（1=vertical，0=horizontal，-1=非 Otoha 方案）。
OTOHA_RIME_EXPORT int otoha_rime_query_layout_vertical(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session || !is_otoha_schema(session->schema())) return -1;
    (void)g_rt.ensure_synced(false);
    return (g_rt.cfg.candidate_nav_mode == "vertical") ? 1 : 0;
  } catch (...) {
    return -1;
  }
}

/// 轻量 C ABI 导出：生成与 Linux/macOS 一致的悬浮/行内预编辑展示串与 UTF-8 字节偏移，
/// 避免高亮部分前缀候选时 librime 重复拼接未覆盖原始编码及尾随 `^`。
/// 返回写入 `out_utf8` 的字节数（不含末尾 NUL）；返回 0 表示不覆盖并回退默认 Rime 预编辑。
OTOHA_RIME_EXPORT size_t otoha_rime_display_preedit(uintptr_t id, char* out_utf8, size_t out_cap,
                                                    size_t* out_sel_start, size_t* out_sel_end,
                                                    size_t* out_cursor_pos) noexcept {
  if (!out_utf8 || out_cap == 0) return 0;
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session || !is_otoha_schema(session->schema())) return 0;
    auto* ctx = session->context();
    if (!ctx || ctx->input().empty() || ctx->composition().empty()) return 0;
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it == g_rt.contexts.end()) return 0;
    const auto& st = it->second;

    const std::string& full_raw = ctx->input();
    const auto& comp = ctx->composition();
    const auto& last_seg = comp.back();
    if (!last_seg.HasTag("otoha_abc") || last_seg.end != full_raw.size() ||
        last_seg.start > last_seg.end) {
      return 0;
    }
    const std::string seg_raw = full_raw.substr(last_seg.start, last_seg.end - last_seg.start);
    std::string display_tail;
    if (!st.last_display_preedit.empty() && last_seg.start == st.last_display_seg_start &&
        seg_raw == st.last_display_raw) {
      display_tail = st.last_display_preedit;
    } else if (last_seg.menu) {
      // 退格重开前一段时 librime 可能直接复用旧段菜单而不重调 Query，此时从首条整段候选恢复 display_preedit。
      if (auto c0 = last_seg.menu->GetCandidateAt(0)) {
        if (c0->start() == last_seg.start && c0->end() == last_seg.end && !c0->preedit().empty()) {
          display_tail = c0->preedit();
        }
      }
    }
    if (display_tail.empty()) return 0;

    std::string confirmed;
    for (const auto& s : comp) {
      if (s.end <= last_seg.start) {
        if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
      }
    }

    const size_t clamped_caret = std::clamp(ctx->caret_pos(), last_seg.start, last_seg.end);
    const auto [vis_tail, tail_cursor] = otoha::compute_preedit_display_and_cursor(
        seg_raw, display_tail, clamped_caret - last_seg.start);
    const std::string full = confirmed + vis_tail;
    if (full.empty() || full.size() + 1 > out_cap) return 0;

    std::memcpy(out_utf8, full.data(), full.size());
    out_utf8[full.size()] = '\0';
    if (out_sel_start) *out_sel_start = confirmed.size();
    if (out_sel_end) *out_sel_end = full.size();
    if (out_cursor_pos) *out_cursor_pos = confirmed.size() + tail_cursor;
    return full.size();
  } catch (...) {
    return 0;
  }
}

/// 轻量 C ABI 导出：供 Weasel 停手定时器揭示低分差 `⇥` 轻提示（`generation == 0` 时按已过延迟判断）。
OTOHA_RIME_EXPORT int otoha_rime_reveal_hint(uintptr_t id, uint64_t generation) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session || !is_otoha_schema(session->schema())) return 0;
    auto* ctx = session->context();
    if (!ctx || ctx->input().empty() || ctx->caret_pos() != ctx->input().size() ||
        ctx->composition().empty()) {
      return 0;
    }
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it == g_rt.contexts.end()) return 0;
    auto& st = it->second;
    if (!st.hint_eligible || st.hint_revealed || st.hint_delay_ms <= 0 || st.cycle_index != 0) {
      return 0;
    }
    if (generation != 0 && st.hint_generation != generation) return 0;
    if (generation == 0 && st.hint_armed_at_us > 0) {
      const int64_t elapsed_ms =
          (static_cast<int64_t>(otoha::monotonic_us()) - st.hint_armed_at_us) / 1000;
      if (elapsed_ms + 40 < static_cast<int64_t>(st.hint_delay_ms)) return 0;
    }
    const auto& last_seg = ctx->composition().back();
    if (last_seg.end != ctx->input().size() || last_seg.HasTag("punct")) return 0;
    std::string confirmed;
    for (const auto& s : ctx->composition()) {
      if (s.end <= last_seg.start) {
        if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
      }
    }
    if (!st.matches_cycle(ctx->input(), last_seg.start, confirmed)) return 0;
    st.hint_revealed = true;
    st.saw_hint_shown = true;
    st.cycle_refresh_pending = true;
    if (ctx->RefreshNonConfirmedComposition()) return 1;
    st.hint_revealed = false;
    st.cycle_refresh_pending = false;
    return 0;
  } catch (...) {
    return 0;
  }
}

/// 轻量 C ABI 导出：查询当前会话待揭示 `⇥` 轻提示的目标延迟（毫秒）；无需启动定时器时返回 0。
OTOHA_RIME_EXPORT int otoha_rime_hint_delay_ms(uintptr_t id) noexcept {
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto session = rime::Service::instance().GetSession(id);
    if (!session || !is_otoha_schema(session->schema())) return 0;
    auto* ctx = session->context();
    if (!ctx || ctx->input().empty() || ctx->caret_pos() != ctx->input().size() ||
        ctx->composition().empty()) {
      return 0;
    }
    auto it = g_rt.contexts.find(reinterpret_cast<uintptr_t>(ctx));
    if (it == g_rt.contexts.end()) return 0;
    const auto& st = it->second;
    if (!st.hint_eligible || st.hint_revealed || st.hint_delay_ms <= 0 || st.cycle_index != 0) {
      return 0;
    }
    return std::clamp(st.hint_delay_ms, 1, 2000);
  } catch (...) {
    return 0;
  }
}

OTOHA_RIME_EXPORT const char* otoha_rime_call(uintptr_t id, const char* message) noexcept {
  static thread_local std::string reply;
  if (!message) {
    reply = "{\"ok\":false}";
    return reply.c_str();
  }
  try {
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    J arg = J::parse(message);
    const auto op = arg.at("op").get<std::string>();
    J out = {{"ok", true}};
    if (op == "initialize") {
      // 放宽至 librime 1.x 主版本兼容，避免滚动升级导致拒载
      const std::string ver(rime_get_api()->get_version());
      if (ver.rfind("1.", 0) != 0) throw std::runtime_error("librime ABI 不兼容");
      rime_otoha_initialize();
    } else if (op == "finalize") {
      rime_otoha_finalize();
    } else {
      auto session = rime::Service::instance().GetSession(id);
      if (!session) throw std::runtime_error("会话不可用");
      auto* ctx = session->context();
      if (!ctx) throw std::runtime_error("上下文不可用");
      auto& st = get_context_state(ctx, nullptr);
      if (op == "set_privacy") {
        const bool sensitive = arg.value("sensitive", false);
        st.sensitive = sensitive;
        ctx->set_property("otoha_sensitive", sensitive ? "1" : "0");
        if (sensitive) {
          g_rt.sync_privacy(st, true, false);
          if (g_rt.ctx_store) {
            const std::string app = ctx->get_property("client_app");
            otoha_ctx_store_clear_session(g_rt.ctx_store, app.data(), app.size(), st.wire_id);
          }
          if (!ctx->input().empty()) {
            ctx->Clear();
            g_rt.notify_session_clear(st.wire_id);
          }
          st.quotes.reset();
          st.en_turn = OtohaEnTurnState{0, 0};
          st.pending_early_switch = 0;
          st.active_app.clear();
          st.clear_all();
        } else {
          const bool excl = g_rt.cfg.is_app_excluded(ctx->get_property("client_app"));
          g_rt.sync_privacy(st, false, excl);
          sync_session_page_size_locked(session);
        }
      } else if (op == "focus_out") {
        g_rt.handle_focus_out(st);
      } else if (op == "hint_state") {
        const bool pending = st.hint_eligible && !st.hint_revealed && st.hint_delay_ms > 0 &&
                             st.cycle_index == 0 && !ctx->input().empty() &&
                             ctx->caret_pos() == ctx->input().size();
        out = {{"ok", true},
               {"pending", pending},
               {"delay_ms", st.hint_delay_ms},
               {"generation", st.hint_generation}};
      } else if (op == "reveal_hint") {
        const uint64_t req_gen = arg.value("generation", uint64_t(0));
        bool revealed = false;
        if (st.hint_eligible && !st.hint_revealed && st.hint_generation == req_gen &&
            st.cycle_index == 0 && !ctx->input().empty() &&
            ctx->caret_pos() == ctx->input().size() && !ctx->composition().empty()) {
          const auto& last_seg = ctx->composition().back();
          if (last_seg.end == ctx->input().size() && !last_seg.HasTag("punct")) {
            std::string confirmed;
            for (const auto& s : ctx->composition()) {
              if (s.end <= last_seg.start) {
                if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
              }
            }
            if (st.matches_cycle(ctx->input(), last_seg.start, confirmed)) {
              st.hint_revealed = true;
              st.saw_hint_shown = true;
              st.cycle_refresh_pending = true;
              if (ctx->RefreshNonConfirmedComposition()) {
                revealed = true;
              } else {
                st.hint_revealed = false;
                st.cycle_refresh_pending = false;
              }
            }
          }
        }
        out = {{"ok", true}, {"revealed", revealed}};
      } else if (op == "underline_count") {
        out["count"] = st.last_underline_count;
      } else if (op == "page_underlines") {
        const size_t offset = arg.value("offset", size_t(0));
        const size_t count = std::min<size_t>(arg.value("count", size_t(0)), 64);
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        J flags = J::array();
        J underline_bytes = J::array();
        auto menu = (!ctx->composition().empty()) ? ctx->composition().back().menu : nullptr;
        for (size_t i = 0; i < count; ++i) {
          size_t ul_bytes = 0;
          if (underline_enabled && menu) {
            if (auto c = menu->GetCandidateAt(offset + i)) {
              ul_bytes = lookup_underline_bytes(st, c);
            }
          }
          flags.push_back(ul_bytes > 0);
          underline_bytes.push_back(ul_bytes);
        }
        out["flags"] = std::move(flags);
        out["underline_bytes"] = std::move(underline_bytes);
      } else if (op == "is_neural") {
        const size_t index = arg.value("index", size_t(0));
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        size_t ul_bytes = 0;
        if (underline_enabled && !ctx->composition().empty() && ctx->composition().back().menu) {
          if (auto c = ctx->composition().back().menu->GetCandidateAt(index)) {
            ul_bytes = lookup_underline_bytes(st, c);
          }
        }
        out["neural"] = (ul_bytes > 0);
        out["underline_bytes"] = ul_bytes;
      } else if (op == "selection") {
        bool underline_enabled = true;
        if (auto* sc = session->schema(); sc && sc->config()) {
          sc->config()->GetBool("otoha/underline_candidates", &underline_enabled);
        }
        auto c = ctx->GetSelectedCandidate();
        const int index = arg.value("index", -1);
        if (index >= 0 && !ctx->composition().empty() && ctx->composition().back().menu) {
          c = ctx->composition().back().menu->GetCandidateAt(index);
        }
        if (c) {
          out = {{"text", c->text()},
                 {"source", rime::Candidate::GetGenuineCandidate(c)->type()},
                 {"comment", c->comment()},
                 {"start", c->start()},
                 {"end", c->end()},
                 {"underline_bytes", underline_enabled ? lookup_underline_bytes(st, c) : size_t(0)}};
        }
      } else {
        throw std::runtime_error("未知模块操作");
      }
    }
    reply = out.dump();
  } catch (...) {
    reply = "{\"ok\":false}";
  }
  return reply.c_str();
}
