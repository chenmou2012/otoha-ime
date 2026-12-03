// Otoha 跨平台 IPC 自动拉起与连续失败超过 3 次触发系统通知状态机单元测试。
//
// 许可证：GPL-3.0-or-later
#include "ipc_client.h"

#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <iostream>
#include <string>
#include <thread>

namespace fs = std::filesystem;

#define OTOHA_CHECK(cond)                                                              \
  do {                                                                                 \
    if (!(cond)) {                                                                     \
      std::cerr << "断言失败 [" << __FILE__ << ":" << __LINE__ << "]: " #cond << "\n"; \
      std::exit(1);                                                                    \
    }                                                                                  \
  } while (0)

namespace {

void test_bootstrap_already_online() {
  uint32_t launches = 0;
  uint32_t notifies = 0;
  auto res = otoha::run_runtime_bootstrap_sync(
      "/tmp/otoha-fake.sock", otoha::kAutostartBootstrapMaxAttempts, 2,
      [](const std::string&) { return true; },
      [&](const std::string&) {
        ++launches;
        return true;
      },
      [&](uint32_t) { ++notifies; }, [](uint32_t) {});
  OTOHA_CHECK(res.online);
  OTOHA_CHECK(res.attempts == 0);
  OTOHA_CHECK(res.failures == 0);
  OTOHA_CHECK(!res.notified);
  OTOHA_CHECK(launches == 0);
  OTOHA_CHECK(notifies == 0);
}

void test_bootstrap_recovers_on_fourth_attempt_without_notify() {
  uint32_t launches = 0;
  uint32_t notifies = 0;
  auto res = otoha::run_runtime_bootstrap_sync(
      "/tmp/otoha-fake.sock", otoha::kAutostartBootstrapMaxAttempts, 2,
      [&](const std::string&) { return launches >= 4; },
      [&](const std::string&) {
        ++launches;
        return true;
      },
      [&](uint32_t) { ++notifies; }, [](uint32_t) {});
  OTOHA_CHECK(res.online);
  OTOHA_CHECK(res.attempts == 4);
  OTOHA_CHECK(res.failures == 3);
  OTOHA_CHECK(!res.notified);
  OTOHA_CHECK(launches == 4);
  OTOHA_CHECK(notifies == 0);
}

void test_bootstrap_notifies_when_failures_exceed_three() {
  uint32_t launches = 0;
  uint32_t notifies = 0;
  uint32_t notified_failures = 0;
  auto res = otoha::run_runtime_bootstrap_sync(
      "/tmp/otoha-fake.sock", otoha::kAutostartBootstrapMaxAttempts, 2,
      [](const std::string&) { return false; },
      [&](const std::string&) {
        ++launches;
        return false;
      },
      [&](uint32_t fails) {
        ++notifies;
        notified_failures = fails;
      },
      [](uint32_t) {});
  OTOHA_CHECK(!res.online);
  OTOHA_CHECK(res.attempts == 4);
  OTOHA_CHECK(res.failures == 4);
  OTOHA_CHECK(res.notified);
  OTOHA_CHECK(launches == 4);
  OTOHA_CHECK(notifies == 1);
  OTOHA_CHECK(notified_failures == 4);
}

void test_ipc_client_reconnect_and_recovery() {
  fs::path tmp_dir =
      fs::temp_directory_path() / ("otoha-ipc-test-" + std::to_string(::getpid()));
  fs::create_directories(tmp_dir);
  fs::path sock_path = tmp_dir / "worker.sock";
  fs::remove(sock_path);

  ::setenv("OTOHA_WORKER_SOCKET", sock_path.c_str(), 1);
  ::setenv("OTOHA_NO_NOTIFY", "1", 1);

  // 场景 A：拉起本身同步返回失败（如二进制缺失）—— 第 4 次失败时触发且仅触发一次通知
  {
    otoha::IpcClient cli;
    uint32_t launches = 0;
    uint32_t notifies = 0;
    uint32_t notified_fails = 0;
    cli.set_autostart_hooks_for_test(
        [&](const std::string&) {
          ++launches;
          return false;
        },
        [&](uint32_t fails) {
          ++notifies;
          notified_fails = fails;
        },
        1000ULL);  // 1ms 冷却，便于快速覆盖状态迁移

    for (int i = 1; i <= 5; ++i) {
      OTOHA_CHECK(!cli.ensure_connected());
      std::this_thread::sleep_for(std::chrono::milliseconds(3));
      if (i <= 3) {
        OTOHA_CHECK(notifies == 0);
        OTOHA_CHECK(cli.autostart_failure_count() == static_cast<uint32_t>(i));
      } else {
        OTOHA_CHECK(notifies == 1);
        OTOHA_CHECK(notified_fails == 4);
        OTOHA_CHECK(cli.autostart_failure_notified());
      }
    }
    OTOHA_CHECK(launches == 4);
  }

  // 场景 B：拉起返回成功但进程启动后崩溃未监听端点 —— 4 轮冷却期满仍未连通时触发一次通知，恢复连通后计数归零
  {
    otoha::IpcClient cli;
    uint32_t launches = 0;
    uint32_t notifies = 0;
    cli.set_autostart_hooks_for_test(
        [&](const std::string&) {
          ++launches;
          return true;
        },
        [&](uint32_t) { ++notifies; }, 1000ULL);

    for (int i = 1; i <= 6; ++i) {
      OTOHA_CHECK(!cli.ensure_connected());
      std::this_thread::sleep_for(std::chrono::milliseconds(3));
    }
    OTOHA_CHECK(launches == 4);
    OTOHA_CHECK(notifies == 1);
    OTOHA_CHECK(cli.autostart_failure_count() == 4);
    OTOHA_CHECK(cli.autostart_failure_notified());

    // 建立真实监听端点模拟 otoha-runtime 恢复上线，验证自动重连并清空失败与通知标志
    int srv = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    OTOHA_CHECK(srv >= 0);
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::memcpy(addr.sun_path, sock_path.c_str(), sock_path.string().size() + 1);
    OTOHA_CHECK(::bind(srv, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0);
    OTOHA_CHECK(::listen(srv, 4) == 0);

    OTOHA_CHECK(cli.ensure_connected());
    OTOHA_CHECK(cli.autostart_failure_count() == 0);
    OTOHA_CHECK(!cli.autostart_failure_notified());
    cli.disconnect(0);
    ::close(srv);
  }

  fs::remove_all(tmp_dir);
}

}  // namespace

int main() {
  test_bootstrap_already_online();
  test_bootstrap_recovers_on_fourth_attempt_without_notify();
  test_bootstrap_notifies_when_failures_exceed_three();
  test_ipc_client_reconnect_and_recovery();
  std::cout << "test_ipc_autostart: 全部断言通过\n";
  return 0;
}
