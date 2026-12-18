<script setup lang="ts">
/** 候选取词来源构成面板：顶部堆叠条 + 轻盈列表（去冗余内联微型条与英文合计底栏）。 */
import { computed } from "vue";
import type { SourceBreakdown } from "../../types/runtime";

const props = defineProps<{ sources: SourceBreakdown }>();

const totalCount = computed(() => {
  const s = props.sources;
  return (
    s.otoha_top1 + s.otoha_alt + s.otoha_word + s.user_phrase + s.utility + s.rime_fallback
  );
});

const items = computed(() => {
  const s = props.sources;
  const total = totalCount.value;
  const rows = [
    { key: "top1", label: "神经首选整句", count: s.otoha_top1, color: "var(--c-signal)" },
    { key: "alt", label: "备选 / Tab 轮换", count: s.otoha_alt, color: "var(--c-primary)" },
    { key: "word", label: "神经前缀词组", count: s.otoha_word, color: "var(--c-primary-dark)" },
    { key: "user", label: "用户自定义短语", count: s.user_phrase, color: "var(--c-warning)" },
    { key: "util", label: "原生工具 / Emoji", count: s.utility, color: "var(--c-text-muted)" },
    { key: "lex", label: "内置词库 / 单字", count: s.rime_fallback, color: "var(--c-border-strong)" },
  ];
  return rows.map((r) => ({
    ...r,
    pct: total > 0 ? (r.count / total) * 100 : 0,
  }));
});
</script>

<template>
  <div class="flex h-full flex-col justify-between gap-4 px-3 py-2">
    <!-- 顶部合并堆叠条 -->
    <div class="flex h-2 w-full overflow-hidden rounded-full bg-bg-sunken">
      <div
        v-for="row in items"
        :key="row.key"
        :style="{ width: `${row.pct}%`, backgroundColor: row.color }"
        :title="`${row.label}: ${row.count} (${row.pct.toFixed(1)}%)`"
      />
    </div>

    <!-- 轻盈明细列表 -->
    <div class="flex-1 space-y-2.5">
      <div
        v-for="row in items"
        :key="row.key"
        class="flex items-center justify-between gap-3 text-xs"
      >
        <span class="flex min-w-0 items-center gap-2.5 text-text-secondary">
          <span
            class="h-2 w-2 shrink-0 rounded-full"
            :style="{ backgroundColor: row.color }"
          />
          <span class="truncate">{{ row.label }}</span>
        </span>
        <span class="mono-num flex shrink-0 items-center gap-3">
          <span class="text-text">{{ row.count.toLocaleString() }}</span>
          <span class="w-11 text-right text-text-muted">
            {{ row.pct.toFixed(1) }}%
          </span>
        </span>
      </div>
    </div>
  </div>
</template>
