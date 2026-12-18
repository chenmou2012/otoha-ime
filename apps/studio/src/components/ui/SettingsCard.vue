<script setup lang="ts">
/** Magpie / WinUI 3 风格单项设置卡片：无框精致图标 + 清晰双行层级 + 右侧交互槽 + 可选底部扩展槽。 */
import type { Component } from "vue";

withDefaults(
  defineProps<{
    title: string;
    description?: string;
    icon?: Component;
    tone?: "default" | "primary" | "warning" | "danger";
    compact?: boolean;
  }>(),
  {
    description: "",
    icon: undefined,
    tone: "default",
    compact: false,
  },
);
</script>

<template>
  <div
    class="panel-surface transition-[background-color,border-color] duration-150 ease-[cubic-bezier(0.1,0.9,0.2,1)]"
    :class="[
      tone === 'danger' ? 'border-error/30' : '',
      tone === 'warning' ? 'border-warning/30' : '',
      tone === 'primary' ? 'border-primary/35 bg-primary-bg/35' : '',
    ]"
  >
    <div
      class="flex flex-wrap items-center justify-between gap-4 px-5"
      :class="compact ? 'min-h-[52px] py-2.5' : 'min-h-[64px] py-3.5'"
    >
      <div class="flex min-w-0 flex-1 items-center gap-4">
        <component
          :is="icon"
          v-if="icon"
          class="h-[18px] w-[18px] shrink-0"
          :class="
            tone === 'danger'
              ? 'text-error'
              : tone === 'warning'
                ? 'text-warning'
                : tone === 'primary'
                  ? 'text-primary'
                  : 'text-text-secondary'
          "
        />
        <div class="min-w-0 flex-1">
          <div
            class="text-[13.5px] font-medium leading-snug"
            :class="tone === 'danger' ? 'text-error' : 'text-text'"
          >
            {{ title }}
          </div>
          <div
            v-if="description || $slots.description"
            class="mt-0.5 text-[12px] leading-relaxed text-text-muted"
          >
            <slot name="description">{{ description }}</slot>
          </div>
        </div>
      </div>

      <div v-if="$slots.action" class="flex shrink-0 items-center gap-2.5">
        <slot name="action" />
      </div>
    </div>

    <div
      v-if="$slots.footer"
      class="border-t border-border-subtle bg-bg-sunken/35 px-5 py-3"
    >
      <slot name="footer" />
    </div>
  </div>
</template>
