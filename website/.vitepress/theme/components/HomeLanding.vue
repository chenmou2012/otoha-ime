<script setup lang="ts">
/**
 * Otoha V2 官方网站首页（五段克制工程排版，去卡片堆砌与模板装饰）：
 * 1. 首屏：平实定位 + 可直接复制的 Linux 安装命令条 + 极光交互候选窗
 * 2. 核心设计：左栏极简原理示意 + 右栏 4 行细分隔线工程规格
 * 3. 实测数据：整幅对比底色带上的交互 Pareto 图 + Flash / Pro 两行参数对照
 * 4. Otoha Studio：清爽顶栏切换 + 大尺寸真实界面截图
 * 5. 平台分级与维护者招募：三行清晰平台台账，自然收尾
 *
 * 许可证：GPL-3.0-or-later
 */

import { ArrowRight, Check, Copy } from "lucide-vue-next";
import { ref } from "vue";
import { benchmarks } from "../../../data/benchmarks";
import { releases } from "../../../data/releases";
import ArchitectureDiagram from "./ArchitectureDiagram.vue";
import ImeDemoWidget from "./ImeDemoWidget.vue";
import ParetoChart from "./ParetoChart.vue";
import PlatformSupportGrid from "./PlatformSupportGrid.vue";
import StudioShowcase from "./StudioShowcase.vue";

const installCmd = `curl -fsSL ${releases.r2_mirror_base}/install.sh | sh`;
const copied = ref<boolean>(false);

async function copyInstallCmd() {
  try {
    await navigator.clipboard.writeText(installCmd);
    copied.value = true;
    window.setTimeout(() => {
      copied.value = false;
    }, 1800);
  } catch {
    // 浏览器剪贴板受限时静默忽略
  }
}

const SPEC_ROWS = [
  {
    title: "本地上下文消歧",
    body: "Linux Fcitx5 读取光标前文送入本地上下文编码器，同一串拼音会随语境自动切出更准确的整句，无需云端联想。",
    linkLabel: "了解输入体验",
    href: "/guide/studio-and-models",
  },
  {
    title: "纯 Rust 原生 SIMD 引擎",
    body: "手写 AVX-512 / AVX2 / NEON 推理内核，脱离 ONNX Runtime。W4 紧凑模型包仅 29.7 MiB，R5 3500X 常驻内存约 81 MiB。",
    linkLabel: "阅读 OMP v2.0 规范",
    href: "/spec/omp-v2",
  },
  {
    title: "物理断网边界",
    body: "推理守护进程、共享会话内核与 Studio 面板均通过 CI 依赖审计保证零网络库；更新仅由独立的 otohactl 在你授权后执行。",
    linkLabel: "查看隔离机制",
    href: "/security/privacy-architecture",
  },
  {
    title: "三包分离与离线工具箱",
    body: "神经模型（OMP v2）、扩展词库（OLP v1）与可编程规则（ORP v1）分开挂载；开箱即支持本地公式计算、日期与人民币大写。",
    linkLabel: "查看架构文档",
    href: "/spec/architecture",
  },
];
</script>

