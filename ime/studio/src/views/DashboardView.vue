<script setup lang="ts">
/** 自定义模块化统计仪表板：12 个终端遥测面板，支持时间窗、拖拽排序、宽窄切换与模块化定制。 */
import { ref } from "vue";
import {
  Check,
  Move,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
} from "lucide-vue-next";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import WidgetShell from "../components/dashboard/WidgetShell.vue";
import DashboardCustomizer from "../components/dashboard/DashboardCustomizer.vue";
import SpeedKpiWidget from "../components/dashboard/SpeedKpiWidget.vue";
import EfficiencyKpiWidget from "../components/dashboard/EfficiencyKpiWidget.vue";
import NeuralKpiWidget from "../components/dashboard/NeuralKpiWidget.vue";
import DailyTrendWidget from "../components/dashboard/DailyTrendWidget.vue";
import SourceBreakdownWidget from "../components/dashboard/SourceBreakdownWidget.vue";
import MarginConfidenceWidget from "../components/dashboard/MarginConfidenceWidget.vue";
import LatencyHistogramWidget from "../components/dashboard/LatencyHistogramWidget.vue";
import SentenceLengthWidget from "../components/dashboard/SentenceLengthWidget.vue";
import HourlyHeatmapWidget from "../components/dashboard/HourlyHeatmapWidget.vue";
import ModelCompareWidget from "../components/dashboard/ModelCompareWidget.vue";
import SchemeCompareWidget from "../components/dashboard/SchemeCompareWidget.vue";
import MilestoneExportWidget from "../components/dashboard/MilestoneExportWidget.vue";
import {
  WIDGET_META_MAP,
  useDashboardLayout,
} from "../composables/useDashboardLayout";
import type { StatsRange, StatsReport } from "../types/runtime";
import type { WidgetId } from "../types/dashboard";

defineProps<{
  report: StatsReport | null;
  range: StatsRange;
  loading: boolean;
  statsEnabled: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "update:range", range: StatsRange): void;
  (e: "refresh"): void;
  (e: "enable-stats"): void;
  (e: "export", format: "json" | "csv"): void;
  (e: "reset"): void;
}>();

const {
  layout,
  visibleWidgets,
  setWidgetEnabled,
  cycleWidgetSpan,
  setWidgetSpan,
  moveWidget,
  applyPreset,
} = useDashboardLayout();

const editMode = ref(false);
const customizerOpen = ref(false);
const draggingId = ref<WidgetId | null>(null);
const dragOverId = ref<WidgetId | null>(null);

const FLUSH_WIDGETS = new Set<WidgetId>([
  "speed_kpi",
  "efficiency_kpi",
  "neural_kpi",
  "source_breakdown",
  "margin_confidence",
  "latency_histogram",
  "model_compare",
  "scheme_compare",
  "milestone_export",
]);

const rangeOptions: { value: StatsRange; label: string }[] = [
  { value: "today", label: "今日" },
  { value: "7d", label: "7 天" },
  { value: "30d", label: "30 天" },
  { value: "all", label: "全部" },
];

function handleDragStart(id: WidgetId) {
  draggingId.value = id;
}

function handleDragOver(id: WidgetId) {
  if (!draggingId.value || draggingId.value === id) return;
  dragOverId.value = id;
  moveWidget(draggingId.value, id);
}

function handleDragEnd() {
  draggingId.value = null;
  dragOverId.value = null;
}

function subtitleFor(id: WidgetId, report: StatsReport | null): string | undefined {
  if (!report) return undefined;
  switch (id) {
    case "speed_kpi":
      return `${report.overview.chars_total.toLocaleString()} chars`;
    case "efficiency_kpi":
      return `${report.overview.keystrokes_total.toLocaleString()} keys`;
    case "neural_kpi":
      return `${report.overview.predict_calls.toLocaleString()} calls`;
    case "margin_confidence":
      return `avg ${report.overview.avg_margin.toFixed(2)}`;
    case "latency_histogram":
      return `avg ${report.overview.avg_latency_ms.toFixed(1)}ms`;
    case "model_compare":
      return `${report.models.length} packs`;
    case "scheme_compare":
      return `${report.schemes.length} schemes`;
    default:
      return undefined;
  }
}
</script>

