// Otoha 跨平台本地同步 IPC 传输客户端实现（Unix Domain Socket / Windows Named Pipe）。
//
// 许可证：GPL-3.0-or-later

#include "ipc_client.h"

#include "otoha_session.h"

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
#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#endif

namespace otoha {

static constexpr size_t kMaxLineBytes = 256 * 1024;

uint64_t monotonic_us() {
  using namespace std::chrono;
  return static_cast<uint64_t>(
      duration_cast<microseconds>(steady_clock::now().time_since_epoch()).count());
}

void zeroize_string(std::string& s) {
  const size_t cap = s.capacity();
  if (cap > 0) {
    s.resize(cap, '\0');
    volatile char* p = s.data();
    for (size_t i = 0; i < s.size(); ++i) p[i] = 0;
  }
  s.clear();
}

int IpcClient::default_sync_timeout_ms() {
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  const size_t len = env ? std::strlen(env) : 0;
  return static_cast<int>(otoha_ipc_compose_timeout_ms(env, len));
}

int IpcClient::config_sync_timeout_ms() {
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  const size_t len = env ? std::strlen(env) : 0;
  return static_cast<int>(otoha_ipc_config_timeout_ms(env, len));
}

int IpcClient::sync_timeout_ms_for_syllables(size_t /*syllables*/) {
  return default_sync_timeout_ms();
}

uint64_t IpcClient::disconnect_cooldown_us() const {
  const uint64_t base = otoha_ipc_disconnect_cooldown_us();
  if (test_launch_fn_) {
    return std::min<uint64_t>(autostart_cooldown_us_, base);
  }
  return base;
}

#ifdef _WIN32
namespace {

/// 将 UTF-8 字符串转为宽字符串（供 Win32 Unicode 文件/命名管道 API 使用）。
std::wstring utf8_to_wide_ipc(const std::string& s) {
  if (s.empty()) return {};
  const int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
  if (n <= 0) return {};
  std::wstring out(static_cast<size_t>(n), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n);
  return out;
}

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

}  // namespace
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
#ifdef __APPLE__
  if (const char* home = std::getenv("HOME"); home && home[0]) {
    std::string candidate = std::string(home) + "/Library/Caches/otoha/worker.sock";
    if (candidate.size() < 100) return candidate;
  }
#endif
  return "/tmp/otoha-" + std::to_string(static_cast<unsigned long>(::geteuid())) + "/worker.sock";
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

void IpcClient::set_autostart_hooks_for_test(LaunchFn launcher, uint64_t cooldown_us) {
  test_launch_fn_ = std::move(launcher);
  autostart_cooldown_us_ = cooldown_us;
  reset_autostart_state();
  last_autostart_us_ = 0;
  reconnect_at_us_ = 0;
}

void IpcClient::reset_autostart_state() {
  last_autostart_us_ = 0;
}

bool IpcClient::maybe_autostart_runtime(const std::string& endpoint, uint64_t now_us) {
  if (!test_launch_fn_ && env_flag_enabled("OTOHA_NO_AUTOSTART")) {
    return false;
  }
  if (last_autostart_us_ != 0 && now_us >= last_autostart_us_ &&
      (now_us - last_autostart_us_) < autostart_cooldown_us_) {
    return false;
  }
  last_autostart_us_ = now_us;
  return test_launch_fn_ ? test_launch_fn_(endpoint) : launch_otoha_runtime_once(endpoint);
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
    reconnect_at_us_ = now + disconnect_cooldown_us();
    return false;
  }
  const int connect_wait_ms = static_cast<int>(otoha_ipc_connect_timeout_ms());

#ifdef _WIN32
  // 启用重叠异步 I/O，使用宽字符 API 并对 ERROR_PIPE_BUSY 按连接截止时间循环等待。
  const std::wstring wide_ep = utf8_to_wide_ipc(ep);
  if (wide_ep.empty()) {
    reconnect_at_us_ = now + disconnect_cooldown_us();
    return false;
  }
  const uint64_t connect_deadline =
      now + static_cast<uint64_t>(std::max(1, connect_wait_ms)) * 1000ULL;
  HANDLE h = INVALID_HANDLE_VALUE;
  DWORD last_err = ERROR_SUCCESS;
  for (;;) {
    h = CreateFileW(wide_ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, nullptr);
    if (h != INVALID_HANDLE_VALUE) break;
    last_err = GetLastError();
    if (last_err != ERROR_PIPE_BUSY) break;
    const uint64_t cur = monotonic_us();
    if (cur >= connect_deadline) break;
    const DWORD rem_ms = static_cast<DWORD>(std::min<uint64_t>(
        (connect_deadline - cur + 999ULL) / 1000ULL, static_cast<uint64_t>(connect_wait_ms)));
    if (!WaitNamedPipeW(wide_ep.c_str(), std::max<DWORD>(1, rem_ms))) {
      last_err = GetLastError();
      if (last_err != ERROR_SEM_TIMEOUT) break;
    }
  }
  if (h == INVALID_HANDLE_VALUE) {
    if (last_err == ERROR_FILE_NOT_FOUND && maybe_autostart_runtime(ep, now)) {
      reconnect_at_us_ = now + disconnect_cooldown_us();
      return false;
    }
    reconnect_at_us_ = now + disconnect_cooldown_us();
    return false;
  }
  if (io_event_ == nullptr) {
    HANDLE ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (ev == nullptr) {
      CloseHandle(h);
      reconnect_at_us_ = now + disconnect_cooldown_us();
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
    reconnect_at_us_ = now + disconnect_cooldown_us();
    return false;
  }
  std::memcpy(addr.sun_path, ep.c_str(), ep.size() + 1);
  int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
  if (fd < 0) {
    reconnect_at_us_ = now + disconnect_cooldown_us();
    return false;
  }
  int rc = ::connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr));
  if (rc < 0) {
    int err = errno;
    if (err != EINPROGRESS) {
      ::close(fd);
      if ((err == ENOENT || err == ECONNREFUSED) && maybe_autostart_runtime(ep, now)) {
        reconnect_at_us_ = now + disconnect_cooldown_us();
        return false;
      }
      reconnect_at_us_ = now + disconnect_cooldown_us();
      return false;
    }
    pollfd pfd{fd, POLLOUT, 0};
    int prc = 0;
    do {
      prc = ::poll(&pfd, 1, connect_wait_ms);
    } while (prc < 0 && errno == EINTR);
    int so_err = 0;
    socklen_t slen = sizeof(so_err);
    if (prc <= 0 || ::getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &slen) != 0 || so_err != 0) {
      ::close(fd);
      if ((so_err == ENOENT || so_err == ECONNREFUSED) && maybe_autostart_runtime(ep, now)) {
        reconnect_at_us_ = now + disconnect_cooldown_us();
        return false;
      }
      reconnect_at_us_ = now + disconnect_cooldown_us();
      return false;
    }
  }
  fd_ = fd;
  reset_autostart_state();
  return true;
