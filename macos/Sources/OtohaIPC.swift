// Otoha macOS 本地 Unix Domain Socket 持久连接客户端与按需拉起管理。
//
// 许可证：GPL-3.0-or-later
// 仅连接本机 otoha-runtime 的 Unix 域套接字，不引入任何外部网络依赖。

import Darwin
import Foundation

final class OtohaIPCClient {
    private static let maxResponseBytes = 8 * 1024 * 1024
    private static let spawnCooldownSec: TimeInterval = 3.0
    private static let retryBackoffSec: TimeInterval = 0.25
    /// 触发系统通知的连续自拉起失败阈值（失败超过 3 次，即第 4 次失败时告警）。
    static let autostartNotifyFailureThreshold = 3
    static let autostartMaxAttempts = autostartNotifyFailureThreshold + 1
    static let crossProcessNotifyCooldownSec: Int64 = 60

    private static let bootstrapLock = NSLock()
    private static var bootstrapStarted = false

    private var fd: Int32 = -1
    private var readBuffer = Data()
    private var backoffUntil: TimeInterval = 0
    private var lastSpawnAttempt: TimeInterval = 0
    private var consecutiveAutoStartFailures: Int = 0
    private var notifiedAutoStartFailure: Bool = false

    let endpoint: String
    private let autoSpawn: Bool

    init(endpoint: String? = nil, autoSpawn: Bool = true) {
        self.endpoint = endpoint ?? OtohaIPCClient.defaultEndpoint()
        self.autoSpawn = autoSpawn
    }

    deinit {
        disconnect(backoffSeconds: 0)
    }

    /// 与 `crates/otoha-protocol/src/client.rs` 保持一致的默认 Unix 域套接字路径。
    static func defaultEndpoint() -> String {
        let env = ProcessInfo.processInfo.environment
        if let explicit = env["OTOHA_WORKER_SOCKET"], !explicit.isEmpty {
            return explicit
        }
        if let xdg = env["XDG_RUNTIME_DIR"], !xdg.isEmpty {
            return "\(xdg)/otoha/worker.sock"
        }
        let home = env["HOME"] ?? NSHomeDirectory()
        if !home.isEmpty {
            let candidate = "\(home)/Library/Caches/otoha/worker.sock"
            if candidate.utf8.count < 100 {
                return candidate
            }
        }
        return "/tmp/otoha/worker.sock"
    }

    /// 根据当前预估音节长度计算同步往返超时（毫秒）。
    static func syncTimeoutMs(forSyllables syllables: Int) -> Int {
        let clamped = max(2, min(syllables, 32))
        return min(350, 45 + clamped * 12)
    }

    var isConnected: Bool {
        fd >= 0
    }

    func disconnect(backoffSeconds: TimeInterval = 0) {
        if fd >= 0 {
            Darwin.close(fd)
            fd = -1
        }
        readBuffer.removeAll(keepingCapacity: true)
        if backoffSeconds > 0 {
            backoffUntil = ProcessInfo.processInfo.systemUptime + backoffSeconds
        }
    }

    /// 确保本地连接可用；若守护进程离线则尝试静默自拉起 `otoha-runtime`，连续失败超过 3 次发送系统通知。
    func ensureConnected() -> Bool {
        if fd >= 0 {
            return true
        }
        let now = ProcessInfo.processInfo.systemUptime
        if now < backoffUntil {
            return false
        }
        if connectOnce() {
            consecutiveAutoStartFailures = 0
            notifiedAutoStartFailure = false
            return true
        }
        // 首次或断连后尝试按需拉起本地 otoha-runtime 守护进程。
        if autoSpawn && !Self.isEnvFlagEnabled("OTOHA_NO_AUTOSTART") && now - lastSpawnAttempt >= Self.spawnCooldownSec {
            lastSpawnAttempt = now
            var recovered = false
            if spawnRuntimeDaemon() {
                let deadline = ProcessInfo.processInfo.systemUptime + 1.5
                while ProcessInfo.processInfo.systemUptime < deadline {
                    if connectOnce() {
                        recovered = true
                        break
                    }
                    usleep(40_000)
                }
            }
            if recovered {
                consecutiveAutoStartFailures = 0
                notifiedAutoStartFailure = false
                return true
            }
            consecutiveAutoStartFailures += 1
            if consecutiveAutoStartFailures > Self.autostartNotifyFailureThreshold && !notifiedAutoStartFailure {
                notifiedAutoStartFailure = true
                Self.sendAutoStartFailureNotification(failures: consecutiveAutoStartFailures)
            }
        }
        backoffUntil = ProcessInfo.processInfo.systemUptime + Self.retryBackoffSec
        return false
    }

