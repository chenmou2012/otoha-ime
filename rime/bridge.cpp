// Linux fcitx5-rime 极薄宿主桥接层（基于上游 fcitx5-rime 5.1.16）。
// 许可证：LGPL-2.1-or-later（保留上游 fcitx5-rime 许可声明）
// 仅负责加载 librime-otoha、转发密码框/失焦事件、驱动停手防抖定时器及查询候选下划线。
#include "bridge.h"
#include "rimeengine.h"

#include <dlfcn.h>
#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/event.h>
#include <fcitx/action.h>
#include <fcitx/statusarea.h>
#include <fcitx/userinterfacemanager.h>
#include <json.hpp>
#include <sys/wait.h>
#include <unistd.h>

#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <string>
#include <unordered_map>
#include <vector>

namespace fcitx::rime {
using J = nlohmann::json;

struct OtohaBridge::Impl {
  RimeEngine* engine;
  using Call = const char* (*)(uintptr_t, const char*);
  Call call = nullptr;
  void* library = nullptr;
  std::vector<std::unique_ptr<HandlerTableEntry<EventHandler>>> watchers;
  SimpleAction studioAction;
  std::vector<ScopedConnection> connections;
  std::unique_ptr<EventSourceTime> hintTimer;
  TrackableObjectReference<InputContext> hintIc;
  RimeSessionId hintSession = 0;
  uint64_t hintGeneration = 0;

  void cancelHintTimer() {
    hintTimer.reset();
    hintIc.unwatch();
    hintSession = 0;
    hintGeneration = 0;
  }

  ~Impl() { cancelHintTimer(); }

  explicit Impl(RimeEngine* e) : engine(e) {
    const char* home = std::getenv("HOME");
    std::string base = home ? home : "";
    const char* override_mod = std::getenv("OTOHA_RIME_MODULE");
    std::vector<std::string> mod_candidates;
    if (override_mod && *override_mod) {
      mod_candidates.emplace_back(override_mod);
    } else {
      if (!base.empty()) mod_candidates.push_back(base + "/.local/lib/otoha/librime-otoha.so");
      mod_candidates.emplace_back("/usr/lib/otoha/librime-otoha.so");
    }
    // 进程生命周期内保留 dlopen 句柄，避免 librime 重新部署时悬空组件虚表。
    for (const auto& cand : mod_candidates) {
      library = dlopen(cand.c_str(), RTLD_NOW | RTLD_LOCAL);
      if (library) break;
    }
    if (library) call = reinterpret_cast<Call>(dlsym(library, "otoha_rime_call"));

    studioAction.setShortText("打开 Otoha 控制面板");
    engine->instance()->userInterfaceManager().registerAction("otoha-rime-studio", &studioAction);
    connections.emplace_back(studioAction.connect<SimpleAction::Activated>([base](InputContext*) {
      std::string bin;
      for (const std::string& cand :
           {base + "/.local/bin/otoha-studio", std::string("/usr/bin/otoha-studio")}) {
        if (!cand.empty() && std::filesystem::exists(cand)) {
          bin = cand;
          break;
        }
      }
      if (bin.empty()) return;
      pid_t pid = ::fork();
      if (pid == 0) {
        // 二次 fork 交由 init 回收，避免 fcitx5 累积僵尸子进程。
        pid_t grand = ::fork();
        if (grand == 0) {
          ::setsid();
          ::execl(bin.c_str(), bin.c_str(), static_cast<char*>(nullptr));
          ::_exit(127);
        }
        ::_exit(0);
      } else if (pid > 0) {
        ::waitpid(pid, nullptr, 0);
      }
    }));

    for (auto type : {EventType::InputContextFocusOut, EventType::InputContextDestroyed,
                      EventType::InputContextCapabilityChanged}) {
      watchers.push_back(engine->instance()->watchEvent(
          type, EventWatcherPhase::Default, [this, type](Event& event) {
            auto* ic = static_cast<InputContextEvent&>(event).inputContext();
            if (!ic) return;
            auto* st = engine->state(ic);
            RimeSessionId sid = st ? st->session(false) : 0;
            if (sid) {
              if (type == EventType::InputContextCapabilityChanged) {
                syncPrivacy(ic, sid);
              } else {
                cancelHintTimer();
                invoke(sid, {{"op", "focus_out"}});
              }
            }
          }));
    }
  }

  J invoke(RimeSessionId session, const J& arg) const {
    if (!call) return J::object();
    try {
      return J::parse(call(session, arg.dump().c_str()));
    } catch (...) {
      return J::object();
    }
  }

