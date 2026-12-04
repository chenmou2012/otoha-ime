// Otoha 跨前端共享中文标点映射、预编辑光标映射与 UTF-8/UTF-16 边界工具实现。
//
// 许可证：GPL-3.0-or-later

#include "preedit_utils.h"

#include <algorithm>
#include <array>
#include <cctype>

namespace otoha {

std::string map_cn_punctuation(char ascii_ch, QuoteState* quotes) {
  switch (ascii_ch) {
    case ',':
      return "，";
    case '.':
      return "。";
    case '?':
      return "？";
    case '!':
      return "！";
    case ':':
      return "：";
    case ';':
      return "；";
    case '(':
      return "（";
    case ')':
      return "）";
    case '[':
      return "【";
    case ']':
      return "】";
    case '<':
      return "《";
    case '>':
      return "》";
    case '\\':
      return "、";
    case '^':
      return "……";
    case '_':
      return "——";
    case '$':
      return "￥";
    case '`':
      return "·";
    case '"': {
      const bool open = quotes ? !quotes->double_open : true;
      if (quotes) quotes->double_open = open;
      return open ? "“" : "”";
    }
    case '\'': {
      const bool open = quotes ? !quotes->single_open : true;
      if (quotes) quotes->single_open = open;
      return open ? "‘" : "’";
    }
    default:
      return {};
  }
}

bool is_auto_commit_punct_key(char ascii_ch) {
  switch (ascii_ch) {
    case ',':
    case '.':
    case ';':
    case ':':
    case '!':
    case '?':
    case '\\':
    case '^':
      return true;
    default:
      return false;
  }
}

void record_recent_ascii_tail(std::string* tail, const std::string& committed_ascii) {
  if (!tail) return;
  if (committed_ascii.empty()) {
    tail->clear();
    return;
  }
  for (unsigned char ch : committed_ascii) {
    if (ch >= 0x80) {
      tail->clear();
      return;
    }
    if (std::isalnum(ch) || ch == '_' || ch == '-') {
      tail->push_back(static_cast<char>(std::tolower(ch)));
    } else {
      tail->clear();
    }
  }
  if (tail->size() > 16) {
    tail->erase(0, tail->size() - 16);
  }
}

bool is_protocol_colon_prefix(const std::string& recent_ascii_tail) {
  if (recent_ascii_tail.empty()) return false;
  static constexpr std::array<const char*, 12> kSchemes = {
      "http", "https", "ftp", "ftps", "ssh", "file", "ws", "wss", "mailto", "magnet", "data",
      "localhost",
  };
  for (const char* scheme : kSchemes) {
    if (recent_ascii_tail == scheme) {
      return true;
    }
  }
  return false;
}

std::pair<std::string, size_t> compute_preedit_display_and_cursor(const std::string& tail,
                                                                  const std::string& display_tail,
                                                                  size_t rel_cursor) {
  const size_t clamped = std::min(rel_cursor, tail.size());
  if (display_tail.empty()) {
    return {tail, clamped};
  }
  if (clamped == tail.size()) {
    return {display_tail, display_tail.size()};
  }
  size_t i = 0;
  size_t j = 0;
  size_t mapped_cursor = 0;
  bool cursor_recorded = false;
  while (i < tail.size() || j < display_tail.size()) {
    if (!cursor_recorded && i == clamped) {
      mapped_cursor = j;
      cursor_recorded = true;
    }
    if (j < display_tail.size() && display_tail[j] == '\'' &&
        (i >= tail.size() || tail[i] != '\'')) {
      ++j;
      continue;
    }
    if (i >= tail.size() || j >= display_tail.size() || tail[i] != display_tail[j]) {
      return {tail, clamped};
    }
    ++i;
    ++j;
  }
  if (!cursor_recorded) {
    mapped_cursor = j;
  }
  return {display_tail, mapped_cursor};
}

size_t clamp_utf8_boundary(const std::string& text, size_t byte_limit) {
  size_t clamped = std::min(byte_limit, text.size());
  while (clamped > 0 && clamped < text.size() &&
         (static_cast<unsigned char>(text[clamped]) & 0xC0) == 0x80) {
    --clamped;
  }
  return clamped;
}

size_t utf8_prefix_to_utf16_len(const std::string& s, size_t byte_len) {
  const size_t limit = clamp_utf8_boundary(s, byte_len);
  size_t i = 0;
  size_t u16 = 0;
  while (i < limit) {
    const unsigned char c = static_cast<unsigned char>(s[i]);
    if (c < 0x80) {
      i += 1;
      u16 += 1;
    } else if ((c & 0xE0) == 0xC0) {
      i += 2;
      u16 += 1;
    } else if ((c & 0xF0) == 0xE0) {
      i += 3;
      u16 += 1;
    } else if ((c & 0xF8) == 0xF0) {
      i += 4;
      u16 += 2;
    } else {
      i += 1;
      u16 += 1;
    }
  }
  return u16;
}

}  // namespace otoha
