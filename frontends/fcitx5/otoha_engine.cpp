// Otoha 原生直连 Fcitx5 输入法引擎核心实现：生命周期、IPC 配置同步、组句与零明文上屏遥测。
//
// 许可证：GPL-3.0-or-later
// 直接通过本地 Unix Domain Socket 与 otoha-runtime 通信，仅链接公开稳定的 Fcitx5Core API，
// 与用户既有的 fcitx5-rime 及其他输入法零冲突共存。
#include "otoha_engine.h"

#if __has_include(<nlohmann/json.hpp>)
#include <nlohmann/json.hpp>
#else
#include <json.hpp>
#endif

#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/keysym.h>
#include <fcitx/globalconfig.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputmethodgroup.h>
#include <fcitx/inputmethodmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/statusarea.h>
#include <fcitx/userinterfacemanager.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <filesystem>

namespace otoha::fcitx5_addon {

using J = nlohmann::json;

namespace {

/// 运行时动态探测 libFcitx5Core 是否导出 GlobalConfig::modifierOnlyKeyTimeout（Fcitx5 5.1.12+）。
/// 保证在 Ubuntu 24.04（5.1.7 头文件）编译的通用二进制包在 Arch/Fedora 等新宿主上仍跟随用户配置。
[[maybe_unused]] int resolveModifierOnlyTimeoutRuntime(const fcitx::GlobalConfig& gcfg) {
  using TimeoutFn = int (*)(const fcitx::GlobalConfig*);
  static const TimeoutFn fn = []() -> TimeoutFn {
    void* sym = ::dlsym(RTLD_DEFAULT, "_ZNK5fcitx12GlobalConfig22modifierOnlyKeyTimeoutEv");
    return reinterpret_cast<TimeoutFn>(sym);
  }();
  if (fn) {
    return fn(&gcfg);
  }
  return 250;
}

/// 读取 Fcitx5 全局修饰键短按门限（兼容 5.1.12+ 编译期接口、5.1.7 编译+新宿主运行态与旧宿主回退）。
template <typename GlobalConfigT>
int resolveModifierOnlyTimeoutMs(const GlobalConfigT& gcfg) {
  if constexpr (requires { gcfg.modifierOnlyKeyTimeout(); }) {
    return gcfg.modifierOnlyKeyTimeout();
  } else {
    return resolveModifierOnlyTimeoutRuntime(gcfg);
  }
}

/// 状态栏中/英文模式快捷开关（按 InputContext 实时显示并可鼠标点击切换）。
class OtohaModeAction final : public fcitx::Action {
 public:
  explicit OtohaModeAction(OtohaEngine* engine) : engine_(engine) {}

  std::string shortText(fcitx::InputContext* ic) const override {
    return (engine_ && engine_->isAsciiModeFor(ic)) ? "英文模式" : "中文模式";
  }

  std::string longText(fcitx::InputContext*) const override {
    return "点击切换中英文输入模式（快捷键：短按 Shift）";
  }

  std::string icon(fcitx::InputContext* ic) const override {
    return (engine_ && engine_->isAsciiModeFor(ic)) ? "input-keyboard" : "otoha-studio";
  }

  void activate(fcitx::InputContext* ic) override {
    if (engine_ && ic) {
      engine_->toggleAsciiModeFromUi(ic);
    }
  }

 private:
  OtohaEngine* engine_;
};

/// 状态栏全/半角标点可见指示与快捷开关（按 InputContext 实时显示并与 Ctrl+. 同步）。
class OtohaPunctAction final : public fcitx::Action {
 public:
  explicit OtohaPunctAction(OtohaEngine* engine) : engine_(engine) {}

  std::string shortText(fcitx::InputContext* ic) const override {
    return (engine_ && engine_->isAsciiPunctFor(ic)) ? "半角英文标点" : "全角中文标点";
  }

  std::string longText(fcitx::InputContext*) const override {
    return "点击切换全角中文标点与半角英文标点（快捷键：Ctrl+.）";
  }

  std::string icon(fcitx::InputContext* ic) const override {
    return (engine_ && engine_->isAsciiPunctFor(ic)) ? "fcitx-punc-inactive" : "fcitx-punc-active";
  }

  void activate(fcitx::InputContext* ic) override {
    if (engine_ && ic) {
      engine_->toggleAsciiPunct(ic, nullptr);
    }
  }

