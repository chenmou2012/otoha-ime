/** Otoha Studio 左侧导航分组与输入方案中文显示名常量。 */
import {
  Activity,
  Bell,
  BookOpen,
  Cpu,
  Keyboard,
  LayoutDashboard,
  SlidersHorizontal,
} from "lucide-vue-next";

export type NavTab =
  | "dashboard"
  | "schemes"
  | "lexicon"
  | "models"
  | "preferences"
  | "diagnostics"
  | "updates";

export interface NavItem {
  id: NavTab;
  label: string;
  code: string;
  group: string;
  icon: typeof LayoutDashboard;
}

export const INFERENCE_CENTER_TITLE = "推理引擎";

export const NAV_GROUPS: { title: string; items: NavItem[] }[] = [
  {
    title: "概览",
    items: [
      { id: "dashboard", label: "统计概览", code: "stats", group: "概览", icon: LayoutDashboard },
    ],
  },
  {
    title: "输入设置",
    items: [
      { id: "schemes", label: "输入方案", code: "pinyin", group: "输入设置", icon: Keyboard },
      { id: "lexicon", label: "词库与短语", code: "olex", group: "输入设置", icon: BookOpen },
      { id: "models", label: INFERENCE_CENTER_TITLE, code: "omp", group: "输入设置", icon: Cpu },
      { id: "preferences", label: "手感与隐私", code: "cfg", group: "输入设置", icon: SlidersHorizontal },
    ],
  },
  {
    title: "系统",
    items: [
      { id: "updates", label: "更新与公告", code: "upd", group: "系统", icon: Bell },
      { id: "diagnostics", label: "系统诊断", code: "diag", group: "系统", icon: Activity },
    ],
  },
];

export const ALL_NAV_ITEMS: NavItem[] = NAV_GROUPS.flatMap((g) => g.items);

export const SCHEME_LABELS: Record<string, string> = {
  full_pinyin: "全拼",
  flypy: "小鹤双拼",
  zrm: "自然码双拼",
  mspy: "微软双拼",
  sogou: "搜狗双拼",
  abc: "智能 ABC",
  ziguang: "紫光双拼",
  jiajia: "拼音加加",
  custom: "自定义双拼",
};
