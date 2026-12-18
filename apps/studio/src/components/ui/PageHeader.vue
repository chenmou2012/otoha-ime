<script setup lang="ts">
/** WinUI 3 / Magpie 统一页面头部：24px 沉稳标题 + 精炼说明 + 右侧主次操作槽。 */
defineProps<{
  title: string;
  description?: string;
}>();
</script>

<template>
  <header class="flex flex-wrap items-end justify-between gap-4 pb-1">
    <div class="min-w-0">
      <h1 class="text-[24px] font-semibold tracking-[-0.025em] text-text leading-tight">
        {{ title }}
      </h1>
      <p
        v-if="description || $slots.description"
        class="mt-1.5 text-[12.5px] text-text-muted leading-relaxed"
      >
        <slot name="description">{{ description }}</slot>
      </p>
    </div>
    <div v-if="$slots.actions" class="flex min-w-0 max-w-full flex-wrap items-center gap-2 pb-0.5">
      <slot name="actions" />
    </div>
  </header>
</template>