 private:
  OtohaEngine* engine_;
};

bool withinModifierOnlyTimeout(const fcitx::GlobalConfig& gcfg, uint64_t press_us) {
  const int timeout_ms = resolveModifierOnlyTimeoutMs(gcfg);
  if (timeout_ms < 0) return true;
  if (timeout_ms == 0) return false;
  const uint64_t now = otoha::monotonic_us();
  return now >= press_us && (now - press_us) <= static_cast<uint64_t>(timeout_ms) * 1000ULL;
}

/// 使用 volatile 字节写入防止编译器死存储消除（DSE）跳过敏感栈缓冲零化。
void zeroizeBytes(void* ptr, size_t len) {
  if (!ptr || len == 0) return;
  volatile unsigned char* p = static_cast<volatile unsigned char*>(ptr);
  for (size_t i = 0; i < len; ++i) {
    p[i] = 0;
  }
}

/// 作用域退出时自动零化敏感 `std::string` 明文缓冲（遵守 ZDR 无痕原则）。
struct ZeroizeStringGuard {
  std::string* target;
  explicit ZeroizeStringGuard(std::string& s) : target(&s) {}
  ~ZeroizeStringGuard() {
    if (target) otoha::zeroize_string(*target);
  }
};

}  // namespace

OtohaState::~OtohaState() {
  cancelHintTimer();
  if (fsm_) {
    otoha_fsm_free(fsm_);
    fsm_ = nullptr;
  }
}

void OtohaState::cancelHintTimer() {
  hint_timer_.reset();
  ++hint_generation_;
}

void OtohaState::clearComposition() {
  cancelHintTimer();
  if (fsm_) {
    otoha_fsm_clear_composition(fsm_);
  }
  ctx_frozen_ = false;
}

OtohaEngine::OtohaEngine(fcitx::Instance* instance)
    : instance_(instance),
      factory_([this](fcitx::InputContext&) { return new OtohaState(next_wire_id_++); }),
      ctx_store_(otoha_ctx_store_new()) {
  instance_->inputContextManager().registerProperty("otohaState", &factory_);

  studio_action_.setShortText("打开 Otoha 控制面板");
  studio_action_.setIcon("otoha-studio");
  instance_->userInterfaceManager().registerAction("otoha-studio", &studio_action_);
  mode_action_ = std::make_unique<OtohaModeAction>(this);
  punct_action_ = std::make_unique<OtohaPunctAction>(this);
  instance_->userInterfaceManager().registerAction("otoha-ascii-mode", mode_action_.get());
  instance_->userInterfaceManager().registerAction("otoha-punct-mode", punct_action_.get());
  connections_.emplace_back(
      studio_action_.connect<fcitx::SimpleAction::Activated>([](fcitx::InputContext*) {
        const char* home = std::getenv("HOME");
        const std::string home_str = home ? home : "";
        const char* otoha_home = std::getenv("OTOHA_HOME");
        const std::string otoha_home_str = otoha_home ? otoha_home : "";
        std::string bin;
        for (const std::string& cand :
             {otoha_home_str.empty() ? std::string()
                                     : (otoha_home_str + "/current/bin/otoha-studio"),
              home_str.empty() ? std::string() : (home_str + "/.otoha/current/bin/otoha-studio"),
              home_str.empty() ? std::string() : (home_str + "/.local/bin/otoha-studio"),
              std::string("/usr/bin/otoha-studio"),
              std::string("/usr/local/bin/otoha-studio")}) {
          std::error_code ec;
          if (!cand.empty() && std::filesystem::is_regular_file(cand, ec) &&
              ::access(cand.c_str(), X_OK) == 0) {
            bin = cand;
            break;
          }
        }
        if (bin.empty()) return;
        pid_t pid = ::fork();
        if (pid == 0) {
          // 二次 fork 让控制面板进程脱离宿主父子关系，重定向标准流并关闭继承的文件描述符。
          pid_t grand = ::fork();
          if (grand == 0) {
            ::setsid();
            int devnull = ::open("/dev/null", O_RDWR);
            if (devnull >= 0) {
              (void)::dup2(devnull, STDIN_FILENO);
              (void)::dup2(devnull, STDOUT_FILENO);
              (void)::dup2(devnull, STDERR_FILENO);
              if (devnull > STDERR_FILENO) ::close(devnull);
            }
            long max_fd = ::sysconf(_SC_OPEN_MAX);
            if (max_fd < 0 || max_fd > 4096) max_fd = 4096;
            for (int fd = 3; fd < static_cast<int>(max_fd); ++fd) {
              ::close(fd);
            }
            ::execl(bin.c_str(), bin.c_str(), static_cast<char*>(nullptr));
            ::_exit(127);
          }
          ::_exit(0);
        } else if (pid > 0) {
          while (::waitpid(pid, nullptr, 0) < 0 && errno == EINTR) {
          }
        }
      }));

  // 监听密码框/敏感属性切换与失焦事件，确保不留敏感缓存。
  watchers_.push_back(instance_->watchEvent(
      fcitx::EventType::InputContextCapabilityChanged, fcitx::EventWatcherPhase::Default,
      [this](fcitx::Event& ev) {
        auto* ic = static_cast<fcitx::InputContextEvent&>(ev).inputContext();
        if (!ic) return;
        auto* st = ic->propertyFor(&factory_);
        if (!st) return;
        const bool sens = isSensitive(ic);
        const bool excl = cfg_.is_app_excluded(ic->program());
        syncPrivacy(*st, sens, excl);
        if (sens || excl) {
          if (ctx_store_) {
            const std::string app = ic->program();
            otoha_ctx_store_clear_session(ctx_store_, app.data(), app.size(), st->wire_id_);
          }
          st->shift_pressed_alone_ = false;
          st->pre_shift_escape_ = false;
          st->pending_early_switch_ = 0;
          st->active_app_.clear();
          const bool had_raw = st->fsm_ && otoha_fsm_clear_privacy_and_quotes(st->fsm_);
          st->cancelHintTimer();
          st->ctx_frozen_ = false;
          clearSessionPanel(ic, st, had_raw);
        }
      }));

  // 当 Otoha 处于内部英文态（如按应用记忆自动切入英文）且 Fcitx5 自身占用了某侧 Shift 作为
  // Trigger/AltTrigger 时，在 PreInputMethod 阶段拦截一次短按 Shift 抬起，直接从「英」切回
  // 「音」（拼音），避免 Fcitx5 先切到 keyboard-us（En）导致用户多按一次甚至陷入 En ↔ 英 循环。
  watchers_.push_back(instance_->watchEvent(
      fcitx::EventType::InputContextKeyEvent, fcitx::EventWatcherPhase::PreInputMethod,
      [this](fcitx::Event& ev) {
        auto& key_ev = static_cast<fcitx::KeyEvent&>(ev);
        auto* ic = key_ev.inputContext();
        if (!ic || instance_->inputMethod(ic) != "otoha") return;
        auto* st = ic->propertyFor(&factory_);
        if (!st) return;
        // 任意非 Shift 实体键按下时，无论是否已被上游插件标记为 filtered，均立即清零裸 Shift
        // 武装态，避免 Shift+标点/快捷键被提前消费后松开 Shift 误触发中英文切换。
        const fcitx::Key key = key_ev.key();
        const fcitx::KeySym sym = key.sym();
        if (sym != FcitxKey_Shift_L && sym != FcitxKey_Shift_R) {
          if (!key_ev.isRelease()) {
            st->shift_pressed_alone_ = false;
            st->pre_shift_escape_ = false;
          }
          return;
        }
        if (key_ev.filtered()) return;
        if (isSensitive(ic) || cfg_.is_app_excluded(ic->program())) {
          st->pre_shift_escape_ = false;
          return;
        }
        // Wayland 共享 InputContext 切窗后首键可能直接按 Shift，需先同步当前应用初始态，
        // 避免沿用旧应用的 ascii_mode_ 误判或污染上一个应用的 10 分钟手动记忆。
        if (!key_ev.isRelease() && ic->program() != st->active_app_) {
          st->shift_pressed_alone_ = false;
          applyAppInitialMode(ic, st);
        }
        if (!st->fsm_ || !otoha_fsm_ascii_mode(st->fsm_)) {
          st->pre_shift_escape_ = false;
          return;
        }
        if (!isShiftOwnedByFcitx5(sym)) {
          st->pre_shift_escape_ = false;
          return;
        }
        const bool other_mod = key.states().testAny(fcitx::KeyStates{
            fcitx::KeyState::Ctrl, fcitx::KeyState::Alt, fcitx::KeyState::Super});
        if (!key_ev.isRelease()) {
          if (!other_mod) {
            st->pre_shift_escape_ = true;
            st->pre_shift_press_us_ = otoha::monotonic_us();
            st->pre_shift_sym_ = sym;
          } else {
            st->pre_shift_escape_ = false;
          }
          return;
        }
        if (st->pre_shift_escape_ && st->pre_shift_sym_ == sym) {
          st->pre_shift_escape_ = false;
          if (withinModifierOnlyTimeout(instance_->globalConfig(), st->pre_shift_press_us_)) {
            st->shift_pressed_alone_ = false;
            switchAsciiMode(ic, st, false, false);
            key_ev.filterAndAccept();
          }
        }
      }));

  // 前端加载时异步探测后台推理服务，离线则自动尝试拉起（失败超过 3 次发送系统通知），不阻塞 Fcitx5 事件循环。
  otoha::start_runtime_bootstrap_async();
}

OtohaEngine::~OtohaEngine() {
  watchers_.clear();
  connections_.clear();
  if (ctx_store_) {
    otoha_ctx_store_free(ctx_store_);
    ctx_store_ = nullptr;
  }
  ipc_.disconnect(0);
}

bool OtohaEngine::isSensitive(fcitx::InputContext* ic) {
  return ic && ic->capabilityFlags().testAny(fcitx::CapabilityFlags{
                   fcitx::CapabilityFlag::Password, fcitx::CapabilityFlag::Sensitive});
}

bool OtohaEngine::isContextAllowed(fcitx::InputContext* ic) const {
  if (!ctx_store_ || !cfg_.context_disambiguation_enabled || cfg_.privacy_mode || !ic) {
    return false;
  }
  if (isSensitive(ic) || cfg_.is_app_excluded(ic->program())) {
    return false;
  }
  return true;
}

std::string OtohaEngine::extractSurroundingLeft(fcitx::InputContext* ic, bool* has_host) const {
  if (has_host) *has_host = false;
  if (!ic || !ic->capabilityFlags().test(fcitx::CapabilityFlag::SurroundingText)) {
    return {};
  }
  const auto& surr = ic->surroundingText();
  if (!surr.isValid()) {
    return {};
  }
  if (has_host) *has_host = true;
  const std::string& full = surr.text();
  if (full.empty()) {
    return {};
  }
  // 严格按选区起点 min(cursor, anchor)（Fcitx5 为 Unicode 码点索引）截取光标左侧正文，避免喂入将被替换的选中旧字
  const uint32_t end_cp = std::min(surr.cursor(), surr.anchor());
  if (end_cp == 0) {
    return {};
  }
  size_t byte_end = 0;
  uint32_t cp_seen = 0;
  while (byte_end < full.size() && cp_seen < end_cp) {
    const unsigned char c = static_cast<unsigned char>(full[byte_end]);
    size_t step = 1;
    if ((c & 0x80) == 0) {
      step = 1;
    } else if ((c & 0xE0) == 0xC0) {
      step = 2;
    } else if ((c & 0xF0) == 0xE0) {
      step = 3;
    } else if ((c & 0xF8) == 0xF0) {
      step = 4;
    }
    if (byte_end + step > full.size()) {
      break;
    }
    byte_end += step;
    ++cp_seen;
  }
  if (byte_end == 0) {
    return {};
  }
  // 截取尾部最多 512 字节并向后对齐至合法 UTF-8 字符起点
  size_t byte_start = (byte_end > 512) ? (byte_end - 512) : 0;
  while (byte_start < byte_end &&
         (static_cast<unsigned char>(full[byte_start]) & 0xC0) == 0x80) {
    ++byte_start;
  }
  return full.substr(byte_start, byte_end - byte_start);
}

bool OtohaEngine::isTraceAllowed(fcitx::InputContext* ic) const {
  if (!ic || !cfg_.trace_capture_active || cfg_.privacy_mode) {
    return false;
  }
  if (isSensitive(ic) || cfg_.is_stats_excluded(ic->program())) {
    return false;
  }
  return true;
}

std::string OtohaEngine::extractSurroundingRight(fcitx::InputContext* ic) const {
  if (!ic || !ic->capabilityFlags().test(fcitx::CapabilityFlag::SurroundingText)) {
    return {};
  }
  const auto& surr = ic->surroundingText();
  if (!surr.isValid()) {
    return {};
  }
  const std::string& full = surr.text();
  if (full.empty()) {
    return {};
  }
  const uint32_t start_cp = std::max(surr.cursor(), surr.anchor());
  size_t byte_start = 0;
  uint32_t cp_seen = 0;
  while (byte_start < full.size() && cp_seen < start_cp) {
    const unsigned char c = static_cast<unsigned char>(full[byte_start]);
    size_t step = 1;
    if ((c & 0x80) == 0) {
      step = 1;
    } else if ((c & 0xE0) == 0xC0) {
      step = 2;
    } else if ((c & 0xF0) == 0xE0) {
      step = 3;
    } else if ((c & 0xF8) == 0xF0) {
      step = 4;
    }
    if (byte_start + step > full.size()) {
      break;
    }
    byte_start += step;
    ++cp_seen;
  }
  if (byte_start >= full.size()) {
    return {};
  }
  const size_t avail = full.size() - byte_start;
  size_t copy_len = std::min<size_t>(avail, 256);
  while (copy_len > 0 && byte_start + copy_len < full.size() &&
         (static_cast<unsigned char>(full[byte_start + copy_len]) & 0xC0) == 0x80) {
    --copy_len;
  }
  return full.substr(byte_start, copy_len);
}

void OtohaEngine::sendTraceCommitFromFsm(fcitx::InputContext* ic, OtohaState* st,
                                         const char* commit_kind, const OtohaFsmCommitView* cv,
                                         uint64_t override_ks, uint64_t override_bs) {
  if (!st || !st->fsm_ || !isTraceAllowed(ic) || !ipc_.is_connected()) {
    return;
  }
  J pieces = J::array();
  bool saw_alt = false;
  if (cv) {
    for (size_t i = 0; i < cv->pieces_len; ++i) {
      OtohaFsmPieceView pv{};
      if (!otoha_fsm_last_commit_piece_at(st->fsm_, i, &pv)) continue;
      const std::string src = viewToString(pv.source);
      if (src == "otoha_alt") saw_alt = true;
      J pj = {{"text", viewToString(pv.text)},
              {"preedit", viewToString(pv.preedit)},
              {"source", src},
              {"candidate_index", pv.candidate_index}};
      if (pv.canonical_text.len > 0) pj["canonical_text"] = viewToString(pv.canonical_text);
      pieces.push_back(std::move(pj));
    }
    if (cv->has_picked) {
      OtohaFsmCandidateView pk{};
      if (otoha_fsm_last_commit_picked(st->fsm_, &pk)) {
        const std::string src = viewToString(pk.source);
        if (src == "otoha_alt") saw_alt = true;
        J pj = {{"text", viewToString(pk.text)},
                {"preedit", viewToString(pk.preedit)},
                {"source", src},
                {"candidate_index", cv->has_candidate_index ? cv->candidate_index : size_t(0)}};
        if (pk.canonical_text.len > 0) pj["canonical_text"] = viewToString(pk.canonical_text);
        pieces.push_back(std::move(pj));
      }
    }
  }

  const std::string committed_text = cv ? viewToString(cv->commit_text) : std::string{};
  const std::string canonical_all = cv ? viewToString(cv->canonical_text) : std::string{};
  const uint64_t ks = cv ? cv->keystrokes : override_ks;
  const uint64_t bs = cv ? cv->backspaces : override_bs;
  const uint64_t tc = cv ? cv->tab_cycles : 0;
  J ev = {{"session", st->wire_id_},
          {"input_scheme", cfg_.input_scheme},
          {"commit_kind", commit_kind},
          {"committed_text", committed_text},
          {"pieces", std::move(pieces)},
          {"was_top1", cv ? cv->was_top1 : false},
          {"keystrokes", ks},
          {"backspaces", bs},
          {"tab_cycles", tc},
          {"tab_rescued", tc > 0 && saw_alt}};
  if (!ic->program().empty()) ev["app"] = ic->program();
  if (!canonical_all.empty() && canonical_all != committed_text) {
    ev["canonical_text"] = canonical_all;
  }
  if (cv && cv->has_candidate_index) ev["candidate_index"] = cv->candidate_index;
  J msg = {{"type", "trace_commit"}, {"event", std::move(ev)}};
  std::string payload = msg.dump();
  if (ipc_.send_only_ex(payload) != otoha::IpcStatus::Ok) {
    onDisconnect();
  }
  otoha::zeroize_string(payload);
}

void OtohaEngine::sendContextWarmup(fcitx::InputContext* ic, OtohaState* st) {
  if (!st || !isContextAllowed(ic) || !ipc_.is_connected()) {
    return;
  }
  const std::string app = ic->program();
  char buf[512];
  const size_t raw_n =
      otoha_ctx_store_focus_in(ctx_store_, app.data(), app.size(), st->wire_id_, 0, buf, sizeof(buf));
  const size_t n = std::min(raw_n, sizeof(buf));
  if (n == 0) {
    return;
  }
  std::string ctx(buf, n);
  zeroizeBytes(buf, n);
  J msg = {{"type", "context_warmup"},
           {"session", st->wire_id_},
           {"context_before_cursor", ctx}};
  if (!app.empty()) {
    msg["app"] = app;
  }
  otoha::zeroize_string(ctx);
  std::string payload = msg.dump();
  if (ipc_.send_only_ex(payload) != otoha::IpcStatus::Ok) {
    onDisconnect();
  }
  otoha::zeroize_string(payload);
}

void OtohaEngine::applyConfigJson(const void* json_obj, uint64_t ver) {
  const bool prev_priv = cfg_.privacy_mode;
  const bool prev_ctx = cfg_.context_disambiguation_enabled;
  otoha::apply_config_json(cfg_, &config_version_, *static_cast<const J*>(json_obj), ver);
  has_config_snapshot_ = true;
  if (ctx_store_ &&
      ((cfg_.privacy_mode && !prev_priv) || (!cfg_.context_disambiguation_enabled && prev_ctx))) {
    otoha_ctx_store_clear_all(ctx_store_);
  }
}

void OtohaEngine::onDisconnect() {
  connected_synced_ = false;
  instance_->inputContextManager().foreach([this](fcitx::InputContext* ic) {
    if (auto* st = ic->propertyFor(&factory_)) {
      st->privacy_synced_ = false;
    }
    return true;
  });
}

bool OtohaEngine::ensureSynced(bool force_poll) {
  if (!ipc_.is_connected()) onDisconnect();
  if (!ipc_.ensure_connected()) return false;

  const uint64_t now = otoha::monotonic_us();
  if (!connected_synced_ ||
      (force_poll && now - last_config_poll_us_ >= otoha::kConfigPollIntervalUs)) {
    std::string reply;
    const otoha::IpcStatus st = ipc_.roundtrip_ex(
        "{\"type\":\"get_config\"}", &reply, otoha::IpcClient::config_sync_timeout_ms());
    if (st == otoha::IpcStatus::TimedOut) {
      // 超时时传输层已主动关闭旧连接（0ms 冷却），必须先复位同步标记并立即重建连接，
      // 防止后续 syncPrivacy 因连接关闭被跳过而让新连接缺失 privacy 状态。
      onDisconnect();
      last_config_poll_us_ = now;
      return has_config_snapshot_ && ipc_.ensure_connected();
    }
    if (st != otoha::IpcStatus::Ok) {
      onDisconnect();
      return false;
    }
    try {
      J g = J::parse(reply);
      if (!g.is_object() || !g.contains("config") || !g["config"].is_object()) {
        ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
        onDisconnect();
        return false;
      }
      const uint64_t ver =
          (g.contains("config_version") && g["config_version"].is_number_unsigned())
              ? g["config_version"].get<uint64_t>()
              : uint64_t(0);
      applyConfigJson(&g["config"], ver);
      connected_synced_ = true;
      last_config_poll_us_ = now;
    } catch (...) {
      ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
      onDisconnect();
      return false;
    }
  }
  return true;
}

void OtohaEngine::syncPrivacy(OtohaState& st, bool sensitive, bool excluded) {
  if (st.privacy_synced_ && st.last_sensitive_ == sensitive && st.last_excluded_ == excluded) {
    return;
  }
  st.last_sensitive_ = sensitive;
  st.last_excluded_ = excluded;
  if (ipc_.is_connected()) {
    J msg = {{"type", "privacy"},
             {"session", st.wire_id_},
             {"sensitive", sensitive},
             {"excluded", excluded}};
    if (ipc_.send_only(msg.dump())) {
      st.privacy_synced_ = true;
    } else {
      onDisconnect();
    }
  } else {
    st.privacy_synced_ = false;
  }
}

void OtohaEngine::notifySessionClear(uint64_t wire_id) {
  if (ipc_.is_connected()) {
    J msg = {{"type", "session_clear"}, {"session", wire_id}};
    if (!ipc_.send_only(msg.dump())) onDisconnect();
  }
}

void OtohaEngine::clearSessionPanel(fcitx::InputContext* ic, OtohaState* st, bool send_clear) {
  if (st) {
    st->cancelHintTimer();
    st->ctx_frozen_ = false;
    if (send_clear) {
      notifySessionClear(st->wire_id_);
    }
  }
  if (ic) {
    ic->inputPanel().reset();
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
  }
}

void OtohaEngine::clearSession(fcitx::InputContext* ic, OtohaState* st, bool send_clear) {
  bool had_raw = false;
  if (st) {
    st->cancelHintTimer();
    st->ctx_frozen_ = false;
    if (st->fsm_) {
      had_raw = otoha_fsm_clear_session(st->fsm_);
    }
  }
  clearSessionPanel(ic, st, send_clear && had_raw);
}

void OtohaEngine::reportAppModeEvent(const std::string& app, bool sensitive, bool is_en,
                                     bool strong) {
  if (app.empty() || sensitive || cfg_.privacy_mode || !cfg_.auto_app_mode_enabled) {
    return;
  }
  if (cfg_.is_app_excluded(app) || !ipc_.is_connected()) {
    return;
  }
  J msg = {{"type", "app_mode_event"},
           {"app", app},
           {"mode", is_en ? "en" : "zh"},
           {"strong", strong}};
  if (ipc_.send_only_ex(msg.dump()) != otoha::IpcStatus::Ok) {
    onDisconnect();
  }
}

void OtohaEngine::reportManualAppMode(const std::string& app, bool sensitive, bool is_en) {
  if (app.empty() || sensitive || cfg_.privacy_mode || cfg_.is_app_excluded(app)) {
    return;
  }
  if (!ipc_.is_connected()) {
    return;
  }
  J msg = {{"type", "app_mode_manual"}, {"app", app}, {"mode", is_en ? "en" : "zh"}};
  if (ipc_.send_only_ex(msg.dump()) != otoha::IpcStatus::Ok) {
    onDisconnect();
  }
}

void OtohaEngine::reportEnTurnChars(OtohaState* st, uint32_t chars) {
  if (!st || chars == 0) return;
  const bool strong = (st->pending_early_switch_ == 1);
  if (chars >= 2 || (strong && chars >= 1)) {
    st->pending_early_switch_ = 0;
    st->app_had_input_ = true;
    reportAppModeEvent(st->active_app_, st->last_sensitive_, true, strong);
  }
}

void OtohaEngine::flushEnTurnIfPending(OtohaState* st) {
  if (!st || !st->fsm_) return;
  const uint32_t chars = otoha_fsm_flush_en_turn_chars(st->fsm_);
  reportEnTurnChars(st, chars);
}

bool OtohaEngine::isShiftOwnedByFcitx5(fcitx::KeySym sym) const {
  if ((sym != FcitxKey_Shift_L && sym != FcitxKey_Shift_R) || !instance_) {
    return false;
  }
  // 单输入法分组（仅含 otoha，无 keyboard-us 等其他输入法）时 Fcitx5 不会切出，仍由 Otoha 接管裸 Shift。
  if (instance_->inputMethodManager().currentGroup().inputMethodList().size() <= 1) {
    return false;
  }
  const auto& gcfg = instance_->globalConfig();
  const auto matches_list = [sym](const fcitx::KeyList& keys) {
    for (const auto& k : keys) {
      if (k.sym() == sym &&
          !k.states().testAny(fcitx::KeyStates{fcitx::KeyState::Ctrl, fcitx::KeyState::Alt,
                                               fcitx::KeyState::Super})) {
        return true;
      }
    }
    return false;
  };
  return matches_list(gcfg.altTriggerKeys()) || matches_list(gcfg.triggerKeys()) ||
         matches_list(gcfg.activateKeys()) || matches_list(gcfg.deactivateKeys()) ||
         matches_list(gcfg.enumerateForwardKeys()) || matches_list(gcfg.enumerateBackwardKeys());
}

void OtohaEngine::switchAsciiMode(fcitx::InputContext* ic, OtohaState* st, bool new_ascii_mode,
                                  bool commit_raw) {
  if (!ic || !st || !st->fsm_) return;
  const OtohaFsmOutcome out = otoha_fsm_switch_ascii_mode(st->fsm_, new_ascii_mode, commit_raw);
  if (out.en_turn_report_chars > 0) {
    reportEnTurnChars(st, out.en_turn_report_chars);
  }
  if (out.commit_kind != OTOHA_FSM_COMMIT_NONE) {
    OtohaFsmCommitView cv{};
    if (otoha_fsm_last_commit(st->fsm_, &cv)) {
      std::string commit_text = viewToString(cv.commit_text);
      std::string canonical_text = viewToString(cv.canonical_text);
      ZeroizeStringGuard commit_guard(commit_text);
      ZeroizeStringGuard canonical_guard(canonical_text);
      if (isContextAllowed(ic) && !commit_text.empty()) {
        const std::string& ctx_text = canonical_text.empty() ? commit_text : canonical_text;
        const std::string app = ic->program();
        otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_,
                                  ctx_text.data(), ctx_text.size(), false,
                                  otoha::has_any_hanzi(commit_text), 0);
      }
      // Shift 切中英提交未上屏内容时同样收尾输入追踪回合，与 Enter/CapsLock 路径对齐。
      sendTraceCommitFromFsm(ic, st, "raw_ascii", &cv);
      clearSessionPanel(ic, st, out.need_notify_session_clear);
      ic->commitString(commit_text);
    }
  }
  const bool ascii_now = otoha_fsm_ascii_mode(st->fsm_);
  const std::string app = st->active_app_.empty() ? ic->program() : st->active_app_;
  if (!app.empty() && !isSensitive(ic) && !cfg_.is_app_excluded(app)) {
    const uint64_t now = otoha::monotonic_us();
    reportManualAppMode(app, false, ascii_now);
    if (!st->app_had_input_ && st->app_activated_us_ > 0 && now >= st->app_activated_us_ &&
        now - st->app_activated_us_ <= otoha::kEarlyAppModeSwitchWindowUs) {
      st->pending_early_switch_ = ascii_now ? 1 : -1;
    }
  }
  ic->updateProperty(&factory_);
  refreshStatusActions(ic);
  ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
}

