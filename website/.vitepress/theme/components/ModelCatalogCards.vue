<script setup lang="ts">
/**
 * 官方模型选型与归档卡片组件：
 * - 上半区呈现 Otoha V2 Flash（轻快主力）vs V2 Pro（旗舰精度）两档定位与核心规格；
 * - 补充 OMP v2 + OLP v1 + ORP v1 三包模块化组合说明；
 * - 下半区折叠收纳当前线上签名目录中全部可下载 .omp 归档、SHA-256 与 CLI 导入命令。
 * 许可证：GPL-3.0-or-later
 */

import { ArrowRight, Check, ChevronRight, Copy, Download, Terminal } from "lucide-vue-next";
import { computed, ref } from "vue";
import { benchmarks } from "../../../data/benchmarks";
import { formatMiB, releases, type ModelRelease } from "../../../data/releases";

const copiedId = ref<string>("");

const activeModels = computed<ModelRelease[]>(() =>
  releases.models.filter((m) => !m.deprecated),
);

const retiredModels = computed<ModelRelease[]>(() =>
  releases.models.filter((m) => Boolean(m.deprecated)),
);

function replacementLabel(model: ModelRelease): string {
  if (!model.superseded_by) return "";
  const hit = releases.models.find((m) => m.model_id === model.superseded_by);
  return hit ? hit.display_name : model.superseded_by;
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
  return `otohactl model import ${m.filename} --switch`;
}
</script>

