<script setup lang="ts">
/** WinUI 3 / Fluent 2 触感布尔开关：按压弹性拉长滑块 + 顺滑减速曲线 + 完整无障碍语义。 */
const props = withDefaults(
  defineProps<{
    modelValue: boolean;
    disabled?: boolean;
    label?: string;
  }>(),
  { disabled: false, label: "" },
);

const emit = defineEmits<{
  (e: "update:modelValue", value: boolean): void;
}>();

function toggle() {
  if (props.disabled) return;
  emit("update:modelValue", !props.modelValue);
}
</script>

<template>
  <button
    type="button"
    role="switch"
    :aria-checked="modelValue"
    :aria-label="label || undefined"
    :disabled="disabled"
    class="group relative inline-flex h-[20px] w-[40px] shrink-0 items-center rounded-full border transition-[background-color,border-color] duration-150 ease-[cubic-bezier(0.1,0.9,0.2,1)]"
    :class="[
      modelValue
        ? 'border-primary bg-primary hover:border-primary-light hover:bg-primary-light'
        : 'border-border-strong bg-transparent hover:border-text-muted hover:bg-[var(--c-nav-hover)]',
      disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer',
    ]"
    @click="toggle"
  >
    <span
      class="inline-block h-[12px] rounded-full transition-all duration-200 ease-[cubic-bezier(0.16,1,0.3,1)] group-hover:h-[13.5px]"
      :class="[
        modelValue
          ? 'w-[12px] translate-x-[23px] bg-text-on-color group-hover:w-[13.5px] group-hover:translate-x-[22px] group-active:w-[17px] group-active:translate-x-[18.5px]'
          : 'w-[12px] translate-x-[3px] bg-text-secondary group-hover:w-[13.5px] group-hover:bg-text group-active:w-[17px]',
      ]"
    />
  </button>
</template>
