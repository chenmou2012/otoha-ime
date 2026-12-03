<script setup lang="ts">
/**
 * 官方 .omp 模型卡组件：首屏以「旗舰首选 vs 轻量低内存」二选一直觉推荐，
 * 历史对照模型、完整四基准指标、SHA-256 与 CLI 导入命令折叠收纳。
 * 许可证：GPL-3.0-or-later
 */

import { Check, ChevronRight, Copy, Download, Terminal } from "lucide-vue-next";
import { computed, ref } from "vue";
import { formatMiB, releases, type ModelRelease } from "../../../data/releases";

const copiedId = ref<string>("");

const featuredModels = computed<ModelRelease[]>(() => {
  const flagship = releases.models.find((m) => m.preferred);
  const lite = releases.models.find((m) => m.track === "lite");
  return [flagship, lite].filter((m): m is ModelRelease => Boolean(m));
});

function plainDesc(m: ModelRelease): string {
  if (m.preferred) {
    return "绝大多数桌面与笔记本电脑的默认首选，长句与同音难句准确率最高。";
  }
  if (m.track === "lite") {
    return "体积减半、内存占用更低，适合轻薄本或配置偏老的设备。";
  }
  return m.summary;
}

async function copyValue(key: string, text: string) {
  try {
    await navigator.clipboard.writeText(text);
    copiedId.value = key;
    window.setTimeout(() => {
      if (copiedId.value === key) copiedId.value = "";
    }, 1800);
  } catch {
    // 剪贴板不可用时静默忽略
  }
}

function importCmd(m: ModelRelease): string {
  return `otoha-runtime import ${m.filename} && otoha-runtime switch-model ${m.model_id}`;
}
</script>

<template>
  <div class="mc-root">
    <!-- 首屏二选一推荐卡片 -->
    <div class="mc-duo-grid">
      <article
        v-for="model in featuredModels"
        :key="model.model_id"
        class="mc-card"
        :class="{ 'is-preferred': model.preferred }"
      >
        <div class="mc-card-top">
          <span class="mc-pill" :class="model.preferred ? 'is-signal' : 'is-neutral'">
            {{ model.preferred ? "默认首选 · 旗舰版" : "低内存推荐 · 轻量版" }}
          </span>
          <span class="mc-size otoha-num">{{ formatMiB(model.size_bytes) }}</span>
        </div>

        <h3 class="mc-card-title">{{ model.display_name }}</h3>
        <p class="mc-card-desc">{{ plainDesc(model) }}</p>

        <div class="mc-key-stats">
          <div>
            <span class="mc-stat-label">高难同音句 P@1</span>
            <strong class="mc-stat-val otoha-num">{{ model.metrics.ob_challenge_p1.toFixed(1) }}%</strong>
          </div>
          <div>
            <span class="mc-stat-label">单核响应 P50</span>
            <strong class="mc-stat-val otoha-num">{{ model.metrics.p50_ms.toFixed(2) }} ms</strong>
          </div>
        </div>

        <a
          v-if="model.mirrors[0]"
          :href="model.mirrors[0].url"
          class="mc-btn"
          :class="model.preferred ? 'is-primary' : 'is-secondary'"
          rel="noopener noreferrer"
        >
          <Download :size="15" :stroke-width="2" />
          <span>下载 {{ model.filename }}</span>
        </a>
      </article>
    </div>

    <!-- 渐进披露：全部版本（含退火对照版）、完整四基准、SHA-256 与 CLI 导入命令 -->
    <details class="mc-details">
      <summary class="mc-details-summary">
        <ChevronRight :size="16" class="mc-chevron" />
        <span>查看全部 {{ releases.models.length }} 个版本、完整指标与 SHA-256 校验信息</span>
      </summary>

      <div class="mc-details-body">
        <div
          v-for="model in releases.models"
          :key="model.model_id"
          class="mc-detail-row"
        >
          <div class="mc-detail-head">
            <div>
              <strong>{{ model.display_name }}</strong>
              <span class="mc-detail-id otoha-num">{{ model.model_id }} · {{ formatMiB(model.size_bytes) }}</span>
            </div>
            <div class="mc-detail-actions">
              <a
                v-if="model.mirrors[0]"
                :href="model.mirrors[0].url"
                class="mc-mini-link"
                rel="noopener noreferrer"
              >
                下载 .omp
              </a>
              <button
                type="button"
                class="mc-copy-btn"
                @click="copyValue(`${model.model_id}-sha`, model.sha256)"
              >
                <Check v-if="copiedId === `${model.model_id}-sha`" :size="13" />
                <Copy v-else :size="13" />
                <span>{{ copiedId === `${model.model_id}-sha` ? "已复制" : "SHA-256" }}</span>
              </button>
              <button
                type="button"
                class="mc-copy-btn"
                @click="copyValue(`${model.model_id}-cli`, importCmd(model))"
              >
                <Check v-if="copiedId === `${model.model_id}-cli`" :size="13" />
                <Terminal v-else :size="13" />
                <span>{{ copiedId === `${model.model_id}-cli` ? "已复制" : "CLI 导入" }}</span>
              </button>
            </div>
          </div>

          <div class="mc-detail-metrics otoha-num">
            <span>Challenge {{ model.metrics.ob_challenge_p1.toFixed(2) }}%</span>
            <span>Natural {{ model.metrics.ob_natural_p1.toFixed(2) }}%</span>
            <span>PD {{ model.metrics.pd_p1.toFixed(2) }}%</span>
            <span>TP {{ model.metrics.tp_p1.toFixed(2) }}%</span>
            <span>P50 {{ model.metrics.p50_ms.toFixed(2) }} ms</span>
            <span>运行时 >= {{ model.min_runtime_version }}</span>
          </div>

          <div class="mc-detail-sha otoha-num">
            SHA-256：{{ model.sha256 }} · 许可：{{ model.license }}
          </div>
        </div>
      </div>
    </details>
  </div>
