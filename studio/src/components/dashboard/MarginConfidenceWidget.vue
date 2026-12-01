<script setup lang="ts">
/** 模块 6：神经网络 Top1–Top2 分差置信度直方图与 Tab 轮换救回漏斗（无嵌套卡片）。 */
import { computed } from "vue";
import type { StatsOverview } from "../../types/runtime";

const props = defineProps<{
  overview: StatsOverview;
  histogram: number[];
}>();

const labels = ["<0.2", "0.2–0.5", "0.5–1.0", "1.0–1.5", "1.5–2.5", "2.5–4.0", "4.0–6.0", "≥6.0"];

const bars = computed(() => {
  const arr = labels.map((label, i) => ({
    label,
    count: props.histogram[i] ?? 0,
    lowMargin: i < 3,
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
    <div class="grid grid-cols-3 divide-x divide-border-subtle">
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">平均分差</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.avg_margin > 0 ? overview.avg_margin.toFixed(2) : "—" }}
          <span class="text-[10px] font-normal text-text-muted">nats</span>
        </div>
      </div>
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">低分差 ⇥ 提示</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.hint_shown_total.toLocaleString() }}
          <span class="text-[10px] font-normal text-text-muted">次</span>
        </div>
      </div>
      <div class="px-3 py-2">
        <div class="text-[11px] text-text-muted">Tab 轮换救回</div>
        <div class="mt-0.5 text-sm font-bold text-text">
          {{ overview.tab_rescues_total }}
          <span class="text-[10px] font-normal text-text-muted">
            ({{ overview.tab_rescue_rate_pct.toFixed(0) }}%)
          </span>
        </div>
      </div>
    </div>

    <div class="px-3 py-2.5">
      <div class="mb-2 flex items-center justify-between text-[11px] text-text-muted">
        <span>Top1–Top2 分差直方图（琥珀 = 低分差区）</span>
        <span>n={{ histogram.reduce((a, b) => a + b, 0) }}</span>
      </div>
      <div class="flex h-24 items-end gap-1.5 border-b border-border pb-1">
        <div
          v-for="b in bars"
          :key="b.label"
          class="flex h-full flex-1 flex-col items-center justify-end gap-1"
          :title="`${b.label} nats：${b.count} 次`"
        >
          <span class="text-[10px] text-text-muted">
            {{ b.count > 0 ? b.count : "" }}
          </span>
          <div
            class="w-full rounded-t-[1px]"
            :style="{
              height: `${b.heightPct}%`,
              backgroundColor: b.lowMargin ? 'var(--c-warning)' : 'var(--c-primary)',
              opacity: b.count > 0 ? 0.88 : 0.14,
            }"
          />
        </div>
      </div>
      <div class="mt-1 flex gap-1.5">
        <span
          v-for="b in bars"
          :key="'lbl-' + b.label"
          class="flex-1 text-center text-[10px] text-text-muted"
        >
          {{ b.label }}
        </span>
      </div>
    </div>
  </div>
</template>
