/**
 * Otoha 音羽输入法官方网站与文档站 VitePress 配置。
 * 许可证：GPL-3.0-or-later
 */

import { defineConfig } from "vitepress";

const SITE_URL = "https://otoha.xyber-nova.space";
const GITHUB_URL = "https://github.com/sakura-madoromi/otoha-ime";

export default defineConfig({
  title: "Otoha 音羽输入法",
  description:
    "为 Linux（Fcitx5）打造的本地上下文感知中文神经整句输入法：纯 Rust Native SIMD 推理、6-Crate 编译期零网络审计、OMP v2 + OLP + ORP 模块化生态与 AI Agent / SAE 模型定制。",
  lang: "zh-CN",
  cleanUrls: true,
  lastUpdated: true,
  ignoreDeadLinks: false,

  sitemap: {
    hostname: SITE_URL,
  },

  head: [
    ["link", { rel: "icon", type: "image/svg+xml", href: "/favicon.svg" }],
    ["meta", { name: "theme-color", content: "#F6F9F9", media: "(prefers-color-scheme: light)" }],
    ["meta", { name: "theme-color", content: "#080E13", media: "(prefers-color-scheme: dark)" }],
    ["meta", { property: "og:type", content: "website" }],
    ["meta", { property: "og:site_name", content: "Otoha 音羽输入法" }],
    ["meta", { property: "og:title", content: "Otoha 音羽输入法 · 本地上下文神经整句输入法" }],
    [
      "meta",
      {
        property: "og:description",
        content:
          "Linux Tier 1 主力 · 纯 Rust 原生 SIMD 本地上下文整句模型，推理进程物理断网，代码 GPL-3.0 与神经权重 Apache-2.0 分层开源。",
      },
    ],
    ["meta", { property: "og:url", content: SITE_URL }],
  ],

  locales: {
    root: {
      label: "简体中文",
      lang: "zh-CN",
    },
  },

  markdown: {
    lineNumbers: false,
    theme: {
      light: "github-light",
      dark: "github-dark-dimmed",
    },
  },

  themeConfig: {
    logo: {
      src: "/assets/otoha-mark.svg",
      alt: "Otoha 音羽输入法",
    },
    siteTitle: "Otoha 音羽",

    nav: [
      { text: "指南", link: "/guide/getting-started", activeMatch: "^/guide/(?!platform-support)" },
      { text: "平台与共建", link: "/guide/platform-support", activeMatch: "^/guide/platform-support" },
      { text: "下载", link: "/download", activeMatch: "^/download" },
      { text: "模型与评测", link: "/models/benchmarks", activeMatch: "^/models/" },
      { text: "开发者", link: "/spec/architecture", activeMatch: "^/(spec|security)/" },
      {
        text: "v0.5.0-rc.1",
        items: [
          {
            text: "更新日志（Changelog）",
            link: "/changelog",
          },
          {
            text: "GitHub Release v0.5.0-rc.1",
            link: `${GITHUB_URL}/releases/tag/v0.5.0-rc.1`,
          },
          {
            text: "线上签名更新目录",
            link: "https://otoha-api.xyber-nova.space/v1/catalog",
          },
          {
            text: "提交问题与反馈",
            link: `${GITHUB_URL}/issues`,
          },
        ],
      },
    ],

    sidebar: {
      "/guide/": [
        {
          text: "入门教程",
          items: [
            { text: "快速上手", link: "/guide/getting-started" },
            { text: "Linux（Fcitx5 · Tier 1）安装", link: "/guide/install-linux" },
            { text: "Windows（Tier 2）安装与卸载", link: "/guide/install-windows" },
          ],
        },
        {
          text: "操作指南",
          items: [
            { text: "Studio 与日常输入体验", link: "/guide/studio-and-models" },
            { text: "更新、公告与匿名统计", link: "/guide/updates-and-announcements" },
            { text: "常见问题与排障", link: "/guide/faq" },
          ],
        },
        {
          text: "概念与说明",
          items: [
            { text: "核心概念与工作原理", link: "/guide/how-it-works" },
            { text: "平台支持分级与维护者招募", link: "/guide/platform-support" },
            { text: "物理断网、隐私模式与诊断采集", link: "/security/privacy-architecture" },
            { text: "独立核验 SHA-256 与 GPG 签名", link: "/security/verification" },
          ],
        },
      ],
      "/models/": [
        {
          text: "模型、评测与定制",
          items: [
            { text: "OtohaBench v1.5.1 实测评测", link: "/models/benchmarks" },
            { text: "模型选型与官方 .omp 卡", link: "/models/catalog" },
            { text: "用 AI Agent + SAE 定制模型", link: "/models/sae-customization" },
            { text: "分层开源许可证指南", link: "/models/licensing" },
            { text: "核心概念与工作原理", link: "/guide/how-it-works" },
          ],
        },
      ],
      "/spec/": [
        {
          text: "技术参考（Reference）",
          items: [
            { text: "系统架构与跨平台共享核心", link: "/spec/architecture" },
            { text: "otohactl 命令行参考", link: "/spec/cli-reference" },
            { text: "OMP v2.0 原生模型包规范", link: "/spec/omp-v2" },
            { text: "OLP v1.0 独立词库包规范", link: "/spec/olp-v1" },
            { text: "ORP v1.0 可编程规则包规范", link: "/spec/orp-v1" },
            { text: "OMP v1.0 经典模型包规范", link: "/spec/omp-v1" },
            { text: "更新、双签名与遥测协议", link: "/spec/update-protocol" },
          ],
        },
        {
          text: "构建、运维与贡献（How-to）",
          items: [
            { text: "从源码构建与测试", link: "/spec/building-from-source" },
            { text: "自托管更新与统计服务", link: "/spec/self-hosting-update-server" },
            { text: "发版标准流程（Release SOP）", link: "/spec/release-sop" },
            { text: "参与贡献与工程约定", link: "/spec/contributing" },
            { text: "更新日志（Changelog）", link: "/changelog" },
          ],
        },
      ],
      "/security/": [
        {
          text: "安全与隐私",
          items: [
            { text: "物理断网、隐私模式与诊断采集", link: "/security/privacy-architecture" },
            { text: "独立核验 SHA-256 与 GPG 签名", link: "/security/verification" },
            { text: "安全策略与漏洞披露", link: "/security/policy" },
          ],
        },
      ],
    },

    outline: {
      level: [2, 3],
      label: "本页目录",
    },

    docFooter: {
      prev: "上一篇",
      next: "下一篇",
    },

    lastUpdated: {
      text: "最后更新于",
      formatOptions: {
        dateStyle: "short",
        timeStyle: "short",
      },
    },

    editLink: {
      pattern: `${GITHUB_URL}/edit/main/website/:path`,
      text: "在 GitHub 上改进此页",
    },

    returnToTopLabel: "回到顶部",
    sidebarMenuLabel: "导航菜单",
    darkModeSwitchLabel: "外观主题",
    lightModeSwitchTitle: "切换到浅色主题",
    darkModeSwitchTitle: "切换到深色主题",

    search: {
      provider: "local",
      options: {
        miniSearch: {
          options: {
            // 将连续汉字与英文词元一并切分，提升中文检索召回
            tokenize: (text: string) => {
              const tokens = text
                .toLowerCase()
                .split(/[\s\-_/.,;:()[\]{}<>"'`~!?|+=\\]+/)
                .filter(Boolean);
              const out: string[] = [];
              for (const token of tokens) {
                out.push(token);
                const hanRuns = token.match(/[\u4e00-\u9fff]+/g);
                if (hanRuns) {
                  for (const run of hanRuns) {
                    for (let i = 0; i < run.length; i += 1) {
                      out.push(run[i]);
                      if (i + 1 < run.length) {
                        out.push(run.slice(i, i + 2));
                      }
                    }
                  }
                }
              }
              return out;
            },
          },
        },
        translations: {
          button: {
            buttonText: "搜索文档",
            buttonAriaLabel: "搜索文档",
          },
          modal: {
            displayDetails: "显示详情",
            resetButtonTitle: "清除查询",
            backButtonTitle: "关闭搜索",
            noResultsText: "未找到匹配文档",
            footer: {
              selectText: "选择",
              navigateText: "切换",
              closeText: "关闭",
            },
          },
        },
      },
    },

    socialLinks: [{ icon: "github", link: GITHUB_URL }],

    footer: {
      message:
        "代码遵循 GPL-3.0-or-later，神经网络权重与 SAE 特征包遵循 Apache-2.0 · Linux Fcitx5 专注维护 · 6-Crate 编译期零网络审计",
      copyright: "Otoha 音羽输入法开源项目",
    },
  },
});
