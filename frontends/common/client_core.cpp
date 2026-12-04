// Otoha 跨前端共享协议常量、实时配置镜像与 UTF-8 辅助函数实现。
//
// 许可证：GPL-3.0-or-later

#include "client_core.h"

#include <algorithm>
#include <cctype>

namespace otoha {

bool is_readonly_notice_type(const std::string& type) {
  return type == kOfflineType || type == kNoModelType;
}

size_t utf8_count(const std::string& s) {
  size_t n = 0;
  for (unsigned char c : s) {
    if ((c & 0xC0) != 0x80) ++n;
  }
  return n;
}

std::string utf8_first_char(const std::string& s) {
  if (s.empty()) return {};
  size_t i = 1;
  while (i < s.size() && (static_cast<unsigned char>(s[i]) & 0xC0) == 0x80) ++i;
  return s.substr(0, i);
}

std::string utf8_last_char(const std::string& s) {
  if (s.empty()) return {};
  size_t i = s.size() - 1;
  while (i > 0 && (static_cast<unsigned char>(s[i]) & 0xC0) == 0x80) --i;
  return s.substr(i);
}

bool has_any_hanzi(const std::string& s) {
  size_t i = 0;
  while (i < s.size()) {
    const unsigned char b0 = static_cast<unsigned char>(s[i]);
    uint32_t cp = 0;
    size_t len = 1;
    if (b0 < 0x80) {
      cp = b0;
      len = 1;
    } else if ((b0 & 0xE0) == 0xC0 && i + 1 < s.size()) {
      cp = ((b0 & 0x1F) << 6) | (static_cast<unsigned char>(s[i + 1]) & 0x3F);
      len = 2;
    } else if ((b0 & 0xF0) == 0xE0 && i + 2 < s.size()) {
      cp = ((b0 & 0x0F) << 12) | ((static_cast<unsigned char>(s[i + 1]) & 0x3F) << 6) |
           (static_cast<unsigned char>(s[i + 2]) & 0x3F);
      len = 3;
    } else if ((b0 & 0xF8) == 0xF0 && i + 3 < s.size()) {
      cp = ((b0 & 0x07) << 18) | ((static_cast<unsigned char>(s[i + 1]) & 0x3F) << 12) |
           ((static_cast<unsigned char>(s[i + 2]) & 0x3F) << 6) |
           (static_cast<unsigned char>(s[i + 3]) & 0x3F);
      len = 4;
    }
    if ((cp >= 0x4E00 && cp <= 0x9FFF) || (cp >= 0x3400 && cp <= 0x4DBF) ||
        (cp >= 0x20000 && cp <= 0x2A6DF) || cp == 0x3007) {
      return true;
    }
    i += len;
  }
  return false;
}

bool is_otoha_neural_source(const std::string& src) {
  return src == "otoha" || src == "otoha_partial" || src == "otoha_alt" || src == "otoha_word";
}

bool is_calc_char(int ch) {
  return (ch >= '0' && ch <= '9') || ch == '+' || ch == '-' || ch == '*' || ch == '/' ||
         ch == '^' || ch == '(' || ch == ')' || ch == '%' || ch == '.';
}

bool is_hex_char(int ch) {
  return (ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f') || (ch >= 'A' && ch <= 'F');
}

std::string normalize_cycle_key(const std::string& raw) {
  std::string out;
  for (char ch : raw) {
    if (!std::isspace(static_cast<unsigned char>(ch))) {
      out.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(ch))));
    }
  }
  if (out == "tab" || out == "grave" || out == "off") return out;
  return "tab";
}

std::string scheme_display_name(const std::string& id) {
  if (id == "full_pinyin") return "全拼";
  if (id == "flypy") return "小鹤双拼";
  if (id == "zrm") return "自然码双拼";
  if (id == "mspy") return "微软双拼";
  if (id == "sogou") return "搜狗双拼";
  if (id == "abc") return "智能 ABC";
  if (id == "ziguang") return "紫光双拼";
  if (id == "jiajia") return "拼音加加";
  if (id == "custom") return "自定义双拼";
  return id;
}

namespace {

bool get_bool_or(const nlohmann::json& obj, const char* key, bool fallback) {
  auto it = obj.find(key);
  if (it != obj.end() && it->is_boolean()) return it->get<bool>();
  return fallback;
}

}  // namespace

