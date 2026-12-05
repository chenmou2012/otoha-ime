// Otoha 跨前端共享中文标点映射、预编辑光标映射与 UTF-8/UTF-16 边界工具实现（委托 otoha-session）。
//
// 许可证：GPL-3.0-or-later

#include "preedit_utils.h"

#include "otoha_session.h"

#include <algorithm>
#include <cstring>

namespace otoha {

std::string map_cn_punctuation(char ascii_ch, QuoteState* quotes) {
  return map_cn_punctuation_with_brace_mode(ascii_ch, quotes, OTOHA_BRACE_PUNCT_CORNER);
}

std::string map_cn_punctuation_with_brace_mode(char ascii_ch, QuoteState* quotes,
                                               uint8_t brace_mode) {
  OtohaQuoteState q{};
  if (quotes) {
    q.double_open = quotes->double_open;
    q.single_open = quotes->single_open;
  }
  char buf[16];
  const size_t n = otoha_map_cn_punctuation_ex(
      static_cast<uint8_t>(static_cast<unsigned char>(ascii_ch)), quotes ? &q : nullptr, brace_mode,
      buf, sizeof(buf));
  if (quotes) {
    quotes->double_open = q.double_open;
    quotes->single_open = q.single_open;
  }
  return n > 0 ? std::string(buf, n) : std::string{};
}

bool is_auto_commit_punct_key(char ascii_ch) {
  return otoha_is_auto_commit_punct_key(
      static_cast<uint8_t>(static_cast<unsigned char>(ascii_ch)));
}

void record_recent_ascii_tail(std::string* tail, const std::string& committed_ascii) {
  if (!tail) return;
  char buf[32];
  const size_t init_len = std::min<size_t>(tail->size(), sizeof(buf));
  if (init_len > 0) {
    std::memcpy(buf, tail->data() + (tail->size() - init_len), init_len);
  }
  const size_t out_len = otoha_record_recent_ascii_tail(
      buf, init_len, sizeof(buf), committed_ascii.data(), committed_ascii.size());
  tail->assign(buf, out_len);
}

bool is_protocol_colon_prefix(const std::string& recent_ascii_tail) {
  return otoha_is_protocol_colon_prefix(recent_ascii_tail.data(), recent_ascii_tail.size());
}

std::pair<std::string, size_t> compute_preedit_display_and_cursor(const std::string& tail,
                                                                  const std::string& display_tail,
                                                                  size_t rel_cursor) {
  const size_t cap = std::max(tail.size(), display_tail.size()) + 1;
  std::string out(cap, '\0');
  const OtohaPreeditCursorResult res = otoha_compute_preedit_display_and_cursor(
      tail.data(), tail.size(), display_tail.data(), display_tail.size(), rel_cursor, out.data(),
      cap);
  out.resize(res.display_len);
  return {std::move(out), res.mapped_cursor};
}

size_t clamp_utf8_boundary(const std::string& text, size_t byte_limit) {
  return otoha_clamp_utf8_boundary(text.data(), text.size(), byte_limit);
}

size_t utf8_prefix_to_utf16_len(const std::string& s, size_t byte_len) {
  return otoha_utf8_prefix_to_utf16_len(s.data(), s.size(), byte_len);
}

}  // namespace otoha
