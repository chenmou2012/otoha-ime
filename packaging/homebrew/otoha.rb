# Otoha 音羽输入法 macOS 社区维护发行版 Homebrew Cask 模板。
# 放置于 chenmou2012/homebrew-otoha 仓库的 Casks/otoha.rb，由 release-macos.yml 自动回填 version 与 sha256。
# 许可证：GPL-3.0-or-later

cask "otoha" do
  arch arm: "arm64"

  version "0.5.0-rc.1-macos.1"
  sha256 "REPLACE_WITH_RELEASE_SHA256"

  url "https://github.com/chenmou2012/otoha-mac/releases/download/v#{version}/Otoha-#{version}-macos-#{arch}.tar.gz"
  name "Otoha 音羽输入法"
  desc "离线神经网络拼音输入法（macOS 社区维护发行版，含 Otoha Studio）"
  homepage "https://github.com/chenmou2012/otoha-mac"

  depends_on macos: ">= :ventura"
  depends_on arch: :arm64

  app "Otoha-#{version}-macos-#{arch}/Otoha Studio.app"
  artifact "Otoha-#{version}-macos-#{arch}/Otoha.app",
           target: "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app"

  binary "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app/Contents/MacOS/otohactl"
  binary "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"

  preflight do
    ctl = "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app/Contents/MacOS/otohactl"
    system_command ctl, args: ["service", "stop"], must_succeed: false if File.executable?(ctl)
    system_command "/usr/bin/pkill", args: ["-x", "Otoha"], must_succeed: false
    system_command "/usr/bin/pkill", args: ["-x", "otoha-runtime"], must_succeed: false
  end

  postflight do
    app_path = "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app"
    ctl = "#{app_path}/Contents/MacOS/otohactl"

    system_command ctl, args: ["service", "install"], must_succeed: false
    system_command ctl, args: ["update", "consent", "--allow-check", "--auto-model=true", "--if-undecided"], must_succeed: false

    lsreg = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
    system_command lsreg, args: ["-f", app_path], must_succeed: false if File.executable?(lsreg)
    system_command "/usr/bin/killall", args: ["TextInputMenuAgent"], must_succeed: false
    system_command "/usr/bin/killall", args: ["TextInputSwitcher"], must_succeed: false
  end

  uninstall script: {
    executable: "#{ENV.fetch("HOME")}/Library/Input Methods/Otoha.app/Contents/MacOS/otohactl",
    args:       ["service", "uninstall"],
    must_succeed: false,
  }

  zap trash: [
    "~/.config/otoha",
    "~/.local/share/otoha",
    "~/.local/state/otoha",
    "~/.cache/otoha",
    "~/Library/Application Support/otoha",
    "~/Library/Caches/otoha",
    "~/Library/Logs/otoha",
  ]

  caveats <<~EOS
    当前版本使用 ad-hoc 签名，首次安装建议附加 --no-quarantine：
      brew install --cask --no-quarantine chenmou2012/otoha/otoha

    安装后启用步骤：
      1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」
      2. 点击「+」，在「简体中文」下添加「Otoha 音羽输入法」
      3. 若列表未立即刷新，注销并重新登录当前 macOS 用户即可生效
  EOS
end
