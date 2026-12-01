<script setup lang="ts">
/** 模块 11：全拼与各双拼方案的真实打字效率对比表（满宽贴边表格）。 */
import type { SchemeStatsRow } from "../../types/runtime";

defineProps<{ schemes: SchemeStatsRow[] }>();

const SCHEME_NAMES: Record<string, string> = {
  full_pinyin: "全拼",
  flypy: "小鹤双拼",
  zrm: "自然码双拼",
  mspy: "微软双拼",
  sogou: "搜狗双拼",
  abc: "智能 ABC",
  ziguang: "紫光双拼",
  jiajia: "拼音加加",
  custom: "自定义双拼",
  otoha_double_pinyin_flypy: "小鹤双拼（旧）",
  otoha_rime_ice: "全拼（旧）",
};

function labelOf(id: string): string {
  return SCHEME_NAMES[id] ?? id;
}

function shortIdOf(id: string): string | null {
  if (!(id in SCHEME_NAMES)) return null;
  if (id.startsWith("otoha_")) return "legacy";
  return id;
}
</script>

<template>
  <div v-if="schemes.length === 0" class="py-6 text-center text-xs text-text-muted">
    暂无分方案统计记录
  </div>
  <div v-else class="overflow-x-auto">
    <table class="w-full border-collapse text-left text-xs">
      <thead>
        <tr class="border-b border-border bg-bg-sunken/70 text-[11px] text-text-muted">
          <th class="px-3 py-2 font-medium">方案</th>
          <th class="px-2.5 py-2 text-right font-medium">字数</th>
          <th class="px-2.5 py-2 text-right font-medium">CPM</th>
          <th class="px-2.5 py-2 text-right font-medium">码长</th>
          <th class="px-3 py-2 text-right font-medium">P@1</th>
        </tr>
      </thead>
      <tbody class="divide-y divide-border-subtle">
        <tr v-for="s in schemes" :key="s.scheme" class="hover:bg-bg-sunken/50">
          <td class="max-w-[180px] truncate px-3 py-2 text-text" :title="s.scheme">
            <span class="font-medium">{{ labelOf(s.scheme) }}</span>
            <span v-if="shortIdOf(s.scheme)" class="ml-1.5 text-[11px] text-text-muted">
              {{ shortIdOf(s.scheme) }}
            </span>
          </td>
          <td class="px-2.5 py-2 text-right text-text-secondary">
            {{ s.chars.toLocaleString() }}
          </td>
          <td class="px-2.5 py-2 text-right font-semibold text-text">
            {{ s.cpm.toFixed(1) }}
          </td>
          <td class="px-2.5 py-2 text-right text-text-secondary">
            {{ s.avg_code_length.toFixed(2) }}
          </td>
          <td class="px-3 py-2 text-right font-semibold text-text">
            {{ s.top1_hit_rate_pct.toFixed(1) }}%
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>
