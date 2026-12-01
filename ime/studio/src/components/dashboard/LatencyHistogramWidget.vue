<script setup lang="ts">
/** 模块 7：推理延迟 12 桶直方图、分位仪与自适应剪枝省算力指标（无嵌套卡片）。 */
import { computed } from "vue";
import type { StatsOverview } from "../../types/runtime";

const props = defineProps<{
  overview: StatsOverview;
  histogram: number[];
}>();

const labels = ["<2", "2-4", "4-6", "6-8", "8-10", "10-14", "14-20", "20-30", "30-50", "50-100", "100-200", "200+"];

const bars = computed(() => {
  const arr = labels.map((label, i) => ({
    label,
    count: props.histogram[i] ?? 0,
    slow: i >= 8,
  }));
  const max = Math.max(1, ...arr.map((a) => a.count));
  return arr.map((a) => ({
    ...a,
    heightPct: Math.max(a.count > 0 ? 6 : 0, (a.count / max) * 100),
  }));
});
</script>

<template>
  <div class="divide-y divide-border-subtle">
    <div class="grid grid-cols-4 divide-x divide-border-subtle">
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">P50</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.p50_latency_ms.toFixed(1) }}<span class="ml-0.5 text-[10px] font-normal text-text-muted">ms</span>
        </div>
      </div>
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">P90</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.p90_latency_ms.toFixed(1) }}<span class="ml-0.5 text-[10px] font-normal text-text-muted">ms</span>
        </div>
      </div>
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">P95</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.p95_latency_ms.toFixed(1) }}<span class="ml-0.5 text-[10px] font-normal text-text-muted">ms</span>
        </div>
      </div>
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">Beam 剪枝</div>
        <div class="mt-0.5 text-sm font-bold text-signal">
          {{ overview.beam_pruned_pct.toFixed(1) }}%
        </div>
      </div>
    </div>

    <div class="px-3 py-2.5">
      <div class="mb-2 flex items-center justify-between text-[11px] text-text-muted">
        <span>单次 ONNX 延迟分布（ms）</span>
        <span>P99 {{ overview.p99_latency_ms.toFixed(1) }}ms · AVG {{ overview.avg_latency_ms.toFixed(1) }}ms</span>
      </div>
      <div class="flex h-24 items-end gap-1 border-b border-border pb-1">
        <div
          v-for="b in bars"
          :key="b.label"
          class="flex h-full flex-1 flex-col items-center justify-end"
          :title="`${b.label} ms：${b.count} 次`"
        >
          <div
            class="w-full rounded-t-[1px]"
            :style="{
              height: `${b.heightPct}%`,
              backgroundColor: b.slow ? 'var(--c-error)' : 'var(--c-primary)',
              opacity: b.count > 0 ? 0.88 : 0.14,
            }"
          />
        </div>
      </div>
      <div class="mt-1 flex gap-1">
        <span
          v-for="(b, idx) in bars"
          :key="'l-' + b.label"
          class="flex-1 text-center text-[9px] text-text-muted"
        >
          {{ idx % 2 === 0 ? b.label : "" }}
        </span>
      </div>
    </div>
  </div>
</template>
