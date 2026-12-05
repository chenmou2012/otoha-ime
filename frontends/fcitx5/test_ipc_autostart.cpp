// Otoha 前端冷启委托 `otohactl service ensure` 与冷却限流单元测试。
//
// 许可证：GPL-3.0-or-later
#include "ipc_client.h"

#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include <atomic>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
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

void test_ipc_client_cooldown_and_recovery() {
  const std::string sock =
      "/tmp/otoha-ipc-autostart-" + std::to_string(::getpid()) + ".sock";
  fs::remove(sock);
  ::setenv("OTOHA_WORKER_SOCKET", sock.c_str(), 1);
  ::unsetenv("OTOHA_NO_AUTOSTART");

  otoha::IpcClient client;
  uint32_t launches = 0;
  // 使 launcher 返回 true 且 autostart_cooldown_us > reconnect_backoff，确保真正覆盖 autostart 冷却逻辑
  client.set_autostart_hooks_for_test(
      [&](const std::string& ep) {
        OTOHA_CHECK(ep == sock);
        ++launches;
        return true;
      },
      /*cooldown_us=*/120000ULL);

  // 首次离线触发一次委托拉起，冷却期内即使再次触发连接也不得重复拉起
  OTOHA_CHECK(!client.ensure_connected());
  OTOHA_CHECK(launches == 1);
  OTOHA_CHECK(!client.ensure_connected());
  OTOHA_CHECK(launches == 1);

  // 冷却期满且服务端仍未就绪时，应允许再次触发拉起
  std::this_thread::sleep_for(std::chrono::milliseconds(150));
  OTOHA_CHECK(!client.ensure_connected());
  OTOHA_CHECK(launches == 2);

  // 服务端恢复监听后，热路径直连不再触发拉起
  std::this_thread::sleep_for(std::chrono::milliseconds(150));
  int srv = ::socket(AF_UNIX, SOCK_STREAM, 0);
  OTOHA_CHECK(srv >= 0);
  struct sockaddr_un addr {};
  addr.sun_family = AF_UNIX;
  std::memcpy(addr.sun_path, sock.c_str(), sock.size() + 1);
  OTOHA_CHECK(::bind(srv, reinterpret_cast<struct sockaddr*>(&addr), sizeof(addr)) == 0);
  OTOHA_CHECK(::listen(srv, 4) == 0);

  OTOHA_CHECK(client.ensure_connected());
  OTOHA_CHECK(client.is_connected());
  OTOHA_CHECK(launches == 2);

  client.disconnect(0);
  ::close(srv);
  fs::remove(sock);
}

