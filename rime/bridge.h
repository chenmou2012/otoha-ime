#pragma once
#include <fcitx/inputcontext.h>
#include <rime_api.h>
#include <cstddef>
#include <memory>
#include <vector>

namespace fcitx::rime {
class RimeEngine;

// Linux fcitx5-rime 极薄宿主桥接层头文件。
// 许可证：LGPL-2.1-or-later
class OtohaBridge {
 public:
  explicit OtohaBridge(RimeEngine* engine);
  ~OtohaBridge();

  void initialize();
  void finalize();
  void syncPrivacy(InputContext* ic, RimeSessionId session);
  void reset(InputContext* ic, RimeSessionId session);
  void afterUpdate(InputContext* ic, RimeSessionId session);
  std::vector<size_t> pageUnderlines(RimeSessionId session, size_t offset, size_t count) const;
  size_t neuralUnderlineBytes(RimeSessionId session, size_t globalIndex) const;

 private:
  struct Impl;
  std::unique_ptr<Impl> d;
};

}  // namespace fcitx::rime
