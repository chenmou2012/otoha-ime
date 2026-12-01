// Otoha 零 rime-ice 独立端到端验收套件（真实 patched fcitx5-rime + librime-otoha + ONNX 守护进程）。
//
// 许可证：GPL-3.0-or-later
// 严格在隔离沙盒运行，不触碰桌面 Fcitx D-Bus 会话，也不依赖任何 rime-ice 词库文件。

#include "ipc_client.h"
#include "rimeengine.h"

#include <dlfcn.h>
#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/eventloopinterface.h>
#include <fcitx/candidatelist.h>
#include <fcitx/focusgroup.h>
#include <fcitx/inputpanel.h>

#include <chrono>
#include <cstdlib>
#include <iostream>
#include <stdexcept>
#include <string>
#include <thread>

using namespace fcitx;

class TestContext : public InputContext {
 public:
  std::string committed;
  explicit TestContext(InputContextManager& m) : InputContext(m, "otoha-rime-test") { created(); }
  ~TestContext() { destroy(); }
  const char* frontend() const override { return "otoha-rime-test"; }
  void commitStringImpl(const std::string& s) override { committed += s; }
  void deleteSurroundingTextImpl(int, unsigned) override {}
  void forwardKeyImpl(const ForwardKeyEvent&) override {}
  void updatePreeditImpl() override {}
};

static void require(bool ok, const char* error) {
  if (!ok) throw std::runtime_error(error);
}
static void require(bool ok, const std::string& error) {
  if (!ok) throw std::runtime_error(error);
}

