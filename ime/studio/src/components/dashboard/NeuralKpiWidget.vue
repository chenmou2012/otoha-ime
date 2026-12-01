<script setup lang="ts">
/** 模块 3：神经引擎核心指标（首选命中率、神经辅助率、缓存命中与多路径切分占比）。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div class="flex h-full flex-col divide-y divide-border-subtle">
    <div class="grid flex-1 grid-cols-2 divide-x divide-border-subtle">
      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">整句首选 P@1</span>
        <div class="mt-1.5 text-2xl font-bold tracking-tight text-text">
          {{ overview.commits_total > 0 ? overview.top1_hit_rate_pct.toFixed(1) + "%" : "—" }}
        </div>
        <span class="mt-1 text-[11px] text-text-secondary">
          神经辅助 {{ overview.neural_assist_rate_pct.toFixed(1) }}%
        </span>
      </div>

      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">LRU 缓存命中</span>
        <div class="mt-1.5 text-2xl font-bold tracking-tight text-text">
          {{ overview.predict_calls > 0 ? overview.cache_hit_rate_pct.toFixed(1) + "%" : "—" }}
        </div>
        <span class="mt-1 text-[11px] text-text-secondary">
          CALLS {{ overview.predict_calls.toLocaleString() }}
        </span>
      </div>
    </div>

    <div class="flex items-center justify-between bg-bg-sunken/35 px-3 py-1.5 text-[11px] text-text-muted">
      <span>多路径切分触发</span>
      <span class="text-text">
        {{ overview.multipath_calls }} 次
        <span class="text-text-muted">({{ overview.multipath_rate_pct.toFixed(1) }}%)</span>
      </span>
    </div>
  </div>
</template>