void apply_config_json(LiveConfig& cfg, uint64_t* config_version, const nlohmann::json& c,
                       uint64_t ver) {
  if (!c.is_object()) return;
  cfg.enabled = get_bool_or(c, "enabled", cfg.enabled);
  if (c.contains("input_scheme") && c["input_scheme"].is_string()) {
    cfg.input_scheme = c["input_scheme"].get<std::string>();
  }
  cfg.scheme_uses_semicolon =
      get_bool_or(c, "scheme_uses_semicolon", cfg.scheme_uses_semicolon);
  if (c.contains("sentence_cycle_key") && c["sentence_cycle_key"].is_string()) {
    cfg.sentence_cycle_key = normalize_cycle_key(c["sentence_cycle_key"].get<std::string>());
  }
  if (c.contains("sentence_cycle_hint_delay_ms") &&
      c["sentence_cycle_hint_delay_ms"].is_number()) {
    cfg.sentence_cycle_hint_delay_ms =
        std::clamp(c["sentence_cycle_hint_delay_ms"].get<int>(), 0, 2000);
  }
  cfg.punct_auto_commit = get_bool_or(c, "punct_auto_commit", cfg.punct_auto_commit);
  if (c.contains("punct_auto_commit_keys") && c["punct_auto_commit_keys"].is_array()) {
    cfg.punct_auto_commit_keys.clear();
    for (const auto& k : c["punct_auto_commit_keys"]) {
      if (k.is_string()) cfg.punct_auto_commit_keys.insert(k.get<std::string>());
    }
  }
  cfg.smart_number_punct = get_bool_or(c, "smart_number_punct", cfg.smart_number_punct);
  cfg.comma_period_paging = get_bool_or(c, "comma_period_paging", cfg.comma_period_paging);
  cfg.select_char_brackets = get_bool_or(c, "select_char_brackets", cfg.select_char_brackets);
  if (c.contains("candidate_nav_mode") && c["candidate_nav_mode"].is_string()) {
    cfg.candidate_nav_mode = c["candidate_nav_mode"].get<std::string>();
  }
  if (c.contains("candidate_page_size") && c["candidate_page_size"].is_number()) {
    cfg.candidate_page_size = std::clamp(c["candidate_page_size"].get<int>(), 3, 9);
  }
  cfg.inline_preedit = get_bool_or(c, "inline_preedit", cfg.inline_preedit);
  cfg.candidate_underline = get_bool_or(c, "candidate_underline", cfg.candidate_underline);
  if (c.contains("tools_enabled") && c["tools_enabled"].is_object()) {
    const auto& t = c["tools_enabled"];
    cfg.tools_calculator = get_bool_or(t, "calculator", cfg.tools_calculator);
    cfg.tools_unicode = get_bool_or(t, "unicode", cfg.tools_unicode);
  }
  cfg.stats_enabled = get_bool_or(c, "stats_enabled", cfg.stats_enabled);
  cfg.learning_enabled = get_bool_or(c, "learning_enabled", cfg.learning_enabled);
  cfg.privacy_mode = get_bool_or(c, "privacy_mode", cfg.privacy_mode);
  cfg.auto_app_mode_enabled =
      get_bool_or(c, "auto_app_mode_enabled", cfg.auto_app_mode_enabled);
  if (c.contains("app_mode_overrides") && c["app_mode_overrides"].is_object()) {
    cfg.app_mode_overrides.clear();
    for (auto it = c["app_mode_overrides"].begin(); it != c["app_mode_overrides"].end(); ++it) {
      if (it.value().is_string()) {
        const std::string mode = it.value().get<std::string>();
        if (mode == "zh" || mode == "en") {
          cfg.app_mode_overrides[it.key()] = mode;
        }
      }
    }
  }
  if (c.contains("excluded_apps") && c["excluded_apps"].is_array()) {
    cfg.excluded_apps.clear();
    for (const auto& a : c["excluded_apps"]) {
      if (a.is_string()) cfg.excluded_apps.insert(a.get<std::string>());
    }
  }
  if (c.contains("stats_excluded_apps") && c["stats_excluded_apps"].is_array()) {
    cfg.stats_excluded_apps.clear();
    for (const auto& a : c["stats_excluded_apps"]) {
      if (a.is_string()) cfg.stats_excluded_apps.insert(a.get<std::string>());
    }
  }
  if (config_version != nullptr && ver > 0) {
    *config_version = ver;
  }
}

}  // namespace otoha
