// Otoha 跨平台本地同步 IPC 客户端实现。
//
// 许可证：GPL-3.0-or-later

#include "ipc_client.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <fstream>
#include <thread>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <sddl.h>
#include <shellapi.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

namespace otoha {

static constexpr size_t kMaxLineBytes = 256 * 1024;
static constexpr uint64_t kCrossProcessNotifyCooldownSec = 60ULL;
static constexpr uint32_t kBootstrapPollStepsPerAttempt = 20;
static constexpr uint32_t kBootstrapPollIntervalMs = 150;
static constexpr uint32_t kBootstrapRetryBackoffMs = 1000;

uint64_t monotonic_us() {
  using namespace std::chrono;
  return static_cast<uint64_t>(
      duration_cast<microseconds>(steady_clock::now().time_since_epoch()).count());
}

void zeroize_string(std::string& s) {
  volatile char* p = s.data();
  for (size_t i = 0; i < s.size(); ++i) p[i] = 0;
  s.clear();
}

int IpcClient::default_sync_timeout_ms() {
#ifdef _WIN32
  constexpr int kDefaultTimeoutMs = 90;
#else
  constexpr int kDefaultTimeoutMs = 60;
#endif
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  if (!env || !env[0]) return kDefaultTimeoutMs;
  char* end = nullptr;
  long v = std::strtol(env, &end, 10);
  if (end == env || v < 5) return kDefaultTimeoutMs;
  return static_cast<int>(std::min<long>(v, 250));
}

int IpcClient::sync_timeout_ms_for_syllables(size_t syllables) {
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  if (env && env[0]) return default_sync_timeout_ms();
#ifdef _WIN32
  constexpr size_t kBaseMs = 90;
  constexpr size_t kMaxMs = 150;
#else
  constexpr size_t kBaseMs = 60;
  constexpr size_t kMaxMs = 120;
#endif
  if (syllables <= 15) return static_cast<int>(kBaseMs);
  const size_t extra = (syllables - 15) * 2;
  return static_cast<int>(std::min<size_t>(kMaxMs, kBaseMs + extra));
}

namespace {

bool env_flag_enabled(const char* name) {
  const char* v = std::getenv(name);
  return v && std::strcmp(v, "1") == 0;
}

uint64_t epoch_seconds_now() {
  const std::time_t t = std::time(nullptr);
  return t > 0 ? static_cast<uint64_t>(t) : 0ULL;
}

/// 跨进程通知去重：避免前端与 Otoha Studio 在登录瞬间同时拉起失败时弹出两条重复通知。
bool claim_cross_process_notify_slot() {
  std::string stamp_path;
#ifdef _WIN32
  char tmp_buf[MAX_PATH + 1];
  const DWORD n = GetTempPathA(MAX_PATH, tmp_buf);
  if (n == 0 || n > MAX_PATH) return true;
  stamp_path.assign(tmp_buf, n);
  stamp_path += "otoha-autostart-notify.stamp";
#else
  const char* runtime = std::getenv("XDG_RUNTIME_DIR");
  if (runtime && runtime[0]) {
    std::string dir = std::string(runtime) + "/otoha";
    (void)::mkdir(dir.c_str(), 0700);
    stamp_path = dir + "/autostart-notify.stamp";
  } else {
    stamp_path = "/tmp/otoha-autostart-notify.stamp";
  }
#endif

  const uint64_t now = epoch_seconds_now();
  if (now == 0) return true;
  {
    std::ifstream in(stamp_path);
    uint64_t prev = 0;
    if (in >> prev) {
      if (now >= prev && (now - prev) < kCrossProcessNotifyCooldownSec) {
        return false;
      }
    }
  }
  {
    std::ofstream out(stamp_path, std::ios::trunc);
    if (out) {
      out << now << "\n";
    }
  }
  return true;
}

#ifdef _WIN32

/// 查询并缓存当前登录用户的 Windows SID 字符串（与 `otoha-protocol` 端点规则完全一致）。
std::string query_current_user_sid() {
  static const std::string cached = []() -> std::string {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) {
      return {};
    }
    DWORD needed = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &needed);
    std::string sid_str;
    if (needed > 0) {
      std::vector<BYTE> buf(needed);
      if (GetTokenInformation(token, TokenUser, buf.data(), needed, &needed)) {
        auto* user = reinterpret_cast<TOKEN_USER*>(buf.data());
        LPSTR raw_sid = nullptr;
        if (user->User.Sid && ConvertSidToStringSidA(user->User.Sid, &raw_sid) && raw_sid) {
          sid_str = raw_sid;
          LocalFree(raw_sid);
        }
      }
    }
    CloseHandle(token);
    return sid_str;
  }();
  return cached;
}

