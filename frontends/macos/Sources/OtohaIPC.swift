// Otoha macOS 本地 Unix Domain Socket 持久连接客户端与按需拉起管理。
//
// 许可证：GPL-3.0-or-later
// 仅连接本机 otoha-runtime 的 Unix 域套接字，不引入任何外部网络依赖。

import Darwin
import Foundation

/// macOS 同步 IPC 调用结果分类：显式区分真实断连与高负载防死锁超时，绝不把「慢」误判为「离线」。
enum OtohaIPCRoundtripResult {
    case ok([String: Any])
    case timedOut
    case disconnected
}

final class OtohaIPCClient {
    private static let maxLineBytes = 256 * 1024
    private static let spawnCooldownSec: TimeInterval = 5.0
    private static var retryBackoffSec: TimeInterval {
        TimeInterval(otoha_ipc_disconnect_cooldown_us()) / 1_000_000.0
    }

    private static let bootstrapLock = NSLock()
    private static var bootstrapStarted = false

    private var fd: Int32 = -1
    private var readBuffer = Data()
    private var backoffUntil: TimeInterval = 0
    private var lastSpawnAttempt: TimeInterval = -.infinity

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
        return "/tmp/otoha-\(Darwin.geteuid())/worker.sock"
    }

    /// 同步往返防死锁安全阀（毫秒；默认 5000 ms，环境变量 OTOHA_SYNC_TIMEOUT_MS=0 表示无限等待）。
    static func defaultSyncTimeoutMs() -> Int {
        let env = ProcessInfo.processInfo.environment["OTOHA_SYNC_TIMEOUT_MS"] ?? ""
        return Int(env.withCString { ptr in
            otoha_ipc_compose_timeout_ms(env.isEmpty ? nil : ptr, env.utf8.count)
        })
    }

    /// 配置与模式查询安全阀（毫秒；默认 2000 ms，环境变量为 0 表示无限等待）。
    static func configSyncTimeoutMs() -> Int {
        let env = ProcessInfo.processInfo.environment["OTOHA_SYNC_TIMEOUT_MS"] ?? ""
        return Int(env.withCString { ptr in
            otoha_ipc_config_timeout_ms(env.isEmpty ? nil : ptr, env.utf8.count)
        })
    }

    /// 兼容既有调用签名：统一返回长防死锁安全阀。
    static func syncTimeoutMs(forSyllables _: Int) -> Int {
        defaultSyncTimeoutMs()
    }

    var isConnected: Bool {
        fd >= 0
    }

    private static func zeroizeData(_ data: inout Data) {
        if !data.isEmpty {
            data.resetBytes(in: data.startIndex..<data.endIndex)
        }
        data.removeAll(keepingCapacity: false)
    }

    func disconnect(backoffSeconds: TimeInterval = 0) {
        if fd >= 0 {
            Darwin.close(fd)
            fd = -1
        }
        Self.zeroizeData(&readBuffer)
        if backoffSeconds > 0 {
            backoffUntil = ProcessInfo.processInfo.systemUptime + backoffSeconds
        } else {
            backoffUntil = 0
        }
    }

    /// 确保本地连接可用；若守护进程离线（ENOENT / ECONNREFUSED）则委托 `otohactl service ensure` 静默拉起。
    func ensureConnected() -> Bool {
        if fd >= 0 {
            return true
        }
        let now = ProcessInfo.processInfo.systemUptime
        if now < backoffUntil {
            return false
        }
        let err = connectOnce()
        if err == 0 {
            return true
        }
        if (err == ENOENT || err == ECONNREFUSED)
            && autoSpawn
            && !Self.isEnvFlagEnabled("OTOHA_NO_AUTOSTART")
            && now - lastSpawnAttempt >= Self.spawnCooldownSec
        {
            lastSpawnAttempt = now
            _ = triggerOtohactlEnsure()
        }
        backoffUntil = ProcessInfo.processInfo.systemUptime + Self.retryBackoffSec
        return false
    }

    static func isEnvFlagEnabled(_ name: String) -> Bool {
        ProcessInfo.processInfo.environment[name] == "1"
    }

    /// 前端进程启动时检测本地守护进程；若离线则单次委托 `otohactl service ensure` 异步拉起。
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
            if probe.connectOnce() == 0 {
                probe.disconnect(backoffSeconds: 0)
                return
            }
            _ = probe.triggerOtohactlEnsure()
        }
    }

    /// 发送单行 JSON 消息（无需等待回复，如 privacy / session_clear / app_mode_manual / commit_stats）。
    @discardableResult
    func sendOnly(_ payload: [String: Any]) -> Bool {
        guard ensureConnected() else { return false }
        guard var data = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
            return false
        }
        defer { Self.zeroizeData(&data) }
        data.append(0x0A)
        guard data.count <= Self.maxLineBytes else {
            return false
        }
        let writeMs = Int(otoha_ipc_write_timeout_ms(0))
        let deadline: TimeInterval? = writeMs > 0
            ? (ProcessInfo.processInfo.systemUptime + TimeInterval(writeMs) / 1000.0)
            : nil
        switch writeAll(data, deadline: deadline) {
        case .ok:
            return true
        case .timedOut:
            disconnect(backoffSeconds: 0)
            return false
        case .disconnected:
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return false
        }
    }

    /// 发送单行 JSON 请求并同步等待单行 JSON 响应，精确区分 `.ok` / `.timedOut` / `.disconnected`。
    func roundtripResult(_ payload: [String: Any], timeoutMs: Int) -> OtohaIPCRoundtripResult {
        guard ensureConnected() else { return .disconnected }
        guard var data = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
            return .disconnected
        }
        defer { Self.zeroizeData(&data) }
        data.append(0x0A)
        guard data.count <= Self.maxLineBytes else {
            return .disconnected
        }
        let effMs = timeoutMs < 0 ? Self.defaultSyncTimeoutMs() : timeoutMs
        let t0 = ProcessInfo.processInfo.systemUptime
        let writeMs = Int(otoha_ipc_write_timeout_ms(Int32(effMs)))
        let writeDeadline: TimeInterval? = writeMs > 0 ? (t0 + TimeInterval(writeMs) / 1000.0) : nil
        switch writeAll(data, deadline: writeDeadline) {
        case .ok:
            break
        case .timedOut:
            disconnect(backoffSeconds: 0)
            return .timedOut
        case .disconnected:
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return .disconnected
        }
        let readDeadline: TimeInterval? = effMs > 0
            ? max(ProcessInfo.processInfo.systemUptime + 0.001, t0 + TimeInterval(effMs) / 1000.0)
            : nil
        var line: Data
        switch readLine(deadline: readDeadline) {
        case .ok(let received):
            line = received
        case .timedOut:
            // 超时仅释放可能滞后错位的旧连接，施加 0s 冷却，绝不触发离线雪崩。
            disconnect(backoffSeconds: 0)
            return .timedOut
        case .disconnected:
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return .disconnected
        }
        defer { Self.zeroizeData(&line) }
        guard let obj = try? JSONSerialization.jsonObject(with: line, options: []),
              let dict = obj as? [String: Any]
        else {
            disconnect(backoffSeconds: Self.retryBackoffSec)
            return .disconnected
        }
        return .ok(dict)
    }

    /// 兼容旧调用签名（如冒烟测试）。
    func roundtrip(_ payload: [String: Any], timeoutMs: Int) -> [String: Any]? {
        if case .ok(let dict) = roundtripResult(payload, timeoutMs: timeoutMs) {
            return dict
        }
        return nil
    }

    /// 查找本地必装的 `otohactl` 可执行文件路径。
    static func locateOtohactlExecutable() -> String? {
        let fm = FileManager.default
        let env = ProcessInfo.processInfo.environment
        if let custom = env["OTOHA_CTL_BIN"], !custom.isEmpty {
            return fm.isExecutableFile(atPath: custom) ? custom : nil
        }
        var candidates: [String] = []
        if let bundleMacOS = Bundle.main.executableURL?.deletingLastPathComponent() {
            candidates.append(bundleMacOS.appendingPathComponent("otohactl").path)
        }
        let home = env["HOME"] ?? NSHomeDirectory()
        if let otohaHome = env["OTOHA_HOME"], !otohaHome.isEmpty {
            candidates.append("\(otohaHome)/current/bin/otohactl")
        }
        candidates.append("\(home)/.otoha/current/bin/otohactl")
        candidates.append("\(home)/Library/Input Methods/Otoha.app/Contents/MacOS/otohactl")
        candidates.append("/Library/Input Methods/Otoha.app/Contents/MacOS/otohactl")
        candidates.append("\(home)/.local/bin/otohactl")
        candidates.append("/opt/homebrew/bin/otohactl")
        candidates.append("/usr/local/bin/otohactl")
        for path in candidates where fm.isExecutableFile(atPath: path) {
            return path
        }
        return nil
    }

    /// 委托必装的 `otohactl` 执行服务控制命令（`ensure` / `restart`）。
    @discardableResult
    func runOtohactlService(_ subcommand: String) -> Bool {
        guard let bin = Self.locateOtohactlExecutable() else {
            return false
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: bin)
        proc.arguments = ["--endpoint", endpoint, "service", subcommand]
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
            return true
        } catch {
            return false
        }
    }

    /// 非阻塞委托 `otohactl service ensure` 拉起本地 `otoha-runtime`。
    @discardableResult
    func triggerOtohactlEnsure() -> Bool {
        runOtohactlService("ensure")
    }

    /// 非阻塞连接本地 Unix 域套接字（带 FD_CLOEXEC 与连接超时），成功返回 0，失败返回对应 errno。
    private func connectOnce() -> Int32 {
        let sock = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard sock >= 0 else { return errno }

        // 设置 FD_CLOEXEC 与非阻塞标志，防止子进程继承套接字句柄以及连接阶段阻塞主线程。
        _ = Darwin.fcntl(sock, F_SETFD, FD_CLOEXEC)
        let curFlags = Darwin.fcntl(sock, F_GETFL, 0)
        if curFlags >= 0 {
            _ = Darwin.fcntl(sock, F_SETFL, curFlags | O_NONBLOCK)
        }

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
            return ENAMETOOLONG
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
            let err = errno
            if err != EINPROGRESS {
                Darwin.close(sock)
                return err
            }
            let waitMs = max(1, Int(otoha_ipc_connect_timeout_ms()))
            let deadline = ProcessInfo.processInfo.systemUptime + TimeInterval(waitMs) / 1000.0
            var prc: Int32 = 0
            while true {
                let remSec = deadline - ProcessInfo.processInfo.systemUptime
                if remSec <= 0 {
                    Darwin.close(sock)
                    return ETIMEDOUT
                }
                var pfd = pollfd(fd: sock, events: Int16(POLLOUT), revents: 0)
                prc = Darwin.poll(&pfd, 1, Int32(max(1, Int(ceil(remSec * 1000.0)))))
                if prc < 0 && errno == EINTR { continue }
                break
            }
            if prc <= 0 {
                let pollErr = (prc == 0) ? ETIMEDOUT : errno
                Darwin.close(sock)
                return pollErr
            }
            var soErr: Int32 = 0
            var slen = socklen_t(MemoryLayout<Int32>.size)
            if Darwin.getsockopt(sock, SOL_SOCKET, SO_ERROR, &soErr, &slen) != 0 || soErr != 0 {
                Darwin.close(sock)
                return soErr != 0 ? soErr : ECONNREFUSED
            }
        }

        self.fd = sock
        Self.zeroizeData(&self.readBuffer)
        self.lastSpawnAttempt = -.infinity
        return 0
    }

    private enum IOStatus {
        case ok
        case timedOut
        case disconnected
    }

    private enum ReadLineStatus {
        case ok(Data)
        case timedOut
        case disconnected
    }

    private func pollWait(events: Int16, deadline: TimeInterval?) -> IOStatus {
        while true {
            let waitMs: Int32
            if let dl = deadline {
                let remSec = dl - ProcessInfo.processInfo.systemUptime
                if remSec <= 0 {
                    return .timedOut
                }
                waitMs = Int32(min(Double(Int32.max), max(1.0, ceil(remSec * 1000.0))))
            } else {
                waitMs = -1
            }
            var pfd = pollfd(fd: fd, events: events, revents: 0)
            let prc = Darwin.poll(&pfd, 1, waitMs)
            if prc < 0 {
                if errno == EINTR { continue }
                return .disconnected
            }
            if prc == 0 {
                return .timedOut
            }
            if (pfd.revents & Int16(POLLERR | POLLNVAL)) != 0 {
                return .disconnected
            }
            if events == Int16(POLLOUT) && (pfd.revents & Int16(POLLHUP)) != 0 {
                return .disconnected
            }
            return .ok
        }
    }

    private func writeAll(_ data: Data, deadline: TimeInterval?) -> IOStatus {
        guard fd >= 0 else { return .disconnected }
        return data.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return .disconnected }
            var written = 0
            while written < data.count {
                let n = Darwin.write(fd, base.advanced(by: written), data.count - written)
                if n > 0 {
                    written += n
                    continue
                }
                if n < 0 {
                    if errno == EINTR { continue }
                    if errno == EAGAIN || errno == EWOULDBLOCK {
                        let pst = pollWait(events: Int16(POLLOUT), deadline: deadline)
                        if pst != .ok { return pst }
                        continue
                    }
                    return .disconnected
                }
                return .disconnected
            }
            return .ok
        }
    }

    private func readLine(deadline: TimeInterval?) -> ReadLineStatus {
        guard fd >= 0 else { return .disconnected }
        var chunk = [UInt8](repeating: 0, count: 4096)
        defer {
            for i in 0..<chunk.count { chunk[i] = 0 }
        }
        while true {
            if let nl = readBuffer.firstIndex(of: 0x0A) {
                let lineLen = readBuffer.distance(from: readBuffer.startIndex, to: nl)
                if lineLen > Self.maxLineBytes {
                    Self.zeroizeData(&readBuffer)
                    return .disconnected
                }
                let line = readBuffer.subdata(in: readBuffer.startIndex..<nl)
                let after = readBuffer.index(after: nl)
                readBuffer.removeSubrange(readBuffer.startIndex..<after)
                if readBuffer.isEmpty {
                    Self.zeroizeData(&readBuffer)
                }
                return .ok(line)
            }
            if readBuffer.count > Self.maxLineBytes {
                Self.zeroizeData(&readBuffer)
                return .disconnected
            }
            let pst = pollWait(events: Int16(POLLIN), deadline: deadline)
            if pst == .timedOut { return .timedOut }
            if pst != .ok { return .disconnected }
            let n = Darwin.read(fd, &chunk, chunk.count)
            if n > 0 {
                readBuffer.append(chunk, count: n)
            } else if n == 0 {
                return .disconnected
            } else if errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR {
                return .disconnected
            }
        }
    }
}