bool OtohaEngine::isAsciiModeFor(fcitx::InputContext* ic) const {
  if (!ic) return false;
  auto* st = ic->propertyFor(&factory_);
  return st && st->fsm_ && otoha_fsm_ascii_mode(st->fsm_);
}

bool OtohaEngine::isAsciiPunctFor(fcitx::InputContext* ic) const {
  if (!ic) return false;
  auto* st = ic->propertyFor(&factory_);
  return st && st->fsm_ && otoha_fsm_ascii_punct(st->fsm_);
}

void OtohaEngine::refreshStatusActions(fcitx::InputContext* ic) {
  if (!ic) return;
  if (mode_action_) mode_action_->update(ic);
  if (punct_action_) punct_action_->update(ic);
}

void OtohaEngine::toggleAsciiModeFromUi(fcitx::InputContext* ic) {
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st || !st->fsm_) return;
  switchAsciiMode(ic, st, !otoha_fsm_ascii_mode(st->fsm_), true);
}

void OtohaEngine::toggleAsciiPunct(fcitx::InputContext* ic, OtohaState* st) {
  if (!ic) return;
  if (!st) st = ic->propertyFor(&factory_);
  if (!st || !st->fsm_) return;
  otoha_fsm_toggle_ascii_punct(st->fsm_);
  ic->updateProperty(&factory_);
  refreshStatusActions(ic);
  ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
}

