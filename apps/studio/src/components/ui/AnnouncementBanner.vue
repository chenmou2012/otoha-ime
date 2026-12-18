<script setup lang="ts">
/** Fluent InfoBar 风格官方公告条：纯文本防 XSS，支持级别着色、安全外链与一键关闭。 */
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
  <div v-if="announcements.length > 0" class="space-y-2">
    <div
      v-for="ann in announcements"
      :key="ann.id"
      class="flex flex-wrap items-start justify-between gap-3 rounded-[10px] border px-4 py-2.5 text-xs"
      :class="
        ann.level === 'critical'
          ? 'border-error/30 bg-error-bg text-text'
          : ann.level === 'warning'
            ? 'border-warning/35 bg-warning-bg text-text'
            : 'border-info/25 bg-info-bg text-text'
      "
    >
      <div class="flex min-w-0 flex-1 items-start gap-2.5">
        <ShieldAlert v-if="ann.level === 'critical'" class="mt-0.5 h-4 w-4 shrink-0 text-error" />
        <AlertTriangle v-else-if="ann.level === 'warning'" class="mt-0.5 h-4 w-4 shrink-0 text-warning" />
        <Info v-else class="mt-0.5 h-4 w-4 shrink-0 text-info" />
        <div class="min-w-0 space-y-0.5">
          <div class="font-semibold text-text">{{ ann.title }}</div>
          <div class="break-words text-[11.5px] leading-relaxed text-text-secondary">{{ ann.body }}</div>
        </div>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        <button
          v-if="ann.action_url"
          type="button"
          class="otoha-btn-secondary px-2.5 py-1 text-[11px] text-primary"
          @click="emit('open-url', ann.action_url)"
        >
          {{ ann.action_label || "查看详情" }}
          <ExternalLink class="h-3 w-3" />
        </button>
        <button
          v-if="ann.dismissible"
          type="button"
          title="关闭该公告"
          class="otoha-btn-ghost p-1 text-text-muted"
          @click="emit('dismiss', ann.id)"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  </div>
</template>
