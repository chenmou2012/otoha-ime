/** 可自定义统计仪表板布局管理：12 个独立统计模块的开关、拖拽排序、宽窄切换、3 套预设与持久化。 */

import { computed, ref } from "vue";
import { api, isTauriEnv } from "./useApi";
import { useTheme } from "./useTheme";
import type {
  DashboardPresetId,
  StudioUiPrefs,
  WidgetId,
  WidgetLayoutItem,
  WidgetMeta,
  WidgetSpan,
} from "../types/dashboard";

export const WIDGET_CATALOG: WidgetMeta[] = [
  {
    id: "speed_kpi",
    title: "打字与击键速度",
    description: "CPM（字/分）、KPM（键/分）以及 10 秒滑窗峰值爆发速率",
    category: "speed",
    defaultSpan: 4,
    allowedSpans: [4, 6, 12],
  },
  {
    id: "efficiency_kpi",
    title: "码长与手感效率",
    description: "平均码长（键/字）、退格回改率、Esc 放弃率与标点一键顶屏率",
    category: "speed",
    defaultSpan: 4,
    allowedSpans: [4, 6, 12],
  },
  {
    id: "neural_kpi",
    title: "神经引擎核心指标",
    description: "整句首选命中率、神经辅助率、LRU 缓存命中与多路径切分占比",
    category: "neural",
    defaultSpan: 4,
    allowedSpans: [4, 6, 12],
  },
  {
    id: "daily_trend",
    title: "每日输入与命中趋势",
    description: "按日统计上屏字数、首选命中率与平均 CPM 折线/柱状图",
    category: "speed",
    defaultSpan: 8,
    allowedSpans: [6, 8, 12],
  },
  {
    id: "source_breakdown",
    title: "候选取词来源构成",
    description: "首选整句、备选轮换、词组前缀、自定义短语、实用工具与经典词库占比",
    category: "neural",
    defaultSpan: 4,
    allowedSpans: [4, 6, 12],
  },
  {
    id: "margin_confidence",
    title: "神经置信度与轮换漏斗",
    description: "Top1–Top2 分差直方图、低分差 ⇥ 提示触发与 Tab 轮换救回率",
    category: "neural",
    defaultSpan: 6,
    allowedSpans: [6, 8, 12],
  },
  {
    id: "latency_histogram",
    title: "推理延迟与剪枝省算力",
    description: "12 桶延迟直方图、P50/P90/P95/P99 分位仪与自适应 Beam 剪枝节流率",
    category: "neural",
    defaultSpan: 6,
    allowedSpans: [6, 8, 12],
  },
  {
    id: "sentence_length",
    title: "输入句长分布",
    description: "1 字、2 字、3 字、4–6 字、7–12 字与 13+ 字长句占比分布",
    category: "speed",
    defaultSpan: 6,
    allowedSpans: [4, 6, 12],
  },
  {
    id: "hourly_heatmap",
    title: "24 小时活跃节律",
    description: "全天各时段输入字数热力分布矩阵",
    category: "speed",
    defaultSpan: 6,
    allowedSpans: [6, 8, 12],
  },
  {
    id: "model_compare",
    title: "模型包个人实测对比",
    description: "不同本地模型包在真实日常输入中的命中率、分差与延迟横评",
    category: "compare",
    defaultSpan: 6,
    allowedSpans: [6, 12],
  },
  {
    id: "scheme_compare",
    title: "全拼与双拼效率横评",
    description: "全拼与各套双拼方案的真实 CPM、KPM、平均码长与首选率对比",
    category: "compare",
    defaultSpan: 6,
    allowedSpans: [6, 12],
  },
  {
    id: "milestone_export",
    title: "活跃里程碑与脱敏导出",
    description: "累计活跃天数、连续打字天数及纯数值 JSON/CSV 脱敏报表导出",
    category: "compare",
    defaultSpan: 12,
    allowedSpans: [6, 12],
  },
];

export const WIDGET_META_MAP: Record<WidgetId, WidgetMeta> = Object.fromEntries(
  WIDGET_CATALOG.map((m) => [m.id, m]),
) as Record<WidgetId, WidgetMeta>;

function buildPreset(preset: DashboardPresetId): WidgetLayoutItem[] {
  const enableSets: Record<DashboardPresetId, Set<WidgetId>> = {
    minimal: new Set([
      "speed_kpi",
      "efficiency_kpi",
      "neural_kpi",
      "daily_trend",
      "source_breakdown",
    ]),
    efficiency: new Set([
      "speed_kpi",
      "efficiency_kpi",
      "neural_kpi",
      "daily_trend",
      "sentence_length",
      "hourly_heatmap",
      "scheme_compare",
      "milestone_export",
    ]),
    neural_full: new Set(WIDGET_CATALOG.map((w) => w.id)),
  };
  const set = enableSets[preset];
  return WIDGET_CATALOG.map((w) => ({
    id: w.id,
    enabled: set.has(w.id),
    span: w.defaultSpan,
  }));
}

