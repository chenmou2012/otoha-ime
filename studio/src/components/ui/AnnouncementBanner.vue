<script setup lang="ts">
/** 顶部官方公告横幅：仅渲染纯文本防 XSS，支持按级别着色、安全外链与一键折叠。 */
import { AlertTriangle, ExternalLink, Info, ShieldAlert, X } from "lucide-vue-next";
import type { AnnouncementEntry } from "../../types/updater";

defineProps<{
  announcements: AnnouncementEntry[];
}>();

const emit = defineEmits<{
  (e: "dismiss", id: string): void;
  (e: "open-url", url: string): void;
}>();
</script>

<template>
  <div v-if="announcements.length > 0" class="space-y-1.5 border-b border-border bg-bg-sunken/50 px-4 py-2">
    <div
      v-for="ann in announcements"
      :key="ann.id"
      class="flex flex-wrap items-start justify-between gap-2 rounded-[3px] border px-3 py-2 text-xs"
      :class="
        ann.level === 'critical'
          ? 'border-error/50 bg-error/10 text-text'
          : ann.level === 'warning'
            ? 'border-warning/50 bg-warning/10 text-text'
            : 'border-primary/40 bg-primary-bg/50 text-text'
      "
    >
      <div class="flex min-w-0 flex-1 items-start gap-2">
        <ShieldAlert v-if="ann.level === 'critical'" class="mt-0.5 h-3.5 w-3.5 shrink-0 text-error" />
        <AlertTriangle v-else-if="ann.level === 'warning'" class="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning" />
        <Info v-else class="mt-0.5 h-3.5 w-3.5 shrink-0 text-primary" />
        <div class="min-w-0 space-y-0.5">
          <div class="font-semibold text-text">{{ ann.title }}</div>
          <div class="break-words text-[11px] text-text-secondary">{{ ann.body }}</div>
        </div>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        <button
          v-if="ann.action_url"
          type="button"
          class="inline-flex items-center gap-1 rounded-[2px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-primary hover:border-primary"
          @click="emit('open-url', ann.action_url)"
        >
          {{ ann.action_label || "查看详情" }}
          <ExternalLink class="h-3 w-3" />
        </button>
        <button
          v-if="ann.dismissible"
          type="button"
          title="关闭该公告"
          class="rounded-[2px] p-0.5 text-text-muted hover:bg-bg-panel hover:text-text"
          @click="emit('dismiss', ann.id)"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  </div>
</template>
