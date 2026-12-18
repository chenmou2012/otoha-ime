// fcitx5-otoha 无头隔离集成测试：
// 在独立临时配置与模拟 UDS 后端上启动真实 Fcitx5 5.1 Instance 与 testfrontend，
// 加载刚编译的 libotoha.so，验证按键组句、神经下划线、候选翻页、Tab 轮换、
// 以词定字、密码框透传、裸 Shift 切换中英、无模型待机提示与离线保护。
//
// 许可证：GPL-3.0-or-later

#if __has_include(<nlohmann/json.hpp>)
#include <nlohmann/json.hpp>
#else
#include <json.hpp>
#endif

#include <testfrontend_public.h>
#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/eventdispatcher.h>
#include <fcitx-utils/keysym.h>
#include <fcitx-utils/standardpath.h>
#include <fcitx/action.h>
#include <fcitx/addonmanager.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputmethodgroup.h>
#include <fcitx/inputmethodmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>
#include <fcitx/userinterfacemanager.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include <atomic>
#include <cassert>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <mutex>
#include <string>
#include <thread>
#include <type_traits>
#include <unordered_map>
#include <vector>

using J = nlohmann::json;
namespace fs = std::filesystem;

#define OTOHA_CHECK(cond)                                                              \
  do {                                                                                 \
    if (!(cond)) {                                                                     \
      std::cerr << "断言失败 [" << __FILE__ << ":" << __LINE__ << "]: " #cond << "\n"; \
      std::exit(1);                                                                    \
    }                                                                                  \
  } while (0)

namespace {

/// 轻量本地 UDS 模拟 OtohaRuntime：支持正常组句、Tab 轮换与无模型待机响应。
class MockRuntimeServer {
 public:
  explicit MockRuntimeServer(std::string sock_path) : sock_path_(std::move(sock_path)) {}
  ~MockRuntimeServer() { stop(); }