</template>

<style scoped>
.mc-root {
  display: flex;
  flex-direction: column;
  gap: 18px;
  margin: 20px 0;
}

.mc-duo-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}

@media (max-width: 720px) {
  .mc-duo-grid {
    grid-template-columns: 1fr;
  }
}

.mc-card {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.mc-card.is-preferred {
  border-color: var(--otoha-accent);
}

.mc-card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.mc-pill {
  padding: 3px 9px;
  border-radius: 5px;
  font-size: 12px;
  font-weight: 600;
}

.mc-pill.is-signal {
  color: var(--otoha-signal);
  background-color: var(--otoha-signal-soft);
}

.mc-pill.is-neutral {
  color: var(--vp-c-text-2);
  background-color: var(--otoha-surface-subtle);
  border: 1px solid var(--otoha-border);
}

.mc-size {
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.mc-card-title {
  margin: 0 !important;
  font-size: 17px !important;
  font-weight: 650;
  color: var(--vp-c-text-1);
}

.mc-card-desc {
  margin: 0 !important;
  font-size: 14px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
  flex: 1;
}

.mc-key-stats {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  padding: 10px 12px;
  border-radius: 8px;
  background-color: var(--otoha-surface-subtle);
  border: 1px solid var(--otoha-border);
}

.mc-stat-label {
  display: block;
  font-size: 11.5px;
  color: var(--vp-c-text-3);
}

.mc-stat-val {
  font-size: 16px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.mc-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 9px 14px;
  border-radius: 7px;
  font-size: 13.5px;
  font-weight: 600;
  text-decoration: none !important;
  border: 1px solid transparent;
  transition:
    background-color 180ms var(--otoha-ease),
    border-color 180ms var(--otoha-ease);
}

.mc-btn.is-primary {
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent) !important;
}

.mc-btn.is-primary:hover {
  background-color: var(--otoha-accent-hover);
}

.mc-btn.is-secondary {
  background-color: var(--otoha-surface-subtle);
  border-color: var(--otoha-border-strong);
  color: var(--vp-c-text-1) !important;
}

.mc-btn.is-secondary:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent) !important;
}

.mc-details {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface-subtle);
  overflow: hidden;
}

.mc-details-summary {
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

.mc-details-summary::-webkit-details-marker {
  display: none;
}

.mc-chevron {
  transition: transform 160ms var(--otoha-ease);
}

.mc-details[open] .mc-chevron {
  transform: rotate(90deg);
}

.mc-details-body {
  border-top: 1px solid var(--otoha-border);
  display: flex;
  flex-direction: column;
}

.mc-detail-row {
  padding: 14px 16px;
  border-bottom: 1px solid var(--otoha-border);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.mc-detail-row:last-child {
  border-bottom: none;
}

.mc-detail-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.mc-detail-id {
  margin-left: 8px;
  font-size: 12px;
  color: var(--vp-c-text-3);
}

.mc-detail-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.mc-mini-link {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--otoha-accent);
}

.mc-copy-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 9px;
  border-radius: 5px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-2);
  font-size: 12px;
  cursor: pointer;
}

.mc-copy-btn:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent);
}

.mc-detail-metrics {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.mc-detail-sha {
  font-size: 11.5px;
  color: var(--vp-c-text-3);
  word-break: break-all;
}
</style>
