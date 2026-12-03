<script setup lang="ts">
/** 每日输入字数与首选命中率/CPM 双轴趋势图（坐标轴文字与 SVG 图形分离，避免缩放拉伸）。 */
import { computed, ref } from "vue";
import type { DailyPoint } from "../../types/runtime";

const props = defineProps<{ daily: DailyPoint[] }>();
const overlay = ref<"top1" | "cpm">("top1");
const hovered = ref<number | null>(null);

const maxChars = computed(() => Math.max(10, ...props.daily.map((d) => d.chars)));
const maxCpm = computed(() => Math.max(40, ...props.daily.map((d) => d.cpm)));

const points = computed(() => {
  const n = props.daily.length;
  if (n === 0) return [];
  const step = 100 / n;
  const bw = Math.min(step * 0.56, 7.5);
  return props.daily.map((d, i) => {
    const cx = step * (i + 0.5);
    const barPct = Math.max(1.5, (d.chars / maxChars.value) * 100);
    const lineRatio =
      overlay.value === "top1"
        ? Math.min(100, d.top1_hit_rate_pct) / 100
        : Math.min(maxCpm.value, d.cpm) / maxCpm.value;
    const ly = 100 - lineRatio * 100;
    return {
      x: cx - bw / 2,
      cx,
      w: bw,
      barY: 100 - barPct,
      barH: barPct,
      ly,
      point: d,
    };
  });
});

const linePath = computed(() => {
  if (points.value.length < 2) return "";
  return points.value
    .map((p, i) => `${i === 0 ? "M" : "L"}${p.cx.toFixed(2)},${p.ly.toFixed(2)}`)
    .join(" ");
});

const labelStep = computed(() => Math.max(1, Math.ceil(props.daily.length / 7)));
</script>

