<script setup lang="ts">
/**
 * Otoha 音羽输入法官方网站定制首页组件（精简聚焦版）。
 * 结构：清爽首屏与极光候选条演示 -> 三项核心体验亮点 -> 核心 Pareto 实测图 -> 极简快速下载。
 * 许可证：GPL-3.0-or-later
 */

import {
  ArrowRight,
  Download,
  Lock,
  Package,
  ShieldCheck,
  Terminal,
} from "lucide-vue-next";
import { ref } from "vue";
import { formatMiB, getPreferredModel, releases } from "../../../data/releases";
import ImeDemoWidget from "./ImeDemoWidget.vue";

const preferredModel = getPreferredModel();
const winAsset = releases.app.windows;
const quickOs = ref<"windows" | "linux">("windows");
</script>

<template>
  <div class="otoha-home">
    <!-- 首屏：直白定位、核心动作与真实极光候选条演示 -->
    <section class="home-section home-hero">
      <div class="home-wrap hero-grid">
        <div class="hero-copy">
          <div class="hero-brand-row">
            <img
              src="/assets/otoha-logo.svg"
              alt="Otoha 音羽输入法标识"
              class="hero-logo"
              width="42"
              height="42"
            />
            <span class="hero-version-tag otoha-num">
              v{{ releases.app.version }} · Windows &amp; Linux
            </span>
          </div>

          <h1 class="hero-title">
            在本地流畅运行的<br />中文神经整句输入法
          </h1>

          <p class="hero-lead">
            在普通电脑单核 CPU 上本地运行中文神经整句模型，不依赖独立显卡和云端服务，打字内容留在你的设备内。
          </p>

          <div class="hero-actions">
            <a href="/download" class="hero-btn is-primary">
              <Download :size="16" :stroke-width="2" />
              <span>下载 v{{ releases.app.version }}</span>
            </a>
            <a href="/guide/getting-started" class="hero-btn is-secondary">
              <span>快速上手</span>
              <ArrowRight :size="15" :stroke-width="2" />
            </a>
          </div>

          <dl class="hero-facts">
            <div class="hero-fact-item">
              <dt>单核响应延迟</dt>
              <dd class="otoha-num">{{ preferredModel.metrics.p50_ms.toFixed(2) }} ms</dd>
            </div>
            <div class="hero-fact-item">
              <dt>高难同音句 P@1</dt>
              <dd class="otoha-num">{{ preferredModel.metrics.ob_challenge_p1.toFixed(1) }}%</dd>
            </div>
            <div class="hero-fact-item">
              <dt>外传键入明文</dt>
              <dd class="otoha-num">0 字节</dd>
            </div>
          </dl>
        </div>

        <div class="hero-visual">
          <ImeDemoWidget />
        </div>
      </div>
    </section>

    <!-- 三项直白核心优势（零重复技术堆砌） -->
    <section class="home-section">
      <div class="home-wrap">
        <div class="pillars-grid">
          <div class="pillar-item">
            <div class="pillar-icon">
              <Lock :size="18" :stroke-width="1.9" />
            </div>
            <h3>推理引擎不联网</h3>
            <p>
              打字守护进程、输入法前端与图形面板均不含直接网络库，也不上传拼音或汉字；更新检测与公告只在独立控制面 <code>otohactl</code> 经你同意后运行。
            </p>
            <a href="/security/privacy-architecture" class="inline-link">
              查看隐私隔离方式
              <ArrowRight :size="14" :stroke-width="2" />
            </a>
          </div>

          <div class="pillar-item">
            <div class="pillar-icon">
              <Package :size="18" :stroke-width="1.9" />
            </div>
            <h3>单文件模型，随时切换</h3>
            <p>
              神经权重和经典词库打包为单个 <code>.omp</code> 文件，可以在旗舰版与 30 MiB 轻量版间直接切换或回滚。
            </p>
            <a href="/models/catalog" class="inline-link">
              选择适合的模型
              <ArrowRight :size="14" :stroke-width="2" />
            </a>
          </div>

          <div class="pillar-item">
            <div class="pillar-icon">
              <ShieldCheck :size="18" :stroke-width="1.9" />
            </div>
            <h3>与现有输入法独立共存</h3>
            <p>
              Linux 为原生 Fcitx5 插件，Windows 与官方小狼毫互不覆盖；程序代码 GPL-3.0，神经模型权重 Apache-2.0。
            </p>
            <a href="/guide/install-windows" class="inline-link">
              查看安装与卸载
              <ArrowRight :size="14" :stroke-width="2" />
            </a>
          </div>
        </div>
      </div>
    </section>

    <!-- 核心 Pareto 实测图（精简清晰，完整四基准与详细口径留在评测内页） -->
    <section class="home-section">
      <div class="home-wrap">
        <div class="section-head-split">
          <div>
            <h2 class="section-title">单核速度与整句准确率实测</h2>
            <p class="section-lead">
              单核单线程、关闭云端与个人词频的同口径冷启动对比（OtohaBench v1 高难同音对抗集）。
            </p>
          </div>
          <a href="/models/benchmarks" class="hero-btn is-secondary">
            <span>查看完整四基准与口径</span>
            <ArrowRight :size="15" :stroke-width="2" />
          </a>
        </div>

        <div class="pareto-frame">
          <img
            src="/assets/e01_ecosystem_ob_chal_p1_zh.png"
            alt="OtohaBench v1 Challenge 高难对抗句准确率与单核延迟 Pareto 对比图"
          />
        </div>
      </div>
    </section>

    <!-- 极简底部获取带 -->
    <section class="home-section home-install">
      <div class="home-wrap">
        <div class="install-box">
          <div class="install-head">
            <div>
              <h2 class="section-title">立即开始使用 Otoha</h2>
              <p class="section-lead">
                安装后在 Otoha Studio 内一键获取模型即可打字。
              </p>
            </div>

            <div class="install-os-switch" role="tablist" aria-label="选择操作系统">
              <button
                type="button"
                role="tab"
                :aria-selected="quickOs === 'windows'"
                class="os-btn"
                :class="{ 'is-active': quickOs === 'windows' }"
                @click="quickOs = 'windows'"
              >
                Windows 10 / 11
              </button>
              <button
                type="button"
                role="tab"
                :aria-selected="quickOs === 'linux'"
                class="os-btn"
                :class="{ 'is-active': quickOs === 'linux' }"
                @click="quickOs = 'linux'"
              >
                Linux
              </button>
            </div>
          </div>

          <div v-if="quickOs === 'windows' && winAsset" class="install-actions">
            <a
              :href="winAsset.mirrors[0]?.url"
              class="hero-btn is-primary"
              rel="noopener noreferrer"
            >
              <Download :size="16" :stroke-width="2" />
              <span>下载 Windows 安装包（{{ formatMiB(winAsset.size_bytes) }}）</span>
            </a>
            <a href="/download" class="hero-btn is-secondary">
              <span>备用镜像与签名校验</span>
            </a>
          </div>

          <div v-else class="install-body">
            <div class="install-actions">
              <a href="/guide/install-linux" class="hero-btn is-primary">
                <Terminal :size="16" :stroke-width="2" />
                <span>获取 Arch / Ubuntu / Debian / Fedora 软件源</span>
              </a>
              <a href="/spec/building-from-source" class="hero-btn is-secondary">
                <span>其他发行版源码构建</span>
              </a>
            </div>
            <p class="install-meta">
              官方 OpenPGP 签名软件源（<code>pacman</code> / <code>apt</code> / <code>dnf</code>），预编译免构建，附 Fcitx5 原生插件与深浅主题。
            </p>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>

