<script setup lang="ts">
/** 模块 8：输入句长分布横条图（1 字 -> 13+ 字长句）。 */
import { computed } from "vue";

const props = defineProps<{ histogram: number[] }>();
const labels = ["1 字", "2 字", "3 字", "4–6 字", "7–12 字", "13+ 字"];

const rows = computed(() => {
  const total = props.histogram.reduce((a, b) => a + b, 0);
  const max = Math.max(1, ...props.histogram);
  return labels.map((label, i) => {
    const count = props.histogram[i] ?? 0;
    return {
      label,
      count,
      pct: total > 0 ? (count / total) * 100 : 0,
      barPct: (count / max) * 100,
      longSent: i >= 3,
    };
  });
});
</script>

<template>
  <div class="space-y-2">
    <div v-for="r in rows" :key="r.label" class="flex items-center gap-2.5 text-xs">
      <span class="w-12 shrink-0 text-text-secondary">{{ r.label }}</span>
      <div class="h-3 flex-1 overflow-hidden rounded-[2px] bg-bg-sunken">
        <div
          class="h-full transition-all"
          :style="{
            width: `${r.barPct}%`,
            backgroundColor: r.longSent ? 'var(--c-primary)' : 'var(--c-border-strong)',
          }"
        />
      </div>
      <span class="w-20 shrink-0 text-right text-text-secondary">
        {{ r.count }} <span class="text-text-muted">({{ r.pct.toFixed(0) }}%)</span>
      </span>
    </div>
  </div>
</template>
