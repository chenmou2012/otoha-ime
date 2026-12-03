// Otoha 跨平台本地同步 IPC 客户端（Linux/macOS UDS，Windows Overlapped Named Pipe + SID 隔离）。
//
// 许可证：GPL-3.0-or-later
#pragma once

#include <cstdint>
#include <functional>
#include <string>

namespace otoha {

/// 自动拉起连续失败超过此次数（即第 4 次失败）后，向用户发送系统通知。
inline constexpr uint32_t kAutostartFailureNotifyThreshold = 3;

/// 启动引导阶段最多尝试拉起次数（首启 + 3 次重试 = 4 次，全部失败即超过 3 次）。
inline constexpr uint32_t kAutostartBootstrapMaxAttempts = kAutostartFailureNotifyThreshold + 1;

/// 返回单调递增时间戳（微秒）。
uint64_t monotonic_us();

/// 立即覆写并清空字符串内存缓冲，避免敏感输入残留。
void zeroize_string(std::string& s);

/// 单次轻量探测本地推理守护进程端点是否已就绪（不保留长连接）。
bool probe_runtime_endpoint(const std::string& endpoint);

/// 按平台规则尝试非阻塞拉起一次本地 `otoha-runtime` 守护进程。
/// - Linux：优先 `systemctl --user start otoha-worker.service`，无 systemd 或自定义端点时回退直启二进制；
/// - Windows：无窗口静默拉起同级或安装目录下的 `otoha-runtime.exe serve --auto`。
bool launch_otoha_runtime_once(const std::string& endpoint);

/// 通过当前桌面原生系统通知告知用户后台推理服务启动失败（内置跨进程去重）。
/// - Linux：优先 `notify-send`，缺失时回退 `busctl` 调用 `org.freedesktop.Notifications`；
/// - Windows：通过独立消息窗口调用 `Shell_NotifyIconW`（`NIF_INFO`）触发系统通知中心弹窗。
void notify_runtime_autostart_failed(uint32_t consecutive_failures);

/// 前端启动时异步检测本地守护进程；若离线则在后台线程自动尝试拉起，失败超过 3 次后发送系统通知。
/// 受 `OTOHA_NO_AUTOSTART=1` 开关控制，同一进程内自动防重入，不阻塞输入法事件循环。
void start_runtime_bootstrap_async();

/// 供单元测试调用的同步启动引导状态机（支持注入探测、拉起、通知与等待回调）。
struct RuntimeBootstrapResult {
  bool online = false;
  uint32_t attempts = 0;
  uint32_t failures = 0;
  bool notified = false;
};

RuntimeBootstrapResult run_runtime_bootstrap_sync(
    const std::string& endpoint, uint32_t max_attempts, uint32_t poll_steps_per_attempt,
    const std::function<bool(const std::string&)>& probe_fn,
    const std::function<bool(const std::string&)>& launch_fn,
    const std::function<void(uint32_t)>& notify_fn,
    const std::function<void(uint32_t)>& sleep_ms_fn);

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