<template>
  <div class="otoha-home">
    <!-- 1. 首屏：直接说产品是什么、给安装命令、右边放真家伙 -->
    <section class="home-hero">
      <div class="home-wrap hero-grid">
        <div class="hero-copy">
          <div class="hero-id-row">
            <img
              src="/assets/otoha-logo.svg"
              alt="Otoha 音羽输入法标识"
              class="hero-logo"
              width="30"
              height="30"
            />
            <span class="hero-id-text">Otoha 音羽 · Linux 主力</span>
          </div>

          <h1 class="hero-title">本地上下文中文输入法</h1>

          <p class="hero-lead">
            在本地 CPU 上用纯 Rust 原生 SIMD 运行中文整句模型，在纯 AVX2 老处理器上仍达 2.09 ms 尾键响应，推理进程物理断网。面向 Linux（Fcitx5）优先打磨，Windows 次级支持，macOS 招募维护者。
          </p>

          <!-- 开发者直觉主动作：一行可直接复制的 Linux 安装命令 -->
          <div class="hero-cmd-block">
            <div class="hero-cmd-bar">
              <code class="hero-cmd-code otoha-num">
                <span class="hero-cmd-prompt" aria-hidden="true">$</span>
                <span>{{ installCmd }}</span>
              </code>
              <button
                type="button"
                class="hero-copy-btn"
                :aria-label="copied ? '已复制安装命令' : '复制 Linux 安装命令'"
                @click="copyInstallCmd"
              >
                <Check v-if="copied" :size="14" :stroke-width="2.2" />
                <Copy v-else :size="14" :stroke-width="2" />
                <span>{{ copied ? "已复制" : "复制" }}</span>
              </button>
            </div>
            <p class="hero-cmd-hint">
              适用于主流 x86_64 发行版；不可变系统可追加 <code>--no-sudo</code>，纯离线可追加 <code>--offline</code>。
            </p>
          </div>

          <div class="hero-links">
            <a href="/download" class="hero-link is-strong">
              <span>下载中心与离线校验</span>
              <ArrowRight :size="14" :stroke-width="2" />
            </a>
            <a href="/guide/platform-support" class="hero-link">
              <span>平台支持分级与招募维护者</span>
              <ArrowRight :size="14" :stroke-width="2" />
            </a>
          </div>
        </div>

        <div class="hero-visual">
          <ImeDemoWidget />
        </div>
      </div>
    </section>

    <!-- 2. 核心设计：无 2×2 卡片，左原理示意 + 右四行细线规格 -->
    <section class="home-section has-rule">
      <div class="home-wrap design-grid">
        <div class="design-left">
          <h2 class="section-title">从切分到推理，全部留在本地</h2>
          <p class="section-lead">
            前端只负责按键与绘制，会话状态机与神经推理完全运行在本机零网络域内，更新和验签隔离在独立命令行工具里。
          </p>
          <div class="design-schematic">
            <ArchitectureDiagram />
          </div>
        </div>

        <div class="spec-list">
          <article v-for="item in SPEC_ROWS" :key="item.title" class="spec-row">
            <h3 class="spec-title">{{ item.title }}</h3>
            <p class="spec-body">{{ item.body }}</p>
            <a :href="item.href" class="spec-link">
              <span>{{ item.linkLabel }}</span>
              <ArrowRight :size="13" :stroke-width="2" />
            </a>
          </article>
        </div>
      </div>
    </section>

    <!-- 3. 实测数据：整幅对比底色带 + 原生 SVG Pareto 图 + 两行档位对照 -->
    <section class="home-section is-band">
      <div class="home-wrap">
        <div class="section-head-split">
          <div>
            <h2 class="section-title">单核速度、内存与整句准确率实测</h2>
            <p class="section-lead">
              OtohaBench v1.5.1（2,938 句 · AMD Ryzen 5 3500X 纯 AVX2）离线冷启动同口径对比，关闭云端联想、个人词频学习与模糊音。
            </p>
          </div>
          <a href="/models/benchmarks" class="section-action-link">
            <span>查看完整数据表与口径</span>
            <ArrowRight :size="14" :stroke-width="2" />
          </a>
        </div>

        <ParetoChart />

        <!-- 紧凑两行档位参数表，替代臃肿的大卡片 -->
        <div class="tiers-table-wrap">
          <div
            v-for="tier in benchmarks.v2_tiers"
            :key="tier.id"
            class="tier-spec-row"
          >
            <div class="tier-spec-name">
              <strong>{{ tier.name }}</strong>
              <span class="tier-spec-meta otoha-num">
                {{ tier.params }} · {{ tier.quant_note }}
              </span>
            </div>
            <div class="tier-spec-nums otoha-num">
              <div>
                <span class="tier-spec-k">综合 P@1</span>
                <span class="tier-spec-v">{{ tier.accuracy_display }}</span>
              </div>
              <div>
                <span class="tier-spec-k">尾键 P50</span>
                <span class="tier-spec-v">{{ tier.latency_display }}</span>
              </div>
              <div>
                <span class="tier-spec-k">常驻内存</span>
                <span class="tier-spec-v">{{ tier.memory_display }}</span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 4. Otoha Studio：清爽大尺寸真实软件画面 -->
    <section class="home-section">
      <div class="home-wrap">
        <div class="section-head">
          <h2 class="section-title">Otoha Studio</h2>
          <p class="section-lead">
            按需启动的本地设置界面，关闭窗口即释放内存；用来热切换模型、配置双拼方案与管理 OLP / ORP 扩展包。
          </p>
        </div>

        <StudioShowcase />
      </div>
    </section>

    <!-- 5. 平台支持分级与维护者招募（自然收口） -->
    <section class="home-section is-band home-close">
      <div class="home-wrap">
        <div class="section-head-split">
          <div>
            <h2 class="section-title">平台支持分级与维护者招募</h2>
            <p class="section-lead">
              Linux 作为主力平台持续优先投入，Windows 与 macOS 如实标明现状，欢迎对应平台开发者认领维护。
            </p>
          </div>
          <a href="/guide/platform-support" class="section-action-link">
            <span>查看完整上手清单</span>
            <ArrowRight :size="14" :stroke-width="2" />
          </a>
        </div>

        <PlatformSupportGrid compact />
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
  padding: 76px 0;
}

