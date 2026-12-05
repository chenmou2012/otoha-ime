<script setup lang="ts">
/**
 * 跨平台下载中心组件：
 * - 默认激活 Linux · Tier 1，彻底将 Linux / Windows / macOS 分轨展示并诚实标注支持分级；
 * - Windows · Tier 2 与 macOS · Tier 3 显式呈现边界说明与维护者认领按钮；
 * - SHA-256 与 OpenPGP 双密钥核验折叠收纳。
 * 许可证：GPL-3.0-or-later
 */

import {
  AlertTriangle,
  Check,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  GitPullRequest,
  ShieldCheck,
  Terminal,
} from "lucide-vue-next";
import { onMounted, ref } from "vue";
import { buildMaintainerIssueUrl, GITHUB_REPO_URL } from "../../../data/platforms";
import { formatFingerprint, formatMiB, releases } from "../../../data/releases";

type PlatformTab = "linux" | "windows" | "macos" | "source";
type InstallVariant = "standard" | "nosudo" | "offline";

const activeTab = ref<PlatformTab>("linux");
const activeVariant = ref<InstallVariant>("standard");
const copiedKey = ref<string>("");

const installScriptUrl = `${releases.r2_mirror_base}/install.sh`;

const installGuides: Record<
  InstallVariant,
  { label: string; summary: string; command: string }
> = {
  standard: {
    label: "默认安装（推荐）",
    summary:
      "适用于 Ubuntu 24.04+、Debian 13+、Fedora 40+、Arch / Manjaro、openSUSE 等主流 x86_64 发行版；自带纯 Rust 原生推理引擎与基础模型，装完即用。",
    command: `curl -fsSL ${installScriptUrl} | sh`,
  },
  nosudo: {
    label: "无 root / 不可变系统",
    summary:
      "全程不调用 sudo，适配 Fedora Silverblue / Bazzite / SteamOS / NixOS；Fcitx5 插件放于 ~/.otoha/fcitx5 并写入 environment.d，注销重登一次生效。",
    command: `curl -fsSL ${installScriptUrl} | sh -s -- --no-sudo`,
  },
  offline: {
    label: "纯离线模式",
    summary: "仅安装内置基础模型，禁用启动后自动联网检查与模型追新。",
    command: `curl -fsSL ${installScriptUrl} | sh -s -- --offline`,
  },
};

function syncTabFromHash() {
  if (typeof window === "undefined") return;
  const h = window.location.hash.replace("#", "").toLowerCase();
  if (h === "linux" || h === "windows" || h === "macos" || h === "source") {
    activeTab.value = h;
  }
}

onMounted(() => {
  syncTabFromHash();
});

async function copyText(key: string, text: string) {
  try {
    await navigator.clipboard.writeText(text);
    copiedKey.value = key;
    window.setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = "";
    }, 1800);
  } catch {
    // 浏览器剪贴板受限时静默忽略
  }
}

const win = releases.app.windows;
const psVerifyCmd = win ? `Get-FileHash .\\${win.filename} -Algorithm SHA256` : "";
const winMaintainerUrl = buildMaintainerIssueUrl("windows");
const macMaintainerUrl = buildMaintainerIssueUrl("macos");
</script>