std::wstring utf8_to_wide(const std::string& s) {
  if (s.empty()) return {};
  const int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
  if (n <= 0) return {};
  std::wstring out(static_cast<size_t>(n), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n);
  return out;
}

bool file_exists_w(const std::wstring& path) {
  const DWORD attr = GetFileAttributesW(path.c_str());
  return attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

std::wstring parent_dir_w(const std::wstring& path) {
  const size_t pos = path.find_last_of(L"\\/");
  if (pos == std::wstring::npos) return {};
  return path.substr(0, pos);
}

/// 按优先级查找 `otoha-runtime.exe`：环境变量 → 模块同目录 → 上级 `bin/` → 子级 `bin/` → PATH。
/// 若显式设置了 `OTOHA_RUNTIME_BIN` 但文件不存在，则返回空字符串以便准确感知失败。
std::wstring locate_windows_runtime_exe() {
  wchar_t env_buf[4096];
  const DWORD env_len = GetEnvironmentVariableW(L"OTOHA_RUNTIME_BIN", env_buf, 4096);
  if (env_len > 0 && env_len < 4096) {
    std::wstring p(env_buf, env_len);
    return file_exists_w(p) ? p : std::wstring();
  }

  HMODULE mod = nullptr;
  if (GetModuleHandleExW(
          GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
          reinterpret_cast<LPCWSTR>(&locate_windows_runtime_exe), &mod) &&
      mod != nullptr) {
    wchar_t mod_path[4096];
    const DWORD n = GetModuleFileNameW(mod, mod_path, 4096);
    if (n > 0 && n < 4096) {
      const std::wstring dir = parent_dir_w(std::wstring(mod_path, n));
      if (!dir.empty()) {
        const std::wstring same_dir = dir + L"\\otoha-runtime.exe";
        if (file_exists_w(same_dir)) return same_dir;
        const std::wstring parent = parent_dir_w(dir);
        if (!parent.empty()) {
          // 适配标准安装目录布局：`<install>\weasel\rime.dll` -> `<install>\bin\otoha-runtime.exe`
          const std::wstring sibling_bin = parent + L"\\bin\\otoha-runtime.exe";
          if (file_exists_w(sibling_bin)) return sibling_bin;
        }
        const std::wstring sub_bin = dir + L"\\bin\\otoha-runtime.exe";
        if (file_exists_w(sub_bin)) return sub_bin;
      }
    }
  }
  return L"otoha-runtime.exe";
}

void copy_wide_trunc(wchar_t* dst, size_t cap, const std::wstring& src) {
  if (cap == 0) return;
  const size_t n = std::min(cap - 1, src.size());
  if (n > 0) std::wmemcpy(dst, src.data(), n);
  dst[n] = L'\0';
}

void show_windows_toast_async(std::string title, std::string body) {
  std::thread([title = std::move(title), body = std::move(body)]() {
    HWND hwnd = CreateWindowExW(0, L"STATIC", L"OtohaNotifyHost", 0, 0, 0, 0, 0, HWND_MESSAGE,
                                nullptr, nullptr, nullptr);
    if (!hwnd) return;

    NOTIFYICONDATAW nid{};
    nid.cbSize = sizeof(NOTIFYICONDATAW);
    nid.hWnd = hwnd;
    nid.uID = 0x4F54;
    nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
    nid.hIcon = LoadIconW(nullptr, MAKEINTRESOURCEW(32515));
    nid.dwInfoFlags = NIIF_WARNING;
    nid.uTimeout = 10000;
    copy_wide_trunc(nid.szTip, sizeof(nid.szTip) / sizeof(wchar_t), L"Otoha 音羽输入法");
    copy_wide_trunc(nid.szInfoTitle, sizeof(nid.szInfoTitle) / sizeof(wchar_t),
                    utf8_to_wide(title));
    copy_wide_trunc(nid.szInfo, sizeof(nid.szInfo) / sizeof(wchar_t), utf8_to_wide(body));

    if (Shell_NotifyIconW(NIM_ADD, &nid)) {
      // 停留数秒确保 Windows 通知中心完成接管，随后自动回收临时托盘句柄。
      Sleep(10000);
      Shell_NotifyIconW(NIM_DELETE, &nid);
    }
    DestroyWindow(hwnd);
  }).detach();
}

#else

bool is_executable_file(const std::string& path) {
  if (path.empty()) return false;
  struct stat st {};
  if (::stat(path.c_str(), &st) != 0 || !S_ISREG(st.st_mode)) return false;
  return ::access(path.c_str(), X_OK) == 0;
}

bool path_exists_posix(const std::string& path) {
  if (path.empty()) return false;
  struct stat st {};
  return ::stat(path.c_str(), &st) == 0;
}

std::string find_in_path_posix(const char* name) {
  if (!name || !name[0]) return {};
  const char* path_env = std::getenv("PATH");
  const std::string paths =
      (path_env && path_env[0]) ? std::string(path_env) : std::string("/usr/local/bin:/usr/bin:/bin");
  size_t pos = 0;
  while (pos <= paths.size()) {
    size_t sep = paths.find(':', pos);
    std::string dir = (sep == std::string::npos) ? paths.substr(pos) : paths.substr(pos, sep - pos);
    if (!dir.empty()) {
      std::string cand = dir + "/" + name;
      if (is_executable_file(cand)) return cand;
    }
    if (sep == std::string::npos) break;
    pos = sep + 1;
  }
  return {};
}

bool is_systemd_user_unit_available() {
  const char* runtime = std::getenv("XDG_RUNTIME_DIR");
  if (!runtime || !runtime[0]) return false;
  if (!path_exists_posix(std::string(runtime) + "/systemd/private")) return false;
  if (find_in_path_posix("systemctl").empty()) return false;

  const char* home = std::getenv("HOME");
  if (home && home[0] &&
      path_exists_posix(std::string(home) + "/.config/systemd/user/otoha-worker.service")) {
    return true;
  }
  return path_exists_posix("/usr/lib/systemd/user/otoha-worker.service") ||
         path_exists_posix("/etc/systemd/user/otoha-worker.service");
}

std::string locate_unix_runtime_bin() {
  const char* env_bin = std::getenv("OTOHA_RUNTIME_BIN");
  if (env_bin && env_bin[0]) {
    std::string p(env_bin);
    return is_executable_file(p) ? p : std::string();
  }

  const char* home = std::getenv("HOME");
  if (home && home[0]) {
    std::string local_bin = std::string(home) + "/.local/bin/otoha-runtime";
    if (is_executable_file(local_bin)) return local_bin;
  }
  for (const char* cand :
       {"/usr/lib/otoha/otoha-runtime", "/usr/lib64/otoha/otoha-runtime", "/usr/bin/otoha-runtime"}) {
    if (is_executable_file(cand)) return cand;
  }
  return find_in_path_posix("otoha-runtime");
}

/// 二次 fork 脱离宿主进程组，直接 exec 绝对路径（不经 shell），既不阻塞输入法事件循环也不产生僵尸进程。
bool spawn_detached_posix(const std::string& exe, const std::vector<std::string>& args) {
  if (exe.empty()) return false;
  std::vector<char*> argv;
  argv.reserve(args.size() + 2);
  argv.push_back(const_cast<char*>(exe.c_str()));
  for (const auto& a : args) {
    argv.push_back(const_cast<char*>(a.c_str()));
  }
  argv.push_back(nullptr);

  pid_t pid = ::fork();
  if (pid < 0) return false;
  if (pid == 0) {
    pid_t grand = ::fork();
    if (grand == 0) {
      (void)::setsid();
      int devnull = ::open("/dev/null", O_RDWR);
      if (devnull >= 0) {
        (void)::dup2(devnull, STDIN_FILENO);
        (void)::dup2(devnull, STDOUT_FILENO);
        (void)::dup2(devnull, STDERR_FILENO);
        if (devnull > STDERR_FILENO) ::close(devnull);
      }
      ::execv(exe.c_str(), argv.data());
      ::_exit(127);
    }
    ::_exit(0);
  }
  int st = 0;
  while (::waitpid(pid, &st, 0) < 0 && errno == EINTR) {
  }
  return true;
}

#endif

}  // namespace

