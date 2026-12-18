<script setup lang="ts">
/** 自定义模块化统计仪表板：12 个终端遥测面板，支持时间窗、拖拽排序、宽窄切换与模块化定制。 */
import { ref } from "vue";
import {
  Check,
  Move,
  RefreshCw,
  RotateCcw,
  Share2,
  SlidersHorizontal,
} from "lucide-vue-next";
import PageHeader from "../components/ui/PageHeader.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import WidgetShell from "../components/dashboard/WidgetShell.vue";
import DashboardCustomizer from "../components/dashboard/DashboardCustomizer.vue";
import ShareCardModal from "../components/dashboard/ShareCardModal.vue";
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
  runtimeVersion?: string;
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
const shareCardOpen = ref(false);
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
      return `${report.overview.chars_total.toLocaleString()} 字`;
    case "efficiency_kpi":
      return `${report.overview.keystrokes_total.toLocaleString()} 键`;
    case "neural_kpi":
      return `${report.overview.predict_calls.toLocaleString()} 次预测`;
    case "margin_confidence":
      return `平均分差 ${report.overview.avg_margin.toFixed(2)}`;
    case "latency_histogram":
      return `平均 ${report.overview.avg_latency_ms.toFixed(1)} ms`;
    case "source_breakdown": {
      const s = report.sources;
      const total =
        s.otoha_top1 + s.otoha_alt + s.otoha_word + s.user_phrase + s.utility + s.rime_fallback;
      return `${total.toLocaleString()} 句`;
    }
    case "daily_trend":
      return `${report.daily.length} 天`;
    case "model_compare":
      return `${report.models.length} 个模型`;
    case "scheme_compare":
      return `${report.schemes.length} 套方案`;
    default:
      return undefined;
  }
}
</script>

<template>
  <div class="space-y-5">
    <PageHeader
      title="统计概览"
      description="纯本地脱敏统计，绝不记录输入的汉字或拼音内容"
    >
      <template #actions>
        <SegmentedControl
          :model-value="range"
          :options="rangeOptions"
          :disabled="!online"
          @update:model-value="(r) => emit('update:range', r)"
        />

        <button
          type="button"
          :disabled="!online || !report"
          class="otoha-btn-secondary px-3 py-1.5 text-xs"
          @click="shareCardOpen = true"
        >
          <Share2 class="h-3.5 w-3.5" />
          分享
        </button>

        <button
          type="button"
          class="otoha-btn-secondary px-3 py-1.5 text-xs"
          @click="customizerOpen = true"
        >
          <SlidersHorizontal class="h-3.5 w-3.5" />
          自定义
        </button>

        <button
          type="button"
          :title="editMode ? '完成排序' : '调整卡片顺序与栏宽'"
          class="h-8 w-8 p-0 text-xs"
          :class="editMode ? 'otoha-btn-primary' : 'otoha-btn-secondary'"
          @click="editMode = !editMode"
        >
          <Check v-if="editMode" class="h-3.5 w-3.5" />
          <Move v-else class="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          :disabled="loading || !online"
          title="刷新统计"
          class="otoha-btn-secondary h-8 w-8 p-0"
          @click="emit('refresh')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
        </button>
      </template>
    </PageHeader>

    <!-- 统计未开启提示条 -->
    <div
      v-if="online && !statsEnabled"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[10px] border border-warning/35 bg-warning-bg px-4 py-2.5 text-xs"
    >
      <span class="font-medium text-warning">本地零明文统计已暂停</span>
      <button
        type="button"
        class="otoha-btn-secondary px-3 py-1 text-xs text-warning"
        @click="emit('enable-stats')"
      >
        恢复统计
      </button>
    </div>

    <!-- 编辑模式提示条 -->
    <div
      v-if="editMode"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[10px] border border-primary/30 bg-primary-bg px-4 py-2.5 text-xs text-primary"
    >
      <span class="font-medium">拖动卡片可调整顺序，右上角可切换宽窄或隐藏</span>
      <button
        type="button"
        class="otoha-btn-secondary px-2.5 py-1 text-xs text-primary"
        @click="applyPreset('minimal')"
      >
        <RotateCcw class="h-3 w-3" />
        恢复精简默认
      </button>
    </div>

    <!-- 离线 / 加载 / 空布局 -->
    <div
      v-if="!online"
      class="panel-surface px-4 py-12 text-center text-xs text-text-muted"
    >
      <div class="text-sm font-semibold text-error">本地推理服务未运行</div>
      <div class="mt-1">可点击右上角「拉起」按钮，或前往「系统诊断」排查</div>
    </div>

    <div
      v-else-if="!report"
      class="panel-surface px-4 py-12 text-center text-xs text-text-muted"
    >
      正在加载本地统计数据…
    </div>

    <div
      v-else-if="visibleWidgets.length === 0"
      class="panel-surface flex flex-col items-center gap-3 px-4 py-12 text-xs text-text-muted"
    >
      <div class="text-sm font-medium text-text-secondary">当前未启用任何统计卡片</div>
      <div class="flex items-center gap-2">
        <button
          type="button"
          class="otoha-btn-primary px-3.5 py-1.5 text-xs"
          @click="customizerOpen = true"
        >
          选择模块
        </button>
        <button
          type="button"
          class="otoha-btn-secondary px-3.5 py-1.5 text-xs"
          @click="applyPreset('minimal')"
        >
          恢复精简 5 模块
        </button>
      </div>
    </div>

    <!-- 12 列控制面统计网格 -->
    <div v-else class="grid grid-cols-12 gap-3.5">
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
          @share-card="shareCardOpen = true"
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

    <ShareCardModal
      :open="shareCardOpen"
      :report="report"
      :range="range"
      :runtime-version="runtimeVersion ?? ''"
      @close="shareCardOpen = false"
      @update:range="(r) => emit('update:range', r)"
    />
  </div>
</template>
