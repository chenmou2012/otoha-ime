// Otoha Windows 小狼毫（Weasel）动态切段器、同步翻译器与静态候选列表。
//
// 许可证：GPL-3.0-or-later

#include "weasel_runtime.h"

#include <rime/segmentation.h>
#include <rime/segmentor.h>
#include <rime/translation.h>
#include <rime/translator.h>

#include <algorithm>
#include <cstring>
#include <vector>

namespace otoha::weasel {
namespace {

/// 静态候选列表翻译器：直接封装 Rust 后端返回的已排序候选集合。
class VecTranslation : public rime::Translation {
 public:
  explicit VecTranslation(std::vector<rime::an<rime::Candidate>> cands)
      : cands_(std::move(cands)) {
    set_exhausted(cands_.empty());
  }

  bool Next() override {
    if (idx_ + 1 < cands_.size()) {
      ++idx_;
      return true;
    }
    set_exhausted(true);
    return false;
  }

  rime::an<rime::Candidate> Peek() override {
    return (idx_ < cands_.size()) ? cands_[idx_] : nullptr;
  }

 private:
  std::vector<rime::an<rime::Candidate>> cands_;
  size_t idx_ = 0;
};

/// 动态字母表切段器：按活跃方案自动兼容全拼、双拼分号、隔音符、计算器与 Unicode 前缀。
class OtohaSegmentor : public rime::Segmentor {
 public:
  explicit OtohaSegmentor(const rime::Ticket& t) : rime::Segmentor(t) {}

  bool Proceed(rime::Segmentation* segmentation) override {
    if (!segmentation || !engine_ || !is_otoha_schema(engine_->schema())) return true;
    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    const std::string& input = segmentation->input();
    const size_t j = segmentation->GetCurrentStartPosition();
    if (j >= input.size()) return true;

    size_t k = j;
    if (j == 0 && input[0] == '=' && g_rt.cfg.tools_calculator) {
      k = 1;
      while (k < input.size() && otoha::is_calc_char(static_cast<unsigned char>(input[k]))) ++k;
    } else if (j == 0 && input.size() >= 2 && (input[0] == 'u' || input[0] == 'U') &&
               input[1] == '+' && g_rt.cfg.tools_unicode) {
      k = 2;
      while (k < input.size() && otoha::is_hex_char(static_cast<unsigned char>(input[k]))) ++k;
    } else {
      for (; k < input.size(); ++k) {
        const char ch = input[k];
        const bool is_alpha = (ch >= 'a' && ch <= 'z');
        const bool is_delim = (k > j && ch == '\'');
        const bool is_semi = (k > j && ch == ';' && g_rt.cfg.scheme_uses_semicolon);
        if (!is_alpha && !is_delim && !is_semi) break;
      }
    }

    if (k > j) {
      rime::Segment seg(j, k);
      seg.tags.insert("otoha_abc");
      seg.tags.insert("abc");
      segmentation->AddSegment(seg);
    }
    return true;
  }
};

/// 极薄同步翻译器：将原始编码段直送 otoha-runtime `compose`；离线时显式返回只读离线提示。
class OtohaTranslator : public rime::Translator {
 public:
  explicit OtohaTranslator(const rime::Ticket& t) : rime::Translator(t) {}