.home-section.has-rule {
  border-top: 1px solid var(--vp-c-divider);
}

.home-section.is-band {
  background-color: var(--otoha-band);
  border-top: 1px solid var(--vp-c-divider);
  border-bottom: 1px solid var(--vp-c-divider);
}

.home-section.home-close {
  border-bottom: none;
  padding-bottom: 88px;
}

/* 1. 首屏 */
.home-hero {
  padding: 48px 0 64px;
}

@media (min-width: 961px) {
  .home-hero {
    min-height: calc(100vh - var(--vp-nav-height, 64px));
    display: flex;
    align-items: center;
    padding: 36px 0 56px;
  }
}

.hero-grid {
  display: grid;
  grid-template-columns: minmax(0, 0.92fr) minmax(0, 1.08fr);
  gap: 48px;
  align-items: center;
}

@media (max-width: 960px) {
  .hero-grid {
    grid-template-columns: minmax(0, 1fr);
    gap: 32px;
  }

  .home-section {
    padding: 56px 0;
  }

  .home-hero {
    padding: 32px 0 44px;
  }
}

.hero-copy,
.hero-visual {
  min-width: 0;
  max-width: 100%;
}

.hero-id-row {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 18px;
}

.hero-logo {
  border-radius: 7px;
  display: block;
}

.hero-id-text {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.hero-title {
  margin: 0 0 16px;
  font-size: clamp(2.1rem, 3.8vw, 3rem);
  font-weight: 700;
  line-height: 1.15;
  letter-spacing: -0.032em;
  color: var(--vp-c-text-1);
}

.hero-lead {
  margin: 0 0 26px;
  font-size: 16px;
  line-height: 1.72;
  color: var(--vp-c-text-2);
  max-width: 48ch;
}

.hero-cmd-block {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 22px;
  min-width: 0;
  max-width: 100%;
}

.hero-cmd-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 10px 10px 14px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  min-width: 0;
  max-width: 100%;
}

.hero-cmd-code {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1 1 auto;
  font-size: 13px;
  line-height: 1.5;
  color: var(--vp-c-text-1);
  overflow-x: auto;
  white-space: nowrap;
  min-width: 0;
}

.hero-cmd-prompt {
  color: var(--otoha-accent);
  user-select: none;
  font-weight: 700;
}

.hero-copy-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 6px 11px;
  border-radius: 6px;
  border: none;
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
  flex-shrink: 0;
  transition:
    background-color 150ms var(--otoha-ease),
    transform 150ms var(--otoha-ease);
}

.hero-copy-btn:hover {
  background-color: var(--otoha-accent-hover);
  transform: translateY(-1px);
}

.hero-copy-btn:active {
  transform: translateY(0);
}

.hero-cmd-hint {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--vp-c-text-3);
}

