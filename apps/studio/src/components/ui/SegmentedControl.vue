<script setup lang="ts" generic="T extends string">
/** Fluent 2 滑动胶囊分段选择器：凹槽底座 + 物理平滑跟随的抬升选中滑块。 */
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

export interface SegmentOption<V extends string = string> {
  value: V;
  label: string;
}

const props = defineProps<{
  modelValue: T;
  options: SegmentOption<T>[];
  disabled?: boolean;
}>();

const emit = defineEmits<{
  (e: "update:modelValue", value: T): void;
}>();

const trackRef = ref<HTMLElement | null>(null);
const btnRefs = new Map<string, HTMLButtonElement>();
const thumbLeft = ref(0);
const thumbWidth = ref(0);
const thumbVisible = ref(false);
const thumbAnimate = ref(false);

function setBtnRef(val: string, el: unknown) {
  if (el instanceof HTMLButtonElement) {
    btnRefs.set(val, el);
  } else {
    btnRefs.delete(val);
  }
}

function syncThumb(animate = true) {
  const track = trackRef.value;
  const active = btnRefs.get(props.modelValue);
  if (!track || !active) {
    thumbVisible.value = false;
    return;
  }
  if (!animate) thumbAnimate.value = false;
  thumbLeft.value = active.offsetLeft;
  thumbWidth.value = active.offsetWidth;
  thumbVisible.value = true;
  if (!animate) {
    requestAnimationFrame(() => {
      thumbAnimate.value = true;
    });
  } else {
    thumbAnimate.value = true;
  }
}

let resizeObserver: ResizeObserver | null = null;

onMounted(() => {
  void nextTick(() => syncThumb(false));
  if (typeof ResizeObserver !== "undefined" && trackRef.value) {
    resizeObserver = new ResizeObserver(() => syncThumb(false));
    resizeObserver.observe(trackRef.value);
  }
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
});

watch(
  () => [props.modelValue, props.options.length],
  () => {
    void nextTick(() => syncThumb(true));
  },
);
</script>

<template>
  <div
    ref="trackRef"
    class="relative inline-flex items-center gap-0.5 rounded-[8px] border border-border bg-bg-sunken p-[3px]"
    role="tablist"
  >
    <!-- 平滑跟随选中滑块 -->
    <span
      v-show="thumbVisible"
      aria-hidden="true"
      class="pointer-events-none absolute top-[3px] bottom-[3px] left-0 rounded-[5.5px] bg-bg-elevated"
      :class="
        thumbAnimate
          ? 'transition-[transform,width] duration-[220ms] ease-[cubic-bezier(0.16,1,0.3,1)]'
          : ''
      "
      :style="{
        width: `${thumbWidth}px`,
        transform: `translateX(${thumbLeft}px)`,
        boxShadow: 'var(--shadow-segment)',
      }"
    />
    <button
      v-for="opt in options"
      :key="opt.value"
      :ref="(el) => setBtnRef(opt.value, el)"
      type="button"
      role="tab"
      :aria-selected="modelValue === opt.value"
      :disabled="disabled"
      class="relative z-10 rounded-[5.5px] px-3 py-1 text-xs transition-colors duration-150"
      :class="[
        modelValue === opt.value
          ? 'font-semibold text-text'
          : 'font-medium text-text-secondary hover:text-text',
        disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer',
      ]"
      @click="emit('update:modelValue', opt.value)"
    >
      {{ opt.label }}
    </button>
  </div>
</template>