void OtohaEngine::applyAppInitialMode(fcitx::InputContext* ic, OtohaState* st,
                                      bool force_chinese) {
  if (!ic || !st || !st->fsm_) return;
  flushEnTurnIfPending(st);
  st->pre_shift_escape_ = false;
  if (otoha_fsm_raw_view(st->fsm_).len > 0) {
    clearSession(ic, st, true);
  }
  otoha_fsm_reset_quotes(st->fsm_);
  (void)otoha_fsm_clear_session(st->fsm_);

  (void)ensureSynced(false);
  const std::string prev_app = st->active_app_;
  const std::string app = ic->program();
  if (ctx_store_ && !prev_app.empty() && prev_app != app) {
    otoha_ctx_store_focus_out(ctx_store_, prev_app.data(), prev_app.size(), st->wire_id_, 0);
  }
  const bool sens = isSensitive(ic);
  const bool excl = !app.empty() && cfg_.is_app_excluded(app);
  syncPrivacy(*st, sens, excl);
  if (app.empty() || sens || excl) {
    if (ctx_store_ && (sens || excl)) {
      otoha_ctx_store_clear_session(ctx_store_, app.data(), app.size(), st->wire_id_);
    }
    st->active_app_.clear();
    st->app_activated_us_ = 0;
    st->app_had_input_ = false;
    st->pending_early_switch_ = 0;
    if (force_chinese && !sens && !excl && otoha_fsm_ascii_mode(st->fsm_)) {
      otoha_fsm_set_ascii_mode(st->fsm_, false);
      ic->updateProperty(&factory_);
      refreshStatusActions(ic);
      ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
    }
    return;
  }

  const uint64_t now = otoha::monotonic_us();
  st->active_app_ = app;
  st->app_activated_us_ = now;
  st->app_had_input_ = false;
  st->pending_early_switch_ = 0;

  bool has_target = false;
  bool target_ascii = false;

  if (force_chinese) {
    has_target = true;
    target_ascii = false;
    reportManualAppMode(app, false, false);
  } else {
    if (ipc_.is_connected()) {
      J req = {{"type", "app_mode_query"}, {"app", app}};
      std::string reply;
      const otoha::IpcStatus qst =
          ipc_.roundtrip_ex(req.dump(), &reply, otoha::IpcClient::config_sync_timeout_ms());
      if (qst == otoha::IpcStatus::Ok) {
        try {
          J res = J::parse(reply);
          if (!res.is_object() || res.value("type", "") != "app_mode_query") {
            ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
            onDisconnect();
          } else {
            const std::string src = res.value("source", "");
            if (src == "default" && !cfg_.auto_app_mode_enabled) {
            } else if (res.contains("mode") && res["mode"].is_string()) {
              const std::string mode = res["mode"].get<std::string>();
              if (mode == "en") {
                target_ascii = true;
                has_target = true;
              } else if (mode == "zh") {
                target_ascii = false;
                has_target = true;
              }
            }
          }
        } catch (...) {
          ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
          onDisconnect();
        }
      } else {
        onDisconnect();
      }
    }
    if (!has_target) {
      const std::string ov = cfg_.lookup_app_mode_override(app);
      if (!ov.empty()) {
        target_ascii = (ov == "en");
        has_target = true;
      }
    }
  }

  if (has_target && otoha_fsm_ascii_mode(st->fsm_) != target_ascii) {
    otoha_fsm_set_ascii_mode(st->fsm_, target_ascii);
    ic->updateProperty(&factory_);
    refreshStatusActions(ic);
    ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
  }
  sendContextWarmup(ic, st);
}

