// Otoha macOS Swift IPC 与文本逻辑冒烟测试（对接真实 otoha-runtime 守护进程）。
//
// 许可证：GPL-3.0-or-later

import Foundation

@main
struct OtohaMacOSSmokeTest {
    static func assertEqual<T: Equatable>(_ a: T, _ b: T, _ msg: String) {
        if a != b {
            fputs("ASSERTION FAILED: \(msg) (got \(a), expected \(b))\n", stderr)
            exit(1)
        }
    }

    static func assertTrue(_ cond: Bool, _ msg: String) {
        if !cond {
            fputs("ASSERTION FAILED: \(msg)\n", stderr)
            exit(1)
        }
    }

    static func main() {
        // 1. 纯逻辑单测：标点交替引号、UTF-8 前缀下划线截断、工具字符与方案名
        var dq = false
        var sq = false
        assertEqual(OtohaText.mapPunctuation("\"", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "“", "左双引号")
        assertEqual(OtohaText.mapPunctuation("\"", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "”", "右双引号")
        assertEqual(OtohaText.mapPunctuation("'", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "‘", "左单引号")
        assertEqual(OtohaText.mapPunctuation("'", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "’", "右单引号")
        assertEqual(OtohaText.mapPunctuation("{", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "「", "左单直角引号")
        assertEqual(OtohaText.mapPunctuation("}", doubleQuoteOpen: &dq, singleQuoteOpen: &sq), "」", "右单直角引号")
        assertEqual(OtohaText.mapPunctuation("{", doubleQuoteOpen: &dq, singleQuoteOpen: &sq, bracePunctMode: 1), "『", "左双直角引号")
        assertEqual(OtohaText.mapPunctuation("}", doubleQuoteOpen: &dq, singleQuoteOpen: &sq, bracePunctMode: 1), "』", "右双直角引号")
        assertEqual(OtohaText.mapPunctuation("{", doubleQuoteOpen: &dq, singleQuoteOpen: &sq, bracePunctMode: 2), nil, "半角花括号透传")
        assertTrue(OtohaText.isEqSymbolPanel("=fh"), "符号面板识别")
        assertTrue(!OtohaText.isEqSymbolPanel("=100km>mi"), "非符号面板区分")
        assertEqual(OtohaText.firstChar("音羽输入法"), "音", "以词定字首字")
        assertEqual(OtohaText.lastChar("音羽输入法"), "法", "以词定字末字")
        assertEqual(OtohaText.utf16LengthForUtf8Prefix("你好世界", byteLimit: 6), 2, "UTF-8 6 字节对应前 2 个汉字")
        assertEqual(OtohaText.utf16LengthForUtf8Prefix("你好世界", byteLimit: 7), 2, "非边界截断安全向下对齐")
        assertTrue(OtohaText.hasAnyHanzi("hello音"), "检测汉字")
        assertTrue(!OtohaText.hasAnyHanzi("hello123"), "纯 ASCII 不含汉字")

        // 1.5 预编辑视觉光标映射（全拼撇号精确映射 + 双拼展开中部编辑回退原码）与跨进程通知冷却判重
        let fullMapped = OtohaText.computePreeditDisplayAndCursor(
            tail: "wshizgr",
            displayTail: "w'shi'z'g'r",
            relCursorUtf8: 4
        )
        assertEqual(fullMapped.text, "w'shi'z'g'r", "全拼中部编辑保留撇号")
        assertEqual(fullMapped.cursorUtf8, 5, "全拼中部光标跳过撇号落在 w'shi| 位置")

        let dpMid = OtohaText.computePreeditDisplayAndCursor(
            tail: "jbtm",
            displayTail: "jin'tian",
            relCursorUtf8: 3
        )
        assertEqual(dpMid.text, "jbtm", "双拼中部编辑自动回退原码串")
        assertEqual(dpMid.cursorUtf8, 3, "双拼中部光标准确落在 jbt|m")

        let dpEnd = OtohaText.computePreeditDisplayAndCursor(
            tail: "jbtm",
            displayTail: "jin'tian",
            relCursorUtf8: 4
        )
        assertEqual(dpEnd.text, "jin'tian", "双拼末尾光标保留展开全拼")
        assertEqual(dpEnd.cursorUtf8, 8, "双拼末尾光标落在末尾")

        var cfgCheck = LiveConfig()
        cfgCheck.apply(json: [
            "excluded_apps": ["keepassxc"],
            "stats_excluded_apps": ["wechat"],
        ])
        assertTrue(cfgCheck.excludedApps.contains("keepassxc"), "隐私直通应用解码")
        assertTrue(cfgCheck.statsExcludedApps.contains("wechat"), "仅排除统计应用解码")
        assertTrue(OtohaText.appIdMatches("Terminal", "com.apple.Terminal"), "Bundle ID 末段匹配")
        assertTrue(OtohaText.appIdMatches("windowsterminal", "WindowsTerminal.exe"), ".exe 归一化匹配")
        assertTrue(!OtohaText.appIdMatches("Terminal", "com.apple.Notes"), "非匹配应用返回 false")

        // 2. 端到端 IPC 冒烟测试（由命令行传入 --runtime <path> 时执行）
        let args = CommandLine.arguments
        if let idx = args.firstIndex(of: "--runtime"), idx + 1 < args.count {
            let runtimeBin = args[idx + 1]
            let pid = ProcessInfo.processInfo.processIdentifier
            let tmpRoot = "/tmp/otoha-swift-test-\(pid)"
            let sockPath = "/tmp/otoha-swift-\(pid).sock"
            let fm = FileManager.default
            try? fm.removeItem(atPath: tmpRoot)
            try? fm.removeItem(atPath: sockPath)
            try! fm.createDirectory(atPath: "\(tmpRoot)/config", withIntermediateDirectories: true)
            try! fm.createDirectory(atPath: "\(tmpRoot)/data", withIntermediateDirectories: true)
            try! fm.createDirectory(atPath: "\(tmpRoot)/models", withIntermediateDirectories: true)

            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: runtimeBin)
            proc.arguments = ["serve", "--auto", sockPath]
            var env = ProcessInfo.processInfo.environment
            env["XDG_CONFIG_HOME"] = "\(tmpRoot)/config"
            env["XDG_DATA_HOME"] = "\(tmpRoot)/data"
            env["OTOHA_MODELS_DIR"] = "\(tmpRoot)/models"
            env["OTOHA_NO_SYSTEM_MODELS"] = "1"
            proc.environment = env
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = FileHandle.nullDevice
            try! proc.run()

            defer {
                if proc.isRunning {
                    proc.terminate()
                    proc.waitUntilExit()
                }
                try? fm.removeItem(atPath: tmpRoot)
                try? fm.removeItem(atPath: sockPath)
            }

            let client = OtohaIPCClient(endpoint: sockPath, autoSpawn: false)
            let deadline = ProcessInfo.processInfo.systemUptime + 5.0
            var statusReply: [String: Any]?
            while ProcessInfo.processInfo.systemUptime < deadline {
                if let st = client.roundtrip(["type": "status"], timeoutMs: 300) {
                    statusReply = st
                    break
                }
                usleep(40_000)
            }
            guard let st = statusReply else {
                fputs("ERROR: 等待 otoha-runtime 待机套接字就绪超时\n", stderr)
                exit(1)
            }
            assertTrue(!(st["runtime_version"] as? String ?? "").isEmpty, "runtime_version 非空")
            assertEqual(st["model_ready"] as? Bool, false, "无模型待机态")

            // 拉取配置并应用至 LiveConfig
            let cfgReply = client.roundtrip(["type": "get_config"], timeoutMs: 300)
            assertTrue(cfgReply != nil, "get_config 往返成功")
            var liveCfg = LiveConfig()
            if let cfgObj = cfgReply?["config"] as? [String: Any] {
                liveCfg.apply(json: cfgObj)
            }
            assertEqual(liveCfg.inputScheme, "full_pinyin", "默认方案 full_pinyin")

            // 验证 compose 无模型待机引导响应
            let comp = client.roundtrip([
                "type": "compose",
                "version": 1,
                "session": 1,
                "request": 1,
                "raw": "nihao",
                "full_raw": "nihao",
            ], timeoutMs: 300)
            assertEqual(comp?["error"] as? String, "no_model", "待机态返回 no_model")

            // 验证优雅关闭
            let bye = client.roundtrip(["type": "shutdown"], timeoutMs: 500)
            assertEqual(bye?["ok"] as? Bool, true, "shutdown 成功")
            proc.waitUntilExit()
            assertEqual(proc.terminationStatus, 0, "otoha-runtime 正常退出")
        }

        print("OK: macOS Swift IPC 与文本冒烟测试全部通过")
    }
}