#endif
}

IpcStatus IpcClient::write_all(const char* data, size_t len, int timeout_ms) {
  const bool infinite = (timeout_ms <= 0);
#ifdef _WIN32
  HANDLE h = static_cast<HANDLE>(handle_);
  HANDLE ev = static_cast<HANDLE>(io_event_);
  const uint64_t deadline =
      infinite ? 0ULL : (monotonic_us() + static_cast<uint64_t>(timeout_ms) * 1000ULL);
  size_t off = 0;
  while (off < len) {
    DWORD wait_ms = INFINITE;
    if (!infinite) {
      const uint64_t now = monotonic_us();
      if (now >= deadline) return IpcStatus::TimedOut;
      wait_ms = static_cast<DWORD>((deadline - now + 999) / 1000);
    }
    ResetEvent(ev);
    OVERLAPPED ov{};
    ov.hEvent = ev;
    DWORD written = 0;
    // Windows 异步 OVERLAPPED 管道 I/O 按 MSDN 要求将 lpNumberOfBytesWritten 置为 nullptr，
    // 即便 WriteFile 同步返回 TRUE 也统一通过 GetOverlappedResult 读取实际传输字节数。
    const BOOL ok = WriteFile(h, data + off, static_cast<DWORD>(len - off), nullptr, &ov);
    if (!ok) {
      if (GetLastError() != ERROR_IO_PENDING) return IpcStatus::Disconnected;
      const DWORD wr = WaitForSingleObject(ev, wait_ms);
      if (wr == WAIT_TIMEOUT) {
        CancelIoEx(h, &ov);
        if (!GetOverlappedResult(h, &ov, &written, TRUE)) {
          return IpcStatus::TimedOut;
        }
      } else if (wr != WAIT_OBJECT_0) {
        CancelIoEx(h, &ov);
        if (!GetOverlappedResult(h, &ov, &written, TRUE)) {
          return IpcStatus::Disconnected;
        }
      } else if (!GetOverlappedResult(h, &ov, &written, FALSE)) {
        return IpcStatus::Disconnected;
      }
    } else if (!GetOverlappedResult(h, &ov, &written, FALSE)) {
      return IpcStatus::Disconnected;
    }
    if (written == 0) return IpcStatus::Disconnected;
    off += written;
  }
  return IpcStatus::Ok;
#else
  const uint64_t deadline =
      infinite ? 0ULL : (monotonic_us() + static_cast<uint64_t>(timeout_ms) * 1000ULL);
  size_t off = 0;
  while (off < len) {
    ssize_t n = ::send(fd_, data + off, len - off, MSG_NOSIGNAL | MSG_DONTWAIT);
    if (n > 0) {
      off += static_cast<size_t>(n);
      continue;
    }
    if (n < 0 && errno == EINTR) continue;
    if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
      int wait_ms = -1;
      if (!infinite) {
        const uint64_t now = monotonic_us();
        if (now >= deadline) return IpcStatus::TimedOut;
        wait_ms = static_cast<int>((deadline - now + 999) / 1000);
      }
      pollfd pfd{fd_, POLLOUT, 0};
      int prc = ::poll(&pfd, 1, wait_ms);
      if (prc < 0 && errno == EINTR) continue;
      if (prc == 0) return IpcStatus::TimedOut;
      if (prc < 0 || (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))) {
        return IpcStatus::Disconnected;
      }
      continue;
    }
    return IpcStatus::Disconnected;
  }
  return IpcStatus::Ok;
