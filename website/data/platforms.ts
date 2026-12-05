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
  "纯 Rust SIMD 推理引擎（otoha-runtime）与纯标准库会话状态机（otoha-session，C99 ABI）已经跨平台完全共享；Windows 与 macOS 维护者无需重写拼音切分、神经网络或候选排序，只需专注对应系统的薄壳前端与安装包。";

export const PLATFORM_TIERS: PlatformTierSpec[] = [
  {
    id: "linux",
    name: "Linux",
    tierCode: "Tier 1",
    tierLabel: "主力支持",
    statusTag: "推荐优先使用",
    summary:
      "尽最大努力保证全部核心功能稳定可用，并优先落地 Linux 专属体验特性。",
    guarantee: "发版前实机完整回归；阻断级缺陷会延迟发版，新特性一律在 Linux 首发。",
    frontendStack: "原生 Fcitx5 5.1+ 插件（C++）· systemd\u00A0\u2011\u2011user",
    frontendPath: "frontends/fcitx5/",
    highlights: [
      "Wayland 与 X11 原生极光深浅悬浮窗、低分差 Tab 整句轮换",
      "环绕文本上下文直连，支撑 V2 本地前文消歧",
      "一条 install.sh 命令装完即用，支持 Silverblue / Bazzite / SteamOS / NixOS（--no-sudo）",
      "原子版本槽位热更新与失败自动回滚，零发行版打包依赖",
    ],
    recruiting: false,
    primaryActionLabel: "获取 Linux 安装命令",
    primaryActionHref: "/download",
  },
  {
    id: "windows",
    name: "Windows 10 / 11",
    tierCode: "Tier 2",
    tierLabel: "次级支持 · 招募维护者",
    statusTag: "招募维护者",
    summary:
      "不保证开箱即用或零缺陷，但基础链路完整，通常经过少量排查或修复后可正常日常使用。",
    guarantee: "核心变更保持 CI 编译通过，缺少主力维护者做多机型与高 DPI 实机回归。",
    frontendStack: "独立命名空间 Weasel TSF（C++）+ Inno Setup",
    frontendPath: "frontends/windows-weasel/",
    highlights: [
      "5 组独立 COM GUID 与注册表路径，与官方小狼毫隔离共存",
      "提供 Inno Setup 安装包、应用本地 VC++ 运行库与独立卸载脚本",
      "当前缺口：多版本 Windows 10/11 实机兼容验证、TSF 环绕文本与高 DPI 打磨",
    ],
    recruiting: true,
    recruitingCta: "认领 Windows 维护",
    recruitingSkills: ["Windows TSF / C++", "Inno Setup / PowerShell", "C99 ABI 桥接"],
    primaryActionLabel: "查看 Windows 安装包",
    primaryActionHref: "/download#windows",
  },
  {
    id: "macos",
    name: "macOS",
    tierCode: "Tier 3",
    tierLabel: "实验占位 · 急需维护者",
    statusTag: "未验证可运行",
    summary:
      "目前仅包含实验性 InputMethodKit 源码骨架，连能否顺利编译或跑起来都无法保证。",
    guarantee: "不列入发版检查，暂不提供预编译安装包；不建议普通用户尝试。",
    frontendStack: "Swift / InputMethodKit（实验骨架）",
    frontendPath: "frontends/macos/",
    highlights: [
      "已有跨平台 otoha-session C99 ABI 与纯 Rust 推理守护进程可供直接对接",
      "当前缺口：真机可编译运行验证、IMK 候选面板绘制、launchd 托管与安装包制作",
      "欢迎熟悉 Apple 生态的开发者接手，从零到一打通 macOS 原生前端",
    ],
    recruiting: true,
    recruitingCta: "认领 macOS 维护",
    recruitingSkills: ["Swift / InputMethodKit", "C99 FFI 桥接", "macOS 打包公证"],
    primaryActionLabel: "查看 macOS 源码目录",
    primaryActionHref: `${GITHUB_REPO_URL}/tree/main/frontends/macos`,
  },
];
