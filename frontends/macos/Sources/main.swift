// Otoha macOS 原生 InputMethodKit 入口进程。
//
// 许可证：GPL-3.0-or-later

import Cocoa
import Darwin
import InputMethodKit

// 防止后端重启触发 SIGPIPE 导致输入法服务退出。
signal(SIGPIPE, SIG_IGN)

let bundle = Bundle.main
let connectionName = (bundle.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String)
    ?? "Otoha_1_Connection"
let bundleIdentifier = bundle.bundleIdentifier ?? "dev.otoha.inputmethod.Otoha"

// 保持强引用避免 IMKServer 被提前释放。
var globalServer: IMKServer?

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)

globalServer = IMKServer(name: connectionName, bundleIdentifier: bundleIdentifier)
app.run()