bool probe_runtime_endpoint(const std::string& endpoint) {
  if (endpoint.empty()) return false;
#ifdef _WIN32
  HANDLE h = CreateFileA(endpoint.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                         0, nullptr);
  if (h != INVALID_HANDLE_VALUE) {
    CloseHandle(h);
    return true;
  }
  return GetLastError() == ERROR_PIPE_BUSY;
#else
  sockaddr_un addr{};
  addr.sun_family = AF_UNIX;
  if (endpoint.size() >= sizeof(addr.sun_path)) return false;
  std::memcpy(addr.sun_path, endpoint.c_str(), endpoint.size() + 1);
  int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
  if (fd < 0) return false;
  int rc = ::connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr));
  bool ok = false;
  if (rc == 0) {
    ok = true;
  } else if (errno == EINPROGRESS) {
    pollfd pfd{fd, POLLOUT, 0};
    int prc = ::poll(&pfd, 1, 20);
    int so_err = 0;
    socklen_t slen = sizeof(so_err);
    ok = (prc > 0 && ::getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &slen) == 0 && so_err == 0);
  }
  ::close(fd);
  return ok;
#endif
}

bool launch_otoha_runtime_once(const std::string& endpoint) {
#ifdef _WIN32
  const std::wstring exe = locate_windows_runtime_exe();
  if (exe.empty()) return false;
  const std::wstring ep_w = utf8_to_wide(endpoint);
  std::wstring cmdline = L"\"" + exe + L"\" serve --auto";
  if (!ep_w.empty()) {
    cmdline += L" \"" + ep_w + L"\"";
  }

  std::vector<wchar_t> cmd_mut(cmdline.begin(), cmdline.end());
  cmd_mut.push_back(L'\0');

  STARTUPINFOW si{};
  si.cb = sizeof(si);
  PROCESS_INFORMATION pi{};
  const DWORD flags = CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NEW_PROCESS_GROUP;
  const BOOL ok = CreateProcessW(nullptr, cmd_mut.data(), nullptr, nullptr, FALSE, flags, nullptr,
                                 nullptr, &si, &pi);
  if (!ok) return false;
  CloseHandle(pi.hThread);
  CloseHandle(pi.hProcess);
  return true;
#else
  const char* custom_sock = std::getenv("OTOHA_WORKER_SOCKET");
  const char* custom_bin = std::getenv("OTOHA_RUNTIME_BIN");
  const bool has_custom_override =
      (custom_sock && custom_sock[0] != '\0') || (custom_bin && custom_bin[0] != '\0');

  // 默认 Linux 桌面环境优先通过 systemd --user 幂等拉起，避免与 Studio 并发启动产生重复进程。
  if (!has_custom_override && is_systemd_user_unit_available()) {
    const std::string systemctl = find_in_path_posix("systemctl");
    if (!systemctl.empty()) {
      return spawn_detached_posix(systemctl, {"--user", "start", "otoha-worker.service"});
    }
  }

  const std::string bin = locate_unix_runtime_bin();
  if (bin.empty()) return false;
  std::vector<std::string> args = {"serve", "--auto"};
  if (!endpoint.empty()) {
    args.push_back(endpoint);
  }
  return spawn_detached_posix(bin, args);
#endif
}

