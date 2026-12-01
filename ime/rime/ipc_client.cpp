#include "ipc_client.h"

#include <algorithm>
#include <chrono>
#include <cstdlib>
#include <cstring>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#endif

namespace otoha {

static constexpr size_t kMaxLineBytes = 65536;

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
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  if (!env || !env[0]) return 60;
  char* end = nullptr;
  long v = std::strtol(env, &end, 10);
  if (end == env || v < 5) return 60;
  return static_cast<int>(std::min<long>(v, 250));
}

int IpcClient::sync_timeout_ms_for_syllables(size_t syllables) {
  const char* env = std::getenv("OTOHA_SYNC_TIMEOUT_MS");
  if (env && env[0]) return default_sync_timeout_ms();
  if (syllables <= 15) return 60;
  const size_t extra = (syllables - 15) * 2;
  return static_cast<int>(std::min<size_t>(120, 60 + extra));
}

std::string IpcClient::resolve_endpoint() {
#ifdef _WIN32
  const char* override_pipe = std::getenv("OTOHA_WORKER_PIPE");
  if (override_pipe && override_pipe[0]) return override_pipe;
  const char* override_sock = std::getenv("OTOHA_WORKER_SOCKET");
  if (override_sock && override_sock[0]) return override_sock;
  return R"(\\.\pipe\otoha-worker)";
#else
  const char* override_sock = std::getenv("OTOHA_WORKER_SOCKET");
  if (override_sock && override_sock[0]) return override_sock;
  const char* runtime = std::getenv("XDG_RUNTIME_DIR");
  if (runtime && runtime[0]) return std::string(runtime) + "/otoha/worker.sock";
  return "/tmp/otoha-worker.sock";
#endif
}

IpcClient::IpcClient() = default;
IpcClient::~IpcClient() { disconnect(0); }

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
    CloseHandle(static_cast<HANDLE>(handle_));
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
  HANDLE h = CreateFileA(ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                         0, nullptr);
  if (h == INVALID_HANDLE_VALUE && GetLastError() == ERROR_PIPE_BUSY) {
    if (WaitNamedPipeA(ep.c_str(), 5)) {
      h = CreateFileA(ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                      0, nullptr);
    }
  }
  if (h == INVALID_HANDLE_VALUE) {
    reconnect_at_us_ = now + 1000000ULL;
    return false;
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
  size_t off = 0;
  while (off < len) {
    DWORD written = 0;
    if (!WriteFile(h, data + off, static_cast<DWORD>(len - off), &written, nullptr) ||
        written == 0) {
      return false;
    }
    off += written;
  }
  (void)timeout_ms;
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
    DWORD avail = 0;
    if (!PeekNamedPipe(h, nullptr, 0, nullptr, &avail, nullptr)) return false;
    if (avail == 0) {
      Sleep(1);
      continue;
    }
    char buf[4096];
    DWORD want = std::min<DWORD>(avail, sizeof(buf));
    DWORD got = 0;
    if (!ReadFile(h, buf, want, &got, nullptr) || got == 0) return false;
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
  if (!ensure_connected()) return false;
  std::string framed = json_line;
  if (framed.empty() || framed.back() != '\n') framed.push_back('\n');
  if (framed.size() > kMaxLineBytes) {
    zeroize_string(framed);
    return false;
  }
  const uint64_t start = monotonic_us();
  bool wok = write_all(framed.data(), framed.size(), std::min(timeout_ms, 5));
  zeroize_string(framed);
  if (!wok) {
    disconnect(1000000ULL);
    return false;
  }
  const uint64_t elapsed_ms = (monotonic_us() - start) / 1000ULL;
  int rem_ms = std::max(1, timeout_ms - static_cast<int>(elapsed_ms));
  if (!read_line(reply_line, rem_ms)) {
    // 读取超时或 EOF 时主动断开连接，避免滞后响应污染后续请求帧；
    // 此处使用无冷却直连重连，仅在 connect()/write_all() 失败时施加 1 秒退避。
    disconnect(0ULL);
    return false;
  }
  return true;
}

}  // namespace otoha