    static func isEnvFlagEnabled(_ name: String) -> Bool {
        ProcessInfo.processInfo.environment[name] == "1"
    }

    /// 跨进程通知去重时间戳文件路径（与 Otoha Studio `runtime_guard.rs` 保持一致）。
    static func notifyStampPath() -> String {
        let env = ProcessInfo.processInfo.environment
        if let xdg = env["XDG_RUNTIME_DIR"], !xdg.isEmpty {
            let dir = "\(xdg)/otoha"
            try? FileManager.default.createDirectory(
                atPath: dir,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
            return "\(dir)/autostart-notify.stamp"
        }
        return "/tmp/otoha-autostart-notify.stamp"
    }

    /// 跨进程 60 秒通知冷却判重，防止前端与 Otoha Studio 同时失败弹出重复告警。
    static func claimCrossProcessNotifySlot(
        stampPath: String? = nil,
        nowSeconds: Int64? = nil,
        cooldownSeconds: Int64 = crossProcessNotifyCooldownSec
    ) -> Bool {
        let path = stampPath ?? notifyStampPath()
        let now = nowSeconds ?? Int64(Date().timeIntervalSince1970)
        if let raw = try? String(contentsOfFile: path, encoding: .utf8),
           let prev = Int64(raw.trimmingCharacters(in: .whitespacesAndNewlines)),
           now >= prev,
           now - prev < cooldownSeconds
        {
            return false
        }
        try? "\(now)\n".write(toFile: path, atomically: true, encoding: .utf8)
        return true
    }

    /// 发送 macOS 原生系统通知，告知用户自动拉起 `otoha-runtime` 多次失败。
    static func sendAutoStartFailureNotification(failures: Int) {
        if isEnvFlagEnabled("OTOHA_NO_NOTIFY") || !claimCrossProcessNotifySlot() {
            return
        }
        let title = "Otoha 后台推理服务启动失败"
        let body = "已连续 \(failures) 次自动拉起 otoha-runtime 失败，中文候选暂时不可用。请打开 Otoha Studio 查看「环境体检」排查。"
        let script = "display notification \"\(body)\" with title \"\(title)\""
        DispatchQueue.global(qos: .utility).async {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            proc.arguments = ["-e", script]
            proc.standardInput = FileHandle.nullDevice
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = FileHandle.nullDevice
            try? proc.run()
        }
    }

    /// 前端进程启动时在后台异步探测并自动拉起 `otoha-runtime`（最多尝试 4 次，全部失败即发送系统通知）。
    static func startRuntimeBootstrapAsync(endpoint: String? = nil) {
        if isEnvFlagEnabled("OTOHA_NO_AUTOSTART") {
            return
        }
        bootstrapLock.lock()
        if bootstrapStarted {
            bootstrapLock.unlock()
            return
        }
        bootstrapStarted = true
        bootstrapLock.unlock()

        let ep = endpoint ?? defaultEndpoint()
        DispatchQueue.global(qos: .utility).async {
            let probe = OtohaIPCClient(endpoint: ep, autoSpawn: false)
            if probe.connectOnce() {
                probe.disconnect(backoffSeconds: 0)
                return
            }
            var failures = 0
            for attempt in 1...autostartMaxAttempts {
                if probe.spawnRuntimeDaemon() {
                    let deadline = ProcessInfo.processInfo.systemUptime + 2.5
                    while ProcessInfo.processInfo.systemUptime < deadline {
                        if probe.connectOnce() {
                            probe.disconnect(backoffSeconds: 0)
                            return
                        }
                        usleep(60_000)
                    }
                }
                if probe.connectOnce() {
                    probe.disconnect(backoffSeconds: 0)
                    return
                }
                failures += 1
                if attempt < autostartMaxAttempts {
                    Thread.sleep(forTimeInterval: 1.0)
                }
            }
            if failures > autostartNotifyFailureThreshold {
                sendAutoStartFailureNotification(failures: failures)
            }
        }
    }

    /// 发送单行 JSON 消息（无需等待回复，如 privacy / session_clear / commit_stats）。
    @discardableResult
    func sendOnly(_ payload: [String: Any]) -> Bool {
        guard ensureConnected() else { return false }
        guard var data = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
            return false
        }
        data.append(0x0A)
        setSocketTimeout(ms: 60)
        if !writeAll(data) {
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return false
        }
        return true
    }

