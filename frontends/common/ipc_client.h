// Otoha 跨平台本地同步 IPC 客户端（Linux/macOS UDS，Windows Overlapped Named Pipe + SID 隔离）。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include "runtime_autostart.h"

#include <cstdint>
#include <functional>
#include <string>

namespace otoha {

/// 返回单调递增时间戳（微秒）。
uint64_t monotonic_us();

/// 立即覆写并清空字符串内存缓冲，避免敏感输入残留。
void zeroize_string(std::string& s);

/// 跨平台本地同步 IPC 客户端，供 Fcitx5 与 librime/Weasel 前端共用。
///
/// 具备严格总超时、离线冷却退避，并在 Windows 与 Linux 上均支持端点缺失时按限流策略静默拉起
/// `otoha-runtime`，连续失败超过 3 次后触发原生系统通知，恢复连接后自动清零计数。
class IpcClient {
 public:
  using LaunchFn = std::function<bool(const std::string& endpoint)>;
  using NotifyFn = std::function<void(uint32_t consecutive_failures)>;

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

  /// 供单元测试注入自定义的拉起、通知回调与冷却时间。
  void set_autostart_hooks_for_test(LaunchFn launcher, NotifyFn notifier,
                                    uint64_t cooldown_us = 5000000ULL);
  uint32_t autostart_failure_count() const { return autostart_failures_; }
  bool autostart_failure_notified() const { return autostart_failure_notified_; }

  /// 解析当前平台默认端点（Windows 为当前用户 SID 命名管道，Unix 为 XDG UDS）。
  static std::string resolve_endpoint();
  static int default_sync_timeout_ms();
  static int sync_timeout_ms_for_syllables(size_t syllables);

 private:
  bool write_all(const char* data, size_t len, int timeout_ms);
  bool read_line(std::string* out, int timeout_ms);
  bool maybe_autostart_runtime(const std::string& endpoint, uint64_t now_us);
  void reset_autostart_state();

#ifdef _WIN32
  void* handle_ = nullptr;
  void* io_event_ = nullptr;
#else
  int fd_ = -1;
#endif
  uint64_t reconnect_at_us_ = 0;
  uint64_t last_autostart_us_ = 0;
  uint64_t autostart_cooldown_us_ = 5000000ULL;
  uint32_t autostart_failures_ = 0;
  bool autostart_in_flight_ = false;
  bool autostart_failure_notified_ = false;
  LaunchFn test_launch_fn_;
  NotifyFn test_notify_fn_;
  std::string rx_;
};

}  // namespace otoha