void notify_runtime_autostart_failed(uint32_t consecutive_failures) {
  if (env_flag_enabled("OTOHA_NO_NOTIFY")) return;
  if (!claim_cross_process_notify_slot()) return;

  const std::string title = "Otoha 后台推理服务启动失败";
#ifdef _WIN32
  const std::string body =
      "已连续 " + std::to_string(consecutive_failures) +
      " 次自动拉起 otoha-runtime.exe 失败，中文候选暂时不可用。请打开 Otoha Studio 查看环境体检，或重新运行安装程序修复。";
  show_windows_toast_async(title, body);
#else
  const std::string body =
      "已连续 " + std::to_string(consecutive_failures) +
      " 次自动拉起 otoha-runtime 失败，中文候选暂时不可用。请在终端运行 otoha-runtime diagnostics 或 systemctl --user status otoha-worker.service 排查原因。";
  const std::string notify_send = find_in_path_posix("notify-send");
  if (!notify_send.empty()) {
    (void)spawn_detached_posix(
        notify_send,
        {"-a", "Otoha 音羽输入法", "-i", "otoha-studio", "-u", "critical", title, body});
    return;
  }
  const std::string busctl = find_in_path_posix("busctl");
  if (!busctl.empty()) {
    (void)spawn_detached_posix(
        busctl, {"--user", "call", "org.freedesktop.Notifications",
                 "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify",
                 "susssasa{sv}i", "Otoha 音羽输入法", "0", "otoha-studio", title, body, "0", "0",
                 "8000"});
  }
#endif
}