  rime::an<rime::Translation> Query(const std::string& input,
                                    const rime::Segment& segment) override {
    if (!engine_ || !engine_->context() || !is_otoha_schema(engine_->schema())) return nullptr;
    if (!segment.HasTag("otoha_abc") || input.empty()) return nullptr;

    std::lock_guard<std::recursive_mutex> lk(g_rt.mu);
    auto* ctx = engine_->context();
    auto& st = get_context_state(ctx, engine_);
    for (auto& it : st.last_items) otoha::zeroize_string(it.text);
    st.last_items.clear();
    st.last_underline_count = 0;
    otoha::zeroize_string(st.last_display_preedit);
    st.last_display_seg_start = 0;
    otoha::zeroize_string(st.last_display_raw);

    const std::string& full_raw = ctx->input();
    const std::string app = ctx->get_property("client_app");
    const bool prop_sensitive = ctx->get_property("otoha_sensitive") == "1";
    const bool is_sensitive = st.sensitive || prop_sensitive;
    if (is_sensitive) {
      g_rt.sync_privacy(st, true, false);
      if (g_rt.ctx_store) {
        otoha_ctx_store_clear_session(g_rt.ctx_store, app.data(), app.size(), st.wire_id);
      }
      st.clear_all();
      return nullptr;
    }

    if (!g_rt.ensure_synced(false)) {
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }

    const bool is_excluded = g_rt.cfg.is_app_excluded(app);
    g_rt.sync_privacy(st, false, is_excluded);
    if (is_excluded) {
      if (g_rt.ctx_store) {
        otoha_ctx_store_clear_session(g_rt.ctx_store, app.data(), app.size(), st.wire_id);
      }
      st.clear_all();
      return nullptr;
    }

    std::string confirmed;
    for (const auto& s : ctx->composition()) {
      if (s.end <= segment.start) {
        if (auto c = s.GetSelectedCandidate()) confirmed += c->text();
      }
    }

    const bool is_cycle_refresh = st.cycle_refresh_pending;
    st.cycle_refresh_pending = false;
    size_t req_cycle_idx = 0;
    bool req_allow_hint = (g_rt.cfg.sentence_cycle_hint_delay_ms == 0);
    if (is_cycle_refresh && st.matches_cycle(full_raw, segment.start, confirmed)) {
      req_cycle_idx = st.cycle_index;
      req_allow_hint = st.hint_revealed || req_allow_hint;
    } else {
      st.cycle_index = 0;
      st.hint_revealed = false;
    }

    const uint64_t req_id = g_rt.next_request++;
    J msg = {{"type", "compose"},
             {"version", 1},
             {"session", st.wire_id},
             {"request", req_id},
             {"raw", input},
             {"seg_start", segment.start},
             {"confirmed", confirmed},
             {"full_raw", full_raw},
             {"cycle_index", req_cycle_idx},
             {"allow_hint", req_allow_hint},
             {"client_config_version", g_rt.config_version}};
    if (!app.empty()) msg["app"] = app;
    if (g_rt.is_context_allowed(app, is_sensitive)) {
      if (auto* store = g_rt.ensure_ctx_store()) {
        char ctx_buf[512];
        size_t ctx_len = 0;
        const bool want_trace = g_rt.cfg.trace_capture_active && !g_rt.cfg.privacy_mode &&
                                !is_sensitive && !g_rt.cfg.is_stats_excluded(app);
        if (!st.ctx_frozen && segment.start == 0) {
          // 优先读取宿主可选传入的 TSF 光标前正文属性；未传入时走纯键盘双段池与仲裁
          std::string host_prop = ctx->get_property("otoha_surrounding_left");
          const bool has_host = !host_prop.empty() ||
                                ctx->get_property("otoha_surrounding_valid") == "1";
          if (want_trace) {
            ctx_len = otoha_ctx_store_begin_sentence_traced(
                store, app.data(), app.size(), st.wire_id, has_host,
                has_host ? host_prop.data() : nullptr, has_host ? host_prop.size() : 0, 0, ctx_buf,
                sizeof(ctx_buf));
            OtohaContextTraceOut tr{};
            if (otoha_ctx_store_read_last_trace(store, &tr)) {
              std::string host_right = ctx->get_property("otoha_surrounding_right");
              msg["trace_context"] = otoha::build_trace_context_json(tr, &host_right);
              otoha::zeroize_string(host_right);
            }
            std::memset(&tr, 0, sizeof(tr));
          } else {
            ctx_len = otoha_ctx_store_begin_sentence(
                store, app.data(), app.size(), st.wire_id, has_host,
                has_host ? host_prop.data() : nullptr, has_host ? host_prop.size() : 0, 0, ctx_buf,
                sizeof(ctx_buf));
          }
          otoha::zeroize_string(host_prop);
          st.ctx_frozen = true;
        } else {
          ctx_len = otoha_ctx_store_get_frozen(store, app.data(), app.size(), st.wire_id, ctx_buf,
                                               sizeof(ctx_buf));
        }
        if (ctx_len > 0) {
          msg["context_before_cursor"] = std::string(ctx_buf, ctx_len);
          std::fill_n(ctx_buf, ctx_len, '\0');
        }
      }
    }

    std::string payload = msg.dump();
    std::string reply_line;
    const int timeout_ms = otoha::IpcClient::sync_timeout_ms_for_syllables(
        std::max<size_t>(2, input.size() / 2));
    const otoha::IpcStatus ipc_st = g_rt.ipc.roundtrip_ex(payload, &reply_line, timeout_ms);
    otoha::zeroize_string(payload);
    if (ipc_st == otoha::IpcStatus::TimedOut) {
      otoha::zeroize_string(reply_line);
      g_rt.on_disconnect();
      st.reset_cycle();
      return build_notice_translation(segment, input, otoha::kBusyType, otoha::kBusyLabel,
                                      otoha::kBusyComment);
    }
    if (ipc_st != otoha::IpcStatus::Ok) {
      otoha::zeroize_string(reply_line);
      g_rt.on_disconnect();
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }

    try {
      J res = J::parse(reply_line);
      otoha::zeroize_string(reply_line);
      if (res.value("version", 0) != 1 || res.value("request", uint64_t(0)) != req_id) {
        g_rt.ipc.disconnect(otoha_ipc_disconnect_cooldown_us());
        g_rt.on_disconnect();
        st.reset_cycle();
        return build_offline_translation(segment, input);
      }
      if (res.contains("config") && res["config"].is_object()) {
        g_rt.apply_config_json(res["config"], res.value("config_version", uint64_t(0)));
      } else if (res.contains("config_version") && res["config_version"].is_number_unsigned()) {
        g_rt.config_version = res["config_version"].get<uint64_t>();
      }
      if (res.contains("error") && !res["error"].is_null()) {
        const std::string err = res["error"].get<std::string>();
        if (err == "private") {
          st.clear_all();
          return nullptr;
        }
        if (err == "no_model") {
          st.reset_cycle();
          return build_notice_translation(segment, input, otoha::kNoModelType, otoha::kNoModelLabel,
                                          otoha::kNoModelComment);
        }
        if (err == "lexicon_unavailable") {
          return build_offline_translation(segment, input);
        }
        st.reset_cycle();
        return nullptr;
      }

      const size_t scount = res.value("sentence_count", size_t(0));
      const bool hint_ok = res.value("hint_eligible", false);
      const int hint_delay = std::clamp(
          res.value("hint_delay_ms", g_rt.cfg.sentence_cycle_hint_delay_ms), 0, 2000);
      if (scount >= 2) {
        st.cycle_raw = full_raw;
        st.cycle_confirmed = confirmed;
        st.cycle_seg_start = segment.start;
        st.cycle_sentence_count = scount;
        st.hint_eligible = hint_ok;
        st.hint_delay_ms = hint_delay;
        if (!is_cycle_refresh) {
          st.hint_revealed = hint_ok && (hint_delay == 0);
          ++st.hint_generation;
          st.hint_armed_at_us = static_cast<int64_t>(otoha::monotonic_us());
        }
        if (st.hint_revealed) st.saw_hint_shown = true;
      } else {
        st.reset_cycle();
      }

      const std::string display_preedit =
          (res.contains("display_preedit") && res["display_preedit"].is_string() &&
           !res["display_preedit"].get_ref<const std::string&>().empty())
              ? res["display_preedit"].get<std::string>()
              : input;
      st.last_display_preedit = display_preedit;
      st.last_display_seg_start = segment.start;
      st.last_display_raw = input;

      if (res.contains("prev_syllable_cut") && res["prev_syllable_cut"].is_number_unsigned()) {
        st.last_prev_syllable_cut = res["prev_syllable_cut"].get<size_t>();
        st.has_prev_syllable_cut = true;
        st.last_cut_seg_start = segment.start;
        st.last_cut_raw = full_raw;
      } else {
        st.last_prev_syllable_cut = 0;
        st.has_prev_syllable_cut = false;
        st.last_cut_seg_start = 0;
        otoha::zeroize_string(st.last_cut_raw);
      }

      // 悬浮窗编码行统一使用 display_preedit（全拼切分原串、双拼展示全拼展开），清空分段 prompt。
      for (auto& seg_mut : ctx->composition()) {
        if (seg_mut.start == segment.start && seg_mut.end == segment.end) {
          seg_mut.prompt.clear();
        }
      }

      std::vector<rime::an<rime::Candidate>> cands;
      if (res.contains("candidates") && res["candidates"].is_array()) {
        const auto& arr = res["candidates"];
        cands.reserve(arr.size());
        st.last_items.reserve(arr.size());
        double quality = 1e6;
        for (const auto& item : arr) {
          std::string text = item.value("text", "");
          if (text.empty()) continue;
          std::string comment = item.value("comment", "");
          std::string source = item.value("source", "otoha_lex");
          std::string cand_preedit = item.value("preedit", input);
          std::string canonical_text;
          if (item.contains("canonical_text") && item["canonical_text"].is_string()) {
            canonical_text = item["canonical_text"].get<std::string>();
          }
          std::string learned_pinyin_key;
          if (item.contains("learned_pinyin_key") && item["learned_pinyin_key"].is_string()) {
            learned_pinyin_key = item["learned_pinyin_key"].get<std::string>();
          }
          std::string learned_word;
          if (item.contains("learned_word") && item["learned_word"].is_string()) {
            learned_word = item["learned_word"].get<std::string>();
          }
          const size_t c_start = item.value("start", segment.start);
          const size_t c_end = item.value("end", segment.end);
          const size_t ul_bytes = item.value("underline_bytes", size_t(0));
          // 部分前缀候选仅写入其自身覆盖段拼音，避免 librime 在其后重复拼接未覆盖原始编码。
          const std::string own_preedit = (c_end >= segment.end) ? display_preedit : cand_preedit;
          auto cand = rime::New<OtohaCandidate>(
              source, c_start, c_end, text, comment, std::move(cand_preedit),
              std::move(canonical_text), std::move(learned_pinyin_key), std::move(learned_word),
              ul_bytes);
          cand->set_preedit(own_preedit);
          cand->set_quality(quality);
          quality -= 1.0;
          cands.push_back(std::move(cand));
          st.last_items.push_back({std::move(text), c_start, c_end, ul_bytes});
          if (ul_bytes > 0) ++st.last_underline_count;
        }
      }
      if (cands.empty()) return nullptr;
      return rime::New<VecTranslation>(std::move(cands));
    } catch (...) {
      otoha::zeroize_string(reply_line);
      st.reset_cycle();
      return build_offline_translation(segment, input);
    }
  }

 private:
  static rime::an<rime::Translation> build_notice_translation(const rime::Segment& segment,
                                                              const std::string& input,
                                                              const char* type,
                                                              const char* label,
                                                              const char* comment) {
    auto cand = rime::New<rime::SimpleCandidate>(type, segment.start, segment.end, label, comment);
    cand->set_preedit(input);
    cand->set_quality(1e6);
    std::vector<rime::an<rime::Candidate>> one;
    one.push_back(std::move(cand));
    return rime::New<VecTranslation>(std::move(one));
  }

  static rime::an<rime::Translation> build_offline_translation(const rime::Segment& segment,
                                                               const std::string& input) {
    return build_notice_translation(segment, input, otoha::kOfflineType, otoha::kOfflineLabel,
                                    otoha::kOfflineComment);
  }
};

}  // namespace

void register_otoha_translators(rime::Registry& registry) {
  registry.Register("otoha_segmentor", new rime::Component<OtohaSegmentor>);
  registry.Register("otoha_translator", new rime::Component<OtohaTranslator>);
}

}  // namespace otoha::weasel
