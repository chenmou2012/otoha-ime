// Otoha 前端冷启委托 `otohactl service ensure` 与冷却限流单元测试。
//
// 许可证：GPL-3.0-or-later
#include "ipc_client.h"

#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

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
  client.set_autostart_hooks_for_test(
      [&](const std::string& ep) {
        OTOHA_CHECK(ep == sock);
        ++launches;
        return false;
      },
      /*cooldown_us=*/30000ULL);

  // 首次离线触发一次委托拉起，冷却期内再次连接不会重复触发
  OTOHA_CHECK(!client.ensure_connected());
  OTOHA_CHECK(launches == 1);
  OTOHA_CHECK(!client.ensure_connected());
  OTOHA_CHECK(launches == 1);

  // 冷却期满后允许再次触发，且服务端恢复监听后热路径直连不再触发拉起
  std::this_thread::sleep_for(std::chrono::milliseconds(40));
  int srv = ::socket(AF_UNIX, SOCK_STREAM, 0);
  OTOHA_CHECK(srv >= 0);
  struct sockaddr_un addr {};
  addr.sun_family = AF_UNIX;
  std::memcpy(addr.sun_path, sock.c_str(), sock.size() + 1);
  OTOHA_CHECK(::bind(srv, reinterpret_cast<struct sockaddr*>(&addr), sizeof(addr)) == 0);
  OTOHA_CHECK(::listen(srv, 4) == 0);

  OTOHA_CHECK(client.ensure_connected());
  OTOHA_CHECK(client.is_connected());
  OTOHA_CHECK(launches == 1);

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
    out << "printf '%s\\n' \"$*\" > \"" << log_path << "\"\n";
  }
  ::chmod(script_path.c_str(), 0755);

  ::setenv("OTOHA_CTL_BIN", script_path.c_str(), 1);
  ::unsetenv("OTOHA_NO_AUTOSTART");

  const std::string fake_ep = dir + "/worker.sock";
  OTOHA_CHECK(otoha::launch_otoha_runtime_once(fake_ep));

  std::string recorded;
  for (int i = 0; i < 40; ++i) {
    if (fs::exists(log_path)) {
      std::ifstream in(log_path);
      std::getline(in, recorded);
      if (!recorded.empty()) break;
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(25));
  }
  OTOHA_CHECK(recorded == "--endpoint " + fake_ep + " service ensure");

  ::unsetenv("OTOHA_CTL_BIN");
  fs::remove_all(dir);
}

}  // namespace

int main() {
  test_ipc_client_cooldown_and_recovery();
  test_launch_delegates_to_otohactl_env_override();
  std::cout << "test_ipc_autostart: 全部断言通过\n";
  return 0;
}
