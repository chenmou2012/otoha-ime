<script setup lang="ts">
/** 模块 9：24 小时输入活跃节律热力矩阵（1px 建筑格栅，无松散圆角卡片）。 */
import { computed } from "vue";
import type { HourlyPoint } from "../../types/runtime";

const props = defineProps<{ hourly: HourlyPoint[] }>();

const cells = computed(() => {
  const map = new Map<number, HourlyPoint>();
  for (const h of props.hourly) map.set(h.hour, h);
  const maxChars = Math.max(1, ...props.hourly.map((h) => h.chars));
  return Array.from({ length: 24 }, (_, hour) => {
    const pt = map.get(hour) ?? { hour, chars: 0, commits: 0 };
    const ratio = pt.chars / maxChars;
    return { ...pt, ratio };
  });
});

function cellBg(ratio: number): string {
  if (ratio <= 0) return "var(--c-bg-sunken)";
  if (ratio < 0.25) return "color-mix(in oklab, var(--c-primary) 22%, var(--c-bg-sunken))";
  if (ratio < 0.55) return "color-mix(in oklab, var(--c-primary) 48%, var(--c-bg-sunken))";
  if (ratio < 0.82) return "color-mix(in oklab, var(--c-primary) 75%, var(--c-bg-sunken))";
  return "var(--c-primary)";
}
</script>

<template>
  <div class="space-y-2">
    <div class="grid grid-cols-12 gap-px overflow-hidden rounded-[3px] border border-border bg-border">
      <div
        v-for="c in cells"
        :key="c.hour"
        class="flex flex-col items-center justify-center py-2 transition-colors"
        :style="{ backgroundColor: cellBg(c.ratio) }"
        :title="`${String(c.hour).padStart(2, '0')}:00 — ${c.chars} 字（${c.commits} 句）`"
      >
        <span
          class="text-[10px] font-medium"
          :class="c.ratio >= 0.7 ? 'text-text-on-color' : 'text-text-secondary'"
        >
          {{ String(c.hour).padStart(2, "0") }}
        </span>
        <span
          class="mt-0.5 text-[10px]"
          :class="c.ratio >= 0.7 ? 'text-text-on-color/85' : 'text-text-muted'"
        >
          {{ c.chars > 0 ? c.chars : "·" }}
        </span>
      </div>
    </div>
    <div class="flex items-center justify-between text-[11px] text-text-muted">
      <span>LOCAL 00–23H</span>
      <div class="flex items-center gap-1">
        <span>LOW</span>
        <span class="h-2.5 w-2.5 border border-border" :style="{ backgroundColor: cellBg(0) }" />
        <span class="h-2.5 w-2.5" :style="{ backgroundColor: cellBg(0.2) }" />
        <span class="h-2.5 w-2.5" :style="{ backgroundColor: cellBg(0.5) }" />
        <span class="h-2.5 w-2.5" :style="{ backgroundColor: cellBg(0.95) }" />
        <span>HIGH</span>
      </div>
    </div>
  </div>
</template>
