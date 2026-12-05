// Otoha 跨前端共享中文标点映射、预编辑光标映射与 UTF-8/UTF-16 边界工具。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include <cstddef>
#include <cstdint>
#include <string>
#include <utility>

namespace otoha {

/// 中英文配对引号（双引号 / 单引号）开闭状态。
struct QuoteState {
  bool double_open = false;
  bool single_open = false;

  /// 切焦点或重置会话时复位为开引号，防止跨窗口或手动删改半边引号后后续一直打反。
  void reset() {
    double_open = false;
    single_open = false;
  }
};

/// 将 ASCII 标点字符映射为对应中文全角标点；引号按 `quotes` 状态交替输出开/闭引号。
std::string map_cn_punctuation(char ascii_ch, QuoteState* quotes);

/// 将 ASCII 标点字符映射为中文标点，并按 `brace_mode` 控制 `{`/`}` 映射为 `「」` / `『』` 或保持半角。
std::string map_cn_punctuation_with_brace_mode(char ascii_ch, QuoteState* quotes,
                                               uint8_t brace_mode);

/// 判断 ASCII 标点键是否属于可配置的一键顶屏标点集合（`, . ; : ! ? \ ^`）。
bool is_auto_commit_punct_key(char ascii_ch);

/// 记录刚上屏或透传的极短 ASCII 尾部（最多保留 16 字节，仅用于识别 `http:` / `https:` / `localhost:` 等协议冒号前缀）。
void record_recent_ascii_tail(std::string* tail, const std::string& committed_ascii);

/// 判断 `recent_ascii_tail` 是否以常见 URL/主机协议前缀结尾（命中时后续 `:` 保持半角冒号而非全角 `：`）。
bool is_protocol_colon_prefix(const std::string& recent_ascii_tail);

/// 计算预编辑尾段的展示文本与视觉光标字节偏移。
///
/// - 光标位于编码末尾时，原样保留后端格式化后的预编辑（全拼分节撇号或双拼展开全拼）；
/// - 光标位于编码中部时，若展示文本与原始编码除插入的 `'` 外逐字符一致（全拼场景），
///   则精确映射光标到带撇号的对应位置；若为双拼展开文本等非等长展示，则临时展示原始编码串，
///   确保左右移光标、插入与删除时所见即所得。
std::pair<std::string, size_t> compute_preedit_display_and_cursor(const std::string& tail,
                                                                  const std::string& display_tail,
                                                                  size_t rel_cursor);

/// 将字节偏移向下对齐至合法 UTF-8 字符起始边界，避免截断多字节字符。
size_t clamp_utf8_boundary(const std::string& text, size_t byte_limit);

/// 将 UTF-8 字符串前 `byte_len` 字节转换为 UTF-16 码元个数（供 Windows DirectWrite 下划线定位）。
size_t utf8_prefix_to_utf16_len(const std::string& s, size_t byte_len);

}  // namespace otoha
