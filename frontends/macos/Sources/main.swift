// Otoha macOS 原生 InputMethodKit 入口进程。
// 支持轻量命令行参数用于原生输入源注册与禁用，避免安装/卸载脚本依赖 swift -e。
//
// 许可证：GPL-3.0-or-later

import Carbon
import Cocoa
import Darwin
import InputMethodKit

private let defaultBundleIdentifier = "dev.otoha.inputmethod.Otoha"

private func writeStderr(_ message: String) {
    fputs(message + "\n", stderr)
}

private func stringProperty(_ source: TISInputSource, key: CFString) -> String? {
    guard let raw = TISGetInputSourceProperty(source, key) else {
        return nil
    }
    let value = Unmanaged<CFTypeRef>.fromOpaque(raw).takeUnretainedValue()
    return value as? String
}

private func boolProperty(_ source: TISInputSource, key: CFString) -> Bool? {
    guard let raw = TISGetInputSourceProperty(source, key) else {
        return nil
    }
    let value = Unmanaged<CFTypeRef>.fromOpaque(raw).takeUnretainedValue()
    return (value as? NSNumber)?.boolValue
}

private func registerInputSource(path: String?) -> Int32 {
    let targetURL: URL
    if let path, !path.isEmpty {
        targetURL = URL(fileURLWithPath: path)
    } else {
        targetURL = Bundle.main.bundleURL
    }

    guard FileManager.default.fileExists(atPath: targetURL.path) else {
        writeStderr("错误：找不到待注册的输入法包路径：\(targetURL.path)")
        return 1
    }

    let status = TISRegisterInputSource(targetURL as CFURL)
    if status != noErr {
        writeStderr("错误：注册输入源失败（路径：\(targetURL.path)，OSStatus=\(status)）")
        return 1
    }
    return 0
}

private func unregisterInputSource(bundleIDPrefix: String?) -> Int32 {
    let targetPrefix: String
    if let bundleIDPrefix, !bundleIDPrefix.isEmpty {
        targetPrefix = bundleIDPrefix
    } else {
        targetPrefix = defaultBundleIdentifier
    }

    guard let rawList = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] else {
        writeStderr("错误：无法枚举系统输入源列表")
        return 1
    }

    var failedCount = 0
    for source in rawList {
        let sourceBundleID = stringProperty(source, key: kTISPropertyBundleID)
        let sourceID = stringProperty(source, key: kTISPropertyInputSourceID)
        let matched = (sourceBundleID == targetPrefix) || (sourceID?.hasPrefix(targetPrefix) == true)
        guard matched else {
            continue
        }

        // 跳过未启用或系统标记为不可禁用的条目，避免返回无意义的错误码。
        if boolProperty(source, key: kTISPropertyInputSourceIsEnabled) == false {
            continue
        }
        if boolProperty(source, key: kTISPropertyInputSourceIsEnableCapable) == false {
            continue
        }

        let status = TISDisableInputSource(source)
        if status != noErr {
            let desc = sourceID ?? sourceBundleID ?? "<unknown>"
            writeStderr("错误：禁用输入源失败（\(desc)，OSStatus=\(status)）")
            failedCount += 1
        }
    }

    return failedCount == 0 ? 0 : 1
}

// 防止后端重启触发 SIGPIPE 导致输入法服务退出。
signal(SIGPIPE, SIG_IGN)

// 在启动 IMKServer 之前处理轻量 CLI 子命令。
let args = CommandLine.arguments
if args.count >= 2 {
    switch args[1] {
    case "--register-input-source":
        let appPath = args.count >= 3 ? args[2] : nil
        exit(registerInputSource(path: appPath))
    case "--unregister-input-source":
        let prefix = args.count >= 3 ? args[2] : nil
        exit(unregisterInputSource(bundleIDPrefix: prefix))
    default:
        break
    }
}

let bundle = Bundle.main
let connectionName = (bundle.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String)
    ?? "Otoha_1_Connection"
let bundleIdentifier = bundle.bundleIdentifier ?? defaultBundleIdentifier

// 保持强引用避免 IMKServer 被提前释放。
var globalServer: IMKServer?

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)

globalServer = IMKServer(name: connectionName, bundleIdentifier: bundleIdentifier)
app.run()
