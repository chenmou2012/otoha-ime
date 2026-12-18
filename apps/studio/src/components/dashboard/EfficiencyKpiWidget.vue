<script setup lang="ts">
/** 平均码长与退格回改率精简 KPI 卡片。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div
    class="grid h-full grid-cols-2 gap-4 px-3 py-2"
    :title="`退格 ${overview.backspaces_total} 次 · 放弃 ${overview.aborts_total} 次 · 标点顶屏 ${overview.punct_commits_total} 次`"
  >
    <div class="flex flex-col justify-center">
      <span class="text-[11.5px] text-text-muted">平均码长</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span class="mono-num text-[26px] font-semibold tracking-tight leading-none text-text">
          {{ overview.avg_code_length > 0 ? overview.avg_code_length.toFixed(2) : "—" }}
        </span>
        <span class="text-[11px] text-text-muted">键/字</span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        标点顶屏 {{ overview.punct_commit_rate_pct.toFixed(1) }}%
      </span>
    </div>

    <div class="flex flex-col justify-center border-l border-border-subtle pl-4">
      <span class="text-[11.5px] text-text-muted">退格回改</span>
      <div class="mt-1 flex items-baseline gap-1">
        <span
          class="mono-num text-[26px] font-semibold tracking-tight leading-none"
          :class="overview.backspace_rate_pct > 15 ? 'text-warning' : 'text-text'"
        >
          {{ overview.backspace_rate_pct.toFixed(1) }}%
        </span>
      </div>
      <span class="mono-num mt-1.5 text-[11px] text-text-muted">
        放弃率 {{ overview.abort_rate_pct.toFixed(1) }}%
      </span>
    </div>
  </div>
</template>