<template>
  <div class="space-y-2">
    <div class="flex flex-wrap items-center justify-between gap-2 text-[11px]">
      <div class="flex items-center gap-3 text-text-secondary">
        <span class="inline-flex items-center gap-1.5">
          <span class="h-2 w-2 bg-primary/70" />
          上屏字数
        </span>
        <span class="inline-flex items-center gap-1.5">
          <span class="h-[1.5px] w-3 bg-signal" />
          {{ overlay === "top1" ? "首选命中率 (%)" : "速度 (字/分)" }}
        </span>
      </div>

      <div class="inline-flex divide-x divide-border overflow-hidden rounded-[3px] border border-border bg-bg-sunken">
        <button
          type="button"
          class="px-2 py-0.5 text-[11px] transition-colors"
          :class="
            overlay === 'top1'
              ? 'bg-primary-bg font-semibold text-primary'
              : 'text-text-muted hover:text-text'
          "
          @click="overlay = 'top1'"
        >
          命中率
        </button>
        <button
          type="button"
          class="px-2 py-0.5 text-[11px] transition-colors"
          :class="
            overlay === 'cpm'
              ? 'bg-primary-bg font-semibold text-primary'
              : 'text-text-muted hover:text-text'
          "
          @click="overlay = 'cpm'"
        >
          CPM
        </button>
      </div>
    </div>

    <div
      v-if="daily.length === 0"
      class="flex h-[168px] items-center justify-center border border-dashed border-border text-xs text-text-muted"
    >
      所选时间范围内暂无每日统计记录
    </div>

    <div v-else class="space-y-1.5">
      <div class="flex items-stretch gap-2">
        <!-- 左侧 Y 轴刻度 -->
        <div class="flex w-9 shrink-0 flex-col justify-between py-0.5 text-right text-[10px] text-text-muted">
          <span>{{ maxChars }}</span>
          <span>{{ Math.round(maxChars / 2) }}</span>
          <span>0</span>
        </div>

        <!-- 图形主区（SVG 仅绘制柱、线与虚线网格；圆点使用 HTML 保证永不拉伸变形） -->
        <div class="relative h-[156px] min-w-0 flex-1 border-y border-border-subtle">
          <svg
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            class="h-full w-full select-none overflow-visible"
          >
            <line x1="0" x2="100" y1="33.3" y2="33.3" stroke="var(--c-border-subtle)" stroke-dasharray="2 2" vector-effect="non-scaling-stroke" />
            <line x1="0" x2="100" y1="66.6" y2="66.6" stroke="var(--c-border-subtle)" stroke-dasharray="2 2" vector-effect="non-scaling-stroke" />

            <rect
              v-for="(p, idx) in points"
              :key="'bar-' + p.point.day"
              :x="p.x"
              :y="p.barY"
              :width="p.w"
              :height="p.barH"
              :fill="hovered === idx ? 'var(--c-primary)' : 'color-mix(in oklab, var(--c-primary) 50%, transparent)'"
            />

            <path
              v-if="linePath"
              :d="linePath"
              fill="none"
              stroke="var(--c-signal)"
              stroke-width="1.6"
              stroke-linejoin="round"
              vector-effect="non-scaling-stroke"
            />
          </svg>

          <!-- 交互热区与等比折线节点 -->
          <div class="pointer-events-none absolute inset-0">
            <span
              v-for="(p, idx) in points"
              :key="'dot-' + p.point.day"
              class="absolute -translate-x-1/2 -translate-y-1/2 rounded-full border border-bg-panel bg-signal transition-transform"
              :class="hovered === idx ? 'h-2.5 w-2.5' : 'h-1.5 w-1.5'"
              :style="{ left: `${p.cx}%`, top: `${p.ly}%` }"
            />
          </div>

          <div
            class="absolute inset-0 grid"
            :style="{ gridTemplateColumns: `repeat(${points.length}, minmax(0, 1fr))` }"
          >
            <div
              v-for="(p, idx) in points"
              :key="'hit-' + p.point.day"
              class="h-full cursor-crosshair"
              @mouseenter="hovered = idx"
              @mouseleave="hovered = null"
            />
          </div>
        </div>

        <!-- 右侧 Y 轴刻度 -->
        <div class="flex w-9 shrink-0 flex-col justify-between py-0.5 text-left text-[10px] text-signal">
          <span>{{ overlay === "top1" ? "100%" : Math.round(maxCpm) }}</span>
          <span>{{ overlay === "top1" ? "50%" : Math.round(maxCpm / 2) }}</span>
          <span class="text-text-muted">0</span>
        </div>
      </div>

      <!-- X 轴日期刻度（与上方柱体网格严格等列居中对齐） -->
      <div
        class="mx-11 grid text-center text-[10px] text-text-muted"
        :style="{ gridTemplateColumns: `repeat(${points.length}, minmax(0, 1fr))` }"
      >
        <span
          v-for="(p, idx) in points"
          :key="'lbl-' + p.point.day"
          class="truncate"
        >
          {{ idx === 0 || idx === points.length - 1 || idx % labelStep === 0 ? p.point.day.slice(5) : "" }}
        </span>
      </div>

      <!-- 底部明细读数行 -->
      <div class="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle pt-1.5 text-[11px] text-text-muted">
        <template v-if="hovered !== null && points[hovered]">
          <span class="font-semibold text-text">{{ points[hovered].point.day }}</span>
          <span>{{ points[hovered].point.chars }} 字 / {{ points[hovered].point.commits }} 句</span>
          <span class="text-signal">首选 {{ points[hovered].point.top1_hit_rate_pct.toFixed(1) }}%</span>
          <span class="text-primary">{{ points[hovered].point.cpm.toFixed(1) }} 字/分</span>
          <span>延迟 {{ points[hovered].point.avg_latency_ms.toFixed(2) }} ms</span>
        </template>
        <template v-else>
          <span>悬停柱体查看单日明细</span>
          <span>共 {{ daily.length }} 天样本</span>
        </template>
      </div>
    </div>
  </div>
</template>