  static bool isSensitive(InputContext* ic) {
    return ic && ic->capabilityFlags().testAny(
                     CapabilityFlags{CapabilityFlag::Password, CapabilityFlag::Sensitive});
  }

  void syncPrivacy(InputContext* ic, RimeSessionId session) {
    if (!call || !session || !ic) return;
    invoke(session, {{"op", "set_privacy"}, {"sensitive", isSensitive(ic)}});
  }

  void afterUpdate(InputContext* ic, RimeSessionId session) {
    cancelHintTimer();
    if (!ic || !call || !session) return;
    if (auto* st = engine->state(ic);
        st && (st->currentSchema() == "otoha" || st->currentSchema().rfind("otoha_", 0) == 0)) {
      ic->statusArea().addAction(StatusGroup::InputMethod, &studioAction);
      auto hs = invoke(session, {{"op", "hint_state"}});
      if (hs.value("pending", false)) {
        const uint64_t delayMs =
            std::min<uint64_t>(std::max<int>(hs.value("delay_ms", 400), 1), 2000);
        const uint64_t gen = hs.value("generation", uint64_t(0));
        hintIc = ic->watch();
        hintSession = session;
        hintGeneration = gen;
        hintTimer = engine->instance()->eventLoop().addTimeEvent(
            CLOCK_MONOTONIC, now(CLOCK_MONOTONIC) + delayMs * 1000ULL, 10000,
            [this](EventSourceTime*, uint64_t) {
              InputContext* targetIc = hintIc.get();
              const RimeSessionId targetSid = hintSession;
              const uint64_t targetGen = hintGeneration;
              cancelHintTimer();
              if (!targetIc || !targetSid || !call) return true;
              auto* state = engine->state(targetIc);
              if (!state || state->session(false) != targetSid) return true;
              auto res = invoke(targetSid, {{"op", "reveal_hint"}, {"generation", targetGen}});
              if (res.value("revealed", false)) {
                state->updateUI(targetIc);
              }
              return true;
            });
      }
    }
  }

  std::vector<size_t> pageUnderlines(RimeSessionId session, size_t offset, size_t count) const {
    std::vector<size_t> out(count, 0);
    if (!call || !session || count == 0) return out;
    auto res = invoke(session, {{"op", "page_underlines"}, {"offset", offset}, {"count", count}});
    if (res.contains("underline_bytes") && res["underline_bytes"].is_array()) {
      const auto& arr = res["underline_bytes"];
      for (size_t i = 0; i < count && i < arr.size(); ++i) {
        if (arr[i].is_number_unsigned()) out[i] = arr[i].get<size_t>();
      }
    } else if (res.contains("flags") && res["flags"].is_array()) {
      const auto& arr = res["flags"];
      for (size_t i = 0; i < count && i < arr.size(); ++i) {
        if (arr[i].is_boolean() && arr[i].get<bool>()) out[i] = static_cast<size_t>(-1);
      }
    }
    return out;
  }

  size_t neuralUnderlineBytes(RimeSessionId session, size_t globalIndex) const {
    if (!call || !session) return 0;
    auto res = invoke(session, {{"op", "is_neural"}, {"index", globalIndex}});
    if (res.contains("underline_bytes") && res["underline_bytes"].is_number_unsigned()) {
      return res["underline_bytes"].get<size_t>();
    }
    return res.value("neural", false) ? static_cast<size_t>(-1) : 0;
  }
};

OtohaBridge::OtohaBridge(RimeEngine* e) : d(std::make_unique<Impl>(e)) {}
OtohaBridge::~OtohaBridge() = default;

void OtohaBridge::initialize() {
  if (!d->invoke(0, {{"op", "initialize"}}).value("ok", false)) d->call = nullptr;
}

void OtohaBridge::finalize() {
  d->cancelHintTimer();
  d->invoke(0, {{"op", "finalize"}});
}

void OtohaBridge::syncPrivacy(InputContext* ic, RimeSessionId sid) { d->syncPrivacy(ic, sid); }

void OtohaBridge::reset(InputContext*, RimeSessionId sid) {
  d->cancelHintTimer();
  if (sid) d->invoke(sid, {{"op", "focus_out"}});
}

void OtohaBridge::afterUpdate(InputContext* ic, RimeSessionId sid) { d->afterUpdate(ic, sid); }

std::vector<size_t> OtohaBridge::pageUnderlines(RimeSessionId sid, size_t offset,
                                                size_t count) const {
  return d->pageUnderlines(sid, offset, count);
}

size_t OtohaBridge::neuralUnderlineBytes(RimeSessionId sid, size_t globalIndex) const {
  return d->neuralUnderlineBytes(sid, globalIndex);
}

}  // namespace fcitx::rime