<template>
  <div class="mc-root">
    <!-- V2 双档位选型对照（Flash vs Pro） -->
    <div class="mc-duo-grid">
      <article
        v-for="tier in benchmarks.v2_tiers"
        :key="tier.id"
        class="mc-card"
        :class="{ 'is-preferred': tier.recommended }"
      >
        <div class="mc-card-top">
          <span class="mc-pill" :class="tier.recommended ? 'is-signal' : 'is-neutral'">
            {{ tier.badge }}
          </span>
          <span class="mc-size otoha-num">{{ tier.params }}</span>
        </div>

        <h3 class="mc-card-title">{{ tier.name }}</h3>
        <p class="mc-card-sub otoha-num">{{ tier.quant_note }}</p>
        <p class="mc-card-desc">{{ tier.summary }}</p>

        <div class="mc-key-stats">
          <div>
            <span class="mc-stat-label">v1.5.1 综合 P@1</span>
            <strong class="mc-stat-val otoha-num">{{ tier.accuracy_display }}</strong>
          </div>
          <div>
            <span class="mc-stat-label">尾键 P50 延迟</span>
            <strong class="mc-stat-val otoha-num">{{ tier.latency_display }}</strong>
          </div>
          <div>
            <span class="mc-stat-label">常驻内存</span>
            <strong class="mc-stat-val otoha-num">{{ tier.memory_display }}</strong>
          </div>
        </div>

        <ul class="mc-points">
          <li v-for="pt in tier.highlights" :key="pt">{{ pt }}</li>
        </ul>
      </article>
    </div>

    <!-- 模块化三包生态条 -->
    <div class="mc-eco-bar">
      <div class="mc-eco-item">
        <strong class="otoha-num">OMP v2</strong>
        <span>纯 Rust SIMD 神经模型包</span>
        <a href="/spec/omp-v2" class="mc-eco-link">规范 <ArrowRight :size="12" /></a>
      </div>
      <div class="mc-eco-item">
        <strong class="otoha-num">OLP v1</strong>
        <span>按需挂载的独立领域词库包</span>
        <a href="/spec/olp-v1" class="mc-eco-link">规范 <ArrowRight :size="12" /></a>
      </div>
      <div class="mc-eco-item">
        <strong class="otoha-num">ORP v1</strong>
        <span>零网络离线规则与工具箱</span>
        <a href="/spec/orp-v1" class="mc-eco-link">规范 <ArrowRight :size="12" /></a>
      </div>
    </div>

    <!-- 渐进披露：当前签名更新目录中的现役 .omp 包 -->
    <details class="mc-details" open>
      <summary class="mc-details-summary">
        <ChevronRight :size="16" class="mc-chevron" />
        <span>当前线上目录可离线下载的 {{ activeModels.length }} 个现役 .omp 模型包与 SHA-256 校验</span>
      </summary>

      <div class="mc-details-body">
        <div
          v-for="model in activeModels"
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
                <Download :size="13" :stroke-width="2" />
                <span>下载 .omp</span>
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
            <span v-if="model.metrics?.ob_challenge_p1 != null">Challenge {{ model.metrics.ob_challenge_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.ob_natural_p1 != null">Natural {{ model.metrics.ob_natural_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.pd_p1 != null">PD {{ model.metrics.pd_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.tp_p1 != null">TP {{ model.metrics.tp_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.p50_ms != null">P50 {{ model.metrics.p50_ms.toFixed(2) }} ms</span>
            <span>运行时 &gt;= {{ model.min_runtime_version }}</span>
          </div>

          <div v-if="model.summary" class="mc-detail-sha">
            {{ model.summary }}
          </div>

          <div class="mc-detail-sha otoha-num">
            SHA-256：{{ model.sha256 }} · 许可：{{ model.license }}
          </div>
        </div>
      </div>
    </details>

    <!-- 默认折叠：已退役历史模型归档（仅用户主动展开时显示） -->
    <details v-if="retiredModels.length > 0" class="mc-details mc-details-retired">
      <summary class="mc-details-summary">
        <ChevronRight :size="16" class="mc-chevron" />
        <span>已退役模型归档（{{ retiredModels.length }} 个历史版本，仅用于旧版客户端回溯）</span>
      </summary>

      <div class="mc-details-body">
        <div
          v-for="model in retiredModels"
          :key="model.model_id"
          class="mc-detail-row is-retired"
        >
          <div class="mc-detail-head">
            <div class="mc-retired-title-wrap">
              <strong>{{ model.display_name }}</strong>
              <span class="mc-retired-badge">已退役</span>
              <span v-if="model.superseded_by" class="mc-superseded-hint">
                已由 {{ replacementLabel(model) }} 替代
              </span>
              <span class="mc-detail-id otoha-num">{{ model.model_id }} · {{ formatMiB(model.size_bytes) }}</span>
            </div>
            <div class="mc-detail-actions">
              <a
                v-if="model.mirrors[0]"
                :href="model.mirrors[0].url"
                class="mc-mini-link"
                rel="noopener noreferrer"
              >
                <Download :size="13" :stroke-width="2" />
                <span>下载 .omp</span>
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
            </div>
          </div>

          <div class="mc-detail-metrics otoha-num">
            <span v-if="model.metrics?.ob_challenge_p1 != null">Challenge {{ model.metrics.ob_challenge_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.ob_natural_p1 != null">Natural {{ model.metrics.ob_natural_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.pd_p1 != null">PD {{ model.metrics.pd_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.tp_p1 != null">TP {{ model.metrics.tp_p1.toFixed(2) }}%</span>
            <span v-if="model.metrics?.p50_ms != null">P50 {{ model.metrics.p50_ms.toFixed(2) }} ms</span>
            <span>运行时 &gt;= {{ model.min_runtime_version }}</span>
          </div>

          <div v-if="model.summary" class="mc-detail-sha">
            {{ model.summary }}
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

@media (max-width: 760px) {
  .mc-duo-grid {
    grid-template-columns: 1fr;
  }
}

.mc-card {
  border: 1px solid var(--otoha-border-strong);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.mc-card.is-preferred {
  border-color: var(--otoha-accent-border);
}

.mc-card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}

.mc-pill {
  padding: 2px 9px;
  border-radius: 5px;
  font-size: 12px;
  font-weight: 650;
}

.mc-pill.is-signal {
  color: var(--otoha-on-accent);
  background-color: var(--otoha-accent);
}

.mc-pill.is-neutral {
  color: var(--vp-c-text-2);
  background-color: var(--otoha-surface-subtle);
  border: 1px solid var(--otoha-border-strong);
}

.mc-size {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--vp-c-text-3);
}

.mc-card-title {
  margin: 0 !important;
  font-size: 18px !important;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.mc-card-sub {
  margin: -6px 0 0 !important;
  font-size: 12px;
  color: var(--vp-c-text-3);
}

.mc-card-desc {
  margin: 0 !important;
  font-size: 13.5px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
  max-width: none !important;
}

.mc-key-stats {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
  padding: 10px 12px;
  border-radius: 8px;
  background-color: var(--otoha-surface-subtle);
  border: 1px solid var(--otoha-border);
}

@media (max-width: 520px) {
  .mc-key-stats {
    grid-template-columns: 1fr;
  }
}

.mc-stat-label {
  display: block;
  font-size: 11px;
  color: var(--vp-c-text-3);
}

.mc-stat-val {
  font-size: 14.5px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.mc-points {
  margin: 0 !important;
  padding-left: 1.15rem !important;
  display: flex;
  flex-direction: column;
  gap: 5px;
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.mc-points li {
  margin: 0 !important;
  max-width: none !important;
}

.mc-eco-bar {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}

@media (max-width: 720px) {
  .mc-eco-bar {
    grid-template-columns: 1fr;
  }
}

.mc-eco-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 11px 14px;
  border-radius: 8px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  font-size: 12.5px;
  color: var(--vp-c-text-2);
  flex-wrap: wrap;
}

.mc-eco-item strong {
  color: var(--otoha-accent);
  font-size: 13px;
}

.mc-eco-link {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-weight: 600;
  color: var(--otoha-accent);
  text-decoration: none;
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
  background-color: var(--otoha-surface);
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
  display: inline-flex;
  align-items: center;
  gap: 4px;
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
  background-color: var(--otoha-surface-subtle);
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

.mc-details-retired {
  opacity: 0.92;
}

.mc-detail-row.is-retired {
  background-color: var(--otoha-surface-subtle);
  color: var(--vp-c-text-2);
}

.mc-retired-title-wrap {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.mc-retired-badge {
  display: inline-flex;
  align-items: center;
  padding: 1px 7px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 600;
  color: var(--vp-c-text-2);
  background-color: var(--otoha-surface);
  border: 1px solid var(--otoha-border-strong);
}

.mc-superseded-hint {
  font-size: 12px;
  color: var(--vp-c-text-3);
}
</style>
