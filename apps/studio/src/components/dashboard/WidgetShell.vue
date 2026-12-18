<script setup lang="ts">
/** CLI Proxy API 风格仪表板模块容器：柔和圆角卡片、开放式留白顶栏，支持编辑态拖拽排序、列宽切换与隐藏。 */
import { computed } from "vue";
import { EyeOff, GripVertical, Maximize2 } from "lucide-vue-next";
import type { WidgetId, WidgetSpan } from "../../types/dashboard";

const props = withDefaults(
  defineProps<{
    widgetId: WidgetId;
    title: string;
    subtitle?: string;
    span: WidgetSpan;
    canResize: boolean;
    editMode: boolean;
    dragging: boolean;
    dragOver: boolean;
    flush?: boolean;
  }>(),
  { flush: false },
);

const emit = defineEmits<{
  (e: "cycle-span", id: WidgetId): void;
  (e: "hide", id: WidgetId): void;
  (e: "drag-start", id: WidgetId): void;
  (e: "drag-over", id: WidgetId): void;
  (e: "drag-end"): void;
}>();

const SPAN_CLASS_MAP: Record<WidgetSpan, string> = {
  4: "col-span-12 md:col-span-6 xl:col-span-4",
  6: "col-span-12 lg:col-span-6",
  8: "col-span-12 xl:col-span-8",
  12: "col-span-12",
};

const spanClass = computed(() => SPAN_CLASS_MAP[props.span]);
</script>

<template>
  <section
    :draggable="editMode"
    class="panel-surface flex flex-col overflow-hidden transition-all duration-150"
    :class="[
      spanClass,
      editMode ? 'cursor-grab border-dashed border-border-strong active:cursor-grabbing' : '',
      dragging ? 'opacity-50 border-primary' : '',
      dragOver ? 'border-primary ring-2 ring-primary/35' : '',
    ]"
    @dragstart="editMode && emit('drag-start', widgetId)"
    @dragover.prevent="editMode && emit('drag-over', widgetId)"
    @dragend="emit('drag-end')"
  >
    <header class="flex shrink-0 items-center justify-between gap-2 px-5 pt-4 pb-2">
      <div class="flex min-w-0 items-center gap-2">
        <GripVertical
          v-if="editMode"
          class="h-3.5 w-3.5 shrink-0 text-primary"
        />
        <h3 class="truncate text-[12.5px] font-medium text-text-secondary">
          {{ title }}
        </h3>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        <span
          v-if="subtitle && !editMode"
          class="mono-num hidden text-[11.5px] text-text-muted sm:inline"
        >
          {{ subtitle }}
        </span>
        <template v-if="editMode">
          <button
            v-if="canResize"
            type="button"
            title="切换栏宽"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2 py-0.5 text-[10.5px] font-medium text-text-secondary transition-colors hover:border-primary hover:text-primary"
            @click.stop="emit('cycle-span', widgetId)"
          >
            <Maximize2 class="h-2.5 w-2.5" />
            {{ span }}/12
          </button>
          <button
            type="button"
            title="隐藏模块"
            class="inline-flex items-center rounded-[6px] border border-border-strong bg-bg-sunken p-1 text-text-muted transition-colors hover:border-error hover:text-error"
            @click.stop="emit('hide', widgetId)"
          >
            <EyeOff class="h-3 w-3" />
          </button>
        </template>
      </div>
    </header>
    <div :class="flush ? 'flex-1 px-2 pb-2' : 'flex-1 px-5 pb-4 pt-1'">
      <slot />
    </div>
  </section>
</template>
