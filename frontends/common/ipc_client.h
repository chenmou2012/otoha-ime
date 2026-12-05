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

/// 本地同步 IPC 调用结果分类：显式区分内核真断连与高负载防死锁超时，杜绝把「慢」误判为「离线」。
enum class IpcStatus {
  Ok = 0,
  Disconnected = 1,   // 端点缺失、对端关闭 EOF、连接重置或命名管道断开
  TimedOut = 2,       // 超过防死锁安全阀（对端高负载繁忙或挂起），不施加惩罚冷却
  ProtocolError = 3,  // 单行超限或协议帧异常
};

/// 跨平台本地同步 IPC 客户端，供 Fcitx5 与 librime/Weasel 前端共用。
///
/// 采用长防死锁安全阀（默认 compose 5000 ms、配置查询 2000 ms，可设为 0 无限等待），
/// 仅在内核明确报断连时触发短退避与按限流委托 `otohactl service ensure`。
class IpcClient {
 public:
  using LaunchFn = std::function<bool(const std::string& endpoint)>;

  IpcClient();
  ~IpcClient();
  IpcClient(const IpcClient&) = delete;
  IpcClient& operator=(const IpcClient&) = delete;

  bool ensure_connected();
  bool is_connected() const;
  void disconnect(uint64_t cooldown_us = 250000ULL);

  /// 单向通知发送（隐私态、上屏、手动切态与统计上报），返回精确状态。
  IpcStatus send_only_ex(const std::string& json_line, int timeout_ms = 1000);
  bool send_only(const std::string& json_line, int timeout_ms = 1000);

  /// 同步请求-响应往返调用：
  /// - `timeout_ms < 0` 使用默认防死锁安全阀（`default_sync_timeout_ms()`）；
  /// - `timeout_ms == 0` 禁用超时无限等待（仅靠内核 EOF/错误感知断连）；
  /// - 超时时断开可能滞后错位的旧连接但施加 0 ms 冷却，绝不触发 1 秒雪崩。
  IpcStatus roundtrip_ex(const std::string& json_line, std::string* reply_line,
                         int timeout_ms = -1);
  bool roundtrip(const std::string& json_line, std::string* reply_line, int timeout_ms = -1);

  /// 供单元测试注入自定义拉起钩子与冷却时间。
  void set_autostart_hooks_for_test(LaunchFn launcher, uint64_t cooldown_us = 5000000ULL);

  /// 解析当前平台默认端点（Windows 为当前用户 SID 命名管道，Unix 为 XDG UDS）。
  static std::string resolve_endpoint();
  static int default_sync_timeout_ms();
  static int config_sync_timeout_ms();
  static int sync_timeout_ms_for_syllables(size_t syllables);

 private:
  uint64_t disconnect_cooldown_us() const;
  IpcStatus write_all(const char* data, size_t len, int timeout_ms);
  IpcStatus read_line(std::string* out, int timeout_ms);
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
  LaunchFn test_launch_fn_;
  std::string rx_;
};

}  // namespace otoha
