// C++20 <-> Rust otoha-ui-renderer C99 ABI 静态链接冒烟测试。
// 许可证：GPL-3.0-or-later
#include "otoha_ui_renderer.h"

#include <cassert>
#include <cstring>
#include <iostream>
#include <string>
#include <vector>

int main() {
  OtohaUiRenderer* ui = otoha_ui_new();
  assert(ui != nullptr);

  OtohaUiConfig cfg{};
  cfg.theme = OTOHA_UI_THEME_DARK;
  cfg.reduced_motion = 0;
  cfg.font_size_px = 17.5f;
  cfg.scale_factor = 1.5f;
  cfg.max_logical_w = 920;
  otoha_ui_set_config(ui, &cfg);

  const std::string preedit = "ni'hao'shi'jie";
  const std::string l1 = "1", t1 = "你好世界", c1 = "";
  const std::string l2 = "2", t2 = "你好", c2 = "";

  OtohaUiCandidateInput cands[2]{};
  cands[0] = {l1.data(), l1.size(), t1.data(), t1.size(), c1.data(), c1.size(), 0, t1.size()};
  cands[1] = {l2.data(), l2.size(), t2.data(), t2.size(), c2.data(), c2.size(), 0, t2.size()};

  OtohaUiSnapshotInput snap{};
  snap.preedit_ptr = preedit.data();
  snap.preedit_len = preedit.size();
  snap.preedit_cursor = static_cast<int32_t>(preedit.size());
  snap.candidates = cands;
  snap.candidate_count = 2;
  snap.cursor_index = 0;
  snap.page_index = 0;
  snap.has_prev_page = 0;
  snap.has_next_page = 1;
  snap.visible = 1;

  otoha_ui_update_snapshot(ui, &snap, 100);
  OtohaUiFrameMetrics m = otoha_ui_measure(ui, 100);
  assert(m.visible == 1);
  assert(m.logical_w > 60 && m.logical_h > 30);
  assert(m.buffer_w >= m.logical_w && m.buffer_h >= m.logical_h);
  assert(m.needs_next_frame == 1);

  std::vector<uint8_t> buf(static_cast<size_t>(m.buffer_w) * m.buffer_h * 4, 0);
  bool more = otoha_ui_render_bgra(ui, 100, buf.data(), m.buffer_w, m.buffer_h, m.buffer_w * 4);
  assert(more);

  // 推进至收敛帧并验证非零像素与零后续帧
  bool more_settled =
      otoha_ui_render_bgra(ui, 400, buf.data(), m.buffer_w, m.buffer_h, m.buffer_w * 4);
  assert(!more_settled);

  size_t non_zero = 0;
  for (uint8_t b : buf) {
    if (b != 0) ++non_zero;
  }
  assert(non_zero > 200);

  // 验证悬停目标去重（仅状态变化返回 true）
  assert(otoha_ui_set_hover(ui, 1));
  assert(!otoha_ui_set_hover(ui, 1));
  assert(otoha_ui_set_hover(ui, -1));
  assert(!otoha_ui_set_hover(ui, -1));

  // 隐藏触发 75ms 极短淡出，结束后自动归零；reset_immediate 立即清空
  snap.visible = 0;
  otoha_ui_update_snapshot(ui, &snap, 500);
  assert(otoha_ui_measure(ui, 530).visible == 1);
  OtohaUiFrameMetrics m_hidden = otoha_ui_measure(ui, 590);
  assert(m_hidden.visible == 0);
  assert(m_hidden.needs_next_frame == 0);

  snap.visible = 1;
  otoha_ui_update_snapshot(ui, &snap, 700);
  otoha_ui_reset_immediate(ui);
  assert(otoha_ui_measure(ui, 700).visible == 0);

  otoha_ui_free(ui);
  std::cout << "test_otoha_ui_ffi passed (buf=" << m.buffer_w << "x" << m.buffer_h
            << ", non_zero_bytes=" << non_zero << ")\n";
  return 0;
}