    /// 发送单行 JSON 请求并同步等待单行 JSON 响应。
    func roundtrip(_ payload: [String: Any], timeoutMs: Int) -> [String: Any]? {
        guard ensureConnected() else { return nil }
        guard var data = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
            return nil
        }
        data.append(0x0A)
        setSocketTimeout(ms: max(20, timeoutMs))
        if !writeAll(data) {
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return nil
        }
        guard let line = readLine() else {
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return nil
        }
        guard let obj = try? JSONSerialization.jsonObject(with: line, options: []),
              let dict = obj as? [String: Any]
        else {
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return nil
        }
        return dict
    }

    /// 查找本地可用的 `otoha-runtime` 可执行文件路径。
    static func locateRuntimeExecutable() -> String? {
        let fm = FileManager.default
        let env = ProcessInfo.processInfo.environment
        if let custom = env["OTOHA_RUNTIME_BIN"], !custom.isEmpty, fm.isExecutableFile(atPath: custom) {
            return custom
        }
        var candidates: [String] = []
        if let bundleMacOS = Bundle.main.executableURL?.deletingLastPathComponent() {
            candidates.append(bundleMacOS.appendingPathComponent("otoha-runtime").path)
        }
        let home = env["HOME"] ?? NSHomeDirectory()
        candidates.append("\(home)/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime")
        candidates.append("/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime")
        candidates.append("\(home)/.local/bin/otoha-runtime")
        candidates.append("/opt/homebrew/bin/otoha-runtime")
        candidates.append("/usr/local/bin/otoha-runtime")
        for path in candidates where fm.isExecutableFile(atPath: path) {
            return path
        }
        return nil
    }

    /// 静默拉起脱离父进程组的 `otoha-runtime serve --auto <endpoint>`，避免输入法进程重启时连带中断守护进程。
    @discardableResult
    func spawnRuntimeDaemon() -> Bool {
        guard let bin = Self.locateRuntimeExecutable() else {
            return false
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/bin/sh")
        proc.arguments = [
            "-c",
            "nohup \"$1\" serve --auto \"$2\" </dev/null >/dev/null 2>&1 &",
            "_",
            bin,
            endpoint,
        ]
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
            proc.waitUntilExit()
            return proc.terminationStatus == 0
        } catch {
            return false
        }
    }

    private func connectOnce() -> Bool {
        let sock = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard sock >= 0 else { return false }

        // 在 macOS 上禁用 SIGPIPE，避免对端重启时异常终止输入法进程。
        var noSigPipe: Int32 = 1
        Darwin.setsockopt(
            sock,
            SOL_SOCKET,
            SO_NOSIGPIPE,
            &noSigPipe,
            socklen_t(MemoryLayout<Int32>.size)
        )

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = Array(endpoint.utf8)
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        guard pathBytes.count < maxLen else {
            Darwin.close(sock)
            return false
        }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            raw.initializeMemory(as: UInt8.self, repeating: 0)
            for (i, b) in pathBytes.enumerated() {
                raw[i] = b
            }
        }
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)

        let rc = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { saPtr in
                Darwin.connect(sock, saPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        if rc != 0 {
            Darwin.close(sock)
            return false
        }

        self.fd = sock
        self.readBuffer.removeAll(keepingCapacity: true)
        setSocketTimeout(ms: 100)
        return true
    }

    private func setSocketTimeout(ms: Int) {
        guard fd >= 0 else { return }
        var tv = timeval(
            tv_sec: ms / 1000,
            tv_usec: __darwin_suseconds_t((ms % 1000) * 1000)
        )
        let len = socklen_t(MemoryLayout<timeval>.size)
        Darwin.setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, len)
        Darwin.setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, len)
    }

    private func writeAll(_ data: Data) -> Bool {
        guard fd >= 0 else { return false }
        return data.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return false }
            var written = 0
            while written < data.count {
                let n = Darwin.write(fd, base.advanced(by: written), data.count - written)
                if n < 0 {
                    if errno == EINTR { continue }
                    return false
                }
                if n == 0 { return false }
                written += n
            }
            return true
        }
    }

    private func readLine() -> Data? {
        guard fd >= 0 else { return nil }
        var chunk = [UInt8](repeating: 0, count: 4096)
        while true {
            if let nl = readBuffer.firstIndex(of: 0x0A) {
                let line = readBuffer.subdata(in: readBuffer.startIndex..<nl)
                let after = readBuffer.index(after: nl)
                readBuffer.removeSubrange(readBuffer.startIndex..<after)
                return line
            }
            if readBuffer.count > Self.maxResponseBytes {
                return nil
            }
            let n = Darwin.read(fd, &chunk, chunk.count)
            if n < 0 {
                if errno == EINTR { continue }
                return nil
            }
            if n == 0 {
                return nil
            }
            readBuffer.append(chunk, count: n)
        }
    }
}