void test_launch_delegates_to_otohactl_env_override() {
  const std::string dir = "/tmp/otoha-ctl-mock-" + std::to_string(::getpid());
  fs::remove_all(dir);
  fs::create_directories(dir);
  const std::string log_path = dir + "/args.txt";
  const std::string script_path = dir + "/fake-otohactl.sh";
  {
    std::ofstream out(script_path);
    out << "#!/bin/sh\n";
    out << "printf '%s\\n' \"$@\" > \"" << log_path << "\"\n";
  }
  ::chmod(script_path.c_str(), 0755);

  ::setenv("OTOHA_CTL_BIN", script_path.c_str(), 1);
  const std::string fake_ep = dir + "/worker with space.sock";

  // 显式关闭自动拉起时不得调用 otohactl
  ::setenv("OTOHA_NO_AUTOSTART", "1", 1);
  OTOHA_CHECK(!otoha::launch_otoha_runtime_once(fake_ep));
  OTOHA_CHECK(!fs::exists(log_path));
  ::unsetenv("OTOHA_NO_AUTOSTART");

  OTOHA_CHECK(otoha::launch_otoha_runtime_once(fake_ep));

  std::string recorded;
  for (int i = 0; i < 40; ++i) {
    if (fs::exists(log_path)) {
      std::ifstream in(log_path);
      std::string content((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
      if (!content.empty()) {
        recorded = content;
        break;
      }
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(25));
  }
  OTOHA_CHECK(recorded == "--endpoint\n" + fake_ep + "\nservice\nensure\n");

  ::unsetenv("OTOHA_CTL_BIN");
  fs::remove_all(dir);
}

void test_ipc_timeout_vs_disconnect_and_zero_cooldown() {
  const std::string sock =
      "/tmp/otoha-ipc-timeout-" + std::to_string(::getpid()) + ".sock";
  fs::remove(sock);
  ::setenv("OTOHA_WORKER_SOCKET", sock.c_str(), 1);
  ::setenv("OTOHA_NO_AUTOSTART", "1", 1);
  ::unsetenv("OTOHA_SYNC_TIMEOUT_MS");

  int srv = ::socket(AF_UNIX, SOCK_STREAM, 0);
  OTOHA_CHECK(srv >= 0);
  struct sockaddr_un addr {};
  addr.sun_family = AF_UNIX;
  std::memcpy(addr.sun_path, sock.c_str(), sock.size() + 1);
  OTOHA_CHECK(::bind(srv, reinterpret_cast<struct sockaddr*>(&addr), sizeof(addr)) == 0);
  OTOHA_CHECK(::listen(srv, 4) == 0);

  std::atomic<int> delay_ms{220};
  std::atomic<bool> force_eof{false};
  std::atomic<bool> stop_srv{false};
  std::thread th([&]() {
    while (!stop_srv.load()) {
      int cfd = ::accept(srv, nullptr, nullptr);
      if (cfd < 0) break;
      if (force_eof.load()) {
        ::close(cfd);
        continue;
      }
      std::thread([cfd, &delay_ms, &stop_srv]() {
        char buf[512];
        while (!stop_srv.load()) {
          ssize_t n = ::read(cfd, buf, sizeof(buf));
          if (n <= 0) break;
          const int d = delay_ms.load();
          if (d > 0) {
            std::this_thread::sleep_for(std::chrono::milliseconds(d));
          }
          const char* rep = "{\"ok\":true}\n";
          if (::send(cfd, rep, std::strlen(rep), MSG_NOSIGNAL) <= 0) break;
        }
        ::close(cfd);
      }).detach();
    }
  });

  otoha::IpcClient client;
  std::string reply;
  // 1. 默认 5000ms 防死锁阀下，220ms 高负载延迟必须正常成功，绝不误报离线
  OTOHA_CHECK(otoha::IpcClient::default_sync_timeout_ms() == 5000);
  OTOHA_CHECK(client.roundtrip_ex("{\"type\":\"ping\"}", &reply) == otoha::IpcStatus::Ok);
  OTOHA_CHECK(reply == "{\"ok\":true}");

  // 2. 触发短安全阀超时返回 TimedOut，且 0 ms 无冷却（后端恢复后下一请求立刻成功，无 1 秒雪崩）
  delay_ms.store(300);
  OTOHA_CHECK(client.roundtrip_ex("{\"type\":\"ping\"}", &reply, 90) == otoha::IpcStatus::TimedOut);
  delay_ms.store(0);
  const uint64_t t_recover = otoha::monotonic_us();
  OTOHA_CHECK(client.roundtrip_ex("{\"type\":\"ping\"}", &reply, 500) == otoha::IpcStatus::Ok);
  OTOHA_CHECK((otoha::monotonic_us() - t_recover) < 200000ULL);

  // 3. 对端直接关闭（EOF）在 < 50ms 内感知为 Disconnected
  client.disconnect(0);
  force_eof.store(true);
  const uint64_t t_eof = otoha::monotonic_us();
  OTOHA_CHECK(client.roundtrip_ex("{\"type\":\"ping\"}", &reply, 5000) ==
              otoha::IpcStatus::Disconnected);
  OTOHA_CHECK((otoha::monotonic_us() - t_eof) < 100000ULL);

  stop_srv.store(true);
  ::shutdown(srv, SHUT_RDWR);
  ::close(srv);
  if (th.joinable()) th.join();
  fs::remove(sock);
  ::unsetenv("OTOHA_NO_AUTOSTART");
}

}  // namespace

int main() {
  test_ipc_client_cooldown_and_recovery();
  test_launch_delegates_to_otohactl_env_override();
  test_ipc_timeout_vs_disconnect_and_zero_cooldown();
  std::cout << "test_ipc_autostart: 全部断言通过\n";
  return 0;
}
