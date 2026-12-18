<script setup lang="ts">
/** 打字速度（CPM）与击键速度（KPM）精简 KPI 卡片。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div
    class="grid h-full grid-cols-2 gap-4 px-3 py-2"
    :title="`上屏 ${overview.chars_total.toLocaleString()} 字 / ${overview.commits_total.toLocaleString()} 句 · ${overview.keystrokes_total.toLocaleString()} 次击键`"
  >
    <div class="flex flex-col justify-center">
      <span class="text-[11.5px] text-text-muted">打字速度</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span class="mono-num text-[26px] font-semibold tracking-tight leading-none text-text">
          {{ overview.cpm > 0 ? overview.cpm.toFixed(1) : "—" }}
        </span>
        <span class="text-[11px] text-text-muted">字/分</span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        峰值 {{ overview.peak_cpm > 0 ? overview.peak_cpm.toFixed(1) : "—" }}
      </span>
    </div>

    <div class="flex flex-col justify-center border-l border-border-subtle pl-4">
      <span class="text-[11.5px] text-text-muted">击键速度</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span class="mono-num text-[26px] font-semibold tracking-tight leading-none text-text">
          {{ overview.kpm > 0 ? overview.kpm.toFixed(1) : "—" }}
        </span>
        <span class="text-[11px] text-text-muted">键/分</span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        峰值 {{ overview.peak_kpm > 0 ? overview.peak_kpm.toFixed(1) : "—" }}
      </span>
    </div>
  </div>
</template>