#endif
}

IpcStatus IpcClient::read_line(std::string* out, int timeout_ms) {
  out->clear();
  const bool infinite = (timeout_ms <= 0);
  const uint64_t deadline =
      infinite ? 0ULL : (monotonic_us() + static_cast<uint64_t>(timeout_ms) * 1000ULL);

  struct BufZeroizer {
    char* ptr;
    size_t len;
    ~BufZeroizer() {
      volatile char* v = ptr;
      for (size_t i = 0; i < len; ++i) v[i] = 0;
    }
  };

  for (;;) {
    auto nl = rx_.find('\n');
    if (nl != std::string::npos) {
      if (nl > kMaxLineBytes) {
        zeroize_string(rx_);
        return IpcStatus::ProtocolError;
      }
      *out = rx_.substr(0, nl);
      rx_.erase(0, nl + 1);
      if (rx_.empty()) {
        zeroize_string(rx_);
      }
      return IpcStatus::Ok;
    }
    if (rx_.size() > kMaxLineBytes) {
      zeroize_string(rx_);
      return IpcStatus::ProtocolError;
    }

#ifdef _WIN32
    DWORD wait_ms = INFINITE;
    if (!infinite) {
      const uint64_t now = monotonic_us();
      if (now >= deadline) return IpcStatus::TimedOut;
      wait_ms = static_cast<DWORD>((deadline - now + 999) / 1000);
    }
    HANDLE h = static_cast<HANDLE>(handle_);
    HANDLE ev = static_cast<HANDLE>(io_event_);
    ResetEvent(ev);
    OVERLAPPED ov{};
    ov.hEvent = ev;
    char buf[4096];
    BufZeroizer zero_buf{buf, sizeof(buf)};
    DWORD got = 0;
    // 同 WriteFile：异步 OVERLAPPED 读取将 lpNumberOfBytesRead 置为 nullptr，统一经 GetOverlappedResult 取回字节数。
    const BOOL ok = ReadFile(h, buf, sizeof(buf), nullptr, &ov);
    if (!ok) {
      if (GetLastError() != ERROR_IO_PENDING) return IpcStatus::Disconnected;
      const DWORD wr = WaitForSingleObject(ev, wait_ms);
      if (wr == WAIT_TIMEOUT) {
        CancelIoEx(h, &ov);
        if (!GetOverlappedResult(h, &ov, &got, TRUE)) {
          return IpcStatus::TimedOut;
        }
      } else if (wr != WAIT_OBJECT_0) {
        CancelIoEx(h, &ov);
        if (!GetOverlappedResult(h, &ov, &got, TRUE)) {
          return IpcStatus::Disconnected;
        }
      } else if (!GetOverlappedResult(h, &ov, &got, FALSE)) {
        return IpcStatus::Disconnected;
      }
    } else if (!GetOverlappedResult(h, &ov, &got, FALSE)) {
      return IpcStatus::Disconnected;
    }
    if (got == 0) return IpcStatus::Disconnected;
    rx_.append(buf, got);
#else
    int wait_ms = -1;
    if (!infinite) {
      const uint64_t now = monotonic_us();
      if (now >= deadline) return IpcStatus::TimedOut;
      wait_ms = static_cast<int>((deadline - now + 999) / 1000);
    }
    pollfd pfd{fd_, POLLIN, 0};
    int prc = ::poll(&pfd, 1, wait_ms);
    if (prc < 0) {
      if (errno == EINTR) continue;
      return IpcStatus::Disconnected;
    }
    if (prc == 0) return IpcStatus::TimedOut;
    if (pfd.revents & (POLLERR | POLLNVAL)) return IpcStatus::Disconnected;
    char buf[4096];
    BufZeroizer zero_buf{buf, sizeof(buf)};
    ssize_t n = ::recv(fd_, buf, sizeof(buf), MSG_DONTWAIT);
    if (n > 0) {
      rx_.append(buf, static_cast<size_t>(n));
    } else if (n == 0) {
      return IpcStatus::Disconnected;
    } else if (errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
      return IpcStatus::Disconnected;
    }
#endif
  }
}