<template>
  <div class="dl-root">
    <!-- 四轨平台切换（默认 Linux Tier 1） -->
    <div class="dl-tabs" role="tablist" aria-label="选择操作系统平台">
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'linux'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'linux' }"
        @click="activeTab = 'linux'"
      >
        <span>Linux</span>
        <span class="dl-tier-dot is-t1 otoha-num">Tier 1</span>
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'windows'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'windows' }"
        @click="activeTab = 'windows'"
      >
        <span>Windows</span>
        <span class="dl-tier-dot is-t2 otoha-num">Tier 2</span>
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'macos'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'macos' }"
        @click="activeTab = 'macos'"
      >
        <span>macOS</span>
        <span class="dl-tier-dot is-t3 otoha-num">Tier 3</span>
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'source'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'source' }"
        @click="activeTab = 'source'"
      >
        <span>源码构建</span>
      </button>
    </div>

    <!-- Linux · Tier 1 面板 -->
    <div v-if="activeTab === 'linux'" id="linux" class="dl-panel is-linux">
      <div class="dl-panel-head">
        <div class="dl-title-wrap">
          <span class="dl-tier-pill is-t1 otoha-num">Tier 1 · 主力平台</span>
          <h3 class="dl-title">Linux（Fcitx5 原生插件 · 一键部署）</h3>
        </div>
        <div class="dl-distro-pills" role="tablist" aria-label="选择安装方式">
          <button
            v-for="(item, key) in installGuides"
            :key="key"
            type="button"
            role="tab"
            :aria-selected="activeVariant === key"
            class="dl-distro-pill"
            :class="{ 'is-active': activeVariant === key }"
            @click="activeVariant = key as InstallVariant"
          >
            {{ item.label }}
          </button>
        </div>
      </div>

      <p class="dl-desc">
        {{ installGuides[activeVariant].summary }}
      </p>

      <div class="dl-script-box">
        <div class="dl-script-head">
          <span class="dl-cmd-line">
            <Terminal :size="14" :stroke-width="1.9" class="dl-cmd-icon" />
            <span>{{ installGuides[activeVariant].label }}命令</span>
          </span>
          <button
            type="button"
            class="dl-copy-btn"
            @click="copyText(`linux-${activeVariant}`, installGuides[activeVariant].command)"
          >
            <Check v-if="copiedKey === `linux-${activeVariant}`" :size="14" />
            <Copy v-else :size="14" />
            <span>{{ copiedKey === `linux-${activeVariant}` ? "已复制" : "复制命令" }}</span>
          </button>
        </div>
        <pre class="dl-script-pre"><code class="otoha-num">{{ installGuides[activeVariant].command }}</code></pre>
      </div>

      <ul class="dl-feature-strip">
        <li>Wayland / X11 原生极光候选面板</li>
        <li>环绕文本前文消歧</li>
        <li>systemd --user 托管与原子槽位回滚</li>
        <li>可与 fcitx5-rime 共存</li>
      </ul>

      <p class="dl-footnote">
        脚本会自动校验哈希、部署内置模型与用户级服务；装完在 Fcitx5 配置中添加「Otoha（音羽）」即可打字。详细步骤见 <a href="/guide/install-linux">Linux 安装指南</a>，分级政策见 <a href="/guide/platform-support">平台支持分级</a>。
      </p>
    </div>

    <!-- Windows · Tier 2 面板 -->
    <div v-else-if="activeTab === 'windows' && win" id="windows" class="dl-panel is-windows">
      <div class="dl-notice is-warning">
        <AlertTriangle :size="16" :stroke-width="2" class="dl-notice-icon" />
        <div class="dl-notice-body">
          <strong>Windows 当前为 Tier 2 次级支持 · 正在招募平台维护者：</strong>
          <span>
            不保证所有环境开箱即用，但基础链路完整，通常经少量排查修复即可正常使用。核心引擎与
            <code>otoha-session</code> 已跨平台共享，欢迎熟悉 TSF / C++ / Inno Setup 的开发者认领维护。
          </span>
        </div>
      </div>

      <div class="dl-panel-head">
        <div class="dl-title-wrap">
          <span class="dl-tier-pill is-t2 otoha-num">Tier 2 · 次级可用</span>
          <h3 class="dl-title">Otoha {{ releases.app.version }}（Windows 64 位安装包）</h3>
        </div>
        <span class="dl-size-pill otoha-num">{{ formatMiB(win.size_bytes) }}</span>
      </div>

      <p class="dl-desc">
        基于独立命名空间的 Weasel TSF 前端（5 组独立 COM GUID 与独立注册表路径），可与官方小狼毫互不干扰共存；内置纯 Rust 推理守护进程与基础模型。
      </p>

      <div class="dl-actions">
        <a
          v-if="win.mirrors[0]"
          :href="win.mirrors[0].url"
          class="dl-btn is-primary"
          rel="noopener noreferrer"
        >
          <Download :size="16" :stroke-width="2" />
          <span>下载安装包（Cloudflare R2）</span>
        </a>
        <a
          v-if="win.mirrors[1]"
          :href="win.mirrors[1].url"
          class="dl-btn is-secondary"
          rel="noopener noreferrer"
        >
          <span>GitHub 备用镜像</span>
        </a>
        <a
          :href="winMaintainerUrl"
          class="dl-btn is-amber"
          target="_blank"
          rel="noopener noreferrer"
        >
          <GitPullRequest :size="15" :stroke-width="2" />
          <span>认领 Windows 维护</span>
          <ExternalLink :size="13" :stroke-width="1.9" />
        </a>
      </div>

      <p class="dl-footnote">
        详细安装、小狼毫隔离明细与卸载方式见 <a href="/guide/install-windows">Windows 安装与卸载指南</a>。
      </p>
    </div>

    <!-- macOS · Tier 3 面板 -->
    <div v-else-if="activeTab === 'macos'" id="macos" class="dl-panel is-macos">
      <div class="dl-notice is-neutral">
        <AlertTriangle :size="16" :stroke-width="2" class="dl-notice-icon" />
        <div class="dl-notice-body">
          <strong>macOS 当前为 Tier 3 实验占位 · 急需平台维护者：</strong>
          <span>
            仓库仅包含实验性 Swift InputMethodKit 源码骨架（<code>frontends/macos/</code>），目前连能否顺利编译或跑起来都未验证，暂不向普通用户提供预编译安装包。
          </span>
        </div>
      </div>

      <div class="dl-panel-head">
        <div class="dl-title-wrap">
          <span class="dl-tier-pill is-t3 otoha-num">Tier 3 · 未验证可运行</span>
          <h3 class="dl-title">macOS 原生前端招募维护者</h3>
        </div>
      </div>

      <p class="dl-desc">
        纯 Rust SIMD 推理内核（<code>otoha-runtime</code>，已支持 ARM64 NEON）与跨平台会话状态机（<code>otoha-session</code>，纯 std + C99 ABI）已经就绪。维护者无需重写拼音切分或神经推理，只需专注 Swift / InputMethodKit 前端适配、候选窗绘制与安装包签名公证。
      </p>

      <div class="dl-actions">
        <a
          :href="macMaintainerUrl"
          class="dl-btn is-primary"
          target="_blank"
          rel="noopener noreferrer"
        >
          <GitPullRequest :size="15" :stroke-width="2" />
          <span>认领 macOS 维护</span>
          <ExternalLink :size="13" :stroke-width="1.9" />
        </a>
        <a
          :href="`${GITHUB_REPO_URL}/tree/main/frontends/macos`"
          class="dl-btn is-secondary"
          target="_blank"
          rel="noopener noreferrer"
        >
          <span>查看 frontends/macos 源码</span>
          <ExternalLink :size="14" :stroke-width="1.8" />
        </a>
        <a href="/guide/platform-support#macos-tier-3" class="dl-btn is-secondary">
          <span>查看 macOS 接入清单</span>
        </a>
      </div>
    </div>

    <!-- 源码构建面板 -->
    <div v-else id="source" class="dl-panel">
      <h3 class="dl-title">从开源仓库自行构建</h3>
      <p class="dl-desc">
        适用于小众 Linux 发行版、希望自行审查零网络依赖树并本地编译的开发者。完整构建命令与 CI 审计脚本见构建指南。
      </p>
      <div class="dl-actions">
        <a href="/spec/building-from-source" class="dl-btn is-primary">
          <span>阅读源码构建指南</span>
        </a>
        <a
          :href="releases.app.release_page_url"
          class="dl-btn is-secondary"
          target="_blank"
          rel="noopener noreferrer"
        >
          <ExternalLink :size="15" :stroke-width="1.8" />
          <span>GitHub Release v{{ releases.app.version }}</span>
        </a>
      </div>
    </div>

    <!-- 渐进披露：SHA-256 与 OpenPGP 签名核验默认折叠 -->
    <details class="dl-verify-details">
      <summary class="dl-verify-summary">
        <ChevronRight :size="16" class="dl-chevron" />
        <ShieldCheck :size="15" class="dl-shield" />
        <span>校验文件 SHA-256 与 OpenPGP 签名指纹</span>
      </summary>

      <div class="dl-verify-body">
        <div v-if="win" class="dl-verify-box">
          <div class="dl-verify-row">
            <span class="dl-verify-label">Windows SHA-256</span>
            <code class="dl-hash otoha-num">{{ win.sha256 }}</code>
            <button type="button" class="dl-copy-btn" @click="copyText('win-sha', win.sha256)">
              <Check v-if="copiedKey === 'win-sha'" :size="13" />
              <Copy v-else :size="13" />
              <span>{{ copiedKey === "win-sha" ? "已复制" : "复制" }}</span>
            </button>
          </div>
          <div class="dl-verify-row">
            <span class="dl-verify-label">PowerShell 校验</span>
            <code class="dl-hash otoha-num">{{ psVerifyCmd }}</code>
            <button type="button" class="dl-copy-btn" @click="copyText('win-ps', psVerifyCmd)">
              <Check v-if="copiedKey === 'win-ps'" :size="13" />
              <Copy v-else :size="13" />
              <span>{{ copiedKey === "win-ps" ? "已复制" : "复制" }}</span>
            </button>
          </div>
          <div class="dl-verify-meta">
            <span>精确体积：<strong class="otoha-num">{{ win.size_bytes.toLocaleString("zh-CN") }}</strong> 字节</span>
            <a :href="win.sha256_url" rel="noopener noreferrer">下载 .sha256 文件</a>
            <a href="https://github.com/sakura-madoromi/otoha-ime/blob/main/packaging/otoha-release-keys.json" target="_blank" rel="noopener noreferrer">查看官方 OpenPGP 公钥环</a>
            <a href="/security/verification">独立 GPG 验签教程</a>
          </div>
        </div>

        <div class="dl-keys-grid">
          <div v-for="k in releases.pgp_keys" :key="k.fingerprint" class="dl-key-item">
            <div class="dl-key-top">
              <span class="dl-key-role">{{ k.role }}</span>
              <button
                type="button"
                class="dl-copy-btn"
                @click="copyText(k.fingerprint, k.fingerprint)"
              >
                <Check v-if="copiedKey === k.fingerprint" :size="13" />
                <Copy v-else :size="13" />
                <span>{{ copiedKey === k.fingerprint ? "已复制" : "复制" }}</span>
              </button>
            </div>
            <code class="dl-key-fpr otoha-num">{{ formatFingerprint(k.fingerprint) }}</code>
          </div>
        </div>
      </div>
    </details>
  </div>
