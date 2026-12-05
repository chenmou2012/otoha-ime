// Otoha macOS 全局共享引擎：IPC 客户端、配置镜像、候选悬浮窗与系统输入源切换监听。
//
// 许可证：GPL-3.0-or-later

import Carbon
import Cocoa
import InputMethodKit

/// 全局共享 IPC 客户端、配置镜像与候选悬浮窗（IMKit 同一进程内所有控制器均运行在主线程）。
final class OtohaSharedEngine {
    static let shared = OtohaSharedEngine()

    let ipc = OtohaIPCClient()
    let panel = CandidatePanelController()
    let modeToast = ModeToastController()
    /// 进程级集中式 256 槽前文总结构体（委托共享 Rust 核心 otoha-session，物理清零且绝不落盘）。
    let ctxStore: OpaquePointer? = otoha_ctx_store_new()

    var config = LiveConfig()
    var configVersion: UInt64 = 0
    var connectedSynced = false
    var hasConfigSnapshot = false
    /// 连接代次：每次断连递增，使所有已创建控制器（含非活跃实例）在重连后自动重新同步隐私状态。
    var connectionEpoch: UInt64 = 1
    var lastConfigPollTime: TimeInterval = 0
    /// 全局共享的中英文模式标志（跨窗口保持一致；macOS 遵循系统输入法习惯，不使用裸 Shift 触发切换）。
    var asciiMode = false
    /// 全局共享的中/英半角标点标志（Control+. 或菜单栏切换，对齐 Linux/Windows 端）。
    var asciiPunct = false
    /// 记录最近一次系统级输入法切换时间戳，用于在切入 Otoha 时复位为中文态并于光标旁展示轻提示气泡。
    var pendingInputSourceSwitchTime: TimeInterval = 0
    /// 记录上一次观测到的系统输入源 ID，仅在从外部输入源（如 ABC）切入 Otoha 时视为显式切入。
    var lastSelectedInputSourceId: String = ""
    weak var activeController: OtohaInputController?

    private var nextWireId: UInt64 = 1
    private var nextRequestId: UInt64 = 1

