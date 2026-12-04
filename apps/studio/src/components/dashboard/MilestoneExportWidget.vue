<script setup lang="ts">
/** 累计活跃里程碑、零明文隐私状态与脱敏 JSON / CSV 导出操作条。 */
import { ref } from "vue";
import { Check, Download, Share2, Trash2 } from "lucide-vue-next";
import type { StatsOverview } from "../../types/runtime";

defineProps<{ overview: StatsOverview }>();

const emit = defineEmits<{
  (e: "export", format: "json" | "csv"): void;
  (e: "share-card"): void;
  (e: "reset"): void;
}>();

const copiedFormat = ref<"json" | "csv" | null>(null);
const confirmingReset = ref(false);

function handleExport(fmt: "json" | "csv") {
  emit("export", fmt);
  copiedFormat.value = fmt;
  setTimeout(() => {
    if (copiedFormat.value === fmt) copiedFormat.value = null;
  }, 1800);
}

function handleReset() {
  if (!confirmingReset.value) {
    confirmingReset.value = true;
    setTimeout(() => {
      confirmingReset.value = false;
    }, 4000);
    return;
  }
  confirmingReset.value = false;
  emit("reset");
}
</script>

<template>
  <div class="flex flex-wrap items-center justify-between gap-3 px-3 py-2.5">
    <div class="flex flex-wrap items-center divide-x divide-border text-xs">
      <div class="pr-4">
        <span class="text-[11px] text-text-muted">连续活跃</span>
        <span class="ml-2 font-bold text-text">{{ overview.streak_days }}</span>
        <span class="ml-0.5 text-[11px] text-text-muted">天</span>
      </div>
      <div class="px-4">
        <span class="text-[11px] text-text-muted">累计活跃</span>
        <span class="ml-2 font-bold text-text">{{ overview.active_days }}</span>
        <span class="ml-0.5 text-[11px] text-text-muted">天</span>
      </div>
      <div class="flex items-center gap-1.5 pl-4 text-[11px] text-text-secondary">
        <span class="h-1.5 w-1.5 rounded-full bg-signal" />
        <span>SQLite 零明文聚合（无汉字/拼音原文）</span>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-[3px] border border-primary/50 bg-primary-bg px-2.5 py-1 text-xs font-medium text-primary hover:bg-primary hover:text-text-on-color"
        @click="emit('share-card')"
      >
        <Share2 class="h-3 w-3" />
        分享卡片
      </button>
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1 text-xs text-text hover:border-primary hover:text-primary"
        @click="handleExport('json')"
      >
        <Check v-if="copiedFormat === 'json'" class="h-3 w-3 text-signal" />
        <Download v-else class="h-3 w-3" />
        {{ copiedFormat === "json" ? "已复制 JSON" : "复制 JSON" }}
      </button>
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1 text-xs text-text hover:border-primary hover:text-primary"
        @click="handleExport('csv')"
      >
        <Check v-if="copiedFormat === 'csv'" class="h-3 w-3 text-signal" />
        <Download v-else class="h-3 w-3" />
        {{ copiedFormat === "csv" ? "已复制 CSV" : "复制 CSV" }}
      </button>
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-[3px] border px-2.5 py-1 text-xs transition-colors"
        :class="
          confirmingReset
            ? 'border-error bg-error-bg text-error'
            : 'border-border text-text-muted hover:border-error hover:text-error'
        "
        @click="handleReset"
      >
        <Trash2 class="h-3 w-3" />
        {{ confirmingReset ? "再次点击确认清空" : "清空统计" }}
      </button>
    </div>
  </div>
</template>