void OtohaEngine::activate(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  if (mode_action_) {
    ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, mode_action_.get());
  }
  if (punct_action_) {
    ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, punct_action_.get());
  }
  ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, &studio_action_);
  (void)ensureSynced(true);
  bool force_chinese = false;
  if (event.type() == fcitx::EventType::InputContextSwitchInputMethod) {
    const auto reason =
        static_cast<const fcitx::InputContextSwitchInputMethodEvent&>(event).reason();
    force_chinese = (reason == fcitx::InputMethodSwitchedReason::Trigger ||
                     reason == fcitx::InputMethodSwitchedReason::AltTrigger ||
                     reason == fcitx::InputMethodSwitchedReason::Activate ||
                     reason == fcitx::InputMethodSwitchedReason::Enumerate ||
                     reason == fcitx::InputMethodSwitchedReason::Other);
  }
  if (auto* st = ic->propertyFor(&factory_)) {
    syncPrivacy(*st, isSensitive(ic), cfg_.is_app_excluded(ic->program()));
    applyAppInitialMode(ic, st, force_chinese);
  }
  refreshStatusActions(ic);
}

void OtohaEngine::deactivate(const fcitx::InputMethodEntry& entry,
                             fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (ic) {
    if (auto* st = ic->propertyFor(&factory_)) {
      flushEnTurnIfPending(st);
      if (st->fsm_ && otoha_fsm_raw_view(st->fsm_).len > 0) {
        OtohaFsmStateSummary sum{};
        if (otoha_fsm_state_summary(st->fsm_, &sum)) {
          sendTraceCommitFromFsm(ic, st, "focus_out", nullptr, sum.keystrokes, sum.backspaces);
        }
      }
      if (ctx_store_) {
        const std::string app = st->active_app_.empty() ? ic->program() : st->active_app_;
        otoha_ctx_store_focus_out(ctx_store_, app.data(), app.size(), st->wire_id_, 0);
      }
      st->pre_shift_escape_ = false;
      st->active_app_.clear();
      st->app_activated_us_ = 0;
      st->app_had_input_ = false;
      st->pending_early_switch_ = 0;
      if (st->fsm_) {
        otoha_fsm_reset_saw_ctrl_a(st->fsm_);
        otoha_fsm_reset_quotes(st->fsm_);
      }
    }
  }
  reset(entry, event);
}

