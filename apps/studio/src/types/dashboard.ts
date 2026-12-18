/** 自定义模块化统计仪表板的组件注册、列宽与布局预设类型定义。 */

export type WidgetId =
  | "speed_kpi"
  | "efficiency_kpi"
  | "neural_kpi"
  | "daily_trend"
  | "margin_confidence"
  | "latency_histogram"
  | "sentence_length"
  | "source_breakdown"
  | "hourly_heatmap"
  | "model_compare"
  | "scheme_compare"
  | "milestone_export";

export type WidgetCategory = "speed" | "neural" | "compare";

export type WidgetSpan = 4 | 6 | 8 | 12;

export interface WidgetMeta {
  id: WidgetId;
  title: string;
  description: string;
  category: WidgetCategory;
  defaultSpan: WidgetSpan;
  allowedSpans: WidgetSpan[];
}

export interface WidgetLayoutItem {
  id: WidgetId;
  enabled: boolean;
  span: WidgetSpan;
}

export type DashboardPresetId = "minimal" | "efficiency" | "neural_full";

export interface StudioUiPrefs {
  theme: "dark" | "light";
  dashboard_layout: WidgetLayoutItem[];
  minimize_to_tray?: boolean;
  autostart_tray?: boolean;
  fcitx5_fluent_ui_enabled?: boolean;
  fcitx5_fluent_ui_theme?: "auto" | "dark" | "light";
  fcitx5_fluent_ui_font_size?: number;
  fcitx5_fluent_ui_reduced_motion?: boolean;
}

export interface ServiceStatusSnapshot {
  platform: string;
  manager: string;
  runtime_online: boolean;
  runtime_service_installed: boolean;
  runtime_service_enabled: boolean;
  background_updater_active: boolean;
  update_poll_interval_secs: number;
  runtime_bin: string;
  ctl_bin: string;
}
