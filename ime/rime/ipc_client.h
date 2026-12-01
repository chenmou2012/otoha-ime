#pragma once
#include <cstdint>
#include <string>

namespace otoha {

uint64_t monotonic_us();
void zeroize_string(std::string& s);

// 跨平台本地同步 IPC 客户端（Linux/macOS Unix Domain Socket，Windows Named Pipe）。
// 许可证：GPL-3.0-or-later
// 仅在 librime 单线程内调用，带超时上限与离线冷却退避。
class IpcClient {
 public:
  IpcClient();
  ~IpcClient();
  IpcClient(const IpcClient&) = delete;
  IpcClient& operator=(const IpcClient&) = delete;

  bool ensure_connected();
  bool is_connected() const;
  void disconnect(uint64_t cooldown_us = 1000000ULL);

  // 单向非阻塞通知发送（隐私态、上屏与统计上报），不等待回包。
  bool send_only(const std::string& json_line, int timeout_ms = 5);

  // 带总超时上限的同步请求-响应往返调用；读超时时主动断连，避免滞后帧错位。
  bool roundtrip(const std::string& json_line, std::string* reply_line, int timeout_ms = 60);

  static std::string resolve_endpoint();
  static int default_sync_timeout_ms();
  static int sync_timeout_ms_for_syllables(size_t syllables);

 private:
  bool write_all(const char* data, size_t len, int timeout_ms);
  bool read_line(std::string* out, int timeout_ms);

#ifdef _WIN32
  void* handle_ = nullptr;
  void* io_event_ = nullptr;
#else
  int fd_ = -1;
#endif
  uint64_t reconnect_at_us_ = 0;
  std::string rx_;
};

}  // namespace otoha
