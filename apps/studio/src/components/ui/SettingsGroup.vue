<script setup lang="ts">
/** Magpie 风格设置分组容器：分组标题 + 紧凑 6px 纵向卡片堆叠。 */
defineProps<{
  title: string;
  description?: string;
}>();
</script>

<template>
  <section class="space-y-2">
    <div class="flex flex-wrap items-end justify-between gap-2 px-0.5">
      <div>
        <h2 class="text-[12.5px] font-semibold text-text-secondary">{{ title }}</h2>
        <p v-if="description" class="mt-0.5 text-[11.5px] text-text-muted">
          {{ description }}
        </p>
      </div>
      <div v-if="$slots.actions" class="flex shrink-0 items-center gap-2">
        <slot name="actions" />
      </div>
    </div>
    <div class="space-y-1.5">
      <slot />
    </div>
  </section>
</template>