RuntimeBootstrapResult run_runtime_bootstrap_sync(
    const std::string& endpoint, uint32_t max_attempts, uint32_t poll_steps_per_attempt,
    const std::function<bool(const std::string&)>& probe_fn,
    const std::function<bool(const std::string&)>& launch_fn,
    const std::function<void(uint32_t)>& notify_fn,
    const std::function<void(uint32_t)>& sleep_ms_fn) {
  RuntimeBootstrapResult res;
  if (probe_fn && probe_fn(endpoint)) {
    res.online = true;
    return res;
  }

  for (uint32_t attempt = 1; attempt <= max_attempts; ++attempt) {
    res.attempts = attempt;
    const bool spawned = launch_fn ? launch_fn(endpoint) : false;
    if (spawned) {
      const uint32_t steps = std::max<uint32_t>(1, poll_steps_per_attempt);
      for (uint32_t s = 0; s < steps; ++s) {
        if (sleep_ms_fn) sleep_ms_fn(kBootstrapPollIntervalMs);
        if (probe_fn && probe_fn(endpoint)) {
          res.online = true;
          return res;
        }
      }
    }
    ++res.failures;
    if (attempt < max_attempts && sleep_ms_fn) {
      sleep_ms_fn(kBootstrapRetryBackoffMs);
    }
  }

  if (res.failures > kAutostartFailureNotifyThreshold) {
    res.notified = true;
    if (notify_fn) notify_fn(res.failures);
  }
  return res;
}

void start_runtime_bootstrap_async() {
  if (env_flag_enabled("OTOHA_NO_AUTOSTART")) return;
  static std::atomic<bool> in_progress{false};
  bool expected = false;
  if (!in_progress.compare_exchange_strong(expected, true)) {
    return;
  }
  const std::string ep = IpcClient::resolve_endpoint();
  std::thread([ep]() {
    (void)run_runtime_bootstrap_sync(
        ep, kAutostartBootstrapMaxAttempts, kBootstrapPollStepsPerAttempt,
        probe_runtime_endpoint, launch_otoha_runtime_once, notify_runtime_autostart_failed,
        [](uint32_t ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); });
    in_progress.store(false);
  }).detach();
}

std::string IpcClient::resolve_endpoint() {
#ifdef _WIN32
  const char* override_pipe = std::getenv("OTOHA_WORKER_PIPE");
  if (override_pipe && override_pipe[0]) return override_pipe;
  const char* override_sock = std::getenv("OTOHA_WORKER_SOCKET");
  if (override_sock && override_sock[0]) return override_sock;
  const std::string sid = query_current_user_sid();
  if (!sid.empty()) {
    return std::string(R"(\\.\pipe\otoha-worker-)") + sid;
  }
  return R"(\\.\pipe\otoha-worker)";
#else
  const char* override_sock = std::getenv("OTOHA_WORKER_SOCKET");
  if (override_sock && override_sock[0]) return override_sock;
  const char* runtime = std::getenv("XDG_RUNTIME_DIR");
  if (runtime && runtime[0]) return std::string(runtime) + "/otoha/worker.sock";
  return "/tmp/otoha/worker.sock";
#endif
}

IpcClient::IpcClient() = default;
IpcClient::~IpcClient() {
  disconnect(0);
#ifdef _WIN32
  if (io_event_ != nullptr) {
    CloseHandle(static_cast<HANDLE>(io_event_));
    io_event_ = nullptr;
  }
#endif
}