</template>

<style scoped>
.dl-root {
  display: flex;
  flex-direction: column;
  gap: 16px;
  margin-top: 20px;
}

.dl-tabs {
  display: inline-flex;
  align-self: flex-start;
  padding: 4px;
  gap: 4px;
  border-radius: 9px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.dl-tab {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 7px 13px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 13.5px;
  font-weight: 500;
  cursor: pointer;
  transition:
    background-color 150ms var(--otoha-ease),
    border-color 150ms var(--otoha-ease),
    color 150ms var(--otoha-ease);
}

.dl-tab:hover {
  color: var(--vp-c-text-1);
}

.dl-tab.is-active {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--vp-c-text-1);
  font-weight: 650;
}

.dl-tier-dot {
  font-size: 10.5px;
  font-weight: 700;
  padding: 1px 6px;
  border-radius: 4px;
}

.dl-tier-dot.is-t1 {
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
}

.dl-tier-dot.is-t2 {
  background-color: var(--otoha-warning-soft);
  color: var(--otoha-warning);
}

.dl-tier-dot.is-t3 {
  background-color: var(--otoha-surface);
  border: 1px solid var(--otoha-border);
  color: var(--vp-c-text-3);
}

.dl-panel {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  padding: 24px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.dl-panel.is-linux {
  border-color: var(--otoha-accent-border);
}

.dl-panel.is-windows {
  border-color: var(--otoha-warning-border);
}

.dl-panel.is-macos {
  border-style: dashed;
  border-color: var(--otoha-border-strong);
}

.dl-notice {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 12px 14px;
  border-radius: 8px;
  border: 1px solid;
  font-size: 13px;
  line-height: 1.6;
}

.dl-notice.is-warning {
  background-color: var(--otoha-warning-soft);
  border-color: var(--otoha-warning-border);
  color: var(--vp-c-text-2);
}

.dl-notice.is-warning .dl-notice-icon,
.dl-notice.is-warning strong {
  color: var(--otoha-warning);
}

.dl-notice.is-neutral {
  background-color: var(--otoha-surface-subtle);
  border-color: var(--otoha-border-strong);
  color: var(--vp-c-text-2);
}

.dl-notice.is-neutral .dl-notice-icon,
.dl-notice.is-neutral strong {
  color: var(--vp-c-text-1);
}

.dl-notice-icon {
  flex-shrink: 0;
  margin-top: 2px;
}

.dl-notice-body {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.dl-panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.dl-title-wrap {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dl-tier-pill {
  align-self: flex-start;
  font-size: 11.5px;
  font-weight: 700;
  padding: 2px 8px;
  border-radius: 5px;
}

.dl-tier-pill.is-t1 {
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent);
}

.dl-tier-pill.is-t2 {
  background-color: var(--otoha-warning-soft);
  border: 1px solid var(--otoha-warning-border);
  color: var(--otoha-warning);
}

.dl-tier-pill.is-t3 {
  background-color: var(--otoha-surface-subtle);
  border: 1px solid var(--otoha-border-strong);
  color: var(--vp-c-text-3);
}

.dl-title {
  margin: 0 !important;
  font-size: 18px !important;
  font-weight: 650;
  color: var(--vp-c-text-1);
}

.dl-size-pill {
  padding: 3px 9px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.dl-desc {
  margin: 0 !important;
  font-size: 14.5px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
  max-width: 66ch;
}

.dl-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  margin-top: 4px;
}

.dl-btn {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 9px 16px;
  border-radius: 7px;
  font-size: 14px;
  font-weight: 600;
  text-decoration: none !important;
  border: 1px solid transparent;
  transition:
    background-color 160ms var(--otoha-ease),
    border-color 160ms var(--otoha-ease),
    transform 160ms var(--otoha-ease);
}

.dl-btn:hover {
  transform: translateY(-1px);
}

.dl-btn:active {
  transform: translateY(0);
}

.dl-btn.is-primary {
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent) !important;
}

.dl-btn.is-primary:hover {
  background-color: var(--otoha-accent-hover);
}

.dl-btn.is-secondary {
  background-color: var(--otoha-surface-subtle);
  border-color: var(--otoha-border-strong);
  color: var(--vp-c-text-1) !important;
}

.dl-btn.is-secondary:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent) !important;
}

