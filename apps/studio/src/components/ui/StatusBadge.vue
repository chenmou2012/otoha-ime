<script setup lang="ts">
/** CLI Proxy API 风格语义胶囊状态徽章：统一在线、当前启用、轨道、警告、错误与信息标签。 */
withDefaults(
  defineProps<{
    tone?: "neutral" | "primary" | "signal" | "warning" | "error" | "info";
    dot?: boolean;
    pulse?: boolean;
  }>(),
  {
    tone: "neutral",
    dot: false,
    pulse: false,
  },
);

const TONE_CLASS: Record<string, string> = {
  neutral: "border-border bg-bg-sunken text-text-secondary",
  primary: "border-primary/25 bg-primary-bg text-primary",
  signal: "border-signal/25 bg-signal-bg text-signal",
  warning: "border-warning/30 bg-warning-bg text-warning",
  error: "border-error/30 bg-error-bg text-error",
  info: "border-info/25 bg-info-bg text-info",
};

const DOT_CLASS: Record<string, string> = {
  neutral: "bg-text-muted",
  primary: "bg-primary",
  signal: "bg-signal",
  warning: "bg-warning",
  error: "bg-error",
  info: "bg-info",
};
</script>

<template>
  <span
    class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium leading-tight whitespace-nowrap"
    :class="TONE_CLASS[tone]"
  >
    <span
      v-if="dot"
      class="h-1.5 w-1.5 shrink-0 rounded-full"
      :class="[DOT_CLASS[tone], pulse ? 'animate-pulse' : '']"
    />
    <slot />
  </span>
</template>
