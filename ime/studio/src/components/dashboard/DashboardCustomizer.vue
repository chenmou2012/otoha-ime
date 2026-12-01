<script setup lang="ts">
/** 自定义仪表板抽屉：按分组独立开关每个统计模块、调节栏宽并支持一键预设。 */
import { RotateCcw, X } from "lucide-vue-next";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import {
  WIDGET_CATALOG,
  WIDGET_META_MAP,
} from "../../composables/useDashboardLayout";
import type {
  DashboardPresetId,
  WidgetCategory,
  WidgetId,
  WidgetLayoutItem,
  WidgetSpan,
} from "../../types/dashboard";

const props = defineProps<{
  open: boolean;
  layout: WidgetLayoutItem[];
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "toggle", id: WidgetId, enabled: boolean): void;
  (e: "set-span", id: WidgetId, span: WidgetSpan): void;
  (e: "preset", preset: DashboardPresetId): void;
}>();

const categories: { key: WidgetCategory; title: string }[] = [
  { key: "speed", title: "速度与手感效率" },
  { key: "neural", title: "神经网络引擎遥测" },
  { key: "compare", title: "横向对比与里程碑" },
];

function layoutOf(id: WidgetId): WidgetLayoutItem {
  return (
    props.layout.find((x) => x.id === id) ?? {
      id,
      enabled: true,
      span: WIDGET_META_MAP[id].defaultSpan,
    }
  );
}

function spanLabel(s: WidgetSpan): string {
  if (s === 4) return "1/3";
  if (s === 6) return "1/2";
  if (s === 8) return "2/3";
  return "全宽";
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex justify-end bg-black/55"
      @click.self="emit('close')"
    >
      <aside
        class="flex h-full w-full max-w-[400px] flex-col border-l border-border-strong bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
      >
        <header class="flex h-11 shrink-0 items-center justify-between border-b border-border px-3.5">
          <div class="flex items-baseline gap-2">
            <h2 class="text-xs font-semibold text-text">自定义统计模块</h2>
            <span class="text-[11px] text-text-muted">// 12 面板</span>
          </div>
          <button
            type="button"
            class="rounded-[3px] p-1 text-text-muted hover:bg-bg-sunken hover:text-text"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <div class="border-b border-border bg-bg-sunken/70 px-3.5 py-2.5">
          <div class="mb-2 flex items-center justify-between text-[11px]">
            <span class="uppercase tracking-wider text-text-muted">预设布局</span>
            <button
              type="button"
              class="inline-flex items-center gap-1 text-primary hover:underline"
              @click="emit('preset', 'neural_full')"
            >
              <RotateCcw class="h-3 w-3" />
              全部开启
            </button>
          </div>
          <div class="grid grid-cols-3 gap-px overflow-hidden rounded-[3px] border border-border bg-border">
            <button
              type="button"
              class="bg-bg-panel px-2.5 py-2 text-left transition-colors hover:bg-primary-bg"
              @click="emit('preset', 'minimal')"
            >
              <div class="text-xs font-semibold text-text">极简日常</div>
              <div class="mt-0.5 text-[10px] text-text-muted">5 核心模块</div>
            </button>
            <button
              type="button"
              class="bg-bg-panel px-2.5 py-2 text-left transition-colors hover:bg-primary-bg"
              @click="emit('preset', 'efficiency')"
            >
              <div class="text-xs font-semibold text-text">效率监控</div>
              <div class="mt-0.5 text-[10px] text-text-muted">速度与双拼</div>
            </button>
            <button
              type="button"
              class="bg-bg-panel px-2.5 py-2 text-left transition-colors hover:bg-primary-bg"
              @click="emit('preset', 'neural_full')"
            >
              <div class="text-xs font-semibold text-text">引擎全景</div>
              <div class="mt-0.5 text-[10px] text-text-muted">12 模块全开</div>
            </button>
          </div>
        </div>

        <div class="flex-1 space-y-4 overflow-y-auto px-3.5 py-3">
          <div v-for="cat in categories" :key="cat.key" class="space-y-1.5">
            <div class="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
              {{ cat.title }}
            </div>
            <div class="divide-y divide-border overflow-hidden rounded-[3px] border border-border bg-bg-panel">
              <div
                v-for="meta in WIDGET_CATALOG.filter((m) => m.category === cat.key)"
                :key="meta.id"
                class="flex items-start justify-between gap-3 px-3 py-2"
              >
                <div class="min-w-0 flex-1">
                  <div class="text-xs font-medium text-text">
                    {{ meta.title }}
                  </div>
                  <p class="mt-0.5 text-[11px] leading-snug text-text-muted">
                    {{ meta.description }}
                  </p>
                  <div
                    v-if="layoutOf(meta.id).enabled && meta.allowedSpans.length > 1"
                    class="mt-1.5 flex items-center gap-1"
                  >
                    <span class="text-[10px] text-text-muted">栏宽:</span>
                    <button
                      v-for="sp in meta.allowedSpans"
                      :key="sp"
                      type="button"
                      class="rounded-[2px] border px-1.5 py-px text-[10px] transition-colors"
                      :class="
                        layoutOf(meta.id).span === sp
                          ? 'border-primary bg-primary-bg text-primary'
                          : 'border-border bg-bg-sunken text-text-muted hover:text-text'
                      "
                      @click="emit('set-span', meta.id, sp)"
                    >
                      {{ spanLabel(sp) }}
                    </button>
                  </div>
                </div>
                <ToggleSwitch
                  :model-value="layoutOf(meta.id).enabled"
                  :label="meta.title"
                  @update:model-value="(v) => emit('toggle', meta.id, v)"
                />
              </div>
            </div>
          </div>
        </div>
      </aside>
    </div>
  </Teleport>
</template>