.dl-btn.is-amber {
  background-color: var(--otoha-warning-soft);
  border-color: var(--otoha-warning-border);
  color: var(--otoha-warning) !important;
}

.dl-btn.is-amber:hover {
  border-color: var(--otoha-warning);
}

.dl-distro-pills {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.dl-distro-pill {
  padding: 5px 11px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  color: var(--vp-c-text-2);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.dl-distro-pill.is-active {
  border-color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
  font-weight: 600;
}

.dl-script-box {
  border: 1px solid var(--otoha-border-strong);
  border-radius: 8px;
  background-color: var(--otoha-surface-subtle);
  overflow: hidden;
}

.dl-script-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 14px;
  border-bottom: 1px solid var(--otoha-border);
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.dl-script-pre {
  margin: 0 !important;
  padding: 12px 14px;
  overflow-x: auto;
  font-size: 13px;
  line-height: 1.65;
  color: var(--vp-c-text-1);
  background: transparent;
}

.dl-script-pre code {
  background: transparent !important;
  padding: 0 !important;
  color: inherit;
  white-space: pre;
}

.dl-cmd-line {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  color: var(--vp-c-text-1);
}

.dl-cmd-icon {
  color: var(--otoha-accent);
}

.dl-feature-strip {
  list-style: none !important;
  margin: 0 !important;
  padding: 0 !important;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.dl-feature-strip li {
  margin: 0 !important;
  padding: 4px 10px;
  border-radius: 5px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.dl-footnote {
  margin: 0 !important;
  font-size: 13.5px;
  color: var(--vp-c-text-2);
  max-width: none !important;
}

/* 折叠校验区 */
.dl-verify-details {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface-subtle);
  overflow: hidden;
}

.dl-verify-summary {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 13px 16px;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--vp-c-text-2);
  cursor: pointer;
  list-style: none;
  user-select: none;
}

.dl-verify-summary::-webkit-details-marker {
  display: none;
}

.dl-verify-summary:hover {
  color: var(--vp-c-text-1);
}

.dl-chevron {
  transition: transform 160ms var(--otoha-ease);
}

.dl-verify-details[open] .dl-chevron {
  transform: rotate(90deg);
}

.dl-shield {
  color: var(--otoha-signal);
}

.dl-verify-body {
  padding: 14px 16px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  border-top: 1px solid var(--otoha-border);
}

.dl-verify-box {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.dl-verify-row {
  display: grid;
  grid-template-columns: 122px minmax(0, 1fr) auto;
  align-items: center;
  gap: 10px;
}

@media (max-width: 680px) {
  .dl-verify-row {
    grid-template-columns: 1fr;
    align-items: flex-start;
  }
}

.dl-verify-label {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.dl-hash {
  font-size: 12px;
  overflow-x: auto;
  white-space: nowrap;
  padding: 5px 8px;
  border-radius: 5px;
  background-color: var(--otoha-surface);
  border: 1px solid var(--otoha-border);
  color: var(--vp-c-text-1);
}

.dl-verify-meta {
  display: flex;
  align-items: center;
  gap: 16px;
  flex-wrap: wrap;
  font-size: 12.5px;
  color: var(--vp-c-text-3);
}

.dl-copy-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 5px 10px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
}

.dl-copy-btn:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent);
}

.dl-keys-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

@media (max-width: 760px) {
  .dl-keys-grid {
    grid-template-columns: 1fr;
  }
}

.dl-key-item {
  padding: 12px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dl-key-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.dl-key-role {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.dl-key-fpr {
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--vp-c-text-1);
  word-break: break-all;
}
</style>