  void start() {
    ::unlink(sock_path_.c_str());
    listen_fd_ = ::socket(AF_UNIX, SOCK_STREAM, 0);
    OTOHA_CHECK(listen_fd_ >= 0);
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::strncpy(addr.sun_path, sock_path_.c_str(), sizeof(addr.sun_path) - 1);
    OTOHA_CHECK(::bind(listen_fd_, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0);
    OTOHA_CHECK(::listen(listen_fd_, 8) == 0);
    running_.store(true);
    thread_ = std::thread([this]() { serveLoop(); });
  }

  void stop() {
    if (!running_.exchange(false)) return;
    int cfd = active_client_fd_.exchange(-1);
    if (cfd >= 0) {
      ::shutdown(cfd, SHUT_RDWR);
    }
    if (listen_fd_ >= 0) {
      ::shutdown(listen_fd_, SHUT_RDWR);
      ::close(listen_fd_);
      listen_fd_ = -1;
    }
    if (thread_.joinable()) thread_.join();
    ::unlink(sock_path_.c_str());
  }

  void setStandby(bool standby) { standby_.store(standby); }
  void setSmartNumberPunct(bool enabled) {
    smart_number_punct_.store(enabled);
    config_version_.fetch_add(1);
  }
  void setBracePunctMode(int mode) {
    brace_punct_mode_.store(mode);
    config_version_.fetch_add(1);
  }
  void setVerticalNav(bool vertical) {
    vertical_nav_.store(vertical);
    config_version_.fetch_add(1);
  }
  void setStatsExcludeEmptyProgram(bool enabled) {
    stats_exclude_testapp_.store(enabled);
    config_version_.fetch_add(1);
  }
  void setPrivacyMode(bool enabled) {
    privacy_mode_.store(enabled);
    config_version_.fetch_add(1);
  }
  void setLearningEnabled(bool enabled) {
    learning_enabled_.store(enabled);
    config_version_.fetch_add(1);
  }
  void setTraceCaptureActive(bool enabled) {
    trace_capture_active_.store(enabled);
    config_version_.fetch_add(1);
  }
  void setComposeDelayMs(int ms) { compose_delay_ms_.store(ms); }
  void setCorruptNextCompose(bool corrupt) { corrupt_next_compose_.store(corrupt); }
  int commitStatsCount() const { return commit_stats_count_.load(); }
  int commitLearnCount() const { return commit_learn_count_.load(); }
  int forgetLearnedCount() const { return forget_learned_count_.load(); }
  int composeTraceCount() const { return compose_trace_count_.load(); }
  int traceCommitCount() const { return trace_commit_count_.load(); }
  J lastComposeTrace() const {
    std::lock_guard<std::mutex> lk(mu_);
    return last_compose_trace_;
  }
  J lastTraceCommit() const {
    std::lock_guard<std::mutex> lk(mu_);
    return last_trace_commit_;
  }

  struct RecordedAppModeEvent {
    std::string app;
    std::string mode;
    bool strong = false;
  };
  void setLearnedAppMode(const std::string& app, const std::string& mode) {
    std::lock_guard<std::mutex> lk(mu_);
    learned_app_modes_[app] = mode;
  }
  std::vector<RecordedAppModeEvent> appModeEvents() const {
    std::lock_guard<std::mutex> lk(mu_);
    return app_mode_events_;
  }

 private:
  void serveLoop() {
    while (running_.load()) {
      int cfd = ::accept(listen_fd_, nullptr, nullptr);
      if (cfd < 0) break;
      active_client_fd_.store(cfd);
      handleClient(cfd);
      active_client_fd_.store(-1);
      ::close(cfd);
    }
  }

  void handleClient(int fd) {
    std::string buf;
    char tmp[1024];
    while (running_.load()) {
      ssize_t n = ::read(fd, tmp, sizeof(tmp));
      if (n <= 0) break;
      buf.append(tmp, static_cast<size_t>(n));
      size_t pos = 0;
      while ((pos = buf.find('\n')) != std::string::npos) {
        std::string line = buf.substr(0, pos);
        buf.erase(0, pos + 1);
        if (line.empty()) continue;
        J req;
        try {
          req = J::parse(line);
        } catch (...) {
          continue;
        }
        const std::string type = req.value("type", "");
        auto make_config = [&]() -> J {
          return J{{"enabled", true},
                   {"input_scheme", "full_pinyin"},
                   {"scheme_uses_semicolon", false},
                   {"sentence_cycle_key", "tab"},
                   {"sentence_cycle_hint_delay_ms", 400},
                   {"punct_auto_commit", true},
                   {"punct_auto_commit_keys", {",", ".", ";", ":", "!", "?", "\\", "^"}},
                   {"smart_number_punct", smart_number_punct_.load()},
                   {"brace_punct_mode",
                    brace_punct_mode_.load() == 1
                        ? "double_corner"
                        : (brace_punct_mode_.load() == 2 ? "halfwidth" : "corner")},
                   {"comma_period_paging", false},
                   {"select_char_brackets", true},
                   {"candidate_nav_mode", vertical_nav_.load() ? "vertical" : "horizontal"},
                   {"candidate_page_size", 5},
                   {"inline_preedit", false},
                   {"candidate_underline", true},
                   {"tools_enabled", {{"calculator", true}, {"unicode", true}}},
                   {"stats_enabled", true},
                   {"learning_enabled", learning_enabled_.load()},
                   {"privacy_mode", privacy_mode_.load()},
                   {"trace_capture_active",
                    trace_capture_active_.load() && !privacy_mode_.load()},
                   {"auto_app_mode_enabled", true},
                   {"app_mode_overrides", J::object()},
                   {"excluded_apps", J::array()},
                   {"stats_excluded_apps",
                    stats_exclude_testapp_.load() ? J::array({"testapp"}) : J::array()}};
        };
        if (type == "get_config") {
          J rep = {
              {"type", "config"},
              {"config_version", config_version_.load()},
              {"config", make_config()},
          };
          sendLine(fd, rep.dump());
        } else if (type == "compose") {
          if (req.contains("trace_context") && req["trace_context"].is_object()) {
            compose_trace_count_.fetch_add(1);
            std::lock_guard<std::mutex> lk(mu_);
            last_compose_trace_ = req["trace_context"];
          }
          const int delay_ms = compose_delay_ms_.load();
          if (delay_ms > 0) {
            std::this_thread::sleep_for(std::chrono::milliseconds(delay_ms));
          }
          if (corrupt_next_compose_.exchange(false)) {
            sendLine(fd, "{not-valid-json");
            continue;
          }
          const std::string raw = req.value("raw", "");
          const size_t cycle = req.value("cycle_index", size_t(0));
          const uint64_t sid = req.value("session", uint64_t(0));
          const uint64_t rid = req.value("request", uint64_t(0));
          const uint64_t cur_ver = config_version_.load();
          const uint64_t cli_ver = req.value("client_config_version", uint64_t(0));
          if (standby_.load()) {
            J rep = {{"version", 1},
                     {"session", sid},
                     {"request", rid},
                     {"candidates", J::array()},
                     {"sentence_count", 0},
                     {"hint_eligible", false},
                     {"hint_delay_ms", 400},
                     {"is_partial", false},
                     {"elapsed_ms", 0.5},
                     {"error", "no_model"},
                     {"config_version", cur_ver}};
            sendLine(fd, rep.dump());
          } else {
            J cands;
            if (raw == "=fh") {
              cands = J::array({
                  {{"text", "「"},
                   {"comment", "左单直角引号"},
                   {"preedit", "=fh"},
                   {"start", 0},
                   {"end", raw.size()},
                   {"source", "otoha_tool"},
                   {"underline_bytes", 0}},
                  {{"text", "」"},
                   {"comment", "右单直角引号"},
                   {"preedit", "=fh"},
                   {"start", 0},
                   {"end", raw.size()},
                   {"source", "otoha_tool"},
                   {"underline_bytes", 0}},
              });
            } else if (raw == "yy") {
              if (!yinyu_forgotten_.load()) {
                cands = J::array({
                    {{"text", "音羽"},
                     {"comment", ""},
                     {"preedit", "yin yu"},
                     {"start", 0},
                     {"end", raw.size()},
                     {"source", "otoha_lex"},
                     {"underline_bytes", 0},
                     {"learned_pinyin_key", "yin yu"},
                     {"learned_word", "音羽"}},
                    {{"text", "银鱼"},
                     {"comment", ""},
                     {"preedit", "yin yu"},
                     {"start", 0},
                     {"end", raw.size()},
                     {"source", "otoha_lex"},
                     {"underline_bytes", 0}},
                });
              } else {
                cands = J::array({
                    {{"text", "银鱼"},
                     {"comment", ""},
                     {"preedit", "yin yu"},
                     {"start", 0},
                     {"end", raw.size()},
                     {"source", "otoha_lex"},
                     {"underline_bytes", 0}},
                });
              }
            } else {
              const std::string first_text = (cycle == 0) ? "我是中国人" : "我市中规人";
              const std::string first_src = (cycle == 0) ? "otoha" : "otoha_alt";
              cands = J::array({
                  {{"text", first_text},
                   {"comment", cycle == 0 ? "" : "2/2"},
                   {"preedit", raw},
                   {"start", 0},
                   {"end", raw.size()},
                   {"source", first_src},
                   {"underline_bytes", first_text.size()}},
                  {{"text", "我是"},
                   {"comment", ""},
                   {"preedit", raw},
                   {"start", 0},
                   {"end", std::min<size_t>(2, raw.size())},
                   {"source", "otoha_word"},
                   {"underline_bytes", std::string("我是").size()}},
              });
            }
            std::string disp_pre = raw;
            size_t prev_cut = raw.empty() ? 0 : (raw.size() - 1);
            if (raw == "wshizgr") {
              disp_pre = "w'shi'z'g'r";
              prev_cut = 6;
            } else if (raw == "jbtm") {
              disp_pre = "jin'tian";
              prev_cut = 2;
            } else if (raw == "jb") {
              disp_pre = "jin";
              prev_cut = 0;
            }
            J rep = {{"version", 1},
                     {"session", sid},
                     {"request", rid},
                     {"candidates", cands},
                     {"display_preedit", disp_pre},
                     {"prev_syllable_cut", prev_cut},
                     {"sentence_count", 2},
                     {"hint_eligible", false},
                     {"hint_delay_ms", 400},
                     {"is_partial", false},
                     {"elapsed_ms", 1.0},
                     {"error", nullptr},
                     {"config_version", cur_ver}};
            if (cli_ver != cur_ver) {
              rep["config"] = make_config();
            }
            sendLine(fd, rep.dump());
          }
        } else if (type == "commit_stats") {
          commit_stats_count_.fetch_add(1);
        } else if (type == "commit_learn") {
          commit_learn_count_.fetch_add(1);
        } else if (type == "trace_commit") {
          trace_commit_count_.fetch_add(1);
          std::lock_guard<std::mutex> lk(mu_);
          last_trace_commit_ = req;
        } else if (type == "forget_learned_entry") {
          forget_learned_count_.fetch_add(1);
          if (req.value("pinyin_key", "") == "yin yu" && req.value("word", "") == "音羽") {
            yinyu_forgotten_.store(true);
          }
          J rep = {{"type", "forget_learned_entry"}, {"ok", true}, {"removed", true}};
          sendLine(fd, rep.dump());
        } else if (type == "app_mode_query") {
          const std::string app = req.value("app", "");
          std::string mode = "zh";
          std::string src = "default";
          {
            std::lock_guard<std::mutex> lk(mu_);
            auto mit = manual_app_modes_.find(app);
            if (!privacy_mode_.load() && mit != manual_app_modes_.end()) {
              mode = mit->second;
              src = "manual";
            } else {
              auto it = learned_app_modes_.find(app);
              if (it != learned_app_modes_.end()) {
                mode = it->second;
                src = "learned";
              }
            }
          }
          J rep = {{"type", "app_mode_query"}, {"mode", mode}, {"source", src}};
          sendLine(fd, rep.dump());
        } else if (type == "app_mode_manual") {
          if (!privacy_mode_.load()) {
            std::lock_guard<std::mutex> lk(mu_);
            manual_app_modes_[req.value("app", "")] = req.value("mode", "zh");
          }
        } else if (type == "app_mode_event") {
          std::lock_guard<std::mutex> lk(mu_);
          app_mode_events_.push_back(
              {req.value("app", ""), req.value("mode", ""), req.value("strong", false)});
        }
      }
    }
  }

  static void sendLine(int fd, std::string s) {
    s.push_back('\n');
    size_t off = 0;
    while (off < s.size()) {
      ssize_t w = ::send(fd, s.data() + off, s.size() - off, MSG_NOSIGNAL);
      if (w <= 0) break;
      off += static_cast<size_t>(w);
    }
  }

  std::string sock_path_;
  int listen_fd_ = -1;
  std::atomic<int> active_client_fd_{-1};
  std::atomic<bool> running_{false};
  std::atomic<bool> standby_{false};
  std::atomic<int> compose_delay_ms_{0};
  std::atomic<bool> corrupt_next_compose_{false};
  std::atomic<bool> smart_number_punct_{true};
  std::atomic<int> brace_punct_mode_{0};
  std::atomic<bool> vertical_nav_{false};
  std::atomic<bool> stats_exclude_testapp_{false};
  std::atomic<bool> privacy_mode_{false};
  std::atomic<bool> learning_enabled_{true};
  std::atomic<bool> trace_capture_active_{false};
  std::atomic<int> commit_stats_count_{0};
  std::atomic<int> commit_learn_count_{0};
  std::atomic<int> forget_learned_count_{0};
  std::atomic<int> compose_trace_count_{0};
  std::atomic<int> trace_commit_count_{0};
  std::atomic<bool> yinyu_forgotten_{false};
  std::atomic<uint64_t> config_version_{1};
  mutable std::mutex mu_;
  J last_compose_trace_;
  J last_trace_commit_;
  std::unordered_map<std::string, std::string> learned_app_modes_;
  std::unordered_map<std::string, std::string> manual_app_modes_;
  std::vector<RecordedAppModeEvent> app_mode_events_;
  std::thread thread_;
};

void copyFile(const fs::path& src, const fs::path& dst) {
  fs::create_directories(dst.parent_path());
  fs::copy_file(src, dst, fs::copy_options::overwrite_existing);
}

void writeFile(const fs::path& dst, const std::string& content) {
  fs::create_directories(dst.parent_path());
  std::ofstream out(dst);
  out << content;
}

}  // namespace

int runMultiImShiftRegressionTest();

int main(int argc, char** cli_argv) {
  if (argc >= 2 && std::string(cli_argv[1]) == "--multi") {
    return runMultiImShiftRegressionTest();
  }
  const fs::path root =
      fs::temp_directory_path() / ("otoha-fcitx5-test-" + std::to_string(::getpid()));
  fs::remove_all(root);
  const fs::path data_dir = root / "share";
  const fs::path cfg_dir = root / "config";
  const fs::path addon_dir = root / "lib";
  const fs::path sock_path = root / "worker.sock";

  // 组装隔离的 Fcitx5 插件与输入法清单，绝不触碰宿主桌面。
  copyFile(fs::path(OTOHA_TEST_BUILD_DIR) / "libotoha.so", addon_dir / "libotoha.so");
  copyFile(fs::path(OTOHA_TEST_SOURCE_DIR) / "otoha-addon.conf",
           data_dir / "fcitx5/addon/otoha.conf");
  copyFile(fs::path(OTOHA_TEST_SOURCE_DIR) / "otoha-im.conf",
           data_dir / "fcitx5/inputmethod/otoha.conf");
  writeFile(data_dir / "fcitx5/addon/testfrontend.conf",
            "[Addon]\nName=TestFrontend\nCategory=Frontend\nLibrary=libtestfrontend\nType=SharedLibrary\n");
  writeFile(data_dir / "fcitx5/addon/testui.conf",
            "[Addon]\nName=TestUI\nCategory=UI\nLibrary=libtestui\nType=SharedLibrary\n");
  writeFile(cfg_dir / "fcitx5/profile",
            "[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=otoha\n\n"
            "[Groups/0/Items/0]\nName=otoha\nLayout=\n\n"
            "[GroupOrder]\n0=Default\n");

  // 合并系统自带 testfrontend / testui 所在目录（兼容 Arch / Fedora / Debian 多架构路径）与本次编译目录
  const std::string addon_dirs = addon_dir.string() +
                                 ":/usr/lib/fcitx5:/usr/lib64/fcitx5"
                                 ":/usr/lib/x86_64-linux-gnu/fcitx5"
                                 ":/usr/lib/aarch64-linux-gnu/fcitx5";
  const std::string data_dirs = data_dir.string() + ":/usr/share";
  ::setenv("FCITX_ADDON_DIRS", addon_dirs.c_str(), 1);
  ::setenv("XDG_DATA_DIRS", data_dirs.c_str(), 1);
  ::setenv("XDG_DATA_HOME", (root / "xdg_data").c_str(), 1);
  ::setenv("XDG_CONFIG_HOME", cfg_dir.c_str(), 1);
  ::setenv("OTOHA_WORKER_SOCKET", sock_path.c_str(), 1);
  // 隔离无头测试：禁止拉起宿主机真实 otoha-runtime 或弹出桌面系统通知
  ::setenv("OTOHA_NO_AUTOSTART", "1", 1);
  ::setenv("OTOHA_NO_NOTIFY", "1", 1);

  MockRuntimeServer server(sock_path.string());
  server.start();

  char arg0[] = "test_fcitx5_otoha";
  char arg1[] = "--disable=all";
  char arg2[] = "--enable=testfrontend,testui,otoha";
  char* argv[] = {arg0, arg1, arg2, nullptr};

  fcitx::Instance instance(3, argv);
  instance.addonManager().registerDefaultLoader(nullptr);
  fcitx::EventDispatcher dispatcher;
  dispatcher.attach(&instance.eventLoop());

  bool all_passed = false;
  dispatcher.schedule([&]() {
    auto* testfrontend = instance.addonManager().addon("testfrontend", true);
    OTOHA_CHECK(testfrontend != nullptr);

    auto uuid = testfrontend->call<fcitx::ITestFrontend::createInputContext>("testapp");
    auto* ic = instance.inputContextManager().findByUUID(uuid);
    OTOHA_CHECK(ic != nullptr);
    ic->focusIn();
    OTOHA_CHECK(instance.inputMethod(ic) == "otoha");

    // 1. 即使应用声明支持 Preedit，默认关闭行内预编辑以固定候选框位置；全拼显示 `'` 分隔原串不补全，保留神经下划线
    ic->setCapabilityFlags(fcitx::CapabilityFlag::Preedit);
    for (char ch : std::string("wshizgr")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    OTOHA_CHECK(ic->inputPanel().clientPreedit().empty());
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "w'shi'z'g'r");
    OTOHA_CHECK(ic->inputPanel().auxUp().empty());
    auto clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && !clist->empty());
    OTOHA_CHECK(clist->label(0).toString() == "1 ");
    OTOHA_CHECK(clist->candidate(0).text().toString() == "我是中国人");
    OTOHA_CHECK(clist->candidate(0).text().formatAt(0).test(fcitx::TextFormatFlag::Underline));

    // Tab 轮换至第二整句「我市中规人」（Fcitx5 5.1.7 无独立 comment 字段，注释回退拼接至候选文本尾部）
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Tab), false);
    clist = ic->inputPanel().candidateList();
    const std::string expected_cycled =
        std::is_constructible_v<fcitx::DisplayOnlyCandidateWord, fcitx::Text, fcitx::Text>
            ? "我市中规人"
            : "我市中规人 2/2";
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == expected_cycled);

    // 空格上屏
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我市中规人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    OTOHA_CHECK(ic->inputPanel().empty());

    // 1.5 双拼预编辑 + Ctrl+BackSpace 按音节退格校验
    for (char ch : std::string("jbtm")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    OTOHA_CHECK(ic->inputPanel().clientPreedit().empty());
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "jin'tian");
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 8);
    OTOHA_CHECK(ic->inputPanel().auxUp().empty());
    // 第一次 Ctrl+BackSpace 删掉整个 `tm`（保留 `jb` -> `jin`），第二次删掉 `jb` 清空面板
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_BackSpace, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "jin");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_BackSpace, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(ic->inputPanel().empty());
    ic->setCapabilityFlags(fcitx::CapabilityFlags{});

    // 1.6 数字后智能半角标点（默认开启：`3` + `.` -> `.`，`2` + Shift + `:` -> `:`；非数字后 `.` -> `。`）
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_3), false));
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>(".");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_period), false);
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_2), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>(":");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_colon, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("。");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_period), false);

    // 1.7 组句中途输入英文符号 `@` / 大写字母 `A` / 数字 `0` 不再被吞掉，直接顶屏上字
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人@");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_at, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人A");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_A, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人0");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_0), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>(".");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_period), false);

    // 1.8 关闭 `smart_number_punct` 开关后，数字后 `.` 恢复输出中文句号 `。`
    server.setSmartNumberPunct(false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_3), false));
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("。");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_period), false);
    server.setSmartNumberPunct(true);

    // 1.9 竖排模式下左右方向键、Home/End、中部插入与 Delete 预编辑光标编辑
    server.setVerticalNav(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    for (char ch : std::string("wshzgr")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    // 左移 3 格到 `wsh|zgr`，插入 `i` -> `wshizgr`，预编辑转为 `w'shi'z'g'r` 且光标落在 `w'shi|`（偏移 5）
    for (int i = 0; i < 3; ++i) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Left), false);
    }
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 3);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_i), false);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "w'shi'z'g'r");
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 5);
    // Home 跳至段首，Delete 删除首字母 `w`，End 跳回末尾
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Home), false);
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 0);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Delete), false);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "shizgr");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_End), false);
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 6);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 双拼 `jbtm` 在末尾展示展开全拼 `jin'tian`，左移进入中部时自动切回原码 `jbt|m` 避免光标错位
    for (char ch : std::string("jbtm")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "jin'tian");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Left), false);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "jbtm");
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 3);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Right), false);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "jin'tian");
    OTOHA_CHECK(ic->inputPanel().preedit().cursor() == 8);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    server.setVerticalNav(false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 1.10 Ctrl+. 快速切换半角标点与中文标点（空输入直通半角，组句中输出候选 + 半角标点）
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_period, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_comma), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人,");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_comma), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_period, fcitx::KeyState::Ctrl), false);

    // 1.11 小键盘选词 KP_1 与 KP_0 顶屏
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_KP_1), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人0");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_KP_0), false);

    // 1.12 仅排除统计的应用（stats_excluded_apps）：照常输出中文候选与习惯学习，仅拦截 commit_stats
    server.setStatsExcludeEmptyProgram(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    // 等待异步 commit_stats / commit_learn 消费稳定后记录基线计数
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    const int stats_before = server.commitStatsCount();
    const int learn_before = server.commitLearnCount();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.commitStatsCount() == stats_before);
    OTOHA_CHECK(server.commitLearnCount() == learn_before + 1);
    server.setStatsExcludeEmptyProgram(false);

    // 1.13 全局隐私模式（privacy_mode）：照常输出中文候选，但同时拦截 commit_stats 与 commit_learn
    server.setPrivacyMode(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    const int priv_stats_before = server.commitStatsCount();
    const int priv_learn_before = server.commitLearnCount();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.commitStatsCount() == priv_stats_before);
    OTOHA_CHECK(server.commitLearnCount() == priv_learn_before);
    server.setPrivacyMode(false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 1.14 候选栏原地快捷键遗忘：Ctrl+Delete 删除带自学习标记的首选并即刻重刷；Shift+Delete 对普通词安全忽略
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_y), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_y), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == "音羽");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Delete, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(server.forgetLearnedCount() == 1);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == "银鱼");
    // 普通系统词条按 Shift+Delete 绝不误删、不发 IPC、不破坏编码
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Delete, fcitx::KeyState::Shift), false);
    OTOHA_CHECK(server.forgetLearnedCount() == 1);
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "yy");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 1.15 加密输入诊断语料采集门控：默认关闭时零追踪；开启后随 compose/commit 上报，
    // 遇到隐私模式或排除应用必须严格零上报。
    OTOHA_CHECK(server.composeTraceCount() == 0);
    OTOHA_CHECK(server.traceCommitCount() == 0);
    server.setTraceCaptureActive(true);
    // 先发一次组句拉取最新配置（trace_capture_active = true）
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    const int tc_base = server.composeTraceCount();
    const int tcommit_base = server.traceCommitCount();

    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    // 每轮在首键冻结句首上下文时附带 1 次 trace_context，提交时发 1 次 trace_commit
    OTOHA_CHECK(server.composeTraceCount() == tc_base + 1);
    OTOHA_CHECK(server.traceCommitCount() == tcommit_base + 1);
    {
      const J tc = server.lastComposeTrace();
      OTOHA_CHECK(tc.contains("arbitration_rule"));
      OTOHA_CHECK(tc.contains("ring_history_before"));
      OTOHA_CHECK(tc.contains("ring_history_after"));
      OTOHA_CHECK(tc.contains("draft_state_after"));
      const J ev = server.lastTraceCommit().value("event", J::object());
      OTOHA_CHECK(ev.value("commit_kind", "") == "candidate");
      OTOHA_CHECK(ev.value("committed_text", "") == "我是中国人");
    }

    // 中止（Esc）上报 abort
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.traceCommitCount() == tcommit_base + 2);
    OTOHA_CHECK(server.lastTraceCommit().value("event", J::object()).value("commit_kind", "") ==
                "abort");

    // 组句中按 CapsLock / 裸 Shift 提交原始拼音并上报 raw_ascii，防止诊断事件丢弃
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("wo");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Caps_Lock), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.traceCommitCount() == tcommit_base + 3);
    {
      const J ev = server.lastTraceCommit().value("event", J::object());
      OTOHA_CHECK(ev.value("commit_kind", "") == "raw_ascii");
      OTOHA_CHECK(ev.value("committed_text", "") == "wo");
    }

    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("wo");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.traceCommitCount() == tcommit_base + 4);
    {
      const J ev = server.lastTraceCommit().value("event", J::object());
      OTOHA_CHECK(ev.value("commit_kind", "") == "raw_ascii");
      OTOHA_CHECK(ev.value("committed_text", "") == "wo");
    }
    // 切回中文模式
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);

    // 组句中失焦（focusOut -> deactivate）上报 focus_out，不留悬挂诊断回合
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    ic->focusOut();
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.traceCommitCount() == tcommit_base + 5);
    OTOHA_CHECK(server.lastTraceCommit().value("event", J::object()).value("commit_kind", "") ==
                "focus_out");
    ic->focusIn();

    // 排除统计应用（testapp）时即使 trace_capture_active=true 也绝不上报 trace_context 或 trace_commit
    server.setStatsExcludeEmptyProgram(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    const int tc_ex = server.composeTraceCount();
    const int tcommit_ex = server.traceCommitCount();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    OTOHA_CHECK(server.composeTraceCount() == tc_ex);
    OTOHA_CHECK(server.traceCommitCount() == tcommit_ex);
    server.setStatsExcludeEmptyProgram(false);

    // 关闭采集恢复默认态
    server.setTraceCaptureActive(false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));

    // 2. `[` 以词定字：键入 wo，按 `[` 上屏首字「我」
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_bracketleft),
                                                       false);

    // 3. 标点一键顶屏：键入 wo，按 `,` 输出「我是中国人，」
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人，");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_comma), false);

    // 3.5 协议冒号智能半角（`https` + Enter + `:` -> `:`；普通拼音 `wo` + Enter + `:` -> `：`）与失焦引号复位
    for (char ch : std::string("https")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("https");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Return), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>(":");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_colon, fcitx::KeyState::Shift), false);

    for (char ch : std::string("wo")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("wo");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Return), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("：");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_colon, fcitx::KeyState::Shift), false);

    // 打出一个左双引号后失焦重入，再次按 `"` 必须复位为左双引号 `“` 而非右引号 `”`
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("“");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);
    ic->focusOut();
    ic->focusIn();
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("“");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);

    // 3.5.1 宿主在提交左引号后发出 reset()，不应破坏成对引号状态，且真实 Shift+" 抬起不误切英文
    ic->focusOut();
    ic->focusIn();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("“");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    ic->reset();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("”");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    // 确认仍停留在中文态（键入字母会被输入法拦截组句，随后 Esc 清空）
    OTOHA_CHECK(testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_w), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 3.5.2 引号内按裸 Shift 切英文再切回中文（`“Word”` 场景），右引号必须正常闭合
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("“");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_w), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("”");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_quotedbl, fcitx::KeyState::Shift), false);

    // 3.5.3 上游插件在 PreInputMethod 阶段截留 Shift+组合键时，松开 Shift 不应误切到英文态
    {
      auto intercept_watcher = instance.watchEvent(
          fcitx::EventType::InputContextKeyEvent, fcitx::EventWatcherPhase::PreInputMethod,
          [](fcitx::Event& ev) {
            auto& key_ev = static_cast<fcitx::KeyEvent&>(ev);
            if (!key_ev.isRelease() && key_ev.key().sym() == FcitxKey_exclam) {
              key_ev.filterAndAccept();
            }
          });
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_Shift_L), false);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_exclam, fcitx::KeyState::Shift), false);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
      OTOHA_CHECK(testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
          uuid, fcitx::Key(FcitxKey_w), false));
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    }

    // 3.5.4 CapsLock 开启态下字母与标点统一直通不转全角；组句中按 CapsLock 提交原编码并放行
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_comma, fcitx::KeyState::CapsLock), false));
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_period, fcitx::KeyState::CapsLock), false));
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_a, fcitx::KeyState::CapsLock), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("wo");
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_Caps_Lock), false));

    // 3.5.5 默认横排候选模式下 Home / End / Ctrl+Left / Ctrl+Right 移动预编辑光标原地修改拼写
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Home), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    // 此时 raw_ 变为 "wo"，Ctrl+Right 移至末尾，Ctrl+Left 退回中间再 End 回末尾，Enter 上屏验证
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Right, fcitx::KeyState::Ctrl), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Left, fcitx::KeyState::Ctrl), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_End), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("wo");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Return), false);

    // 3.5.5b 多音节下 Ctrl+Left / Ctrl+Right 按音节边界跳转并在边界处原地插入
    for (char ch : std::string("wshizgr")) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false);
    }
    OTOHA_CHECK(ic->inputPanel().preedit().toString() == "w'shi'z'g'r");
    // 4 次 Ctrl+Left 从末尾(7)依次跨过 r(6) / g(5) / z(4) / shi(1) 落到 'w' 之后
    for (int i = 0; i < 4; ++i) {
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_Left, fcitx::KeyState::Ctrl), false);
    }
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("woshizgr");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Return), false);

    // 3.5.6 状态栏中英文与全/半角标点快捷开关：可点击切换且与键盘状态实时同步
    {
      auto* mode_act = instance.userInterfaceManager().lookupAction("otoha-ascii-mode");
      auto* punct_act = instance.userInterfaceManager().lookupAction("otoha-punct-mode");
      OTOHA_CHECK(mode_act != nullptr);
      OTOHA_CHECK(punct_act != nullptr);
      OTOHA_CHECK(mode_act->shortText(ic) == "中文模式");
      OTOHA_CHECK(punct_act->shortText(ic) == "全角中文标点");

      // 点击切至半角标点后，按逗号直接透传；再点回全角中文标点恢复映射
      punct_act->activate(ic);
      OTOHA_CHECK(punct_act->shortText(ic) == "半角英文标点");
      OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
          uuid, fcitx::Key(FcitxKey_comma), false));
      punct_act->activate(ic);
      OTOHA_CHECK(punct_act->shortText(ic) == "全角中文标点");

      // 点击切至英文模式后字母直通，再点回中文模式恢复组句
      mode_act->activate(ic);
      OTOHA_CHECK(mode_act->shortText(ic) == "英文模式");
      OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
          uuid, fcitx::Key(FcitxKey_w), false));
      mode_act->activate(ic);
      OTOHA_CHECK(mode_act->shortText(ic) == "中文模式");
    }

    // 3.55 Shift+[ / Shift+] 直角引号映射（单直角 / 双直角 / 半角透传）与 =fh 符号面板数字选词
    {
      testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("「");
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_braceleft, fcitx::KeyState::Shift), false);
      testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("」");
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_braceright, fcitx::KeyState::Shift), false);

      // 切换为双直角引号模式（通过一次 compose 热同步配置）
      server.setBracePunctMode(1);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
      testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("『");
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_braceleft, fcitx::KeyState::Shift), false);
      testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("』");
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(
          uuid, fcitx::Key(FcitxKey_braceright, fcitx::KeyState::Shift), false);

      // 还原为默认单直角引号模式，并验证 `=fh` 符号面板按数字 2 选词上屏 `」`
      server.setBracePunctMode(0);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_equal), false);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_f), false);
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_h), false);
      testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("」");
      testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_2), false);
    }

    // 3.6 按应用自动切换初始中英文、5 秒强纠偏与 10 分钟手动留存
    server.setLearnedAppMode("alacritty", "en");
    auto uuid_term = testfrontend->call<fcitx::ITestFrontend::createInputContext>("alacritty");
    auto* ic_term = instance.inputContextManager().findByUUID(uuid_term);
    OTOHA_CHECK(ic_term != nullptr);
    ic->focusOut();
    ic_term->focusIn();
    // 切入已学习为英文的应用后，按键直通并统计英文回合
    for (char ch : std::string("git")) {
      OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
          uuid_term, fcitx::Key(static_cast<fcitx::KeySym>(ch)), false));
    }
    OTOHA_CHECK(!testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid_term, fcitx::Key(FcitxKey_Return), false));
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    {
      auto evs = server.appModeEvents();
      bool saw_en = false;
      for (const auto& e : evs) {
        if (e.app == "alacritty" && e.mode == "en" && !e.strong) saw_en = true;
      }
      OTOHA_CHECK(saw_en);
    }
    // 再次切入 alacritty 并在 5 秒内裸 Shift 切回中文且上屏汉字，应上报强中文纠偏并保留手动状态 10 分钟
    ic_term->focusOut();
    ic_term->focusIn();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid_term, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid_term, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid_term, fcitx::Key(FcitxKey_w), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid_term, fcitx::Key(FcitxKey_o), false);
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid_term, fcitx::Key(FcitxKey_space),
                                                       false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    {
      auto evs = server.appModeEvents();
      bool saw_strong_zh = false;
      for (const auto& e : evs) {
        if (e.app == "alacritty" && e.mode == "zh" && e.strong) saw_strong_zh = true;
      }
      OTOHA_CHECK(saw_strong_zh);
    }
    // 10 分钟留存期内重新聚焦 alacritty，应维持用户手动切出的中文态而非弹回英文
    ic_term->focusOut();
    ic_term->focusIn();
    OTOHA_CHECK(testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid_term, fcitx::Key(FcitxKey_w), false));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid_term, fcitx::Key(FcitxKey_Escape),
                                                       false);
    ic_term->focusOut();
    testfrontend->call<fcitx::ITestFrontend::destroyInputContext>(uuid_term);
    ic->focusIn();

    // 4. 密码框透传保护：设 Password 标志后按键不被拦截
    ic->setCapabilityFlags(fcitx::CapabilityFlag::Password);
    bool handled = testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_a), false);
    OTOHA_CHECK(!handled);
    ic->setCapabilityFlags(fcitx::CapabilityFlags{});

    // 5. 无模型待机提示态：拦截空格防误上屏，Enter 直出英文
    server.setStandby(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_n), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_i), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString().starts_with("Otoha 未安装模型包"));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_space), false);
    OTOHA_CHECK(!ic->inputPanel().empty());
    testfrontend->call<fcitx::ITestFrontend::pushCommitExpectation>("ni");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Return), false);

    // 5.5 高负载慢推理不误报离线；触发安全阀超时显示「响应繁忙」且 0 ms 无冷却恢复
    server.setStandby(false);
    ::unsetenv("OTOHA_SYNC_TIMEOUT_MS");
    server.setComposeDelayMs(200);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == "我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    ::setenv("OTOHA_SYNC_TIMEOUT_MS", "80", 1);
    server.setComposeDelayMs(260);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString().starts_with("OtohaRuntime 响应繁忙"));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 后端恢复速度后，无任何睡眠直接敲下一键即可立刻恢复正常组句（证明无 1 秒冷却雪崩）
    server.setComposeDelayMs(0);
    ::unsetenv("OTOHA_SYNC_TIMEOUT_MS");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == "我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 5.6 服务端返回损坏 JSON 时主动断开错位连接并显示离线提示，冷却后自动重连恢复正常组句
    server.setCorruptNextCompose(true);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString().starts_with("OtohaRuntime 离线"));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(300));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_w), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString() == "我是中国人");
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);

    // 6. 守护进程离线保护：停止 mock 后端，显示「OtohaRuntime 离线」且按 Esc 清空
    server.stop();
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_h), false);
    clist = ic->inputPanel().candidateList();
    OTOHA_CHECK(clist && clist->candidate(0).text().toString().starts_with("OtohaRuntime 离线"));
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Escape), false);
    OTOHA_CHECK(ic->inputPanel().empty());

    // 7. 裸 Shift 短按切换英文模式后按键直通
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(uuid, fcitx::Key(FcitxKey_Shift_L), false);
    testfrontend->call<fcitx::ITestFrontend::keyEvent>(
        uuid, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    bool handled_en = testfrontend->call<fcitx::ITestFrontend::sendKeyEvent>(
        uuid, fcitx::Key(FcitxKey_a), false);
    OTOHA_CHECK(!handled_en);

    testfrontend->call<fcitx::ITestFrontend::destroyInputContext>(uuid);
    all_passed = true;
    instance.exit();
  });

  instance.exec();
  server.stop();
  fs::remove_all(root);
  if (!all_passed) {
    std::cerr << "fcitx5-otoha 单输入法集成测试未完成\n";
    return 1;
  }
  std::cout << "fcitx5-otoha 单输入法集成测试通过！\n";
  return 0;
}

