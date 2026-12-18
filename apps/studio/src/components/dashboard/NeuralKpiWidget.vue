<script setup lang="ts">
/** 神经引擎核心指标精简 KPI 卡片（首选命中率与缓存命中率）。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div
    class="grid h-full grid-cols-2 gap-4 px-3 py-2"
    :title="`总预测 ${overview.predict_calls.toLocaleString()} 次 · 多路径切分 ${overview.multipath_calls.toLocaleString()} 次`"
  >
    <div class="flex flex-col justify-center">
      <span class="text-[11.5px] text-text-muted">首选命中率</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span class="mono-num text-[26px] font-semibold tracking-tight leading-none text-text">
          {{ overview.commits_total > 0 ? overview.top1_hit_rate_pct.toFixed(1) + "%" : "—" }}
        </span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        神经辅助 {{ overview.neural_assist_rate_pct.toFixed(1) }}%
      </span>
    </div>

    <div class="flex flex-col justify-center border-l border-border-subtle pl-4">
      <span class="text-[11.5px] text-text-muted">缓存命中</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span class="mono-num text-[26px] font-semibold tracking-tight leading-none text-text">
          {{ overview.predict_calls > 0 ? overview.cache_hit_rate_pct.toFixed(1) + "%" : "—" }}
        </span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        多路径 {{ overview.multipath_rate_pct.toFixed(1) }}%
      </span>
    </div>
  </div>
</template>
