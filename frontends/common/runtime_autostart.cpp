// Otoha 前端冷启拉起薄委托实现：离线时非阻塞调用必装的 `otohactl service ensure`。
//
// 许可证：GPL-3.0-or-later

#include "runtime_autostart.h"
#include "ipc_client.h"

#include <atomic>
#include <cstdlib>
#include <cstring>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

namespace otoha {

bool env_flag_enabled(const char* name) {
  const char* v = std::getenv(name);
  return v && std::strcmp(v, "1") == 0;
}

namespace {

#ifdef _WIN32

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

/// 按 Win32 `CommandLineToArgvW` 规则转义单个宽字符命令行参数（处理空格、双引号与尾部反斜杠）。
std::wstring quote_windows_arg_w(const std::wstring& arg) {
  if (!arg.empty() && arg.find_first_of(L" \t\n\v\"") == std::wstring::npos) {
    return arg;
  }
  std::wstring out;
  out.push_back(L'"');
  size_t backslashes = 0;
  for (wchar_t ch : arg) {
    if (ch == L'\\') {
      ++backslashes;
    } else if (ch == L'"') {
      out.append(backslashes * 2 + 1, L'\\');
      out.push_back(L'"');
      backslashes = 0;
    } else {
      if (backslashes > 0) {
        out.append(backslashes, L'\\');
        backslashes = 0;
      }
      out.push_back(ch);
    }
  }
  if (backslashes > 0) {
    out.append(backslashes * 2, L'\\');
  }
  out.push_back(L'"');
  return out;
}

/// 按优先级查找必装的 `otohactl.exe`：`OTOHA_CTL_BIN` → 模块同目录 → 上级 `bin/` → 子级 `bin/` → PATH。
std::wstring locate_windows_ctl_exe() {
  wchar_t env_buf[4096];
  const DWORD env_len = GetEnvironmentVariableW(L"OTOHA_CTL_BIN", env_buf, 4096);
  if (env_len > 0 && env_len < 4096) {
    std::wstring p(env_buf, env_len);
    return file_exists_w(p) ? p : std::wstring();
  }

  HMODULE hmod = nullptr;
  if (GetModuleHandleExW(
          GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
          reinterpret_cast<LPCWSTR>(&locate_windows_ctl_exe), &hmod)) {
    wchar_t mod_buf[4096];
    const DWORD mod_len = GetModuleFileNameW(hmod, mod_buf, 4096);
    if (mod_len > 0 && mod_len < 4096) {
      const std::wstring mod_dir = parent_dir_w(std::wstring(mod_buf, mod_len));
      const std::wstring parent = parent_dir_w(mod_dir);
      const std::wstring candidates[] = {
          mod_dir + L"\\otohactl.exe",
          parent + L"\\bin\\otohactl.exe",
          mod_dir + L"\\bin\\otohactl.exe",
      };
      for (const auto& c : candidates) {
        if (!c.empty() && file_exists_w(c)) return c;
      }
    }
  }
  const wchar_t* env_roots[] = {L"LOCALAPPDATA", L"ProgramFiles"};
  for (const wchar_t* var : env_roots) {
    wchar_t root_buf[4096];
    const DWORD root_len = GetEnvironmentVariableW(var, root_buf, 4096);
    if (root_len > 0 && root_len < 4096) {
      const std::wstring candidate = std::wstring(root_buf, root_len) + L"\\Otoha\\bin\\otohactl.exe";
      if (file_exists_w(candidate)) return candidate;
    }
  }
  return L"otohactl.exe";
}

#else

bool is_executable_file(const std::string& path) {
  struct stat st {};
  return !path.empty() && ::stat(path.c_str(), &st) == 0 && S_ISREG(st.st_mode) &&
         ::access(path.c_str(), X_OK) == 0;
}

/// 按优先级查找必装的 `otohactl`：`OTOHA_CTL_BIN` → `~/.local/bin/otohactl` → `/usr/bin/otohactl` → PATH。
std::string locate_unix_ctl_bin() {
  const char* env_bin = std::getenv("OTOHA_CTL_BIN");
  if (env_bin && env_bin[0]) {
    std::string p(env_bin);
    return is_executable_file(p) ? p : std::string();
  }
  if (const char* otoha_home = std::getenv("OTOHA_HOME"); otoha_home && otoha_home[0]) {
    std::string portable = std::string(otoha_home) + "/current/bin/otohactl";
    if (is_executable_file(portable)) return portable;
  }
  if (const char* home = std::getenv("HOME"); home && home[0]) {
    std::string local = std::string(home) + "/.local/bin/otohactl";
    if (is_executable_file(local)) return local;
    std::string portable = std::string(home) + "/.otoha/current/bin/otohactl";
    if (is_executable_file(portable)) return portable;
  }
  const char* candidates[] = {
      "/usr/bin/otohactl",
      "/usr/local/bin/otohactl",
  };
  for (const char* c : candidates) {
    if (is_executable_file(c)) return c;
  }
  return "otohactl";
}

/// 采用双 fork 脱离父进程组，后台非阻塞执行 `otohactl`，避免在输入法宿主进程中产生僵尸子进程。
///
/// 关键并发安全约束：在多线程宿主进程（如 `fcitx5`）内调用 `::fork()` 后，子进程仅允许调用
/// async-signal-safe 系统调用，因此 `argv` 指针表必须在 `::fork()` 之前完成构造，且显式关闭继承的 fd >= 3。
bool spawn_detached_unix(const std::string& bin, const std::vector<std::string>& args) {
  if (bin.empty()) return false;
  std::vector<char*> argv;
  argv.reserve(args.size() + 2);
  argv.push_back(const_cast<char*>(bin.c_str()));
  for (const auto& a : args) {
    argv.push_back(const_cast<char*>(a.c_str()));
  }
  argv.push_back(nullptr);
  const long max_fd_raw = ::sysconf(_SC_OPEN_MAX);
  const int max_fd = (max_fd_raw > 3 && max_fd_raw <= 4096) ? static_cast<int>(max_fd_raw) : 1024;

  pid_t first = ::fork();
  if (first < 0) return false;
  if (first == 0) {
    (void)::setsid();
    pid_t second = ::fork();
    if (second == 0) {
      int devnull = ::open("/dev/null", O_RDWR);
      if (devnull >= 0) {
        (void)::dup2(devnull, STDIN_FILENO);
        (void)::dup2(devnull, STDOUT_FILENO);
        (void)::dup2(devnull, STDERR_FILENO);
        if (devnull > STDERR_FILENO) ::close(devnull);
      }
#if defined(__linux__) && defined(CLOSE_RANGE_UNSHARE)
      if (::close_range(3, ~0U, 0) != 0) {
        for (int fd = 3; fd < max_fd; ++fd) ::close(fd);
      }
#else
      for (int fd = 3; fd < max_fd; ++fd) ::close(fd);
#endif
      ::execvp(bin.c_str(), argv.data());
      ::_exit(127);
    }
    ::_exit(0);
  }
  int status = 0;
  while (::waitpid(first, &status, 0) < 0 && errno == EINTR) {
  }
  return true;
}

#endif

}  // namespace

bool probe_runtime_endpoint(const std::string& endpoint) {
  if (endpoint.empty()) return false;
#ifdef _WIN32
  std::wstring wide_ep = utf8_to_wide(endpoint);
  if (wide_ep.empty()) return false;
  if (WaitNamedPipeW(wide_ep.c_str(), 100)) return true;
  HANDLE h = CreateFileW(wide_ep.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                         FILE_FLAG_OVERLAPPED, nullptr);
  if (h != INVALID_HANDLE_VALUE) {
    CloseHandle(h);
    return true;
  }
  return false;
#else
  struct sockaddr_un addr {};
  if (endpoint.size() >= sizeof(addr.sun_path)) return false;
#ifdef SOCK_CLOEXEC
  int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
#else
  int fd = ::socket(AF_UNIX, SOCK_STREAM, 0);
#endif
  if (fd < 0) return false;
  addr.sun_family = AF_UNIX;
  std::memcpy(addr.sun_path, endpoint.c_str(), endpoint.size() + 1);
  const bool ok = (::connect(fd, reinterpret_cast<struct sockaddr*>(&addr), sizeof(addr)) == 0);
  ::close(fd);
  return ok;
#endif
}

bool launch_otoha_runtime_once(const std::string& endpoint) {
  if (env_flag_enabled("OTOHA_NO_AUTOSTART")) return false;
#ifdef _WIN32
  const std::wstring exe = locate_windows_ctl_exe();
  if (exe.empty()) return false;
  std::wstring cmdline = quote_windows_arg_w(exe) + L" --endpoint " +
                         quote_windows_arg_w(utf8_to_wide(endpoint)) + L" service ensure";
  STARTUPINFOW si{};
  si.cb = sizeof(si);
  PROCESS_INFORMATION pi{};
  std::vector<wchar_t> mutable_cmd(cmdline.begin(), cmdline.end());
  mutable_cmd.push_back(L'\0');
  const DWORD flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
  const BOOL ok = CreateProcessW(nullptr, mutable_cmd.data(), nullptr, nullptr, FALSE, flags,
                                 nullptr, nullptr, &si, &pi);
  if (!ok) return false;
  CloseHandle(pi.hThread);
  CloseHandle(pi.hProcess);
  return true;
#else
  const std::string bin = locate_unix_ctl_bin();
  if (bin.empty()) return false;
  return spawn_detached_unix(bin, {"--endpoint", endpoint, "service", "ensure"});
#endif
}

void start_runtime_bootstrap_async() {
  if (env_flag_enabled("OTOHA_NO_AUTOSTART")) return;
  static std::atomic<bool> started{false};
  if (started.exchange(true, std::memory_order_acq_rel)) return;

  const std::string ep = IpcClient::resolve_endpoint();
  std::thread([ep]() {
    if (!probe_runtime_endpoint(ep)) {
      (void)launch_otoha_runtime_once(ep);
    }
  }).detach();
}

}  // namespace otoha
