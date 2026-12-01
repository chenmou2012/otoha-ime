<script setup lang="ts">
/** 模块 10：不同模型包在个人日常输入中的实测对比表（满宽贴边表格）。 */
import type { ModelStatsRow } from "../../types/runtime";

defineProps<{ models: ModelStatsRow[] }>();
</script>

<template>
  <div v-if="models.length === 0" class="py-6 text-center text-xs text-text-muted">
    暂无模型包实测数据
  </div>
  <div v-else class="overflow-x-auto">
    <table class="w-full border-collapse text-left text-xs">
      <thead>
        <tr class="border-b border-border bg-bg-sunken/70 text-[11px] text-text-muted">
          <th class="px-3 py-2 font-medium">模型包</th>
          <th class="px-2.5 py-2 text-right font-medium">字数</th>
          <th class="px-2.5 py-2 text-right font-medium">P@1</th>
          <th class="px-2.5 py-2 text-right font-medium">分差</th>
          <th class="px-3 py-2 text-right font-medium">P50 / P95</th>
        </tr>
      </thead>
      <tbody class="divide-y divide-border-subtle">
        <tr v-for="m in models" :key="m.model_id" class="hover:bg-bg-sunken/50">
          <td class="max-w-[200px] truncate px-3 py-2 text-text" :title="m.model_id">
            {{ m.model_id }}
          </td>
          <td class="px-2.5 py-2 text-right text-text-secondary">
            {{ m.chars.toLocaleString() }}
          </td>
          <td class="px-2.5 py-2 text-right font-semibold text-text">
            {{ m.top1_hit_rate_pct.toFixed(1) }}%
          </td>
          <td class="px-2.5 py-2 text-right text-text-secondary">
            {{ m.avg_margin > 0 ? m.avg_margin.toFixed(2) : "—" }}
          </td>
          <td class="px-3 py-2 text-right text-text-secondary">
            {{ m.p50_latency_ms.toFixed(1) }} / {{ m.p95_latency_ms.toFixed(1) }}ms
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>