const STORAGE_LAYOUT_KEY = "otoha.studio.dashboard.layout.v2";
const LEGACY_MIGRATION_FLAG = "otoha.studio.dashboard.migrated.minimal.v2";

function normalizeLayout(raw: WidgetLayoutItem[] | null | undefined): WidgetLayoutItem[] {
  if (!Array.isArray(raw) || raw.length === 0) {
    return buildPreset("minimal");
  }
  const seen = new Set<WidgetId>();
  const out: WidgetLayoutItem[] = [];
  for (const item of raw) {
    const meta = WIDGET_META_MAP[item.id];
    if (!meta || seen.has(item.id)) continue;
    seen.add(item.id);
    const span = meta.allowedSpans.includes(item.span) ? item.span : meta.defaultSpan;
    out.push({ id: item.id, enabled: Boolean(item.enabled), span });
  }
  for (const meta of WIDGET_CATALOG) {
    if (!seen.has(meta.id)) {
      out.push({ id: meta.id, enabled: false, span: meta.defaultSpan });
    }
  }
  return out;
}

const layout = ref<WidgetLayoutItem[]>(loadLocalFallback());
const minimizeToTray = ref(false);
const autostartTray = ref(false);
const fluentUiEnabled = ref(true);
const fluentUiTheme = ref<"auto" | "dark" | "light">("auto");
const fluentUiFontSize = ref(17.5);
const fluentUiReducedMotion = ref(false);
const initialized = ref(false);

function loadLocalFallback(): WidgetLayoutItem[] {
  try {
    const raw = localStorage.getItem(STORAGE_LAYOUT_KEY);
    if (raw) return normalizeLayout(JSON.parse(raw));
  } catch {
    // 忽略损坏的本地缓存
  }
  return buildPreset("minimal");
}

function detectPreset(items: WidgetLayoutItem[]): DashboardPresetId | "custom" {
  const enabled = items.filter((i) => i.enabled).map((i) => i.id);
  const minimalIds = buildPreset("minimal")
    .filter((i) => i.enabled)
    .map((i) => i.id);
  if (
    enabled.length === minimalIds.length &&
    minimalIds.every((id) => enabled.includes(id))
  ) {
    return "minimal";
  }
  if (enabled.length === WIDGET_CATALOG.length) {
    return "neural_full";
  }
  const effIds = buildPreset("efficiency")
    .filter((i) => i.enabled)
    .map((i) => i.id);
  if (enabled.length === effIds.length && effIds.every((id) => enabled.includes(id))) {
    return "efficiency";
  }
  return "custom";
}