void OtohaEngine::reset(const fcitx::InputMethodEntry&, fcitx::InputContextEvent& event) {
  auto* ic = event.inputContext();
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (st) {
    flushEnTurnIfPending(st);
    st->shift_pressed_alone_ = false;
    st->pre_shift_escape_ = false;
    // 宿主编辑器在提交中文引号后常下发常规 reset()，此处不复位 quotes_（失焦 deactivate 与切应用会复位）。
  }
  clearSession(ic, st, true);
}

std::string OtohaEngine::subMode(const fcitx::InputMethodEntry&, fcitx::InputContext& ic) {
  auto* st = ic.propertyFor(&factory_);
  if (st && st->fsm_ && otoha_fsm_ascii_mode(st->fsm_)) return "英文";
  std::string label = otoha::scheme_display_name(cfg_.input_scheme);
  if (st && st->fsm_ && otoha_fsm_ascii_punct(st->fsm_)) {
    label += " · 半角标点";
  }
  return label;
}

std::string OtohaEngine::subModeLabelImpl(const fcitx::InputMethodEntry&,
                                          fcitx::InputContext& ic) {
  auto* st = ic.propertyFor(&factory_);
  return (st && st->fsm_ && otoha_fsm_ascii_mode(st->fsm_)) ? "英" : "音";
}

void OtohaEngine::composeAndRender(fcitx::InputContext* ic, OtohaState* st,
                                   bool is_cycle_or_hint) {
  if (!st || !st->fsm_) return;
  std::string raw = viewToString(otoha_fsm_raw_view(st->fsm_));
  ZeroizeStringGuard raw_guard(raw);
  if (raw.empty()) {
    clearSession(ic, st, true);
    return;
  }
  std::string tail = viewToString(otoha_fsm_tail_view(st->fsm_));
  ZeroizeStringGuard tail_guard(tail);
  if (tail.empty()) {
    clearSession(ic, st, true);
    return;
  }

  if (!ensureSynced(false)) {
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
    return;
  }

  const bool sens = isSensitive(ic);
  const bool excl = cfg_.is_app_excluded(ic->program());
  syncPrivacy(*st, sens, excl);
  if (sens || excl) {
    clearSession(ic, st, true);
    return;
  }

  OtohaFsmStateSummary sum{};
  (void)otoha_fsm_state_summary(st->fsm_, &sum);
  const OtohaFsmConfig fcfg = buildFsmConfig();
  const OtohaFsmComposeReq creq = otoha_fsm_prepare_compose(st->fsm_, is_cycle_or_hint, &fcfg);
  std::string confirmed = viewToString(otoha_fsm_confirmed_view(st->fsm_));
  ZeroizeStringGuard confirmed_guard(confirmed);
  const uint64_t req_id = next_request_id_++;

  J msg = {{"type", "compose"},
           {"version", 1},
           {"session", st->wire_id_},
           {"request", req_id},
           {"raw", tail},
           {"seg_start", sum.seg_start},
           {"confirmed", confirmed},
           {"full_raw", raw},
           {"cycle_index", creq.cycle_index},
           {"allow_hint", creq.allow_hint},
           {"client_config_version", config_version_}};
  if (!ic->program().empty()) {
    msg["app"] = ic->program();
  }
  if (isContextAllowed(ic)) {
    const std::string app = ic->program();
    char ctx_buf[512];
    size_t ctx_len = 0;
    const bool want_trace = isTraceAllowed(ic);
    if (!st->ctx_frozen_ && sum.seg_start == 0) {
      bool has_host = false;
      std::string host_ctx = extractSurroundingLeft(ic, &has_host);
      if (want_trace) {
        ctx_len = otoha_ctx_store_begin_sentence_traced(
            ctx_store_, app.data(), app.size(), st->wire_id_, has_host,
            has_host ? host_ctx.data() : nullptr, has_host ? host_ctx.size() : 0, 0, ctx_buf,
            sizeof(ctx_buf));
        OtohaContextTraceOut tr{};
        if (otoha_ctx_store_read_last_trace(ctx_store_, &tr)) {
          std::string host_right = extractSurroundingRight(ic);
          msg["trace_context"] = otoha::build_trace_context_json(tr, &host_right);
          otoha::zeroize_string(host_right);
        }
        zeroizeBytes(&tr, sizeof(tr));
      } else {
        ctx_len = otoha_ctx_store_begin_sentence(
            ctx_store_, app.data(), app.size(), st->wire_id_, has_host,
            has_host ? host_ctx.data() : nullptr, has_host ? host_ctx.size() : 0, 0, ctx_buf,
            sizeof(ctx_buf));
      }
      otoha::zeroize_string(host_ctx);
      st->ctx_frozen_ = true;
    } else {
      ctx_len = otoha_ctx_store_get_frozen(ctx_store_, app.data(), app.size(), st->wire_id_,
                                           ctx_buf, sizeof(ctx_buf));
    }
    ctx_len = std::min(ctx_len, sizeof(ctx_buf));
    if (ctx_len > 0) {
      msg["context_before_cursor"] = std::string(ctx_buf, ctx_len);
      zeroizeBytes(ctx_buf, ctx_len);
    }
  }

  std::string payload = msg.dump();
  std::string reply_line;
  const int timeout_ms =
      otoha::IpcClient::sync_timeout_ms_for_syllables(std::max<size_t>(2, tail.size() / 2));
  const otoha::IpcStatus st_ipc = ipc_.roundtrip_ex(payload, &reply_line, timeout_ms);
  otoha::zeroize_string(payload);
  if (st_ipc == otoha::IpcStatus::TimedOut) {
    otoha::zeroize_string(reply_line);
    onDisconnect();
    showNotice(ic, st, otoha::kBusyLabel, otoha::kBusyComment);
    return;
  }
  if (st_ipc != otoha::IpcStatus::Ok) {
    otoha::zeroize_string(reply_line);
    onDisconnect();
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
    return;
  }

  try {
    J res = J::parse(reply_line);
    otoha::zeroize_string(reply_line);
    if (!res.is_object() || res.value("version", 0) != 1 ||
        res.value("session", uint64_t(0)) != st->wire_id_ ||
        res.value("request", uint64_t(0)) != req_id) {
      ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
      onDisconnect();
      showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
      return;
    }
    if (res.contains("config") && res["config"].is_object()) {
      applyConfigJson(&res["config"], res.value("config_version", uint64_t(0)));
    } else if (res.contains("config_version") && res["config_version"].is_number_unsigned()) {
      config_version_ = res["config_version"].get<uint64_t>();
    }
    if (res.contains("error") && !res["error"].is_null()) {
      const std::string err =
          res["error"].is_string() ? res["error"].get<std::string>() : std::string("unknown");
      if (err == "private") {
        clearSession(ic, st, false);
      } else if (err == "no_model") {
        showNotice(ic, st, otoha::kNoModelLabel, otoha::kNoModelComment);
      } else if (err == "lexicon_unavailable") {
        showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
      } else {
        const OtohaFsmConfig empty_cfg = buildFsmConfig();
        (void)otoha_fsm_apply_compose_response(st->fsm_, false, nullptr, 0, false, 0, nullptr, 0, 0,
                                               false, empty_cfg.hint_delay_ms, is_cycle_or_hint,
                                               &empty_cfg);
        renderPanel(ic, st);
      }
      return;
    }

    const bool has_disp =
        res.contains("display_preedit") && res["display_preedit"].is_string();
    const std::string disp_str = has_disp ? res["display_preedit"].get<std::string>() : tail;
    const bool has_prev_cut =
        res.contains("prev_syllable_cut") && res["prev_syllable_cut"].is_number_unsigned();
    const size_t prev_cut = has_prev_cut ? res["prev_syllable_cut"].get<size_t>() : 0;

    struct OwnedCand {
      std::string text;
      std::string canonical_text;
      std::string comment;
      std::string preedit;
      std::string source;
      size_t start = 0;
      size_t end = 0;
      size_t underline_bytes = 0;
      std::string learned_pinyin_key;
      std::string learned_word;
    };
    std::vector<OwnedCand> owned;
    std::vector<OtohaFsmCandidateInput> inputs;
    if (res.contains("candidates") && res["candidates"].is_array()) {
      const auto& arr = res["candidates"];
      owned.reserve(arr.size());
      for (const auto& item : arr) {
        std::string text = item.value("text", "");
        if (text.empty()) continue;
        OwnedCand oc;
        oc.text = std::move(text);
        if (item.contains("canonical_text") && item["canonical_text"].is_string()) {
          oc.canonical_text = item["canonical_text"].get<std::string>();
        }
        oc.comment = item.value("comment", "");
        oc.preedit = item.value("preedit", tail);
        oc.source = item.value("source", "otoha_lex");
        oc.start = item.value("start", sum.seg_start);
        oc.end = item.value("end", raw.size());
        oc.underline_bytes = item.value("underline_bytes", size_t(0));
        if (item.contains("learned_pinyin_key") && item["learned_pinyin_key"].is_string()) {
          oc.learned_pinyin_key = item["learned_pinyin_key"].get<std::string>();
        }
        if (item.contains("learned_word") && item["learned_word"].is_string()) {
          oc.learned_word = item["learned_word"].get<std::string>();
        }
        owned.push_back(std::move(oc));
      }
      inputs.reserve(owned.size());
      for (const auto& oc : owned) {
        OtohaFsmCandidateInput ci{};
        ci.text = oc.text.data();
        ci.text_len = oc.text.size();
        ci.canonical_text = oc.canonical_text.data();
        ci.canonical_text_len = oc.canonical_text.size();
        ci.comment = oc.comment.data();
        ci.comment_len = oc.comment.size();
        ci.preedit = oc.preedit.data();
        ci.preedit_len = oc.preedit.size();
        ci.source = oc.source.data();
        ci.source_len = oc.source.size();
        ci.start = oc.start;
        ci.end = oc.end;
        ci.underline_bytes = oc.underline_bytes;
        ci.learned_pinyin_key = oc.learned_pinyin_key.data();
        ci.learned_pinyin_key_len = oc.learned_pinyin_key.size();
        ci.learned_word = oc.learned_word.data();
        ci.learned_word_len = oc.learned_word.size();
        inputs.push_back(ci);
      }
    }

    const size_t sentence_count = res.value("sentence_count", size_t(0));
    const bool hint_eligible = res.value("hint_eligible", false);
    const int hint_delay_ms =
        std::clamp(res.value("hint_delay_ms", cfg_.sentence_cycle_hint_delay_ms), 0, 2000);
    const OtohaFsmConfig after_cfg = buildFsmConfig();
    const bool should_sched = otoha_fsm_apply_compose_response(
        st->fsm_, true, disp_str.data(), disp_str.size(), has_prev_cut, prev_cut,
        inputs.empty() ? nullptr : inputs.data(), inputs.size(), sentence_count, hint_eligible,
        hint_delay_ms, is_cycle_or_hint, &after_cfg);

    for (auto& oc : owned) {
      otoha::zeroize_string(oc.text);
      otoha::zeroize_string(oc.canonical_text);
      otoha::zeroize_string(oc.comment);
      otoha::zeroize_string(oc.preedit);
      otoha::zeroize_string(oc.learned_pinyin_key);
      otoha::zeroize_string(oc.learned_word);
    }

    renderPanel(ic, st);
    if (should_sched) {
      scheduleHintTimer(ic, st);
    } else {
      st->cancelHintTimer();
    }
  } catch (...) {
    otoha::zeroize_string(reply_line);
    ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
    onDisconnect();
    showNotice(ic, st, otoha::kOfflineLabel, otoha::kOfflineComment);
  }
}

