<script setup lang="ts">
/**
 * 跨平台下载中心组件：首屏突出单一推荐下载动作，将 SHA-256 摘要、校验命令与双 OpenPGP 指纹折叠收纳。
 * 许可证：GPL-3.0-or-later
 */

import { Check, ChevronRight, Copy, Download, ExternalLink, ShieldCheck, Terminal } from "lucide-vue-next";
import { ref } from "vue";
import { formatFingerprint, formatMiB, releases } from "../../../data/releases";

type PlatformTab = "windows" | "linux" | "source";
type InstallVariant = "standard" | "nosudo" | "offline";

const activeTab = ref<PlatformTab>("windows");
const activeVariant = ref<InstallVariant>("standard");
const copiedKey = ref<string>("");

const installScriptUrl = `${releases.r2_mirror_base}/install.sh`;

const installGuides: Record<
  InstallVariant,
  { label: string; summary: string; command: string }
> = {
  standard: {
    label: "默认安装（推荐）",
    summary: "适用于 Ubuntu 24.04+、Debian 13+、Fedora 40+、Arch / Manjaro、openSUSE 与 macOS；内置 ONNX Runtime 1.24.4 与基础模型，装完即用并自动在后台追新最新模型。",
    command: `curl -fsSL ${installScriptUrl} | sh`,
  },
  nosudo: {
    label: "无 root / 不可变系统",
    summary: "全程不调用 sudo，适配 Fedora Silverblue / Bazzite / SteamOS / NixOS；Fcitx5 插件放于 ~/.otoha/fcitx5 并写入 environment.d，注销重登一次生效。",
    command: `curl -fsSL ${installScriptUrl} | sh -s -- --no-sudo`,
  },
  offline: {
    label: "纯离线模式",
    summary: "仅安装内置基础模型，禁用启动后自动联网检查与模型追新。",
    command: `curl -fsSL ${installScriptUrl} | sh -s -- --offline`,
  },
};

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
</script>

<template>
  <div class="dl-root">
    <div class="dl-tabs" role="tablist" aria-label="选择操作系统平台">
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'windows'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'windows' }"
        @click="activeTab = 'windows'"
      >
        Windows 10 / 11
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'linux'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'linux' }"
        @click="activeTab = 'linux'"
      >
        Linux / macOS（安装脚本）
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'source'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'source' }"
        @click="activeTab = 'source'"
      >
        从源码构建
      </button>
    </div>

    <div v-if="activeTab === 'windows' && win" class="dl-panel">
      <div class="dl-panel-head">
        <h3 class="dl-title">Otoha {{ releases.app.version }}（Windows 64 位安装包）</h3>
        <span class="dl-size-pill otoha-num">{{ formatMiB(win.size_bytes) }}</span>
      </div>

      <p class="dl-desc">
        独立自包含安装，已内置基础神经网络模型与 ONNX Runtime，可与系统已有的官方小狼毫和平共存；装完切到输入法即可直接打字，后台会自动追新最新签名模型。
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
      </div>
    </div>

    <div v-else-if="activeTab === 'linux'" class="dl-panel">
      <div class="dl-panel-head">
        <h3 class="dl-title">Linux / macOS 统一安装脚本（零包管理器依赖）</h3>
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
            <Terminal :size="14" :stroke-width="1.8" class="dl-cmd-icon" />
            <span>{{ installGuides[activeVariant].label }}命令</span>
          </span>
          <button
            type="button"
            class="dl-copy-btn"
            @click="copyText(`linux-${activeVariant}`, installGuides[activeVariant].command)"
          >
            <Check v-if="copiedKey === `linux-${activeVariant}`" :size="14" />
            <Copy v-else :size="14" />
            <span>{{ copiedKey === `linux-${activeVariant}` ? "已复制" : "复制全部" }}</span>
          </button>
        </div>
        <pre class="dl-script-pre"><code class="otoha-num">{{ installGuides[activeVariant].command }}</code></pre>
      </div>

      <p class="dl-footnote">
        脚本会自动部署内置基础模型、注册后台服务与自动更新；装完后在 Fcitx5 或 macOS 系统设置中添加「Otoha（音羽）」即可打字。完整步骤见 <a href="/guide/install-linux">Linux 安装指南</a>。
      </p>
    </div>

    <div v-else class="dl-panel">
      <h3 class="dl-title">从开源仓库自行构建</h3>
      <p class="dl-desc">
        适用于其他 Linux 发行版或希望自行审计编译的开发者。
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
            <span class="dl-verify-label">安装包 SHA-256</span>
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
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.dl-tab {
  padding: 7px 14px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 13.5px;
  font-weight: 500;
  cursor: pointer;
}

.dl-tab.is-active {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--otoha-accent);
  font-weight: 600;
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

.dl-panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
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
  max-width: 60ch;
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
  gap: 8px;
  padding: 10px 18px;
  border-radius: 7px;
  font-size: 14px;
  font-weight: 600;
  text-decoration: none !important;
  border: 1px solid transparent;
  transition:
    background-color 180ms var(--otoha-ease),
    border-color 180ms var(--otoha-ease),
    transform 180ms var(--otoha-ease);
}

.dl-btn:hover {
  transform: translateY(-1px);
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
  border: 1px solid var(--otoha-border);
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
  gap: 10px;
  font-size: 14px;
  color: var(--vp-c-text-1);
}

.dl-cmd-icon {
  color: var(--otoha-accent);
}

.dl-footnote {
  margin: 0 !important;
  font-size: 13.5px;
  color: var(--vp-c-text-2);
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
  padding: 0 16px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  border-top: 1px solid var(--otoha-border);
  padding-top: 14px;
}

.dl-verify-box {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.dl-verify-row {
  display: grid;
  grid-template-columns: 112px minmax(0, 1fr) auto;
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