.hero-cmd-hint code {
  font-family: var(--vp-font-family-mono);
  font-size: 0.92em;
  color: var(--vp-c-text-2);
}

.hero-links {
  display: flex;
  align-items: center;
  gap: 20px;
  flex-wrap: wrap;
}

.hero-link {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 14px;
  font-weight: 500;
  color: var(--vp-c-text-2);
  text-decoration: none;
  transition: color 150ms var(--otoha-ease);
}

.hero-link.is-strong {
  color: var(--otoha-accent);
  font-weight: 600;
}

.hero-link:hover {
  color: var(--otoha-accent);
  text-decoration: underline;
  text-underline-offset: 4px;
}

/* 通用标题 */
.section-head {
  margin-bottom: 28px;
}

.section-head-split {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 20px;
  margin-bottom: 28px;
  flex-wrap: wrap;
}

.section-title {
  margin: 0 0 10px;
  font-size: clamp(1.5rem, 2.5vw, 2rem);
  font-weight: 680;
  letter-spacing: -0.028em;
  line-height: 1.22;
  color: var(--vp-c-text-1);
}

.section-lead {
  margin: 0;
  font-size: 15px;
  line-height: 1.68;
  color: var(--vp-c-text-2);
  max-width: 60ch;
}

.section-action-link {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 14px;
  font-weight: 600;
  color: var(--otoha-accent);
  text-decoration: none;
  white-space: nowrap;
}

.section-action-link:hover {
  color: var(--otoha-accent-hover);
  text-decoration: underline;
  text-underline-offset: 4px;
}

/* 2. 核心设计双栏 */
.design-grid {
  display: grid;
  grid-template-columns: minmax(0, 1.05fr) minmax(0, 0.95fr);
  gap: 52px;
  align-items: start;
}

@media (max-width: 960px) {
  .design-grid {
    grid-template-columns: minmax(0, 1fr);
    gap: 36px;
  }
}

.design-left,
.spec-list {
  min-width: 0;
}

.design-left {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.design-schematic {
  margin-top: 12px;
}

.spec-list {
  border-top: 1px solid var(--otoha-border-strong);
}

.spec-row {
  padding: 20px 0;
  border-bottom: 1px solid var(--vp-c-divider);
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.spec-title {
  margin: 0;
  font-size: 16px;
  font-weight: 650;
  letter-spacing: -0.015em;
  color: var(--vp-c-text-1);
}

.spec-body {
  margin: 0;
  font-size: 14px;
  line-height: 1.68;
  color: var(--vp-c-text-2);
}

.spec-link {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  margin-top: 2px;
  font-size: 13px;
  font-weight: 600;
  color: var(--otoha-accent);
  text-decoration: none;
  align-self: flex-start;
}

.spec-link:hover {
  text-decoration: underline;
  text-underline-offset: 4px;
}

/* 3. Flash vs Pro 两行紧凑规格表 */
.tiers-table-wrap {
  margin-top: 24px;
  border-top: 1px solid var(--otoha-border-strong);
  border-bottom: 1px solid var(--otoha-border-strong);
}

.tier-spec-row {
  display: grid;
  grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr);
  gap: 20px;
  align-items: center;
  padding: 16px 0;
  border-top: 1px solid var(--vp-c-divider);
}

.tier-spec-row:first-child {
  border-top: none;
}

@media (max-width: 820px) {
  .tier-spec-row {
    grid-template-columns: 1fr;
    gap: 12px;
  }
}

.tier-spec-name {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.tier-spec-name strong {
  font-size: 15.5px;
  font-weight: 650;
  color: var(--vp-c-text-1);
}

.tier-spec-meta {
  font-size: 12.5px;
  color: var(--vp-c-text-3);
}

.tier-spec-nums {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 14px;
}

@media (max-width: 520px) {
  .tier-spec-nums {
    grid-template-columns: 1fr;
    gap: 8px;
  }
}

.tier-spec-k {
  display: block;
  font-size: 11.5px;
  color: var(--vp-c-text-3);
}

.tier-spec-v {
  font-size: 14.5px;
  font-weight: 650;
  color: var(--vp-c-text-1);
}
</style>