void OtohaEngine::commitFromFsm(fcitx::InputContext* ic, OtohaState* st) {
  if (!ic || !st || !st->fsm_) return;
  OtohaFsmCommitView cv{};
  if (!otoha_fsm_last_commit(st->fsm_, &cv) || cv.kind == OTOHA_FSM_COMMIT_NONE) {
    return;
  }

  std::string body_text = viewToString(cv.body_text);
  std::string final_commit = viewToString(cv.commit_text);
  std::string canonical_all = viewToString(cv.canonical_text);
  ZeroizeStringGuard body_guard(body_text);
  ZeroizeStringGuard commit_guard(final_commit);
  ZeroizeStringGuard canonical_guard(canonical_all);
  const std::string primary_source = viewToString(cv.primary_source);

  if (cv.kind == OTOHA_FSM_COMMIT_PUNCT) {
    if (isContextAllowed(ic) && !final_commit.empty()) {
      const std::string app = ic->program();
      otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_,
                                final_commit.data(), final_commit.size(), true, false, 0);
    }
    ic->commitString(final_commit);
    return;
  }

  if (cv.kind == OTOHA_FSM_COMMIT_CAPSLOCK_RAW) {
    if (isContextAllowed(ic) && !final_commit.empty()) {
      const std::string& ctx_text = canonical_all.empty() ? final_commit : canonical_all;
      const std::string app = ic->program();
      otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_,
                                ctx_text.data(), ctx_text.size(), false,
                                otoha::has_any_hanzi(final_commit), 0);
    }
    // CapsLock 提交未上屏内容时同步收尾输入追踪回合。
    sendTraceCommitFromFsm(ic, st, "raw_ascii", &cv);
    clearSessionPanel(ic, st, true);
    ic->commitString(final_commit);
    return;
  }

  if (cv.kind == OTOHA_FSM_COMMIT_RAW_ASCII) {
    if (!cv.pure_raw_ascii && otoha::has_any_hanzi(final_commit)) {
      const bool strong_zh = (st->pending_early_switch_ == -1);
      st->pending_early_switch_ = 0;
      st->app_had_input_ = true;
      reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
    }
    if (isContextAllowed(ic) && !final_commit.empty()) {
      const std::string& ctx_text = canonical_all.empty() ? final_commit : canonical_all;
      const std::string app = ic->program();
      otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_,
                                ctx_text.data(), ctx_text.size(), false,
                                otoha::has_any_hanzi(final_commit), 0);
    }
    sendTraceCommitFromFsm(ic, st, "raw_ascii", &cv);
    clearSessionPanel(ic, st, true);
    ic->commitString(final_commit);
    return;
  }

  if (cv.kind == OTOHA_FSM_COMMIT_SELECT_CHAR) {
    if (otoha::has_any_hanzi(final_commit)) {
      const bool strong_zh = (st->pending_early_switch_ == -1);
      st->pending_early_switch_ = 0;
      st->app_had_input_ = true;
      reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
    }
    if (isContextAllowed(ic) && !final_commit.empty()) {
      const std::string& ctx_text = canonical_all.empty() ? final_commit : canonical_all;
      const std::string app = ic->program();
      otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_,
                                ctx_text.data(), ctx_text.size(), false,
                                otoha::has_any_hanzi(final_commit), 0);
    }
    sendTraceCommitFromFsm(ic, st, "candidate", &cv);
    clearSessionPanel(ic, st, true);
    ic->commitString(final_commit);
    return;
  }

  // OTOHA_FSM_COMMIT_CANDIDATE / OTOHA_FSM_COMMIT_PUNCT_AUTO_COMMIT
  const bool base_private =
      isSensitive(ic) || cfg_.is_app_excluded(ic->program()) || cfg_.privacy_mode;
  const bool stats_blocked = base_private || cfg_.is_stats_excluded(ic->program());
  const size_t chars = otoha::utf8_count(body_text);
  const bool should_record = !body_text.empty() &&
                             (otoha::has_any_hanzi(body_text) || primary_source == "otoha_user" ||
                              primary_source == "otoha_tool");

  bool notified_backend = false;
  if (!base_private && cfg_.learning_enabled && !body_text.empty() && ipc_.is_connected()) {
    J pieces = J::array();
    auto push_piece = [&](const std::string& p_text, const std::string& p_canon,
                          const std::string& p_pre, const std::string& p_src, size_t p_idx) {
      J obj = {{"text", p_text},
               {"preedit", p_pre},
               {"source", p_src},
               {"candidate_index", p_idx}};
      if (!p_canon.empty()) obj["canonical_text"] = p_canon;
      pieces.push_back(std::move(obj));
    };
    for (size_t i = 0; i < cv.pieces_len; ++i) {
      OtohaFsmPieceView pv{};
      if (!otoha_fsm_last_commit_piece_at(st->fsm_, i, &pv)) continue;
      push_piece(viewToString(pv.text), viewToString(pv.canonical_text), viewToString(pv.preedit),
                 viewToString(pv.source), pv.candidate_index);
    }
    if (cv.has_picked) {
      OtohaFsmCandidateView pk{};
      if (otoha_fsm_last_commit_picked(st->fsm_, &pk)) {
        push_piece(viewToString(pk.text), viewToString(pk.canonical_text), viewToString(pk.preedit),
                   viewToString(pk.source), cv.candidate_index);
      }
    }
    J learn_ev = {{"session", st->wire_id_},
                  {"pieces", std::move(pieces)},
                  {"input_scheme", cfg_.input_scheme}};
    if (!ic->program().empty()) learn_ev["app"] = ic->program();
    J learn_msg = {{"type", "commit_learn"}, {"event", std::move(learn_ev)}};
    std::string payload = learn_msg.dump();
    if (!ipc_.send_only(payload)) {
      otoha::zeroize_string(payload);
      onDisconnect();
    } else {
      otoha::zeroize_string(payload);
      notified_backend = true;
    }
  }

  if (!stats_blocked && cfg_.stats_enabled && should_record && ipc_.is_connected()) {
    J ev = {{"session", st->wire_id_},
            {"chars", chars},
            {"syllables", chars},
            {"source", primary_source},
            {"candidate_index", cv.candidate_index},
            {"input_scheme", cfg_.input_scheme},
            {"keystrokes", cv.keystrokes},
            {"backspaces", cv.backspaces},
            {"aborts", 0},
            {"punct_auto_commit", cv.punct_auto_commit},
            {"tab_cycles", cv.tab_cycles},
            {"tab_rescued", cv.tab_cycles > 0 && primary_source == "otoha_alt"},
            {"hint_shown", cv.saw_hint_shown}};
    if (!ic->program().empty()) ev["app"] = ic->program();
    J msg = {{"type", "commit_stats"}, {"event", std::move(ev)}};
    if (!ipc_.send_only(msg.dump())) {
      onDisconnect();
    } else {
      notified_backend = true;
    }
  }

  if (!body_text.empty() && otoha::has_any_hanzi(body_text)) {
    const bool strong_zh = (st->pending_early_switch_ == -1);
    st->pending_early_switch_ = 0;
    st->app_had_input_ = true;
    reportAppModeEvent(st->active_app_, isSensitive(ic), false, strong_zh);
  }

  if (isContextAllowed(ic) && !final_commit.empty()) {
    const std::string& ctx_text = canonical_all.empty() ? final_commit : canonical_all;
    const std::string app = ic->program();
    const bool is_zh = otoha::has_any_hanzi(body_text);
    otoha_ctx_store_on_commit(ctx_store_, app.data(), app.size(), st->wire_id_, ctx_text.data(),
                              ctx_text.size(), cv.was_top1, is_zh, 0);
  }

  if (isTraceAllowed(ic)) {
    sendTraceCommitFromFsm(ic, st, cv.punct_auto_commit ? "punct_auto_commit" : "candidate", &cv);
  }

  clearSessionPanel(ic, st, !notified_backend);
  ic->commitString(final_commit);
}

