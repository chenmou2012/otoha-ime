// Otoha 跨平台本地同步 IPC 客户端实现。
//
// 许可证：GPL-3.0-or-later

#include "ipc_client.h"

#include <algorithm>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <sddl.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#endif

namespace otoha {

static constexpr size_t kMaxLineBytes = 256 * 1024;
#ifdef _WIN32
static constexpr uint64_t kAutostartCooldownUs = 5000000ULL;
#endif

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

#ifdef _WIN32
namespace {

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
std::wstring locate_windows_runtime_exe() {
  wchar_t env_buf[4096];
  const DWORD env_len = GetEnvironmentVariableW(L"OTOHA_RUNTIME_BIN", env_buf, 4096);
  if (env_len > 0 && env_len < 4096) {
    std::wstring p(env_buf, env_len);
    if (file_exists_w(p)) return p;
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

}  // namespace

bool IpcClient::maybe_autostart_runtime(const std::string& endpoint, uint64_t now_us) {
  const char* disabled = std::getenv("OTOHA_NO_AUTOSTART");
  if (disabled && std::strcmp(disabled, "1") == 0) return false;
  if (last_autostart_us_ != 0 && now_us - last_autostart_us_ < kAutostartCooldownUs) {
    return false;
  }
  last_autostart_us_ = now_us;

  const std::wstring exe = locate_windows_runtime_exe();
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
}
#endif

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
      reconnect_at_us_ = now + 250000ULL;
      return false;
    }
    reconnect_at_us_ = now + 1000000ULL;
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
    if (errno != EINPROGRESS) {
      ::close(fd);
      reconnect_at_us_ = now + 1000000ULL;
      return false;
    }
    pollfd pfd{fd, POLLOUT, 0};
    int prc = ::poll(&pfd, 1, 5);
    int so_err = 0;
    socklen_t slen = sizeof(so_err);
    if (prc <= 0 || ::getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &slen) != 0 || so_err != 0) {
      ::close(fd);
      reconnect_at_us_ = now + 1000000ULL;
      return false;
    }
  }
  fd_ = fd;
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
