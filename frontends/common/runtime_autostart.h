// Otoha 跨平台后台推理服务（otoha-runtime）探测、自拉起与失败系统通知模块。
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

/// 检查环境变量开关是否显式置为 `"1"`。
bool env_flag_enabled(const char* name);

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

}  // namespace otoha