<template>
  <div class="space-y-3">
    <!-- 紧凑 NOJ 命令页头 -->
    <div class="flex flex-wrap items-center justify-between gap-2.5 border-b border-border pb-2.5">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[17px] font-bold text-text">统计仪表板</h1>
        <span class="hidden text-xs text-text-muted sm:inline">
          // 零明文遥测 · {{ visibleWidgets.length }}/12 模块
        </span>
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <SegmentedControl
          :model-value="range"
          :options="rangeOptions"
          :disabled="!online"
          @update:model-value="(r) => emit('update:range', r)"
        />

        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-[3px] border px-2.5 py-1 text-xs transition-colors"
          :class="
            editMode
              ? 'border-primary bg-primary-bg font-semibold text-primary'
              : 'border-border bg-bg-panel text-text-secondary hover:border-border-strong hover:text-text'
          "
          @click="editMode = !editMode"
        >
          <Check v-if="editMode" class="h-3 w-3" />
          <Move v-else class="h-3 w-3" />
          {{ editMode ? "完成排序" : "布局" }}
        </button>

        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-[3px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary transition-colors hover:border-border-strong hover:text-text"
          @click="customizerOpen = true"
        >
          <SlidersHorizontal class="h-3 w-3" />
          模块
        </button>

        <button
          type="button"
          :disabled="loading || !online"
          title="刷新统计"
          class="inline-flex items-center justify-center rounded-[3px] border border-border bg-bg-panel p-1.5 text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('refresh')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
        </button>
      </div>
    </div>

    <!-- 统计未开启提示条 -->
    <div
      v-if="online && !statsEnabled"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[4px] border border-warning/40 bg-warning-bg px-3 py-2 text-xs"
    >
      <span class="text-warning">! 本地零明文统计采集已暂停</span>
      <button
        type="button"
        class="rounded-[3px] border border-warning/60 bg-bg-panel px-2 py-0.5 text-xs text-warning hover:bg-warning hover:text-text-on-color"
        @click="emit('enable-stats')"
      >
        恢复采集
      </button>
    </div>

    <!-- 编辑模式提示条 -->
    <div
      v-if="editMode"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[4px] border border-primary/40 bg-primary-bg px-3 py-1.5 text-xs text-primary"
    >
      <span>[EDIT] 拖动标题栏互换顺序，右上角可切换栏宽或移出模块</span>
      <button
        type="button"
        class="inline-flex items-center gap-1 rounded-[2px] border border-primary/45 bg-bg-panel px-2 py-0.5 text-[11px] text-primary hover:bg-primary hover:text-text-on-color"
        @click="applyPreset('neural_full')"
      >
        <RotateCcw class="h-3 w-3" />
        重置默认
      </button>
    </div>

    <!-- 离线 / 加载 / 空布局 -->
    <div
      v-if="!online"
      class="panel-surface px-4 py-10 text-center text-xs text-text-muted"
    >
      <div class="font-semibold text-error">[OFFLINE] OtohaRuntime 未响应</div>
      <div class="mt-1">请前往「系统诊断」或按 Ctrl+K 执行重启服务</div>
    </div>

    <div
      v-else-if="!report"
      class="panel-surface px-4 py-10 text-center text-xs text-text-muted"
    >
      loading stats.sqlite3 ...
    </div>

    <div
      v-else-if="visibleWidgets.length === 0"
      class="panel-surface flex flex-col items-center gap-2.5 px-4 py-10 text-xs text-text-muted"
    >
      <div>当前仪表板未启用任何统计模块</div>
      <div class="flex items-center gap-2">
        <button
          type="button"
          class="rounded-[3px] bg-primary px-3 py-1 font-semibold text-text-on-color"
          @click="customizerOpen = true"
        >
          选择模块
        </button>
        <button
          type="button"
          class="rounded-[3px] border border-border-strong bg-bg-sunken px-3 py-1 text-text-secondary hover:text-text"
          @click="applyPreset('neural_full')"
        >
          恢复默认 12 模块
        </button>
      </div>
    </div>

    <!-- 12 列终端遥测网格 -->
    <div v-else class="grid grid-cols-12 gap-3">
      <WidgetShell
        v-for="item in visibleWidgets"
        :key="item.id"
        :widget-id="item.id"
        :title="WIDGET_META_MAP[item.id].title"
        :subtitle="subtitleFor(item.id, report)"
        :span="item.span"
        :flush="FLUSH_WIDGETS.has(item.id)"
        :can-resize="WIDGET_META_MAP[item.id].allowedSpans.length > 1"
        :edit-mode="editMode"
        :dragging="draggingId === item.id"
        :drag-over="dragOverId === item.id"
        @cycle-span="cycleWidgetSpan"
        @hide="(id) => setWidgetEnabled(id, false)"
        @drag-start="handleDragStart"
        @drag-over="handleDragOver"
        @drag-end="handleDragEnd"
      >
        <SpeedKpiWidget
          v-if="item.id === 'speed_kpi'"
          :overview="report.overview"
        />
        <EfficiencyKpiWidget
          v-else-if="item.id === 'efficiency_kpi'"
          :overview="report.overview"
        />
        <NeuralKpiWidget
          v-else-if="item.id === 'neural_kpi'"
          :overview="report.overview"
        />
        <DailyTrendWidget
          v-else-if="item.id === 'daily_trend'"
          :daily="report.daily"
        />
        <SourceBreakdownWidget
          v-else-if="item.id === 'source_breakdown'"
          :sources="report.sources"
        />
        <MarginConfidenceWidget
          v-else-if="item.id === 'margin_confidence'"
          :overview="report.overview"
          :histogram="report.margin_histogram"
        />
        <LatencyHistogramWidget
          v-else-if="item.id === 'latency_histogram'"
          :overview="report.overview"
          :histogram="report.latency_histogram"
        />
        <SentenceLengthWidget
          v-else-if="item.id === 'sentence_length'"
          :histogram="report.length_histogram"
        />
        <HourlyHeatmapWidget
          v-else-if="item.id === 'hourly_heatmap'"
          :hourly="report.hourly"
        />
        <ModelCompareWidget
          v-else-if="item.id === 'model_compare'"
          :models="report.models"
        />
        <SchemeCompareWidget
          v-else-if="item.id === 'scheme_compare'"
          :schemes="report.schemes"
        />
        <MilestoneExportWidget
          v-else-if="item.id === 'milestone_export'"
          :overview="report.overview"
          @export="(fmt) => emit('export', fmt)"
          @reset="emit('reset')"
        />
      </WidgetShell>
    </div>

    <DashboardCustomizer
      :open="customizerOpen"
      :layout="layout"
      @close="customizerOpen = false"
      @toggle="setWidgetEnabled"
      @set-span="setWidgetSpan"
      @preset="applyPreset"
    />
  </div>
</template>