int main(int argc, char** argv) {
  try {
    Instance instance(argc, argv);
    instance.addonManager().registerDefaultLoader(nullptr);
    instance.initialize();
    auto* engine = dynamic_cast<fcitx::rime::RimeEngine*>(instance.inputMethodEngine("rime"));
    require(engine, "加载补丁版 fcitx5-rime 失败");
    TestContext ic(instance.inputContextManager());
    FocusGroup group("otoha-rime-test", instance.inputContextManager());
    ic.setFocusGroup(&group);
    ic.focusIn();
    instance.setCurrentInputMethod(&ic, "rime", false);
    auto* state = engine->state(&ic);
    engine->api()->join_maintenance_thread();
    InputMethodEntry entry("rime", "Rime", "zh_CN", "rime");

    auto key = [&](const char* name) {
      KeyEvent event(&ic, Key(name));
      engine->keyEvent(entry, event);
    };
    auto type = [&](const std::string& text) {
      for (char c : text) {
        if (c == ';') {
          key("semicolon");
        } else if (c == '=') {
          key("equal");
        } else if (c == '*') {
          key("asterisk");
        } else if (c == ',') {
          key("comma");
        } else if (c == '[') {
          key("bracketleft");
        } else if (c == ']') {
          key("bracketright");
        } else {
          key(std::string(1, c).c_str());
        }
      }
    };
    auto list = [&]() { return ic.inputPanel().candidateList().get(); };

    auto library = dlopen(std::getenv("OTOHA_RIME_MODULE"), RTLD_NOW | RTLD_NOLOAD);
    using ModuleCall = const char* (*)(uintptr_t, const char*);
    auto moduleCall =
        library ? reinterpret_cast<ModuleCall>(dlsym(library, "otoha_rime_call")) : nullptr;
    auto selectionMeta = [&](int index) {
      if (!moduleCall) return std::string{};
      return std::string(moduleCall(
          state->session(),
          ("{\"op\":\"selection\",\"index\":" + std::to_string(index) + "}").c_str()));
    };

    const bool offlineTest = std::getenv("OTOHA_TEST_OFFLINE") != nullptr;

    auto adminCall = [&](const std::string& req) -> std::string {
      otoha::IpcClient cli;
      std::string rep;
      require(cli.roundtrip(req, &rep, 5000), "管理 IPC 调用失败");
      return rep;
    };

    int inputPanelPaints = 0;
    auto uiWatcher = instance.watchEvent(
        EventType::InputContextUpdateUI, EventWatcherPhase::Default, [&](Event& event) {
          auto& uiEvent = static_cast<InputContextUpdateUIEvent&>(event);
          if (uiEvent.inputContext() == &ic &&
              uiEvent.component() == UserInterfaceComponent::InputPanel) {
            ++inputPanelPaints;
          }
        });
    (void)uiWatcher;

    bool passed = false;
    std::string error;
    std::unique_ptr<EventSourceTime> idleVerifyTimer;
    auto timer = instance.eventLoop().addTimeEvent(
        CLOCK_MONOTONIC, now(CLOCK_MONOTONIC) + 50000, 1000, [&](EventSourceTime*, uint64_t) {
          try {
            state->selectSchema("otoha");
            engine->api()->set_option(state->session(), "ascii_mode", false);

            // 离线模式专项验收：打字显式显示「OtohaRuntime 离线」，空格不误上屏，Enter 直出英文
            if (offlineTest) {
              ic.committed.clear();
              type("woaixiedaima");
              require(list() && !list()->empty(), "离线模式未展示状态候选");
              require(list()->candidate(0).text().toString() == "OtohaRuntime 离线",
                      "离线模式首位文本不匹配：" + list()->candidate(0).text().toString());
              key("space");
              require(ic.committed.empty(), "离线模式按空格不应把离线提示语上屏");
              key("Return");
              require(ic.committed == "woaixiedaima",
                      "离线模式按 Enter 应原样上屏英文，实际：" + ic.committed);
              passed = true;
              instance.eventLoop().exit();
              return false;
            }

            // 1. 零 rime-ice 独立全拼：每键严格单次绘制（零闪烁）+ 原生神经下划线
            const int uiBefore = inputPanelPaints;
            type("woaixiedaima");
            require(inputPanelPaints == uiBefore + 12,
                    "检测到闪烁：预期 12 次绘制，实际 " +
                        std::to_string(inputPanelPaints - uiBefore));
            require(list() && !list()->empty(), "全拼候选为空");
            require(list()->candidate(0).text().toString() == "我爱写代码",
                    "全拼首选不匹配：" + list()->candidate(0).text().toString());
            require(selectionMeta(0).find("\"source\":\"otoha\"") != std::string::npos,
                    "首位来源应为 otoha");
            require(list()->candidate(0).text().formatAt(0).test(TextFormatFlag::Underline),
                    "神经首选缺少原生下划线标记");

            // 2. 高频标点一键顶屏
            ic.committed.clear();
            key("comma");
            require(ic.committed == "我爱写代码，",
                    "标点顶屏结果不符：" + ic.committed);

            // 3. 未完音节续写与逐键非空防闪烁（全拼单声母 n、1 字+声母 nih、简拼 nh 及长句未完尾段）
            for (const char ch : std::string("nihaoma")) {
              const std::string ks(1, ch);
              key(ks.c_str());
              require(list() && !list()->empty(),
                      std::string("全拼逐键输入 nihaoma 在按键 ") + ch + " 时候选窗意外消失");
            }
            key("Escape");
            type("nh");
            require(list() && !list()->empty(), "全拼纯声母简拼 nh 候选为空");
            key("Escape");
            type("tianqizhenh");
            require(list() && !list()->empty(), "未完音节候选为空");
            const std::string ptxt = list()->candidate(0).text().toString();
            require(ptxt.rfind("天气真", 0) == 0, "未完音节前缀不匹配：" + ptxt);
            key("Escape");

            // 4. 多路径切分（等长 + 拆音节）
            type("woquxianwan");
            require(list() && list()->candidate(0).text().toString() == "我去西安玩",
                    "多路径切分不匹配：" + list()->candidate(0).text().toString());
            key("Escape");

            // 5. 实时热切小鹤双拼（零 Rime 重新部署），并断言逐键（含第 3 键仅声母）候选窗全程不闪烁消失
            require(adminCall("{\"type\":\"update_config\",\"patch\":{\"input_scheme\":\"flypy\"}}")
                        .find("\"ok\":true") != std::string::npos,
                    "热切小鹤双拼失败");
            ic.committed.clear();
            for (const char ch : std::string("jbtmtmqi")) {
              const std::string ks(1, ch);
              key(ks.c_str());
              require(list() && !list()->empty(),
                      std::string("小鹤双拼逐键输入 jbtmtmqi 在按键 ") + ch + " 时候选窗意外消失");
            }
            require(list()->candidate(0).text().toString() == "今天天气",
                    "小鹤双拼 jbtmtmqi 预期今天天气，实际：" + list()->candidate(0).text().toString());
            key("space");
            require(ic.committed == "今天天气", "小鹤上屏异常：" + ic.committed);

            // 6. 实时热切微软双拼（含动态分号 `;` -> ing，且空输入 `;` 仍出中文分号）
            require(adminCall("{\"type\":\"update_config\",\"patch\":{\"input_scheme\":\"mspy\"}}")
                        .find("\"scheme_uses_semicolon\":true") != std::string::npos,
                    "热切微软双拼失败");
            ic.committed.clear();
            key("semicolon");
            require(ic.committed == "；", "空输入分号应输出中文分号，实际：" + ic.committed);
            ic.committed.clear();
            type("m;tm");
            require(list() && list()->candidate(0).text().toString() == "明天",
                    "微软双拼 m;tm 预期明天，实际：" + list()->candidate(0).text().toString());
            key("space");
            require(ic.committed == "明天", "微软双拼上屏异常");

            // 7. 切回全拼 + 模糊音 z/zh：zongguo -> 中国
            require(
                adminCall(
                    "{\"type\":\"update_config\",\"patch\":{\"input_scheme\":\"full_pinyin\","
                    "\"fuzzy_pinyin\":{\"enabled\":true,\"z_zh\":true}}}")
                    .find("\"ok\":true") != std::string::npos,
                "开启模糊音失败");
            type("zongguo");
            require(list() && list()->candidate(0).text().toString() == "中国",
                    "模糊音 zongguo 预期中国，实际：" + list()->candidate(0).text().toString());
            key("Escape");
            adminCall(
                "{\"type\":\"update_config\",\"patch\":{\"fuzzy_pinyin\":{\"enabled\":false}}}");

            // 8. 繁体中文实时输出
            adminCall("{\"type\":\"update_config\",\"patch\":{\"traditional_chinese\":true}}");
            type("woaixiedaima");
            require(list() && list()->candidate(0).text().toString() == "我愛寫代碼",
                    "繁体输出异常：" + list()->candidate(0).text().toString());
            key("Escape");
            adminCall("{\"type\":\"update_config\",\"patch\":{\"traditional_chinese\":false}}");

            // 9. 原生 `[` / `]` 以词定字（零 Lua 依赖）
            ic.committed.clear();
            type("woaixiedaima");
            key("bracketleft");
            require(ic.committed == "我", "`[` 定首字异常：" + ic.committed);
            ic.committed.clear();
            type("woaixiedaima");
            key("bracketright");
            require(ic.committed == "码", "`]` 定尾字异常：" + ic.committed);

            // 10. 用户自定义短语与原生 Rust 计算器
            adminCall(
                "{\"type\":\"save_user_phrases\",\"phrases\":[{\"id\":\"t1\",\"code\":\"otohadev\","
                "\"text\":\"音羽研发组\",\"weight\":200,\"scheme_filter\":\"\",\"enabled\":true}]}");
            ic.committed.clear();
            type("otohadev");
            require(list() && list()->candidate(0).text().toString() == "音羽研发组",
                    "自定义短语未置顶");
            key("space");
            require(ic.committed == "音羽研发组", "自定义短语上屏异常");

            ic.committed.clear();
            type("=128*64");
            require(list() && list()->candidate(0).text().toString() == "8192",
                    "计算器输出异常：" + list()->candidate(0).text().toString());
            key("space");
            require(ic.committed == "8192", "计算器上屏异常");

            // 11. 每页候选词数量默认 7 及热切换至 9 / 5（零重启、零重新部署即时生效）
            type("woaixiedaima");
            require(list() && list()->size() == 7,
                    "默认每页候选数预期 7，实际：" +
                        std::to_string(list() ? list()->size() : -1));
            key("Escape");
            require(adminCall("{\"type\":\"update_config\",\"patch\":{\"candidate_page_size\":9}}")
                        .find("\"candidate_page_size\":9") != std::string::npos,
                    "更新 candidate_page_size=9 失败");
            std::this_thread::sleep_for(std::chrono::milliseconds(60));
            type("woaixiedaima");
            require(list() && list()->size() == 9,
                    "热切每页候选数至 9 后预期 9，实际：" +
                        std::to_string(list() ? list()->size() : -1));
            key("Escape");
            require(adminCall("{\"type\":\"update_config\",\"patch\":{\"candidate_page_size\":7}}")
                        .find("\"candidate_page_size\":7") != std::string::npos,
                    "恢复 candidate_page_size=7 失败");
            std::this_thread::sleep_for(std::chrono::milliseconds(60));

            // 12. 密码框隐私隔离
            ic.setCapabilityFlags(CapabilityFlag::Password);
            type("woaixiedaima");
            require(!list() || list()->empty(), "密码框中不应产生 Otoha 候选");
            key("Escape");
            ic.setCapabilityFlags(CapabilityFlags{});

            // 12. 停手防抖低分差 `⇥` 轻提示 + Tab 原地整句轮换
            adminCall(
                "{\"type\":\"update_config\",\"patch\":{\"sentence_cycle_hint_margin\":1.5,"
                "\"sentence_cycle_hint_delay_ms\":80}}");
            type("taqulebeijing");
            require(list() && !list()->empty(), "低分差测试候选为空");
            require(selectionMeta(0).find("⇥") == std::string::npos,
                    "打字瞬间不应立刻出现 ⇥（必须等待停手防抖）");
            const std::string beforeTab = list()->candidate(0).text().toString();

            idleVerifyTimer = instance.eventLoop().addTimeEvent(
                CLOCK_MONOTONIC, now(CLOCK_MONOTONIC) + 180000ULL, 10000,
                [&, beforeTab](EventSourceTime*, uint64_t) {
                  try {
                    require(selectionMeta(0).find("⇥") != std::string::npos,
                            "停手防抖到期后应亮起单字符 ⇥ 轻提示");
                    key("Tab");
                    require(list() && list()->candidate(0).text().toString() != beforeTab,
                            "按 Tab 后整句首位应切换至备选整句");
                    key("space");
                    passed = true;
                  } catch (const std::exception& ex) {
                    error = ex.what();
                  }
                  instance.eventLoop().exit();
                  return false;
                });
            return false;
          } catch (const std::exception& ex) {
            error = ex.what();
            instance.eventLoop().exit();
            return false;
          }
        });
    (void)timer;

    instance.exec();
    if (!passed) {
      std::cerr << "验收失败：" << (error.empty() ? "未知错误" : error) << "\n";
      return 1;
    }
    std::cout << "{\"passed\":true,\"offline_mode\":" << (offlineTest ? "true" : "false") << "}\n";
    return 0;
  } catch (const std::exception& e) {
    std::cerr << "验收异常：" << e.what() << "\n";
    return 1;
  }
}
