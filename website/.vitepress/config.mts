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
    "运行在本地单核 CPU 上的中文神经整句拼音输入法：推理进程不联网、OMP v1.0 单文件模型包，支持 Linux Fcitx5、Windows 10/11 与 macOS 14+。",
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
    ["meta", { property: "og:title", content: "Otoha 音羽输入法 · 本地中文神经整句输入法" }],
    [
      "meta",
      {
        property: "og:description",
        content:
          "在本地单核 CPU 上运行中文拼音整句模型，推理进程不联网，程序代码 GPL-3.0 与神经权重 Apache-2.0 分开开源。",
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
      { text: "指南", link: "/guide/getting-started", activeMatch: "^/guide/" },
      { text: "下载", link: "/download", activeMatch: "^/download" },
      { text: "模型与评测", link: "/models/catalog", activeMatch: "^/models/" },
      { text: "开发者", link: "/spec/omp-v1", activeMatch: "^/(spec|security)/" },
      {
        text: "v0.4.1",
        items: [
          {
            text: "GitHub Release v0.4.1",
            link: `${GITHUB_URL}/releases/tag/v0.4.1`,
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
          text: "使用指南",
          items: [
            { text: "快速上手", link: "/guide/getting-started" },
            { text: "Windows 安装与卸载", link: "/guide/install-windows" },
            { text: "macOS 安装与卸载", link: "/guide/install-macos" },
            { text: "Linux（Fcitx5）安装", link: "/guide/install-linux" },
            { text: "Studio 与输入体验", link: "/guide/studio-and-models" },
            { text: "更新、公告与匿名统计", link: "/guide/updates-and-announcements" },
            { text: "常见问题与排障", link: "/guide/faq" },
          ],
        },
        {
          text: "隐私与核验",
          items: [
            { text: "物理断网与零明文架构", link: "/security/privacy-architecture" },
            { text: "核验 SHA-256 与 GPG 签名", link: "/security/verification" },
          ],
        },
      ],
      "/models/": [
        {
          text: "模型与评测",
          items: [
            { text: "官方 .omp 模型卡", link: "/models/catalog" },
            { text: "单核实测与四基准评测", link: "/models/benchmarks" },
            { text: "分层开源许可证指南", link: "/models/licensing" },
          ],
        },
      ],
      "/spec/": [
        {
          text: "技术规范与开发",
          items: [
            { text: "OMP v1.0 模型包规范", link: "/spec/omp-v1" },
            { text: "更新、双签名与遥测协议", link: "/spec/update-protocol" },
            { text: "自托管更新与统计服务", link: "/spec/self-hosting-update-server" },
            { text: "从源码构建与测试", link: "/spec/building-from-source" },
            { text: "发版标准流程（Release SOP）", link: "/spec/release-sop" },
            { text: "参与贡献与工程约定", link: "/spec/contributing" },
          ],
        },
      ],
      "/security/": [
        {
          text: "安全与隐私",
          items: [
            { text: "物理断网与零明文架构", link: "/security/privacy-architecture" },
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
        "代码遵循 GPL-3.0-or-later，神经网络模型权重遵循 Apache-2.0 · 核心推理进程 100% 本地运行",
      copyright: "Otoha 音羽输入法开源项目",
    },
  },
});