void IpcClient::set_autostart_hooks_for_test(LaunchFn launcher, NotifyFn notifier,
                                             uint64_t cooldown_us) {
  test_launch_fn_ = std::move(launcher);
  test_notify_fn_ = std::move(notifier);
  autostart_cooldown_us_ = cooldown_us;
  reset_autostart_state();
  last_autostart_us_ = 0;
  reconnect_at_us_ = 0;
}

void IpcClient::reset_autostart_state() {
  autostart_in_flight_ = false;
  autostart_failures_ = 0;
  autostart_failure_notified_ = false;
}

bool IpcClient::maybe_autostart_runtime(const std::string& endpoint, uint64_t now_us) {
  if (!test_launch_fn_ && env_flag_enabled("OTOHA_NO_AUTOSTART")) {
    return false;
  }
  if (last_autostart_us_ != 0 && now_us >= last_autostart_us_ &&
      (now_us - last_autostart_us_) < autostart_cooldown_us_) {
    return autostart_in_flight_;
  }

  // 冷却窗口结束仍无法连通，说明上一轮拉起未能使服务就绪，计为一次失败。
  if (autostart_in_flight_) {
    ++autostart_failures_;
    autostart_in_flight_ = false;
  }

  if (autostart_failures_ > kAutostartFailureNotifyThreshold) {
    if (!autostart_failure_notified_) {
      autostart_failure_notified_ = true;
      if (test_notify_fn_) {
        test_notify_fn_(autostart_failures_);
      } else {
        notify_runtime_autostart_failed(autostart_failures_);
      }
    }
    return false;
  }

  last_autostart_us_ = now_us;
  const bool spawned = test_launch_fn_ ? test_launch_fn_(endpoint)
                                       : launch_otoha_runtime_once(endpoint);
  if (spawned) {
    autostart_in_flight_ = true;
    return true;
  }

  ++autostart_failures_;
  if (autostart_failures_ > kAutostartFailureNotifyThreshold && !autostart_failure_notified_) {
    autostart_failure_notified_ = true;
    if (test_notify_fn_) {
      test_notify_fn_(autostart_failures_);
    } else {
      notify_runtime_autostart_failed(autostart_failures_);
    }
  }
  return false;
}

bool IpcClient::is_connected() const {
#ifdef _WIN32
  return handle_ != nullptr && handle_ != INVALID_HANDLE_VALUE;
#else
  return fd_ >= 0;
#endif
}

void IpcClient::disconnect(uint64_t cooldown_us) {
#ifdef _WIN32
  if (handle_ != nullptr && handle_ != INVALID_HANDLE_VALUE) {
    HANDLE h = static_cast<HANDLE>(handle_);
    CancelIoEx(h, nullptr);
    CloseHandle(h);
  }
  handle_ = nullptr;
#else
  if (fd_ >= 0) {
    ::close(fd_);
    fd_ = -1;
  }
#endif
  zeroize_string(rx_);
  reconnect_at_us_ = cooldown_us ? (monotonic_us() + cooldown_us) : 0;
}