export function useDashboardLayout() {
  const { theme, setTheme } = useTheme();

  const persist = async (throwOnError = false) => {
    try {
      localStorage.setItem(STORAGE_LAYOUT_KEY, JSON.stringify(layout.value));
      localStorage.setItem(LEGACY_MIGRATION_FLAG, "1");
    } catch {
      // 忽略
    }
    if (isTauriEnv()) {
      const prefs: StudioUiPrefs = {
        theme: theme.value,
        dashboard_layout: layout.value,
        minimize_to_tray: minimizeToTray.value,
        autostart_tray: autostartTray.value,
        fcitx5_fluent_ui_enabled: fluentUiEnabled.value,
        fcitx5_fluent_ui_theme: fluentUiTheme.value,
        fcitx5_fluent_ui_font_size: fluentUiFontSize.value,
        fcitx5_fluent_ui_reduced_motion: fluentUiReducedMotion.value,
      };
      try {
        await api.saveStudioUiPrefs(prefs);
      } catch (e) {
        if (throwOnError) throw e;
      }
    }
  };

  const hydrateFromDisk = async () => {
    if (initialized.value) return;
    initialized.value = true;
    if (!isTauriEnv()) return;
    try {
      const prefs = await api.loadStudioUiPrefs();
      if (prefs) {
        if (prefs.theme === "dark" || prefs.theme === "light") {
          setTheme(prefs.theme);
        }
        minimizeToTray.value = Boolean(prefs.minimize_to_tray);
        autostartTray.value = Boolean(prefs.autostart_tray);
        if (typeof prefs.fcitx5_fluent_ui_enabled === "boolean") {
          fluentUiEnabled.value = prefs.fcitx5_fluent_ui_enabled;
        }
        if (
          prefs.fcitx5_fluent_ui_theme === "auto" ||
          prefs.fcitx5_fluent_ui_theme === "dark" ||
          prefs.fcitx5_fluent_ui_theme === "light"
        ) {
          fluentUiTheme.value = prefs.fcitx5_fluent_ui_theme;
        }
        if (
          typeof prefs.fcitx5_fluent_ui_font_size === "number" &&
          Number.isFinite(prefs.fcitx5_fluent_ui_font_size)
        ) {
          fluentUiFontSize.value = Math.min(26, Math.max(12, Math.round(prefs.fcitx5_fluent_ui_font_size * 2) / 2));
        }
        if (typeof prefs.fcitx5_fluent_ui_reduced_motion === "boolean") {
          fluentUiReducedMotion.value = prefs.fcitx5_fluent_ui_reduced_motion;
        }
        const alreadyMigrated = localStorage.getItem(LEGACY_MIGRATION_FLAG) === "1";
        if (!alreadyMigrated) {
          // 激进迁移旧版 12 模块默认布局至精简 5 模块，仅执行一次并立即落盘
          layout.value = buildPreset("minimal");
          await persist();
        } else if (Array.isArray(prefs.dashboard_layout)) {
          layout.value = normalizeLayout(prefs.dashboard_layout);
          localStorage.setItem(STORAGE_LAYOUT_KEY, JSON.stringify(layout.value));
        }
      }
    } catch {
      // 首次启动尚无 studio_ui.json 属正常现象
    }
  };

  const visibleWidgets = computed(() => layout.value.filter((item) => item.enabled));
  const activePreset = computed(() => detectPreset(layout.value));

  const toggleWidget = (id: WidgetId) => {
    const target = layout.value.find((x) => x.id === id);
    if (!target) return;
    target.enabled = !target.enabled;
    void persist();
  };

  const setWidgetEnabled = (id: WidgetId, enabled: boolean) => {
    const target = layout.value.find((x) => x.id === id);
    if (!target) return;
    target.enabled = enabled;
    void persist();
  };

  const cycleWidgetSpan = (id: WidgetId) => {
    const target = layout.value.find((x) => x.id === id);
    if (!target) return;
    const allowed = WIDGET_META_MAP[id].allowedSpans;
    const idx = allowed.indexOf(target.span);
    target.span = allowed[(idx + 1) % allowed.length];
    void persist();
  };

  const setWidgetSpan = (id: WidgetId, span: WidgetSpan) => {
    const target = layout.value.find((x) => x.id === id);
    if (!target) return;
    if (WIDGET_META_MAP[id].allowedSpans.includes(span)) {
      target.span = span;
      void persist();
    }
  };

  const moveWidget = (fromId: WidgetId, toId: WidgetId) => {
    if (fromId === toId) return;
    const fromIdx = layout.value.findIndex((x) => x.id === fromId);
    const toIdx = layout.value.findIndex((x) => x.id === toId);
    if (fromIdx < 0 || toIdx < 0) return;
    const next = [...layout.value];
    const [moved] = next.splice(fromIdx, 1);
    next.splice(toIdx, 0, moved);
    layout.value = next;
    void persist();
  };

  const applyPreset = (preset: DashboardPresetId) => {
    layout.value = buildPreset(preset);
    void persist();
  };

  const setMinimizeToTray = async (enabled: boolean) => {
    const prev = minimizeToTray.value;
    minimizeToTray.value = enabled;
    try {
      await persist(true);
    } catch (e) {
      minimizeToTray.value = prev;
      throw e;
    }
  };

  const setAutostartTray = async (enabled: boolean) => {
    const prevAutostart = autostartTray.value;
    const prevMinimize = minimizeToTray.value;
    autostartTray.value = enabled;
    if (enabled) {
      minimizeToTray.value = true;
    }
    try {
      await persist(true);
    } catch (e) {
      autostartTray.value = prevAutostart;
      minimizeToTray.value = prevMinimize;
      throw e;
    }
  };

  const setFluentUiPrefs = async (patch: {
    enabled?: boolean;
    themeMode?: "auto" | "dark" | "light";
    fontSize?: number;
    reducedMotion?: boolean;
  }) => {
    const prev = {
      enabled: fluentUiEnabled.value,
      themeMode: fluentUiTheme.value,
      fontSize: fluentUiFontSize.value,
      reducedMotion: fluentUiReducedMotion.value,
    };
    if (patch.enabled !== undefined) fluentUiEnabled.value = patch.enabled;
    if (patch.themeMode !== undefined) fluentUiTheme.value = patch.themeMode;
    if (patch.fontSize !== undefined) {
      fluentUiFontSize.value = Math.min(22, Math.max(12, Math.round(patch.fontSize)));
    }
    if (patch.reducedMotion !== undefined) fluentUiReducedMotion.value = patch.reducedMotion;
    try {
      await persist(true);
    } catch (e) {
      fluentUiEnabled.value = prev.enabled;
      fluentUiTheme.value = prev.themeMode;
      fluentUiFontSize.value = prev.fontSize;
      fluentUiReducedMotion.value = prev.reducedMotion;
      throw e;
    }
  };

  return {
    layout,
    minimizeToTray,
    autostartTray,
    fluentUiEnabled,
    fluentUiTheme,
    fluentUiFontSize,
    fluentUiReducedMotion,
    visibleWidgets,
    activePreset,
    hydrateFromDisk,
    persist,
    setMinimizeToTray,
    setAutostartTray,
    setFluentUiPrefs,
    toggleWidget,
    setWidgetEnabled,
    cycleWidgetSpan,
    setWidgetSpan,
    moveWidget,
    applyPreset,
  };
}