    private init() {
        // 前端加载时异步探测并自动拉起 otoha-runtime（连续失败超过 3 次触发系统通知）。
        OtohaIPCClient.startRuntimeBootstrapAsync(endpoint: ipc.endpoint)
        if let src = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
           let rawPtr = TISGetInputSourceProperty(src, kTISPropertyInputSourceID)
        {
            lastSelectedInputSourceId = Unmanaged<CFString>.fromOpaque(rawPtr).takeUnretainedValue() as String
        }
        let notifName = Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String)
        DistributedNotificationCenter.default().addObserver(
            forName: notifName,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.handleSystemInputSourceChanged()
        }
    }

    deinit {
        if let store = ctxStore {
            otoha_ctx_store_free(store)
        }
    }

    private func handleSystemInputSourceChanged() {
        guard let src = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let rawPtr = TISGetInputSourceProperty(src, kTISPropertyInputSourceID)
        else {
            return
        }
        let sourceId = Unmanaged<CFString>.fromOpaque(rawPtr).takeUnretainedValue() as String
        let switchedFromExternal = (lastSelectedInputSourceId != sourceId)
        lastSelectedInputSourceId = sourceId
        guard sourceId.hasPrefix("dev.otoha.inputmethod.Otoha"), switchedFromExternal else {
            return
        }
        pendingInputSourceSwitchTime = ProcessInfo.processInfo.systemUptime
        if let ctrl = activeController {
            ctrl.handleExplicitInputSourceSwitch()
        }
    }

    func allocateWireId() -> UInt64 {
        let id = nextWireId
        nextWireId += 1
        return id
    }

    func allocateRequestId() -> UInt64 {
        let id = nextRequestId
        nextRequestId += 1
        return id
    }

    func onDisconnect() {
        connectedSynced = false
        connectionEpoch &+= 1
    }

    func applyConfig(json: [String: Any], version: UInt64?) {
        let prevPriv = config.privacyMode
        let prevCtx = config.contextDisambiguationEnabled
        config.apply(json: json)
        if let ver = version {
            configVersion = ver
        }
        hasConfigSnapshot = true
        if let store = ctxStore,
           (config.privacyMode && !prevPriv) || (!config.contextDisambiguationEnabled && prevCtx)
        {
            otoha_ctx_store_clear_all(store)
        }
    }

    func sendContextWarmup(appId: String, wireId: UInt64, sensitive: Bool) {
        guard let store = ctxStore,
              config.contextDisambiguationEnabled,
              !config.privacyMode,
              !sensitive,
              !config.isAppExcluded(appId),
              ipc.isConnected
        else { return }
        var buf = [CChar](repeating: 0, count: 512)
        let n = appId.withCString { aPtr in
            buf.withUnsafeMutableBufferPointer { dst in
                otoha_ctx_store_focus_in(store, aPtr, appId.utf8.count, wireId, 0, dst.baseAddress, dst.count)
            }
        }
        guard n > 0 else { return }
        let ctx = String(decoding: buf.prefix(n).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        for i in 0..<n { buf[i] = 0 }
        var msg: [String: Any] = [
            "type": "context_warmup",
            "session": wireId,
            "context_before_cursor": ctx,
        ]
        if !appId.isEmpty {
            msg["app"] = appId
        }
        if !ipc.sendOnly(msg) {
            onDisconnect()
        }
    }

    func recordManualAppMode(appId: String, asciiMode: Bool) {
        guard !appId.isEmpty, !config.privacyMode, !config.isAppExcluded(appId) else { return }
        guard ipc.isConnected else { return }
        let msg: [String: Any] = [
            "type": "app_mode_manual",
            "app": appId,
            "mode": asciiMode ? "en" : "zh",
        ]
        if !ipc.sendOnly(msg) {
            onDisconnect()
        }
    }

    func resolveInitialAsciiMode(appId: String) -> Bool? {
        guard !appId.isEmpty else { return nil }
        if ipc.isConnected {
            switch ipc.roundtripResult(
                ["type": "app_mode_query", "app": appId],
                timeoutMs: OtohaIPCClient.configSyncTimeoutMs()
            ) {
            case .ok(let reply):
                let src = (reply["source"] as? String) ?? ""
                if src == "default" && !config.autoAppModeEnabled {
                    return nil
                }
                if let mode = reply["mode"] as? String {
                    if mode == "en" { return true }
                    if mode == "zh" { return false }
                }
            case .timedOut:
                onDisconnect()
            case .disconnected:
                onDisconnect()
            }
        }
        if let ov = config.lookupAppModeOverride(appId) {
            return ov == "en"
        }
        return nil
    }

    func reportAppModeEvent(appId: String, sensitive: Bool, isEn: Bool, strong: Bool) {
        guard !appId.isEmpty, !sensitive, !config.privacyMode, config.autoAppModeEnabled else {
            return
        }
        if config.isAppExcluded(appId) { return }
        guard ipc.isConnected else { return }
        let msg: [String: Any] = [
            "type": "app_mode_event",
            "app": appId,
            "mode": isEn ? "en" : "zh",
            "strong": strong,
        ]
        if !ipc.sendOnly(msg) {
            onDisconnect()
        }
    }

    func ensureSynced(forcePoll: Bool) -> Bool {
        if !ipc.isConnected {
            onDisconnect()
        }
        guard ipc.ensureConnected() else { return false }

        let now = ProcessInfo.processInfo.systemUptime
        if !connectedSynced || (forcePoll && now - lastConfigPollTime >= 0.5) {
            let reply: [String: Any]
            switch ipc.roundtripResult(
                ["type": "get_config"],
                timeoutMs: OtohaIPCClient.configSyncTimeoutMs()
            ) {
            case .ok(let dict):
                reply = dict
            case .timedOut:
                // 超时时传输层已关闭旧连接（0s 冷却），先复位同步状态再立即重连，保证后续 privacy 同步送达。
                onDisconnect()
                lastConfigPollTime = now
                return hasConfigSnapshot && ipc.ensureConnected()
            case .disconnected:
                onDisconnect()
                return false
            }
            var parsedVer: UInt64?
            if let ver = reply["config_version"] as? UInt64 {
                parsedVer = ver
            } else if let ver = reply["config_version"] as? Int {
                parsedVer = UInt64(max(0, ver))
            }
            if let cfgObj = reply["config"] as? [String: Any] {
                applyConfig(json: cfgObj, version: parsedVer)
            } else if let ver = parsedVer {
                configVersion = ver
            }
            connectedSynced = true
            lastConfigPollTime = now
        }
        return true
    }

    func openStudio() {
        let fm = FileManager.default
        let home = NSHomeDirectory()
        let appCandidates = [
            "/Applications/Otoha Studio.app",
            "\(home)/Applications/Otoha Studio.app",
        ]
        for app in appCandidates where fm.fileExists(atPath: app) {
            NSWorkspace.shared.open(URL(fileURLWithPath: app))
            return
        }
        var binCandidates: [String] = []
        if let otohaHome = ProcessInfo.processInfo.environment["OTOHA_HOME"], !otohaHome.isEmpty {
            binCandidates.append("\(otohaHome)/current/bin/otoha-studio")
        }
        binCandidates.append(contentsOf: [
            "\(home)/.otoha/current/bin/otoha-studio",
            "\(home)/.local/bin/otoha-studio",
            "/usr/local/bin/otoha-studio",
            "/opt/homebrew/bin/otoha-studio",
        ])
        for bin in binCandidates where fm.isExecutableFile(atPath: bin) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: bin)
            p.standardInput = FileHandle.nullDevice
            p.standardOutput = FileHandle.nullDevice
            p.standardError = FileHandle.nullDevice
            try? p.run()
            return
        }
    }

    func restartRuntime() {
        if ipc.isConnected {
            ipc.disconnect(backoffSeconds: 0)
        }
        onDisconnect()
        _ = ipc.runOtohactlService("restart")
    }
}