void OtohaEngine::reportAbortTelemetry(fcitx::InputContext* ic, OtohaState* st, uint64_t keystrokes,
                                       uint64_t backspaces) {
  sendTraceCommitFromFsm(ic, st, "abort", nullptr, keystrokes, backspaces);
  const bool blocked =
      isSensitive(ic) || cfg_.privacy_mode || cfg_.is_stats_excluded(ic->program());
  if (!blocked && cfg_.stats_enabled && ipc_.is_connected()) {
    J ev = {{"session", st->wire_id_},
            {"keystrokes", keystrokes},
            {"backspaces", backspaces},
            {"aborts", 1},
            {"input_scheme", cfg_.input_scheme}};
    if (!ic->program().empty()) ev["app"] = ic->program();
    J msg = {{"type", "key_telemetry"}, {"event", std::move(ev)}};
    if (!ipc_.send_only(msg.dump())) onDisconnect();
  }
}

void OtohaEngine::selectCandidateByIndex(fcitx::InputContext* ic, size_t global_index,
                                         const std::string& trailing_punct,
                                         bool punct_auto_commit) {
  if (!ic) return;
  auto* st = ic->propertyFor(&factory_);
  if (!st || !st->fsm_) return;
  const OtohaFsmOutcome out = otoha_fsm_select_candidate(
      st->fsm_, global_index, trailing_punct.empty() ? nullptr : trailing_punct.data(),
      trailing_punct.size(), punct_auto_commit);
  handleFsmOutcome(ic, st, out);
}

bool OtohaEngine::forgetCandidateByIndex(fcitx::InputContext* ic, OtohaState* st,
                                         size_t global_index) {
  if (!ic || !st || !st->fsm_) {
    return false;
  }
  OtohaFsmStateSummary sum{};
  if (!otoha_fsm_state_summary(st->fsm_, &sum) || sum.readonly_notice) {
    return false;
  }
  OtohaFsmCandidateView cv{};
  if (!otoha_fsm_candidate_at(st->fsm_, global_index, &cv)) {
    return false;
  }
  std::string py_key = viewToString(cv.learned_pinyin_key);
  std::string word = viewToString(cv.learned_word);
  ZeroizeStringGuard py_guard(py_key);
  ZeroizeStringGuard word_guard(word);
  if (py_key.empty() || word.empty()) {
    return false;
  }
  if (!ensureSynced(true)) {
    return false;
  }
  if (isSensitive(ic) || cfg_.privacy_mode || cfg_.is_app_excluded(ic->program())) {
    return false;
  }
  J msg = {{"type", "forget_learned_entry"}, {"pinyin_key", py_key}, {"word", word}};
  std::string payload = msg.dump();
  std::string reply;
  const otoha::IpcStatus fst =
      ipc_.roundtrip_ex(payload, &reply, otoha::IpcClient::default_sync_timeout_ms());
  otoha::zeroize_string(payload);
  if (fst != otoha::IpcStatus::Ok) {
    otoha::zeroize_string(reply);
    onDisconnect();
    return false;
  }
  bool succeeded = false;
  try {
    J res = J::parse(reply);
    succeeded = res.is_object() && res.value("ok", false);
  } catch (...) {
    ipc_.disconnect(otoha_ipc_disconnect_cooldown_us());
    onDisconnect();
    succeeded = false;
  }
  otoha::zeroize_string(reply);
  if (succeeded) {
    otoha_fsm_on_forget_succeeded(st->fsm_);
    composeAndRender(ic, st, false);
  }
  return succeeded;
}

}  // namespace otoha::fcitx5_addon

#ifdef FCITX_ADDON_FACTORY_V2_BACKWARDS
FCITX_ADDON_FACTORY_V2_BACKWARDS(otoha, otoha::fcitx5_addon::OtohaEngineFactory)
#else
FCITX_ADDON_FACTORY(otoha::fcitx5_addon::OtohaEngineFactory)
#endif