IpcStatus IpcClient::send_only_ex(const std::string& json_line, int timeout_ms) {
  if (!ensure_connected()) return IpcStatus::Disconnected;
  std::string framed = json_line;
  if (framed.empty() || framed.back() != '\n') framed.push_back('\n');
  if (framed.size() > kMaxLineBytes) {
    zeroize_string(framed);
    return IpcStatus::ProtocolError;
  }
  const IpcStatus st = write_all(framed.data(), framed.size(), timeout_ms);
  zeroize_string(framed);
  if (st == IpcStatus::TimedOut) {
    disconnect(0);
  } else if (st != IpcStatus::Ok) {
    disconnect(disconnect_cooldown_us());
  }
  return st;
}

bool IpcClient::send_only(const std::string& json_line, int timeout_ms) {
  return send_only_ex(json_line, timeout_ms) == IpcStatus::Ok;
}

IpcStatus IpcClient::roundtrip_ex(const std::string& json_line, std::string* reply_line,
                                  int timeout_ms) {
  if (!reply_line) return IpcStatus::ProtocolError;
  reply_line->clear();
  if (!ensure_connected()) return IpcStatus::Disconnected;
  const int eff_timeout_ms = (timeout_ms < 0) ? default_sync_timeout_ms() : timeout_ms;
  std::string framed = json_line;
  if (framed.empty() || framed.back() != '\n') framed.push_back('\n');
  if (framed.size() > kMaxLineBytes) {
    zeroize_string(framed);
    return IpcStatus::ProtocolError;
  }
  const uint64_t t0 = monotonic_us();
  const int write_ms = static_cast<int>(otoha_ipc_write_timeout_ms(eff_timeout_ms));
  const IpcStatus wst = write_all(framed.data(), framed.size(), write_ms);
  zeroize_string(framed);
  if (wst != IpcStatus::Ok) {
    disconnect(wst == IpcStatus::TimedOut ? 0ULL : disconnect_cooldown_us());
    return wst;
  }
  int rem_ms = 0;
  if (eff_timeout_ms > 0) {
    const int spent_ms = static_cast<int>((monotonic_us() - t0) / 1000ULL);
    rem_ms = std::max(1, eff_timeout_ms - spent_ms);
  }
  const IpcStatus rst = read_line(reply_line, rem_ms);
  if (rst != IpcStatus::Ok) {
    // 读超时仅释放可能滞后的旧连接、施加 0 ms 冷却，绝不误触发 1 秒断连雪崩。
    disconnect(rst == IpcStatus::TimedOut ? 0ULL : disconnect_cooldown_us());
    return rst;
  }
  return IpcStatus::Ok;
}

bool IpcClient::roundtrip(const std::string& json_line, std::string* reply_line, int timeout_ms) {
  return roundtrip_ex(json_line, reply_line, timeout_ms) == IpcStatus::Ok;
}

}  // namespace otoha
