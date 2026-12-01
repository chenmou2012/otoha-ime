// Otoha 跨平台本地同步 IPC 客户端（Linux/macOS UDS，Windows Overlapped Named Pipe + SID 隔离）。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include <cstdint>
#include <string>

namespace otoha {

/// 返回单调递增时间戳（微秒）。
uint64_t monotonic_us();

/// 立即覆写并清空字符串内存缓冲，避免敏感输入残留。
void zeroize_string(std::string& s);

/// 跨平台本地同步 IPC 客户端，供 Fcitx5 与 librime/Weasel 前端共用。
///
/// 具备严格总超时、离线冷却退避，并在 Windows 上支持管道缺失时按限流策略静默拉起
/// `otoha-runtime.exe serve --auto`，使输入体验不依赖 Otoha Studio 窗口驻留。
class IpcClient {
 public:
  IpcClient();
  ~IpcClient();
  IpcClient(const IpcClient&) = delete;
  IpcClient& operator=(const IpcClient&) = delete;

  bool ensure_connected();
  bool is_connected() const;
  void disconnect(uint64_t cooldown_us = 1000000ULL);

  /// 单向通知发送（隐私态、上屏与统计上报），不等待回包。
  bool send_only(const std::string& json_line, int timeout_ms = 5);

  /// 带总超时上限的请求-响应往返调用；读超时时主动断连，避免滞后帧错位。
  bool roundtrip(const std::string& json_line, std::string* reply_line, int timeout_ms = 60);

  /// 解析当前平台默认端点（Windows 为当前用户 SID 命名管道，Unix 为 XDG UDS）。
  static std::string resolve_endpoint();
  static int default_sync_timeout_ms();
  static int sync_timeout_ms_for_syllables(size_t syllables);

 private:
  bool write_all(const char* data, size_t len, int timeout_ms);
  bool read_line(std::string* out, int timeout_ms);
#ifdef _WIN32
  bool maybe_autostart_runtime(const std::string& endpoint, uint64_t now_us);
  void* handle_ = nullptr;
  void* io_event_ = nullptr;
  uint64_t last_autostart_us_ = 0;
#else
  int fd_ = -1;
#endif
  uint64_t reconnect_at_us_ = 0;
  std::string rx_;
};

}  // namespace otoha
