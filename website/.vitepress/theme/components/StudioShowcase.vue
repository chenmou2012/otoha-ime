<script setup lang="ts">
/**
 * Otoha Studio 桌面界面展示：
 * 去掉仿 macOS 圆点标题栏与多余标签堆砌，仅以清爽文字 tab + 真实大尺寸界面截图直接呈现。
 * 许可证：GPL-3.0-or-later
 */

import { ArrowRight } from "lucide-vue-next";
import { computed, ref } from "vue";

interface StudioView {
  id: string;
  label: string;
  image: string;
  alt: string;
  summary: string;
}

const VIEWS: StudioView[] = [
  {
    id: "models",
    label: "模型与扩展包",
    image: "/assets/screenshots/studio-models.png",
    alt: "Otoha Studio 模型管理页面：在线拉取或离线导入 .omp 模型并热切换",
    summary:
      "在 Flash 与 Pro 间热切换或回滚，也支持拖入本地 .omp 模型、OLP 词库与 ORP 规则包，无需重启输入法。",
  },
  {
    id: "schemes",
    label: "全拼与双拼",
    image: "/assets/screenshots/studio-schemes.png",
    alt: "Otoha Studio 输入方案页面：内置 7 套双拼键位图与 11 组模糊音开关",
    summary:
      "内置全拼、小鹤、自然码、微软、搜狗、紫光、智能 ABC 与拼音加加，带键位图编辑与 11 组软模糊音。",
  },
  {
    id: "preferences",
    label: "手感与隐私",
    image: "/assets/screenshots/studio-preferences.png",
    alt: "Otoha Studio 手感与隐私设置页面",
    summary:
      "调节候选数、横竖排、标点顶屏、Tab 轮换键与无痕隐私模式（ZDR）；Studio 默认关闭窗口即退出释放内存。",
  },
  {
    id: "dashboard",
    label: "运行总览",
    image: "/assets/screenshots/studio-dashboard.png",
    alt: "Otoha Studio 运行总览页面：守护进程状态与脱敏统计",
    summary:
      "查看守护进程健康度、当前加载模型与本地脱敏统计，只记录句长桶与耗时，不保存拼音与汉字明文。",
  },
  {
    id: "updates",
    label: "更新与验签",
    image: "/assets/screenshots/studio-updates.png",
    alt: "Otoha Studio 更新与公告页面",
    summary:
      "更新检查默认关闭，经同意后由独立 otohactl 拉取 Ed25519 + OpenPGP 双签目录，异常自动回滚。",
  },
];

const activeId = ref<string>(VIEWS[0].id);

const activeView = computed<StudioView>(
  () => VIEWS.find((v) => v.id === activeId.value) ?? VIEWS[0],
);
</script>

<template>
  <div class="studio-root">
    <div class="studio-bar">
      <div class="studio-tabs" role="tablist" aria-label="Otoha Studio 界面切换">
        <button
          v-for="view in VIEWS"
          :key="view.id"
          type="button"
          role="tab"
          :aria-selected="activeId === view.id"
          class="studio-tab"
          :class="{ 'is-active': activeId === view.id }"
          @click="activeId = view.id"
        >
          {{ view.label }}
        </button>
      </div>

      <a href="/guide/studio-and-models" class="studio-more">
        <span>Studio 使用指南</span>
        <ArrowRight :size="14" :stroke-width="2" />
      </a>
    </div>

    <div class="studio-stage">
      <img
        :src="activeView.image"
        :alt="activeView.alt"
        class="studio-img"
      />
    </div>

    <p class="studio-summary">{{ activeView.summary }}</p>
  </div>
</template>

<style scoped>
.studio-root {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.studio-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  border-bottom: 1px solid var(--vp-c-divider);
  flex-wrap: wrap;
}

.studio-tabs {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-wrap: wrap;
}

.studio-tab {
  position: relative;
  padding: 10px 12px;
  border: none;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 13.5px;
  font-weight: 500;
  cursor: pointer;
  transition: color 150ms var(--otoha-ease);
}

.studio-tab:hover {
  color: var(--vp-c-text-1);
}

.studio-tab.is-active {
  color: var(--otoha-accent);
  font-weight: 600;
}

.studio-tab.is-active::after {
  content: "";
  position: absolute;
  left: 12px;
  right: 12px;
  bottom: -1px;
  height: 2px;
  background-color: var(--otoha-accent);
}

.studio-more {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-2);
  text-decoration: none;
  padding-bottom: 4px;
  transition: color 150ms var(--otoha-ease);
}

.studio-more:hover {
  color: var(--otoha-accent);
}

.studio-stage {
  border-radius: 10px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  box-shadow: var(--otoha-shadow-panel);
  overflow: hidden;
}

.studio-img {
  display: block;
  width: 100%;
  height: auto;
}

.studio-summary {
  margin: 0 !important;
  font-size: 14px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
  max-width: 68ch;
}
</style>
