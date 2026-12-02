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

    private var fd: Int32 = -1
    private var readBuffer = Data()
    private var backoffUntil: TimeInterval = 0
    private var lastSpawnAttempt: TimeInterval = 0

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

    /// 确保本地连接可用；若守护进程离线则尝试静默自拉起 `otoha-runtime`。
    func ensureConnected() -> Bool {
        if fd >= 0 {
            return true
        }
        let now = ProcessInfo.processInfo.systemUptime
        if now < backoffUntil {
            return false
        }
        if connectOnce() {
            return true
        }
        // 首次连接失败时尝试按需拉起本地 otoha-runtime 守护进程。
        if autoSpawn && now - lastSpawnAttempt >= Self.spawnCooldownSec {
            lastSpawnAttempt = now
            if spawnRuntimeDaemon() {
                let deadline = ProcessInfo.processInfo.systemUptime + 1.5
                while ProcessInfo.processInfo.systemUptime < deadline {
                    if connectOnce() {
                        return true
                    }
                    usleep(40_000)
                }
            }
        }
        backoffUntil = ProcessInfo.processInfo.systemUptime + Self.retryBackoffSec
        return false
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

    /// 静默拉起 `otoha-runtime serve --auto <endpoint>`。
    @discardableResult
    func spawnRuntimeDaemon() -> Bool {
        guard let bin = Self.locateRuntimeExecutable() else {
            return false
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: bin)
        proc.arguments = ["serve", "--auto", endpoint]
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
