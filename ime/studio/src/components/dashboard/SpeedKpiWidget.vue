<script setup lang="ts">
/** 模块 1：打字速度（CPM）、击键速度（KPM）与 10 秒滑窗峰值，平铺发丝网格无嵌套卡片。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div class="flex h-full flex-col divide-y divide-border-subtle">
    <div class="grid flex-1 grid-cols-2 divide-x divide-border-subtle">
      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">打字速度 CPM</span>
        <div class="mt-1.5 flex items-baseline gap-1">
          <span class="text-2xl font-bold tracking-tight text-text">
            {{ overview.cpm > 0 ? overview.cpm.toFixed(1) : "—" }}
          </span>
          <span class="text-[11px] text-text-muted">字/分</span>
        </div>
        <span class="mt-1 text-[11px] text-text-secondary">
          PEAK {{ overview.peak_cpm > 0 ? overview.peak_cpm.toFixed(1) : "—" }}
        </span>
      </div>

      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">击键速度 KPM</span>
        <div class="mt-1.5 flex items-baseline gap-1">
          <span class="text-2xl font-bold tracking-tight text-text">
            {{ overview.kpm > 0 ? overview.kpm.toFixed(1) : "—" }}
          </span>
          <span class="text-[11px] text-text-muted">键/分</span>
        </div>
        <span class="mt-1 text-[11px] text-text-secondary">
          PEAK {{ overview.peak_kpm > 0 ? overview.peak_kpm.toFixed(1) : "—" }}
        </span>
      </div>
    </div>

    <div class="flex items-center justify-between bg-bg-sunken/35 px-3 py-1.5 text-[11px] text-text-muted">
      <span>
        上屏 <strong class="font-semibold text-text">{{ overview.chars_total.toLocaleString() }}</strong> 字 /
        <strong class="font-semibold text-text">{{ overview.commits_total.toLocaleString() }}</strong> 句
      </span>
      <span>{{ overview.keystrokes_total.toLocaleString() }} keys</span>
    </div>
  </div>
</template>