<style scoped>
.otoha-home {
  width: 100%;
  color: var(--vp-c-text-1);
}

.home-wrap {
  max-width: 1200px;
  margin: 0 auto;
  padding: 0 24px;
}

.home-section {
  padding: 64px 0;
  border-top: 1px solid var(--vp-c-divider);
}

.home-hero {
  border-top: none;
  padding: 48px 0 60px;
}

@media (min-width: 961px) {
  .home-hero {
    min-height: calc(100vh - var(--vp-nav-height, 64px));
    display: flex;
    align-items: center;
    padding: 36px 0 52px;
  }
}

.hero-grid {
  display: grid;
  grid-template-columns: minmax(0, 0.88fr) minmax(0, 1.12fr);
  gap: 44px;
  align-items: center;
}

@media (max-width: 960px) {
  .hero-grid {
    grid-template-columns: 1fr;
    gap: 32px;
  }
  .home-section {
    padding: 48px 0;
  }
  .home-hero {
    padding: 32px 0 44px;
  }
}

.hero-brand-row {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 20px;
}

.hero-logo {
  border-radius: 10px;
  display: block;
}

.hero-version-tag {
  font-size: 12.5px;
  font-weight: 600;
  padding: 4px 10px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-2);
}

.hero-title {
  margin: 0 0 16px;
  font-size: clamp(2rem, 3.6vw, 2.8rem);
  font-weight: 750;
  line-height: 1.18;
  letter-spacing: -0.03em;
  color: var(--vp-c-text-1);
}

