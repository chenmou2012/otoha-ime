<script setup lang="ts" generic="T extends string">
/** 终端风格紧凑分段选择器（无多余边距，激活项清晰沉底反色）。 */
export interface SegmentOption<V extends string = string> {
  value: V;
  label: string;
}

defineProps<{
  modelValue: T;
  options: SegmentOption<T>[];
  disabled?: boolean;
}>();

const emit = defineEmits<{
  (e: "update:modelValue", value: T): void;
}>();
</script>

<template>
  <div
    class="inline-flex items-center divide-x divide-border overflow-hidden rounded-[3px] border border-border bg-bg-sunken"
    role="tablist"
  >
    <button
      v-for="opt in options"
      :key="opt.value"
      type="button"
      role="tab"
      :aria-selected="modelValue === opt.value"
      :disabled="disabled"
      class="px-2.5 py-1 text-xs transition-colors"
      :class="[
        modelValue === opt.value
          ? 'bg-primary-bg font-semibold text-primary'
          : 'text-text-secondary hover:bg-bg-panel/60 hover:text-text',
        disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer',
      ]"
      @click="emit('update:modelValue', opt.value)"
    >
      {{ opt.label }}
    </button>
  </div>
</template>