bool IpcClient::ensure_connected() {
  if (is_connected()) return true;
  const uint64_t now = monotonic_us();
  if (now < reconnect_at_us_) return false;

  const std::string ep = resolve_endpoint();
  if (ep.empty()) {
    reconnect_at_us_ = now + 1000000ULL;
    return false;
  }

#ifdef _WIN32
  // 启用重叠异步 I/O，通过内核事件等待响应，避免依赖轮询与系统时钟片休眠。
  HANDLE h = CreateFileA(ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                         FILE_FLAG_OVERLAPPED, nullptr);
  if (h == INVALID_HANDLE_VALUE && GetLastError() == ERROR_PIPE_BUSY) {
    if (WaitNamedPipeA(ep.c_str(), 10)) {
      h = CreateFileA(ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                      FILE_FLAG_OVERLAPPED, nullptr);
    }
  }
  if (h == INVALID_HANDLE_VALUE) {
    const DWORD err = GetLastError();
    if (err == ERROR_FILE_NOT_FOUND && maybe_autostart_runtime(ep, now)) {
      // 已触发无窗口自拉起，采用较短冷却便于下一次按键快速连入。
      reconnect_at_us_ = now + std::min<uint64_t>(250000ULL, autostart_cooldown_us_);
      return false;
    }
    reconnect_at_us_ = now + (test_launch_fn_ ? std::min<uint64_t>(autostart_cooldown_us_, 1000000ULL)
                                              : 1000000ULL);
    return false;
  }
  if (io_event_ == nullptr) {
    HANDLE ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (ev == nullptr) {
      CloseHandle(h);
      reconnect_at_us_ = now + 1000000ULL;
      return false;
    }
    io_event_ = static_cast<void*>(ev);
  }
  DWORD mode = PIPE_READMODE_BYTE;
  SetNamedPipeHandleState(h, &mode, nullptr, nullptr);
  handle_ = static_cast<void*>(h);
  reset_autostart_state();
  return true;
#else
  sockaddr_un addr{};
  addr.sun_family = AF_UNIX;
  if (ep.size() >= sizeof(addr.sun_path)) {
    reconnect_at_us_ = now + 1000000ULL;
    return false;
  }
  std::memcpy(addr.sun_path, ep.c_str(), ep.size() + 1);
  int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
  if (fd < 0) {
    reconnect_at_us_ = now + 1000000ULL;
    return false;
  }
  int rc = ::connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr));
  if (rc < 0) {
    int err = errno;
    if (err != EINPROGRESS) {
      ::close(fd);
      if ((err == ENOENT || err == ECONNREFUSED) && maybe_autostart_runtime(ep, now)) {
        reconnect_at_us_ = now + std::min<uint64_t>(250000ULL, autostart_cooldown_us_);
        return false;
      }
      reconnect_at_us_ =
          now + (test_launch_fn_ ? std::min<uint64_t>(autostart_cooldown_us_, 1000000ULL)
                                 : 1000000ULL);
      return false;
    }
    pollfd pfd{fd, POLLOUT, 0};
    int prc = ::poll(&pfd, 1, 5);
    int so_err = 0;
    socklen_t slen = sizeof(so_err);
    if (prc <= 0 || ::getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &slen) != 0 || so_err != 0) {
      ::close(fd);
      if ((so_err == ENOENT || so_err == ECONNREFUSED) && maybe_autostart_runtime(ep, now)) {
        reconnect_at_us_ = now + std::min<uint64_t>(250000ULL, autostart_cooldown_us_);
        return false;
      }
      reconnect_at_us_ =
          now + (test_launch_fn_ ? std::min<uint64_t>(autostart_cooldown_us_, 1000000ULL)
                                 : 1000000ULL);
      return false;
    }
  }
  fd_ = fd;
  reset_autostart_state();
  return true;
#endif
}

bool IpcClient::write_all(const char* data, size_t len, int timeout_ms) {
#ifdef _WIN32
  HANDLE h = static_cast<HANDLE>(handle_);
  HANDLE ev = static_cast<HANDLE>(io_event_);
  const uint64_t deadline =
      monotonic_us() + static_cast<uint64_t>(std::max(1, timeout_ms)) * 1000ULL;
  size_t off = 0;
  while (off < len) {
    const uint64_t now = monotonic_us();
    if (now >= deadline) return false;
    ResetEvent(ev);
    OVERLAPPED ov{};
    ov.hEvent = ev;
    DWORD written = 0;
    const BOOL ok = WriteFile(h, data + off, static_cast<DWORD>(len - off), &written, &ov);
    if (!ok) {
      if (GetLastError() != ERROR_IO_PENDING) return false;
      const DWORD wait_ms = static_cast<DWORD>((deadline - now + 999) / 1000);
      const DWORD wr = WaitForSingleObject(ev, wait_ms);
      if (wr != WAIT_OBJECT_0) {
        CancelIoEx(h, &ov);
        DWORD ignored = 0;
        GetOverlappedResult(h, &ov, &ignored, TRUE);
        return false;
      }
      if (!GetOverlappedResult(h, &ov, &written, FALSE)) return false;
    }
    if (written == 0) return false;
    off += written;
  }
  return true;
#else
  const uint64_t deadline = monotonic_us() + static_cast<uint64_t>(std::max(1, timeout_ms)) * 1000ULL;
  size_t off = 0;
  while (off < len) {
    ssize_t n = ::send(fd_, data + off, len - off, MSG_NOSIGNAL | MSG_DONTWAIT);
    if (n > 0) {
      off += static_cast<size_t>(n);
      continue;
    }
    if (n < 0 && (errno == EINTR)) continue;
    if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
      const uint64_t now = monotonic_us();
      if (now >= deadline) return false;
      int wait_ms = static_cast<int>((deadline - now + 999) / 1000);
      pollfd pfd{fd_, POLLOUT, 0};
      int prc = ::poll(&pfd, 1, wait_ms);
      if (prc <= 0 || (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))) return false;
      continue;
    }
    return false;
  }
  return true;
