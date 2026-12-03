<script setup lang="ts">
/**
 * 跨平台下载中心组件：首屏突出单一推荐下载动作，将 SHA-256 摘要、校验命令与双 OpenPGP 指纹折叠收纳。
 * 许可证：GPL-3.0-or-later
 */

import { Check, ChevronRight, Copy, Download, ExternalLink, ShieldCheck, Terminal } from "lucide-vue-next";
import { ref } from "vue";
import { formatFingerprint, formatMiB, releases } from "../../../data/releases";

type PlatformTab = "windows" | "macos" | "linux" | "source";
type LinuxDistro = "arch" | "apt" | "fedora";

const activeTab = ref<PlatformTab>("windows");
const activeDistro = ref<LinuxDistro>("arch");
const copiedKey = ref<string>("");

const repoBase = `${releases.r2_mirror_base}/repos`;
const primaryFpr = releases.pgp_keys[0]?.fingerprint ?? "4C844E3116EB18AF66259AB8F9DA9C74D4FC34D0";

const distroGuides: Record<
  LinuxDistro,
  { label: string; summary: string; command: string }
> = {
  arch: {
    label: "Arch Linux",
    summary: "预编译签名 pacman 源，开启索引与包体双重验签，自动复用系统 extra/onnxruntime。",
    command: `curl -fsSL ${repoBase}/otoha-archive-keyring.asc | sudo pacman-key -a -
sudo pacman-key --lsign-key ${primaryFpr}
sudo tee -a /etc/pacman.conf >/dev/null <<'EOF'

[otoha]
SigLevel = Required DatabaseRequired
Server = ${repoBase}/archlinux/$arch
EOF
sudo pacman -Syu otoha`,
  },
  apt: {
    label: "Ubuntu / Debian",
    summary: "支持 Ubuntu 24.04 (noble) / 26.04 (resolute) 与 Debian 13 (trixie)，独立 Signed-By 公钥环，内置私有 ONNX Runtime 1.24.4。",
    command: `sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL ${repoBase}/otoha-archive-keyring.gpg | sudo tee /etc/apt/keyrings/otoha.gpg >/dev/null
. /etc/os-release
sudo tee /etc/apt/sources.list.d/otoha.sources >/dev/null <<EOF
Types: deb
URIs: ${repoBase}/apt
Suites: \${VERSION_CODENAME}
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/otoha.gpg
EOF
sudo apt update && sudo apt install -y otoha`,
  },
  fedora: {
    label: "Fedora 43–45",
    summary: "支持 Fedora 43 / 44 / 45，默认开启 gpgcheck=1 与 repo_gpgcheck=1 双重验签，内置私有 ONNX Runtime 1.24.4。",
    command: `sudo curl -fsSL ${repoBase}/rpm/otoha.repo -o /etc/yum.repos.d/otoha.repo
sudo dnf install -y otoha`,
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
const macInstallCmd =
  "curl -fsSL https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/packaging/macos/install-release.sh | bash";
const macQuarantineCmd =
  "xattr -d com.apple.quarantine ~/Downloads/Otoha-*-macos-arm64.pkg";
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
        :aria-selected="activeTab === 'macos'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'macos' }"
        @click="activeTab = 'macos'"
      >
        macOS 14+（Apple Silicon）
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'linux'"
        class="dl-tab"
        :class="{ 'is-active': activeTab === 'linux' }"
        @click="activeTab = 'linux'"
      >
        Linux（官方软件源）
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
        独立安装，可与系统已有的官方小狼毫同时使用；装好后在 Otoha Studio 的「模型管理」里下载模型即可打字。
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
        <h3 class="dl-title">Linux 原生 Fcitx5 5.1+ 套件（x86_64）</h3>
        <div class="dl-distro-pills" role="tablist" aria-label="选择 Linux 发行版">
          <button
            v-for="(item, key) in distroGuides"
            :key="key"
            type="button"
            role="tab"
            :aria-selected="activeDistro === key"
            class="dl-distro-pill"
            :class="{ 'is-active': activeDistro === key }"
            @click="activeDistro = key as LinuxDistro"
          >
            {{ item.label }}
          </button>
        </div>
      </div>

      <p class="dl-desc">
        {{ distroGuides[activeDistro].summary }}
      </p>

      <div class="dl-script-box">
        <div class="dl-script-head">
          <span class="dl-cmd-line">
            <Terminal :size="14" :stroke-width="1.8" class="dl-cmd-icon" />
            <span>{{ distroGuides[activeDistro].label }} 安装命令</span>
          </span>
          <button
            type="button"
            class="dl-copy-btn"
            @click="copyText(`linux-${activeDistro}`, distroGuides[activeDistro].command)"
          >
            <Check v-if="copiedKey === `linux-${activeDistro}`" :size="14" />
            <Copy v-else :size="14" />
            <span>{{ copiedKey === `linux-${activeDistro}` ? "已复制" : "复制全部" }}</span>
          </button>
        </div>
        <pre class="dl-script-pre"><code class="otoha-num">{{ distroGuides[activeDistro].command }}</code></pre>
      </div>

      <p class="dl-footnote">
        装好后运行 <code>systemctl --user enable --now otoha-worker.service</code>，并在 Otoha Studio 内下载模型。完整步骤见 <a href="/guide/install-linux">Linux 安装指南</a>。
      </p>
    </div>

    <div v-else-if="activeTab === 'macos'" class="dl-panel">
      <div class="dl-panel-head">
        <h3 class="dl-title">macOS 14+ 原生 InputMethodKit 版（Apple Silicon）</h3>
      </div>

      <p class="dl-desc">
        内嵌微软官方独立 ONNX Runtime（零 Homebrew 依赖）与 LaunchAgent 开机自启，与系统输入法及鼠须管零冲突共存。推荐通过终端一键脚本安装（强制校验 SHA-256 且免受浏览器 quarantine 拦截）：
      </p>

      <div class="dl-script-box">
        <div class="dl-script-head">
          <span class="dl-script-label">
            <Terminal :size="14" />
            <span>终端一键安装命令</span>
          </span>
          <button
            type="button"
            class="dl-copy-btn"
            @click="copyText('mac-install', macInstallCmd)"
          >
            <Check v-if="copiedKey === 'mac-install'" :size="13" />
            <Copy v-else :size="13" />
            <span>{{ copiedKey === "mac-install" ? "已复制" : "复制命令" }}</span>
          </button>
        </div>
        <pre class="dl-script-pre"><code class="otoha-num">{{ macInstallCmd }}</code></pre>
      </div>

      <div class="dl-actions">
        <a
          :href="releases.app.release_page_url"
          class="dl-btn is-secondary"
          target="_blank"
          rel="noopener noreferrer"
        >
          <ExternalLink :size="15" :stroke-width="1.8" />
          <span>前往 GitHub Release 下载 .pkg / .tar.gz</span>
        </a>
      </div>

      <p class="dl-footnote">
        若通过浏览器下载 <code>.pkg</code> 遇到 Gatekeeper 提示「已损坏」，先执行 <code>{{ macQuarantineCmd }}</code> 再打开。Intel Mac 请参考源码构建；完整步骤见 <a href="/guide/install-macos">macOS 安装指南</a>。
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
            <a :href="`${repoBase}/otoha-archive-keyring.asc`" rel="noopener noreferrer">下载官方 GPG 公钥 (.asc)</a>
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
