<script setup lang="ts">
/** 模块 2：平均码长、退格回改率、放弃率与标点顶屏，平铺发丝网格无嵌套卡片。 */
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();
</script>

<template>
  <div class="flex h-full flex-col divide-y divide-border-subtle">
    <div class="grid flex-1 grid-cols-2 divide-x divide-border-subtle">
      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">平均码长</span>
        <div class="mt-1.5 flex items-baseline gap-1">
          <span class="text-2xl font-bold tracking-tight text-text">
            {{ overview.avg_code_length > 0 ? overview.avg_code_length.toFixed(2) : "—" }}
          </span>
          <span class="text-[11px] text-text-muted">键/字</span>
        </div>
        <span class="mt-1 text-[11px] text-text-muted">双拼理论下限 2.00</span>
      </div>

      <div class="flex flex-col justify-between px-3 py-2.5">
        <span class="text-[11px] text-text-muted">退格回改率</span>
        <div class="mt-1.5 flex items-baseline gap-1">
          <span
            class="text-2xl font-bold tracking-tight"
            :class="overview.backspace_rate_pct > 15 ? 'text-warning' : 'text-text'"
          >
            {{ overview.backspace_rate_pct.toFixed(1) }}%
          </span>
        </div>
        <span class="mt-1 text-[11px] text-text-secondary">
          BS {{ overview.backspaces_total }} · ESC {{ overview.aborts_total }}
        </span>
      </div>
    </div>

    <div class="flex items-center justify-between bg-bg-sunken/35 px-3 py-1.5 text-[11px] text-text-muted">
      <span>标点一键顶屏</span>
      <span class="text-text">
        {{ overview.punct_commits_total }} 次
        <span class="text-text-muted">({{ overview.punct_commit_rate_pct.toFixed(1) }}%)</span>
      </span>
    </div>
  </div>
</template>
