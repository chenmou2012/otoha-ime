<script setup lang="ts">
/** 终端风格布尔开关（无障碍 switch 语义，硬朗 3px 近直角）。 */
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
    class="relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-[3px] border transition-colors"
    :class="[
      modelValue
        ? 'border-primary bg-primary'
        : 'border-border-strong bg-bg-sunken',
      disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer',
    ]"
    @click="toggle"
  >
    <span
      class="inline-block h-3 w-3 rounded-[2px] transition-transform"
      :class="
        modelValue
          ? 'translate-x-[15px] bg-text-on-color'
          : 'translate-x-[2px] bg-text-muted'
      "
    />
  </button>
</template>