// =========================================================================
// 多输入法回归测试（testim + otoha + 默认 AltTriggerKeys=Shift_L）：
// 在独立进程中启动真实 Fcitx5 5.1 实例，验证彻底消除 En ↔ 英 死循环、
// 251–500ms 左 Shift 误触与一键英→音脱困。
// =========================================================================
int runMultiImShiftRegressionTest() {
  const fs::path multi_root =
      fs::temp_directory_path() / ("otoha-fcitx5-multi-test-" + std::to_string(::getpid()));
  fs::remove_all(multi_root);
  const fs::path multi_data = multi_root / "share";
  const fs::path multi_cfg = multi_root / "config";
  const fs::path multi_addon = multi_root / "lib";
  const fs::path multi_sock = multi_root / "worker.sock";

  copyFile(fs::path(OTOHA_TEST_BUILD_DIR) / "libotoha.so", multi_addon / "libotoha.so");
  copyFile(fs::path(OTOHA_TEST_SOURCE_DIR) / "otoha-addon.conf",
           multi_data / "fcitx5/addon/otoha.conf");
  copyFile(fs::path(OTOHA_TEST_SOURCE_DIR) / "otoha-im.conf",
           multi_data / "fcitx5/inputmethod/otoha.conf");
  writeFile(multi_data / "fcitx5/addon/testfrontend.conf",
            "[Addon]\nName=TestFrontend\nCategory=Frontend\nLibrary=libtestfrontend\nType=SharedLibrary\n");
  writeFile(multi_data / "fcitx5/addon/testui.conf",
            "[Addon]\nName=TestUI\nCategory=UI\nLibrary=libtestui\nType=SharedLibrary\n");
  writeFile(multi_data / "fcitx5/addon/testim.conf",
            "[Addon]\nName=TestIM\nCategory=InputMethod\nLibrary=libtestim\nType=SharedLibrary\n");
  writeFile(multi_data / "fcitx5/inputmethod/testim.conf",
            "[InputMethod]\nName=TestIM\nIcon=input-keyboard\nLabel=En\nLangCode=en\nAddon=testim\n");
  writeFile(multi_cfg / "fcitx5/profile",
            "[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=otoha\n\n"
            "[Groups/0/Items/0]\nName=testim\nLayout=\n\n"
            "[Groups/0/Items/1]\nName=otoha\nLayout=\n\n"
            "[GroupOrder]\n0=Default\n");
  writeFile(multi_cfg / "fcitx5/config",
            "[Hotkey]\nModifierOnlyKeyTimeout=250\n\n"
            "[Hotkey/TriggerKeys]\n0=Control+space\n\n"
            "[Hotkey/AltTriggerKeys]\n0=Shift_L\n\n"
            "[Behavior]\nActiveByDefault=True\n");

  const std::string multi_addon_dirs = multi_addon.string() +
                                       ":/usr/lib/fcitx5:/usr/lib64/fcitx5"
                                       ":/usr/lib/x86_64-linux-gnu/fcitx5"
                                       ":/usr/lib/aarch64-linux-gnu/fcitx5";
  const std::string multi_data_dirs = multi_data.string() + ":/usr/share";
  ::setenv("FCITX_ADDON_DIRS", multi_addon_dirs.c_str(), 1);
  ::setenv("XDG_DATA_DIRS", multi_data_dirs.c_str(), 1);
  ::setenv("XDG_DATA_HOME", (multi_root / "xdg_data").c_str(), 1);
  ::setenv("XDG_CONFIG_HOME", multi_cfg.c_str(), 1);
  ::setenv("OTOHA_WORKER_SOCKET", multi_sock.c_str(), 1);
  ::setenv("OTOHA_NO_AUTOSTART", "1", 1);
  ::setenv("OTOHA_NO_NOTIFY", "1", 1);

  MockRuntimeServer multi_server(multi_sock.string());
  multi_server.start();
  multi_server.setLearnedAppMode("term_en", "en");
  multi_server.setLearnedAppMode("term_en2", "en");
  multi_server.setLearnedAppMode("term_en_early", "en");

  char marg0[] = "test_fcitx5_otoha_multi";
  char marg1[] = "--disable=all";
  char marg2[] = "--enable=testfrontend,testui,testim,otoha";
  char* margv[] = {marg0, marg1, marg2, nullptr};

  fcitx::Instance multi_instance(3, margv);
  multi_instance.addonManager().registerDefaultLoader(nullptr);
  fcitx::EventDispatcher multi_dispatcher;
  multi_dispatcher.attach(&multi_instance.eventLoop());

  bool multi_passed = false;
  multi_dispatcher.schedule([&]() {
    auto* tf = multi_instance.addonManager().addon("testfrontend", true);
    OTOHA_CHECK(tf != nullptr);

    auto tap_key = [&](const fcitx::ICUUID& u, fcitx::KeySym sym, fcitx::KeyStates rel_state,
                       int hold_ms = 0) {
      tf->call<fcitx::ITestFrontend::keyEvent>(u, fcitx::Key(sym), false);
      if (hold_ms > 0) {
        std::this_thread::sleep_for(std::chrono::milliseconds(hold_ms));
      }
      tf->call<fcitx::ITestFrontend::keyEvent>(u, fcitx::Key(sym, rel_state), true);
    };

    auto u_app = tf->call<fcitx::ITestFrontend::createInputContext>("multiapp");
    auto* ic_app = multi_instance.inputContextManager().findByUUID(u_app);
    OTOHA_CHECK(ic_app != nullptr);
    ic_app->focusIn();
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "otoha");

    // M1. 左 Shift 按住 280ms 后抬起：
    // - Fcitx5 >= 5.1.12（支持 ModifierOnlyKeyTimeout=250）：框架超时放行，Otoha 绝不误翻「英」态；
    // - Fcitx5 < 5.1.12（如 Ubuntu 24.04 5.1.7，无超时门限）：框架按 AltTrigger 切到 testim，再按一次回 otoha 必为「音」。
    tap_key(u_app, FcitxKey_Shift_L, fcitx::KeyState::Shift, 280);
    if (multi_instance.inputMethod(ic_app) == "testim") {
      tap_key(u_app, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    }
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_app, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_app, fcitx::Key(FcitxKey_Escape), false);

    // M2. 正常短按左 Shift：音 -> testim (En) -> 音
    tap_key(u_app, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "testim");
    tap_key(u_app, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_app, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_app, fcitx::Key(FcitxKey_Escape), false);

    // M3. 右 Shift（未归属 Fcitx5）切入内部「英」态并写入 10 分钟手动记忆后，短按一次左 Shift 应直接回到「音」而非被切去 En
    tap_key(u_app, FcitxKey_Shift_R, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "otoha");
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_app, fcitx::Key(FcitxKey_w), false));
    tap_key(u_app, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_app) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_app, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_app, fcitx::Key(FcitxKey_Escape), false);

    // M4. 已学习为英文的应用聚焦落入「英」态：Shift_L+A 输入大写不误切，单按一次左 Shift 直接进「音」
    auto u_t1 = tf->call<fcitx::ITestFrontend::createInputContext>("term_en");
    auto* ic_t1 = multi_instance.inputContextManager().findByUUID(u_t1);
    OTOHA_CHECK(ic_t1 != nullptr);
    ic_app->focusOut();
    ic_t1->focusIn();
    OTOHA_CHECK(multi_instance.inputMethod(ic_t1) == "otoha");
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t1, fcitx::Key(FcitxKey_w), false));
    // Shift_L + A 组合键不触发切回中文
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t1, fcitx::Key(FcitxKey_Shift_L), false);
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(
        u_t1, fcitx::Key(FcitxKey_A, fcitx::KeyState::Shift), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t1, fcitx::Key(FcitxKey_A, fcitx::KeyState::Shift),
                                             true);
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t1, fcitx::Key(FcitxKey_Shift_L, fcitx::KeyState::Shift), true);
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t1, fcitx::Key(FcitxKey_w), false));
    // 单按一次左 Shift 直接从「英」切回「音」
    tap_key(u_t1, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t1) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t1, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t1, fcitx::Key(FcitxKey_Escape), false);

    // M4.5 刚聚焦自动落入「英」态且尚未键入任何字符时，5 秒内按左 Shift 脱困并上屏汉字，应上报强中文纠偏（strong=true）
    auto u_t_early = tf->call<fcitx::ITestFrontend::createInputContext>("term_en_early");
    auto* ic_t_early = multi_instance.inputContextManager().findByUUID(u_t_early);
    OTOHA_CHECK(ic_t_early != nullptr);
    ic_t1->focusOut();
    ic_t_early->focusIn();
    OTOHA_CHECK(multi_instance.inputMethod(ic_t_early) == "otoha");
    tap_key(u_t_early, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t_early) == "otoha");
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t_early, fcitx::Key(FcitxKey_w), false);
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t_early, fcitx::Key(FcitxKey_o), false);
    tf->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t_early, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    {
      auto evs = multi_server.appModeEvents();
      bool saw_strong_early = false;
      for (const auto& e : evs) {
        if (e.app == "term_en_early" && e.mode == "zh" && e.strong) saw_strong_early = true;
      }
      OTOHA_CHECK(saw_strong_early);
    }
    ic_t_early->focusOut();
    tf->call<fcitx::ITestFrontend::destroyInputContext>(u_t_early);
    ic_t1->focusIn();

    // M5. 在已学习为英文的应用里，从 testim (En) 通过 Trigger (Ctrl+Space) 或 AltTrigger (Shift_L)
    // 显式切入 otoha，必须直接进入「音」而非被应用记忆拉回「英」
    auto u_t2 = tf->call<fcitx::ITestFrontend::createInputContext>("term_en2");
    auto* ic_t2 = multi_instance.inputContextManager().findByUUID(u_t2);
    OTOHA_CHECK(ic_t2 != nullptr);
    ic_t1->focusOut();
    ic_t2->focusIn();
    // 聚焦时按应用学习落入「英」态；经 Ctrl+Space 切至 testim (En)，再经 Ctrl+Space 显式切回 otoha -> 必进「音」
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t2, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "testim");
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), false);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t2, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t2, fcitx::Key(FcitxKey_Escape), false);

    // 再用 Shift_R 切回「英」（刷新 10 分钟手动记忆为 true），经 Ctrl+Space 切到 testim 再切回 otoha -> 仍必进「音」
    tap_key(u_t2, FcitxKey_Shift_R, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(!tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t2, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), false);
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), true);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "testim");
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), false);
    tf->call<fcitx::ITestFrontend::keyEvent>(
        u_t2, fcitx::Key(FcitxKey_space, fcitx::KeyState::Ctrl), true);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "otoha");
    OTOHA_CHECK(tf->call<fcitx::ITestFrontend::sendKeyEvent>(u_t2, fcitx::Key(FcitxKey_w), false));
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t2, fcitx::Key(FcitxKey_Escape), false);

    // 验证 AltTrigger (Shift_L) 完整循环：otoha (音) -> Shift_L -> testim (En) -> Shift_L -> otoha (音)
    // 且从外部输入法显式切入后上屏汉字按普通中文回合（strong=false）上报，不误洗英文应用的自动学习。
    tap_key(u_t2, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "testim");
    tap_key(u_t2, FcitxKey_Shift_L, fcitx::KeyState::Shift, 0);
    OTOHA_CHECK(multi_instance.inputMethod(ic_t2) == "otoha");
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t2, fcitx::Key(FcitxKey_w), false);
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t2, fcitx::Key(FcitxKey_o), false);
    tf->call<fcitx::ITestFrontend::pushCommitExpectation>("我是中国人");
    tf->call<fcitx::ITestFrontend::keyEvent>(u_t2, fcitx::Key(FcitxKey_space), false);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    {
      auto evs = multi_server.appModeEvents();
      bool saw_normal_t2 = false;
      bool saw_strong_t2 = false;
      for (const auto& e : evs) {
        if (e.app == "term_en2" && e.mode == "zh") {
          if (e.strong) {
            saw_strong_t2 = true;
          } else {
            saw_normal_t2 = true;
          }
        }
      }
      OTOHA_CHECK(saw_normal_t2);
      OTOHA_CHECK(!saw_strong_t2);
    }

    ic_t2->focusOut();
    tf->call<fcitx::ITestFrontend::destroyInputContext>(u_t2);
    tf->call<fcitx::ITestFrontend::destroyInputContext>(u_t1);
    tf->call<fcitx::ITestFrontend::destroyInputContext>(u_app);
    multi_passed = true;
    multi_instance.exit();
  });

  multi_instance.exec();
  multi_server.stop();
  fs::remove_all(multi_root);
  if (!multi_passed) {
    std::cerr << "fcitx5-otoha 多输入法 Shift 回归测试未完成\n";
    return 1;
  }
  std::cout << "fcitx5-otoha 多输入法 Shift 回归测试通过！\n";
  return 0;
}
