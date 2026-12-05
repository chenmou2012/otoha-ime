// otoha_common 共享标点映射、预编辑光标定位与 UTF-8/UTF-16 边界单元测试。
//
// 许可证：GPL-3.0-or-later

#include "client_core.h"
#include "ipc_client.h"
#include "otoha_session.h"
#include "preedit_utils.h"

#include <cassert>
#include <iostream>
#include <string>

int main() {
  // 1. 中文标点映射与成对引号开闭状态翻转
  otoha::QuoteState q;
  assert(otoha::map_cn_punctuation(',', &q) == "，");
  assert(otoha::map_cn_punctuation('.', &q) == "。");
  assert(otoha::map_cn_punctuation('^', &q) == "……");
  assert(otoha::map_cn_punctuation('"', &q) == "“");
  assert(otoha::map_cn_punctuation('"', &q) == "”");
  assert(otoha::map_cn_punctuation('\'', &q) == "‘");
  assert(otoha::map_cn_punctuation('\'', &q) == "’");
  assert(otoha::map_cn_punctuation('"', &q) == "“");
  q.reset();
  assert(otoha::map_cn_punctuation('"', &q) == "“");
  assert(otoha::map_cn_punctuation('a', &q).empty());
  assert(otoha::map_cn_punctuation('{', &q) == "「");
  assert(otoha::map_cn_punctuation('}', &q) == "」");
  assert(otoha::map_cn_punctuation_with_brace_mode('{', &q, OTOHA_BRACE_PUNCT_DOUBLE_CORNER) ==
         "『");
  assert(otoha::map_cn_punctuation_with_brace_mode('}', &q, OTOHA_BRACE_PUNCT_DOUBLE_CORNER) ==
         "』");
  assert(
      otoha::map_cn_punctuation_with_brace_mode('{', &q, OTOHA_BRACE_PUNCT_HALFWIDTH).empty());
  assert(otoha::is_calc_char('>') && otoha::is_calc_char(':') && otoha::is_calc_char('a') &&
         otoha::is_calc_char('A') && otoha::is_calc_char(','));
  assert(otoha::is_eq_symbol_panel("=fh") && otoha::is_eq_symbol_panel("=SX") &&
         otoha::is_eq_symbol_panel("=help") && !otoha::is_eq_symbol_panel("=100km>mi"));

  // 1.5 协议前缀半角冒号识别
  {
    std::string tail;
    otoha::record_recent_ascii_tail(&tail, "https");
    assert(otoha::is_protocol_colon_prefix(tail));
    otoha::record_recent_ascii_tail(&tail, "你好");
    assert(!otoha::is_protocol_colon_prefix(tail));
    otoha::record_recent_ascii_tail(&tail, "LocalHost");
    assert(otoha::is_protocol_colon_prefix(tail));
    otoha::record_recent_ascii_tail(&tail, "myhttp");
    assert(!otoha::is_protocol_colon_prefix(tail));
  }

  // 2. 顶屏标点集合校验
  for (char ch : {',', '.', ';', ':', '!', '?', '\\', '^'}) {
    assert(otoha::is_auto_commit_punct_key(ch));
  }
  for (char ch : {'a', '0', '(', '"', '_', '$'}) {
    assert(!otoha::is_auto_commit_punct_key(ch));
  }

  // 3. 预编辑展示与光标映射：末尾光标、全拼分节撇号中部光标、双拼非等长展开回退
  {
    const auto [text, cur] = otoha::compute_preedit_display_and_cursor("jintian", "jin'tian", 7);
    assert(text == "jin'tian" && cur == 8);
  }
  {
    const auto [text, cur] = otoha::compute_preedit_display_and_cursor("jintian", "jin'tian", 3);
    assert(text == "jin'tian" && cur == 3);
  }
  {
    const auto [text, cur] = otoha::compute_preedit_display_and_cursor("jintian", "jin'tian", 4);
    assert(text == "jin'tian" && cur == 5);
  }
  {
    // 双拼编码 `jbtm` 展开为 `jin'tian`，光标位于中部时回退原始编码以保证所见即所得编辑
    const auto [text, cur] = otoha::compute_preedit_display_and_cursor("jbtm", "jin'tian", 2);
    assert(text == "jbtm" && cur == 2);
  }

  // 4. UTF-8 字符边界回退与 UTF-16 码元换算（含 BMP 汉字与 4 字节 Emoji 代理对）
  {
    const std::string zh = "今天";  // 6 字节，2 个 UTF-16 码元
    assert(otoha::clamp_utf8_boundary(zh, 0) == 0);
    assert(otoha::clamp_utf8_boundary(zh, 2) == 0);
    assert(otoha::clamp_utf8_boundary(zh, 3) == 3);
    assert(otoha::clamp_utf8_boundary(zh, 5) == 3);
    assert(otoha::clamp_utf8_boundary(zh, 6) == 6);
    assert(otoha::utf8_prefix_to_utf16_len(zh, 6) == 2);

    const std::string mixed = "A中😀";  // 1 + 3 + 4 = 8 字节，UTF-16 为 1 + 1 + 2 = 4 码元
    assert(otoha::utf8_prefix_to_utf16_len(mixed, mixed.size()) == 4);
    assert(otoha::utf8_prefix_to_utf16_len(mixed, 4) == 2);
    // 落在多字节字符中间时向下回退到完整边界，不虚增码元计数
    assert(otoha::utf8_prefix_to_utf16_len(mixed, 2) == 1);
    assert(otoha::utf8_prefix_to_utf16_len(mixed, 5) == 2);
  }

  // 5. 跨平台应用标识归一化匹配与零化擦除
  {
    assert(otoha::app_id_matches("alacritty", "Alacritty.exe"));
    assert(otoha::app_id_matches("WindowsTerminal.exe", "windowsterminal"));
    assert(otoha::app_id_matches("Terminal", "com.apple.Terminal"));
    assert(!otoha::app_id_matches("code", "xcode"));
    otoha::LiveConfig cfg;
    cfg.excluded_apps.insert("KeePassXC");
    cfg.app_mode_overrides["Terminal"] = "en";
    assert(cfg.is_app_excluded("keepassxc.exe"));
    assert(cfg.is_app_excluded("org.keepassxc.KeePassXC"));
    assert(cfg.lookup_app_mode_override("com.apple.Terminal") == "en");

    std::string secret = "yin yu secret payload";
    otoha::zeroize_string(secret);
    assert(secret.empty());
  }

  // 6. 跨平台共享前文总结构体 C99 ABI：双段拼接、休眠时钟、双源仲裁与清空擦除
  {
    OtohaContextStore* store = otoha_ctx_store_new();
    assert(store != nullptr);
    const std::string app = "org.kde.kate";
    const uint64_t ic = 1001;
    char buf[512];

    const std::string s1 = "在化学实验室做";
    otoha_ctx_store_on_commit(store, app.data(), app.size(), ic, s1.data(), s1.size(), true, true,
                              1000);
    otoha_ctx_store_on_enter(store, app.data(), app.size(), ic, 2000);
    const std::string s2 = "准备开始";
    otoha_ctx_store_on_commit(store, app.data(), app.size(), ic, s2.data(), s2.size(), true, true,
                              3000);

    size_t n = otoha_ctx_store_begin_sentence(store, app.data(), app.size(), ic, false, nullptr, 0,
                                              4000, buf, sizeof(buf));
    assert(std::string(buf, n) == "在化学实验室做\n准备开始");

    // 句内复用冻结快照
    char frozen[512];
    size_t fn = otoha_ctx_store_get_frozen(store, app.data(), app.size(), ic, frozen, sizeof(frozen));
    assert(std::string(frozen, fn) == "在化学实验室做\n准备开始");

    // 焦点切出保留文本并降级为 Loose，切入可返回预热文本
    otoha_ctx_store_focus_out(store, app.data(), app.size(), ic, 5000);
    size_t wn = otoha_ctx_store_focus_in(store, app.data(), app.size(), ic, 6000, buf, sizeof(buf));
    assert(std::string(buf, wn) == "在化学实验室做\n准备开始");

    // 裸退格弹出末尾单字，清空总开关擦除全部槽位
    otoha_ctx_store_on_bare_backspace(store, app.data(), app.size(), ic, 7000);
    n = otoha_ctx_store_begin_sentence(store, app.data(), app.size(), ic, false, nullptr, 0, 8000,
                                       buf, sizeof(buf));
    assert(std::string(buf, n) == "在化学实验室做\n准备开");

    otoha_ctx_store_clear_all(store);
    n = otoha_ctx_store_begin_sentence(store, app.data(), app.size(), ic, false, nullptr, 0, 9000,
                                       buf, sizeof(buf));
    assert(n == 0);
    otoha_ctx_store_free(store);
  }

  std::cout << "test_common_utils passed\n";
  return 0;
}