#endif
}

bool IpcClient::read_line(std::string* out, int timeout_ms) {
  out->clear();
  const uint64_t deadline = monotonic_us() + static_cast<uint64_t>(std::max(1, timeout_ms)) * 1000ULL;

  for (;;) {
    auto nl = rx_.find('\n');
    if (nl != std::string::npos) {
      *out = rx_.substr(0, nl);
      rx_.erase(0, nl + 1);
      return true;
    }
    if (rx_.size() > kMaxLineBytes) return false;
    const uint64_t now = monotonic_us();
    if (now >= deadline) return false;

#ifdef _WIN32
    HANDLE h = static_cast<HANDLE>(handle_);
    HANDLE ev = static_cast<HANDLE>(io_event_);
    ResetEvent(ev);
    OVERLAPPED ov{};
    ov.hEvent = ev;
    char buf[4096];
    DWORD got = 0;
    const BOOL ok = ReadFile(h, buf, sizeof(buf), &got, &ov);
    if (!ok) {
      if (GetLastError() != ERROR_IO_PENDING) return false;
      const DWORD wait_ms = static_cast<DWORD>((deadline - now + 999) / 1000);
      const DWORD wr = WaitForSingleObject(ev, wait_ms);
      if (wr != WAIT_OBJECT_0) {
        CancelIoEx(h, &ov);
        DWORD ignored = 0;
        GetOverlappedResult(h, &ov, &ignored, TRUE);
        return false;
      }
      if (!GetOverlappedResult(h, &ov, &got, FALSE)) return false;
    }
    if (got == 0) return false;
    rx_.append(buf, got);
#else
    int wait_ms = static_cast<int>((deadline - now + 999) / 1000);
    pollfd pfd{fd_, POLLIN, 0};
    int prc = ::poll(&pfd, 1, wait_ms);
    if (prc < 0) {
      if (errno == EINTR) continue;
      return false;
    }
    if (prc == 0) return false;
    if (pfd.revents & (POLLERR | POLLNVAL)) return false;
    char buf[4096];
    ssize_t n = ::recv(fd_, buf, sizeof(buf), MSG_DONTWAIT);
    if (n > 0) {
      rx_.append(buf, static_cast<size_t>(n));
    } else if (n == 0) {
      return false;
    } else if (errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
      return false;
    }
#endif
  }
}

bool IpcClient::send_only(const std::string& json_line, int timeout_ms) {
  if (!ensure_connected()) return false;
  std::string framed = json_line;
  if (framed.empty() || framed.back() != '\n') framed.push_back('\n');
  if (framed.size() > kMaxLineBytes) {
    zeroize_string(framed);
    return false;
  }
  bool ok = write_all(framed.data(), framed.size(), timeout_ms);
  zeroize_string(framed);
  if (!ok) disconnect(1000000ULL);
  return ok;
}

bool IpcClient::roundtrip(const std::string& json_line, std::string* reply_line, int timeout_ms) {
  if (!reply_line) return false;
  reply_line->clear();
  if (!ensure_connected()) return false;
  std::string framed = json_line;
  if (framed.empty() || framed.back() != '\n') framed.push_back('\n');
  if (framed.size() > kMaxLineBytes) {
    zeroize_string(framed);
    return false;
  }
  const uint64_t t0 = monotonic_us();
  const bool wrote = write_all(framed.data(), framed.size(), std::min(timeout_ms, 10));
  zeroize_string(framed);
  if (!wrote) {
    disconnect(1000000ULL);
    return false;
  }
  const int spent_ms = static_cast<int>((monotonic_us() - t0) / 1000ULL);
  const int rem_ms = std::max(1, timeout_ms - spent_ms);
  if (!read_line(reply_line, rem_ms)) {
    disconnect(1000000ULL);
    return false;
  }
  return true;
}

}  // namespace otoha
