// Otoha 跨前端共享协议常量、实时配置镜像与 UTF-8 辅助函数实现（核心规则委托 otoha-session）。
//
// 许可证：GPL-3.0-or-later

#include "client_core.h"

#include "otoha_session.h"

#include <algorithm>
#include <cctype>

namespace otoha {

bool is_readonly_notice_type(const std::string& type) {
  return otoha_is_readonly_notice_type(type.data(), type.size());
}

size_t utf8_count(const std::string& s) {
  return otoha_utf8_count(s.data(), s.size());
}

std::string utf8_first_char(const std::string& s) {
  if (s.empty()) return {};
  char buf[8];
  const size_t n = otoha_utf8_first_char(s.data(), s.size(), buf, sizeof(buf));
  return std::string(buf, n);
}

std::string utf8_last_char(const std::string& s) {
  if (s.empty()) return {};
  char buf[8];
  const size_t n = otoha_utf8_last_char(s.data(), s.size(), buf, sizeof(buf));
  return std::string(buf, n);
}

bool has_any_hanzi(const std::string& s) {
  return otoha_has_any_hanzi(s.data(), s.size());
}

bool is_otoha_neural_source(const std::string& src) {
  return otoha_is_neural_source(src.data(), src.size());
}

bool is_calc_char(int ch) {
  return otoha_is_calc_char(static_cast<int32_t>(ch));
}

bool is_eq_symbol_panel(const std::string& raw) {
  return otoha_is_eq_symbol_panel(raw.data(), raw.size());
}

bool is_hex_char(int ch) {
  return otoha_is_hex_char(static_cast<int32_t>(ch));
}

std::string normalize_cycle_key(const std::string& raw) {
  const char* res = otoha_normalize_cycle_key(raw.data(), raw.size());
  return res ? std::string(res) : std::string("tab");
}

std::string scheme_display_name(const std::string& id) {
  const char* name = otoha_scheme_display_name(id.data(), id.size());
  return name ? std::string(name) : id;
}

bool app_id_matches(const std::string& rule, const std::string& app) {
  return otoha_app_id_matches(rule.data(), rule.size(), app.data(), app.size());
}

namespace {

bool get_bool_or(const nlohmann::json& obj, const char* key, bool fallback) {
  auto it = obj.find(key);
  if (it != obj.end() && it->is_boolean()) return it->get<bool>();
  return fallback;
}

std::string trim_ascii(const std::string& s) {
  size_t l = 0;
  while (l < s.size() && std::isspace(static_cast<unsigned char>(s[l]))) ++l;
  size_t r = s.size();
  while (r > l && std::isspace(static_cast<unsigned char>(s[r - 1]))) --r;
  return s.substr(l, r - l);
}

}  // namespace

bool LiveConfig::is_app_excluded(const std::string& app) const {
  for (const auto& rule : excluded_apps) {
    if (app_id_matches(rule, app)) return true;
  }
  return false;
}

bool LiveConfig::is_stats_excluded(const std::string& app) const {
  if (is_app_excluded(app)) return true;
  for (const auto& rule : stats_excluded_apps) {
    if (app_id_matches(rule, app)) return true;
  }
  return false;
}

nlohmann::json build_trace_context_json(const OtohaContextTraceOut& tr,
                                        const std::string* host_right) {
  nlohmann::json j = {
      {"has_host_surrounding", tr.has_host_param},
      {"ring_history_before", std::string(tr.ring_history_before, tr.ring_history_before_len)},
      {"ring_draft_before", std::string(tr.ring_draft_before, tr.ring_draft_before_len)},
      {"ring_history_after", std::string(tr.ring_history_after, tr.ring_history_after_len)},
      {"ring_draft_after", std::string(tr.ring_draft_after, tr.ring_draft_after_len)},
      {"draft_state_before", otoha_draft_state_name(tr.draft_state_before)},
      {"draft_state_after", otoha_draft_state_name(tr.draft_state_after)},
      {"arbitration_rule", otoha_arbitration_rule_name(tr.arbitration_rule)},
      {"host_ever_echoed", tr.host_ever_echoed},
      {"bs_streak", tr.bs_streak},
      {"miss_streak", tr.miss_streak},
  };
  if (tr.has_host_param) {
    j["host_surrounding_left"] = std::string(tr.host_surrounding_raw, tr.host_surrounding_len);
  }
  if (host_right && !host_right->empty()) {
    j["host_surrounding_right"] = *host_right;
  }
  return j;
}

std::string LiveConfig::lookup_app_mode_override(const std::string& app) const {
  auto exact = app_mode_overrides.find(app);
  if (exact != app_mode_overrides.end()) return exact->second;
  for (const auto& kv : app_mode_overrides) {
    if (app_id_matches(kv.first, app)) return kv.second;
  }
  return {};
}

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
      c["sentence_cycle_hint_delay_ms"].is_number_integer()) {
    const int64_t v = c["sentence_cycle_hint_delay_ms"].get<int64_t>();
    cfg.sentence_cycle_hint_delay_ms = static_cast<int>(std::clamp<int64_t>(v, 0, 2000));
  }
  cfg.punct_auto_commit = get_bool_or(c, "punct_auto_commit", cfg.punct_auto_commit);
  if (c.contains("punct_auto_commit_keys") && c["punct_auto_commit_keys"].is_array()) {
    cfg.punct_auto_commit_keys.clear();
    for (const auto& k : c["punct_auto_commit_keys"]) {
      if (k.is_string()) cfg.punct_auto_commit_keys.insert(k.get<std::string>());
    }
  }
  cfg.smart_number_punct = get_bool_or(c, "smart_number_punct", cfg.smart_number_punct);
  if (c.contains("brace_punct_mode") && c["brace_punct_mode"].is_string()) {
    const std::string mode = c["brace_punct_mode"].get<std::string>();
    if (mode == "double_corner") {
      cfg.brace_punct_mode = OTOHA_BRACE_PUNCT_DOUBLE_CORNER;
    } else if (mode == "halfwidth") {
      cfg.brace_punct_mode = OTOHA_BRACE_PUNCT_HALFWIDTH;
    } else {
      cfg.brace_punct_mode = OTOHA_BRACE_PUNCT_CORNER;
    }
  }
  cfg.comma_period_paging = get_bool_or(c, "comma_period_paging", cfg.comma_period_paging);
  cfg.select_char_brackets = get_bool_or(c, "select_char_brackets", cfg.select_char_brackets);
  if (c.contains("candidate_nav_mode") && c["candidate_nav_mode"].is_string()) {
    cfg.candidate_nav_mode = c["candidate_nav_mode"].get<std::string>();
  }
  if (c.contains("candidate_page_size") && c["candidate_page_size"].is_number_integer()) {
    const int64_t v = c["candidate_page_size"].get<int64_t>();
    cfg.candidate_page_size = static_cast<int>(std::clamp<int64_t>(v, 3, 9));
  }
  cfg.inline_preedit = get_bool_or(c, "inline_preedit", cfg.inline_preedit);
  cfg.candidate_underline = get_bool_or(c, "candidate_underline", cfg.candidate_underline);
  if (c.contains("tools_enabled") && c["tools_enabled"].is_object()) {
    const auto& t = c["tools_enabled"];
    const bool calc = get_bool_or(t, "calculator", cfg.tools_calculator);
    const bool conv = get_bool_or(t, "converter", calc);
    const bool sym = get_bool_or(t, "symbols", calc);
    const bool dt = get_bool_or(t, "datetime", calc);
    const bool lun = get_bool_or(t, "lunar", calc);
    const bool rnd = get_bool_or(t, "random", calc);
    cfg.tools_calculator = calc || conv || sym || dt || lun || rnd;
    cfg.tools_unicode = get_bool_or(t, "unicode", cfg.tools_unicode);
  }
  cfg.stats_enabled = get_bool_or(c, "stats_enabled", cfg.stats_enabled);
  cfg.learning_enabled = get_bool_or(c, "learning_enabled", cfg.learning_enabled);
  cfg.context_disambiguation_enabled = get_bool_or(
      c, "context_disambiguation_enabled", cfg.context_disambiguation_enabled);
  cfg.privacy_mode = get_bool_or(c, "privacy_mode", cfg.privacy_mode);
  cfg.trace_capture_active =
      get_bool_or(c, "trace_capture_active", cfg.trace_capture_active) && !cfg.privacy_mode;
  cfg.auto_app_mode_enabled =
      get_bool_or(c, "auto_app_mode_enabled", cfg.auto_app_mode_enabled);
  if (c.contains("app_mode_overrides") && c["app_mode_overrides"].is_object()) {
    cfg.app_mode_overrides.clear();
    for (auto it = c["app_mode_overrides"].begin(); it != c["app_mode_overrides"].end(); ++it) {
      const std::string key = trim_ascii(it.key());
      if (!key.empty() && it.value().is_string()) {
        const std::string mode = it.value().get<std::string>();
        if (mode == "zh" || mode == "en") {
          cfg.app_mode_overrides[key] = mode;
        }
      }
    }
  }
  if (c.contains("excluded_apps") && c["excluded_apps"].is_array()) {
    cfg.excluded_apps.clear();
    for (const auto& a : c["excluded_apps"]) {
      if (a.is_string()) {
        const std::string trimmed = trim_ascii(a.get<std::string>());
        if (!trimmed.empty()) cfg.excluded_apps.insert(trimmed);
      }
    }
  }
  if (c.contains("stats_excluded_apps") && c["stats_excluded_apps"].is_array()) {
    cfg.stats_excluded_apps.clear();
    for (const auto& a : c["stats_excluded_apps"]) {
      if (a.is_string()) {
        const std::string trimmed = trim_ascii(a.get<std::string>());
        if (!trimmed.empty()) cfg.stats_excluded_apps.insert(trimmed);
      }
    }
  }
  if (config_version != nullptr && ver > 0) {
    *config_version = ver;
  }
}

}  // namespace otoha