.hero-lead {
  margin: 0 0 26px;
  font-size: 16px;
  line-height: 1.7;
  color: var(--vp-c-text-2);
  max-width: 46ch;
}

.hero-actions {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 32px;
}

.hero-btn {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 10px 18px;
  border-radius: 7px;
  font-size: 14.5px;
  font-weight: 600;
  text-decoration: none;
  border: 1px solid transparent;
  transition:
    background-color 180ms var(--otoha-ease),
    border-color 180ms var(--otoha-ease),
    transform 180ms var(--otoha-ease);
}

.hero-btn:hover {
  transform: translateY(-1px);
}

.hero-btn.is-primary {
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent);
}

.hero-btn.is-primary:hover {
  background-color: var(--otoha-accent-hover);
}

.hero-btn.is-secondary {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--vp-c-text-1);
}

.hero-btn.is-secondary:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent);
}

.hero-facts {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 16px;
  margin: 0;
  padding-top: 22px;
  border-top: 1px solid var(--vp-c-divider);
}

@media (max-width: 520px) {
  .hero-facts {
    grid-template-columns: 1fr;
    gap: 12px;
  }
}

.hero-fact-item dt {
  font-size: 12.5px;
  color: var(--vp-c-text-3);
  margin-bottom: 4px;
}

.hero-fact-item dd {
  margin: 0;
  font-size: 20px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

/* 三列精简亮点（零多余边框嵌套） */
.pillars-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 36px;
}

@media (max-width: 860px) {
  .pillars-grid {
    grid-template-columns: 1fr;
    gap: 28px;
  }
}

.pillar-item {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.pillar-icon {
  width: 36px;
  height: 36px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--otoha-accent);
  display: inline-flex;
  align-items: center;
  justify-content: center;
}

.pillar-item h3 {
  margin: 4px 0 0;
  font-size: 16.5px;
  font-weight: 650;
  color: var(--vp-c-text-1);
}

.pillar-item p {
  margin: 0;
  font-size: 14px;
  line-height: 1.7;
  color: var(--vp-c-text-2);
}

.pillar-item code {
  font-family: var(--vp-font-family-mono);
  font-size: 0.88em;
  padding: 1px 5px;
  border-radius: 4px;
  background-color: var(--vp-code-bg);
  color: var(--vp-code-color);
}

.inline-link {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--otoha-accent);
  text-decoration: none;
  margin-top: 2px;
}

.inline-link:hover {
  color: var(--otoha-accent-hover);
  text-decoration: underline;
  text-underline-offset: 4px;
}

.section-title {
  margin: 0 0 8px;
  font-size: clamp(1.4rem, 2.3vw, 1.8rem);
  font-weight: 700;
  letter-spacing: -0.025em;
  line-height: 1.25;
  color: var(--vp-c-text-1);
}

.section-lead {
  margin: 0;
  font-size: 15px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
  max-width: 58ch;
}

.section-head-split {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 20px;
  margin-bottom: 24px;
  flex-wrap: wrap;
}

.pareto-frame {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: #ffffff;
  padding: 12px;
  overflow: hidden;
}

.pareto-frame img {
  display: block;
  width: 100%;
  height: auto;
  border-radius: 4px;
}

.home-install {
  padding-bottom: 80px;
}

.install-box {
  border: 1px solid var(--otoha-border-strong);
  border-radius: 12px;
  background-color: var(--otoha-surface);
  padding: 28px;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.install-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 18px;
  flex-wrap: wrap;
}

.install-os-switch {
  display: inline-flex;
  padding: 3px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  gap: 4px;
}

.os-btn {
  padding: 6px 14px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
}

.os-btn.is-active {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--otoha-accent);
  font-weight: 600;
}

.install-actions {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}

.install-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.install-cmd-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 16px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.install-cmd-code {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  font-size: 14.5px;
  color: var(--vp-c-text-1);
}

.install-cmd-icon {
  color: var(--otoha-accent);
}

.install-copy-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 6px 11px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-2);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.install-copy-btn:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent);
}

.install-meta {
  margin: 0;
  font-size: 13px;
  color: var(--vp-c-text-3);
}

.install-meta a {
  color: var(--otoha-accent);
  text-decoration: underline;
  text-underline-offset: 3px;
}
</style>
