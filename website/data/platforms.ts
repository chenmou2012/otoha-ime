/**
 * 跨平台支持分级（Tier 1 / Tier 2 / Tier 3）与维护者招募单一数据源。
 * 供首页 PlatformSupportGrid、下载中心 DownloadMatrix 与 /guide/platform-support 共用。
 * 许可证：GPL-3.0-or-later
 */

export type PlatformTierId = "linux" | "windows" | "macos";

export interface PlatformTierSpec {
  id: PlatformTierId;
  name: string;
  tierCode: "Tier 1" | "Tier 2" | "Tier 3";
  tierLabel: string;
  statusTag: string;
  /** 面向普通用户的诚实一句话边界说明 */
  summary: string;
  /** 发版保障与日常测试承诺 */
  guarantee: string;
  /** 平台前端技术栈与入口路径 */
  frontendStack: string;
  frontendPath: string;
  /** 当前亮点或主要缺口 */
  highlights: string[];
  /** 是否正在招募平台维护者 */
  recruiting: boolean;
  recruitingCta?: string;
  recruitingSkills?: string[];
  primaryActionLabel: string;
  primaryActionHref: string;
}

export const GITHUB_REPO_URL = "https://github.com/sakura-madoromi/otoha-ime";

/** 生成结构化预填参数的 GitHub New Issue 维护者认领链接 */
export function buildMaintainerIssueUrl(platform: "windows" | "macos"): string {
  const isWin = platform === "windows";
  const title = isWin
    ? "[Maintainer] 申请认领 Windows (Tier 2) 平台维护"
    : "[Maintainer] 申请认领 macOS (Tier 3) 平台维护";
  const labels = isWin
    ? "help wanted,platform:windows,maintainer"
    : "help wanted,platform:macos,maintainer";
  const body = isWin
    ? [
        "### 申请维护平台",
        "- 平台：Windows 10 / 11（当前 Tier 2）",
        "- 对应目录：`frontends/windows-weasel/`、`packaging/windows/`",
        "",
        "### 熟悉的技术栈",
        "- [ ] Windows TSF / C++ / Weasel",
        "- [ ] Inno Setup / PowerShell / Windows 打包签名",
        "- [ ] Rust FFI (`otoha-session` C99 ABI)",
        "",
        "### 可投入的维护方式与近期想解决的问题",
        "（请简单介绍你的开发经验、常用 Windows 环境以及希望协助的方向）",
      ].join("\n")
    : [
        "### 申请维护平台",
        "- 平台：macOS（当前 Tier 3 实验占位）",
        "- 对应目录：`frontends/macos/`",
        "",
        "### 熟悉的技术栈",
        "- [ ] Swift / Objective-C / InputMethodKit (IMK)",
        "- [ ] Rust FFI (`otoha-session` C99 ABI) & XCFramework / 通用二进制",
        "- [ ] macOS `.app` / `.dmg` / `.pkg` 打包与公证流程",
        "",
        "### 可投入的维护方式与近期想推进的目标",
        "（请简单介绍你的开发经验、常用 macOS 硬件/系统版本以及希望推进的里程碑）",
      ].join("\n");

  const params = new URLSearchParams({ title, labels, body });
  return `${GITHUB_REPO_URL}/issues/new?${params.toString()}`;
}

export const SHARED_CORE_ADVANTAGE =
  "纯 Rust SIMD 推理核心库（otoha-rt）与纯 std 会话状态机（otoha-session，C99 ABI）保持跨平台解耦；社区维护者如需接手 Windows 或 macOS，无需重写拼音切分、神经网络或候选排序，只需专注对应系统的薄壳前端与打包。";

export const PLATFORM_TIERS: PlatformTierSpec[] = [
  {
    id: "linux",
    name: "Linux",
    tierCode: "Tier 1",
    tierLabel: "唯一官方维护平台",
    statusTag: "官方主力支持",
    summary:
      "尽最大努力保证全部核心功能稳定可用，优先落地新模型、SAE 定制与 Linux 桌面深度集成。",
    guarantee: "发版前实机完整回归；CI 全套测试、6-Crate 零网络审计与轻量便携包均以 Linux 为唯一官方目标。",
    frontendStack: "原生 Fcitx5 5.1+ 插件（C++）· 单守护进程 systemd\u00A0\u2011\u2011user",
    frontendPath: "frontends/fcitx5/",
    highlights: [
      "Wayland 与 X11 原生极光深浅悬浮窗、低分差 Tab 整句轮换",
      "环绕文本上下文直连，驱动 V2 本地前文消歧",
      "一条 install.sh 命令装完即用，零 ONNX Runtime 依赖，支持不可变发行版（--no-sudo）",
      "原子版本槽位热更新与 5 秒健康自动回滚，零发行版打包依赖",
    ],
    recruiting: false,
    primaryActionLabel: "获取 Linux 安装命令",
    primaryActionHref: "/download",
  },
  {
    id: "windows",
    name: "Windows 10 / 11",
    tierCode: "Tier 2",
    tierLabel: "停止官方维护 · 社区认领",
    statusTag: "Unmaintained",
    summary:
      "自 v0.5.0-rc.1 起停止官方维护与 CI/发版构建，仅保留历史独立命名空间 Weasel 源码骨架供社区认领。",
    guarantee: "已移出官方 CI 与 release.yml，不保证当前主分支可直接编译或运行。",
    frontendStack: "独立命名空间 Weasel TSF（历史骨架）",
    frontendPath: "frontends/windows-weasel/",
    highlights: [
      "保留 5 组独立 COM GUID、注册表隔离与 Inno Setup 打包脚本参考",
      "已移出官方发版矩阵，历史 v0.4.2-rc.1 安装包留存于 GitHub Releases",
      "欢迎社区开发者基于 otoha-rt / otoha-session 认领维护",
    ],
    recruiting: true,
    recruitingCta: "认领 Windows 维护",
    recruitingSkills: ["Windows TSF / C++", "Inno Setup / PowerShell", "C99 ABI 桥接"],
    primaryActionLabel: "查看 Windows 归档源码",
    primaryActionHref: `${GITHUB_REPO_URL}/tree/main/frontends/windows-weasel`,
  },
  {
    id: "macos",
    name: "macOS",
    tierCode: "Tier 3",
    tierLabel: "停止官方维护 · 社区认领",
    statusTag: "Unmaintained",
    summary:
      "仅保留早期 Swift / InputMethodKit 实验性源码骨架，已移出官方 CI 与发版流程，不提供预编译安装包。",
    guarantee: "已移出官方 CI 与 release.yml，不保证可编译或运行。",
    frontendStack: "Swift / InputMethodKit（历史实验骨架）",
    frontendPath: "frontends/macos/",
    highlights: [
      "已有跨平台 otoha-session C99 ABI 与纯 Rust SIMD 核心库 otoha-rt 可供对接",
      "当前缺口：真机编译验证、IMK 候选面板、launchd 托管与签名公证打包",
      "欢迎熟悉 Apple 生态的社区开发者认领并独立推进",
    ],
    recruiting: true,
    recruitingCta: "认领 macOS 维护",
    recruitingSkills: ["Swift / InputMethodKit", "C99 FFI 桥接", "macOS 打包公证"],
    primaryActionLabel: "查看 macOS 归档源码",
    primaryActionHref: `${GITHUB_REPO_URL}/tree/main/frontends/macos`,
  },
];
