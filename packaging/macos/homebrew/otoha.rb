# Otoha 音羽输入法 Homebrew Cask 模板（方案 B：支持无付费苹果公证时一键安装与卸载）
# 维护者发布新版本后，将此文件同步至 Homebrew Tap 仓库的 Casks/otoha.rb 并填入对应 SHA-256。
# 用户安装命令：
#   brew install --cask --no-quarantine <owner>/tap/otoha
cask "otoha" do
  arch arm: "arm64", intel: "x86_64"

  version "0.4.1"
  sha256 arm:   "REPLACE_WITH_ARM64_TARBALL_SHA256",
         intel: "REPLACE_WITH_X86_64_TARBALL_SHA256"

  url "https://github.com/sakura-madoromi/otoha-ime/releases/download/v#{version}/Otoha-#{version}-macos-#{arch}.tar.gz"
  name "Otoha 音羽输入法"
  desc "本地神经网络中文拼音输入法（原生 InputMethodKit + Otoha Studio）"
  homepage "https://github.com/sakura-madoromi/otoha-ime"

  depends_on macos: ">= :ventura"

  app "Otoha-#{version}-macos-#{arch}/Otoha Studio.app"
  input_method "Otoha-#{version}-macos-#{arch}/Otoha.app"
  binary "#{Dir.home}/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"

  postflight do
    im_app = "#{Dir.home}/Library/Input Methods/Otoha.app"
    studio_app = "#{appdir}/Otoha Studio.app"

    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", im_app, studio_app],
                   must_succeed: false

    plist_src = staged_path/"Otoha-#{version}-macos-#{arch}/dev.otoha.worker.plist"
    plist_dst = Pathname.new("#{Dir.home}/Library/LaunchAgents/dev.otoha.worker.plist")
    if plist_src.exist?
      plist_dst.dirname.mkpath
      plist_dst.write(plist_src.read.gsub("__RUNTIME_BIN__", "#{im_app}/Contents/MacOS/otoha-runtime"))
      uid = Process.uid.to_s
      system_command "/bin/launchctl", args: ["bootout", "gui/#{uid}", plist_dst.to_s], must_succeed: false
      system_command "/bin/launchctl", args: ["bootstrap", "gui/#{uid}", plist_dst.to_s], must_succeed: false
    end

    system_command "/usr/bin/killall", args: ["TextInputMenuAgent", "TextInputSwitcher"], must_succeed: false
  end

  uninstall_preflight do
    uid = Process.uid.to_s
    plist_dst = "#{Dir.home}/Library/LaunchAgents/dev.otoha.worker.plist"
    system_command "/bin/launchctl", args: ["bootout", "gui/#{uid}", plist_dst], must_succeed: false
    File.delete(plist_dst) if File.exist?(plist_dst)
    system_command "/usr/bin/pkill", args: ["-x", "Otoha Studio"], must_succeed: false
    system_command "/usr/bin/pkill", args: ["-x", "Otoha"], must_succeed: false
    system_command "/usr/bin/pkill", args: ["-x", "otoha-runtime"], must_succeed: false
  end

  zap trash: [
    "~/.config/otoha",
    "~/.local/share/otoha",
    "~/.cache/otoha",
    "~/Library/Caches/otoha",
  ]

  caveats <<~EOS
    请在「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」中添加「Otoha 音羽输入法」。
    若首次打开仍遇到 Gatekeeper 拦截，请执行：
      xattr -dr com.apple.quarantine "/Applications/Otoha Studio.app" "$HOME/Library/Input Methods/Otoha.app"
  EOS
end
