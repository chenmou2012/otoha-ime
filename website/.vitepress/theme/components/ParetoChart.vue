<script setup lang="ts">
/**
 * 1:1 复刻 OtohaBench v1.5.1（AMD Ryzen 5 3500X）出版级「斩杀线（支配区）」Pareto 交互图表：
 * - 完整复现单核 1T 多点 Pareto 支配区渐变填充、前沿虚线边界、144Hz/60Hz 单帧参考线、
 *   3T/4T 多核实测虚线菱形、内存视图包体积平方根外环与三行分组图例；
 * - 原生自适应深色 / 浅色主题，无白底贴片；
 * - 悬停或点击任意数据点（或图例项）可高亮该家族轨迹并弹出完整指标详情卡。
 *
 * 数据源自 website/data/benchmarks.json。
 * 许可证：GPL-3.0-or-later
 */

import { useData } from "vitepress";
import { computed, ref } from "vue";
import {
  benchmarks,
  type BenchmarkSystemEntry,
} from "../../../data/benchmarks";

type ChartViewId = "real_ctx" | "composite" | "memory" | "ctx_disambig";

interface ViewSpec {
  id: ChartViewId;
  tabLabel: string;
  titleSub: string;
  subtitle: string;
  xLabel: string;
  yLabel: string;
  xMin: number;
  xMax: number;
  xTicks: number[];
  majorXTicks: number[];
  yMin: number;
  yMax: number;
  yTicks: number[];
  getX: (s: BenchmarkSystemEntry) => number;
  getY: (s: BenchmarkSystemEntry) => number;
  formatTickX: (v: number) => string;
  footerLines: string[];
}

const VIEWS: ViewSpec[] = [
  {
    id: "real_ctx",
    tabLabel: "真实前文六域续打",
    titleSub: "真实前文六域续打（P@1）与尾键延迟",
    subtitle:
      "评测基准：OtohaBench v1.5.1（冻结 2,938 题 · 真实前文六域续打 1,192 题，覆盖对话/新闻/技术/生活/医疗/百科）",
    xLabel: "尾键延迟 P50（毫秒，标准对数刻度 log10 · AMD Ryzen 5 3500X）",
    yLabel: "真实前文六域续打整句准确率（P@1）",
    xMin: 0.13,
    xMax: 210,
    xTicks: [0.2, 0.5, 1, 2, 5, 10, 20, 50, 100, 200],
    majorXTicks: [1, 10, 100],
    yMin: 46,
    yMax: 100.5,
    yTicks: [50, 60, 70, 80, 90, 95],
    getX: (s) => s.latP50Ms,
    getY: (s) => s.realCtxP1,
    formatTickX: (v) => `${v}ms`,
    footerLines: [
      "硬件与口径：全部数据均实测于同一台服务器 CPU（AMD Ryzen 5 3500X，6 核 6 线程 Zen 2，纯 AVX2 无 AVX-512/VNNI，fast-300 空闲延迟校准）。",
      "支配参考区：浅蓝渐变区严格以 Otoha V2 单核 1T 前沿（与全部竞品同为 taskset -c 0 单核单线程）为界；多核 3T/4T 曲线以虚线菱形单独标示真实桌面手感。Otoha V2 Pro 1215 真实前文整句 P@1 达 95.39%（W8 综合 90.74%）。",
    ],
  },
  {
    id: "composite",
    tabLabel: "综合 × 延迟",
    titleSub: "加权综合准确率（P@1）与尾键延迟",
    subtitle:
      "评测基准：OtohaBench v1.5.1（冻结 2,938 题 · 35% 单句核心 / 35% 六域续打 / 20% 消歧 / 10% 抗干扰）",
    xLabel: "尾键延迟 P50（毫秒，标准对数刻度 log10 · AMD Ryzen 5 3500X）",
    yLabel: "加权综合整句准确率（P@1）",
    xMin: 0.13,
    xMax: 210,
    xTicks: [0.2, 0.5, 1, 2, 5, 10, 20, 50, 100, 200],
    majorXTicks: [1, 10, 100],
    yMin: 36,
    yMax: 97.0,
    yTicks: [40, 50, 60, 70, 80, 90],
    getX: (s) => s.latP50Ms,
    getY: (s) => s.compositeP1,
    formatTickX: (v) => `${v}ms`,
    footerLines: [
      "硬件与口径：全部数据均实测于同一台服务器 CPU（AMD Ryzen 5 3500X，纯 AVX2 无 AVX-512/VNNI）；所有开源竞品与 Otoha V2 实线前沿均严格绑定单物理核（taskset -c 0，1T）。",
      "纯 AVX2 量化特性：无 VNNI 机器上，W4A8（W4+I4 / W4Dec+I8）天然避免 16-bit 累加饱和、保持完整 group-32 8-bit 激活精度，较 W8 快 1.8×；Pro 1215 W4Dec+I8 在 4T 下仅 7.10ms 即达 89.81%，W8 以 12.94ms 推至 90.74%。",
    ],
  },
  {
    id: "memory",
    tabLabel: "内存 / 包体积",
    titleSub: "加权综合准确率（P@1）与端侧峰值内存",
    subtitle:
      "评测基准：OtohaBench v1.5.1（冻结 2,938 题 · Linux 进程 VmHWM 峰值常驻内存与磁盘包体积对照）",
    xLabel: "推理峰值常驻内存 VmHWM（MiB，对数刻度 · 柔色光环面积对应磁盘体积）",
    yLabel: "加权综合整句准确率（P@1）",
    xMin: 20,
    xMax: 680,
    xTicks: [25, 40, 60, 80, 100, 150, 200, 300, 500],
    majorXTicks: [25, 100, 300, 500],
    yMin: 36,
    yMax: 96.5,
    yTicks: [40, 50, 60, 70, 80, 90],
    getX: (s) => s.peakRssMib,
    getY: (s) => s.compositeP1,
    formatTickX: (v) => `${v}M`,
    footerLines: [
      "内存口径：所有系统均于 AMD Ryzen 5 3500X 读取独立进程 /proc/<pid>/status VmHWM 峰值常驻内存，包含词库与全部推理缓冲。",
      "Otoha V2 神经权重体积（OMP v2.0）：Flash 1217 W4+I4 31.0 MiB（83.0 MiB RSS）、W4Dec+I8 44.8 MiB（111.3 MiB RSS）、W8 47.3 MiB；Pro 1215 W4+I4 73.6 MiB、W4+I8 83.2 MiB（191.4 MiB RSS）、W8 110.4 MiB（250.0 MiB RSS），全区间低于主流神经与大型词库方案。",
    ],
  },
  {
    id: "ctx_disambig",
    tabLabel: "上下文消歧",
    titleSub: "反事实上下文消歧（P@1）与尾键延迟",
    subtitle:
      "同一拼音串配对两组语义相反前文的最小对翻转评测（含 146 对反事实最小对）；传统词库与无上下文模型无法随前文翻转",
    xLabel: "尾键延迟 P50（毫秒，标准对数刻度 log10 · AMD Ryzen 5 3500X）",
    yLabel: "反事实上下文消歧准确率（P@1）",
    xMin: 0.13,
    xMax: 210,
    xTicks: [0.2, 0.5, 1, 2, 5, 10, 20, 50, 100, 200],
    majorXTicks: [1, 10, 100],
    yMin: 46,
    yMax: 98.5,
    yTicks: [50, 60, 70, 80, 90, 95],
    getX: (s) => s.latP50Ms,
    getY: (s) => s.ctxDisambigP1,
    formatTickX: (v) => `${v}ms`,
    footerLines: [
      "反事实消歧口径：同一拼音在相反语境下检验首候选能否准确翻转；Otoha V2 Flash 1217 W4Dec+I8 仅用 2.75ms（3T）即达 90.52%（双翻 75.34%）；Pro 1215 W4+I8 达 90.10%（双翻 76.71%）、W8 达 91.55%（双翻 78.77%、抗干扰 85.36%）。",
      "作为对照，开源神经重排最高分青简+知意 L12 在 R5 3500X 单核耗时 103.37ms、消歧 76.91%（双翻 43.15%），水杉与 Rime 统计词库双翻均为 0%。",
    ],
  },
];

const SVG_W = 1032;
const SVG_H = 584;
const PLOT = { left: 62, right: 1008, top: 44, bottom: 528 };
const PLOT_W = PLOT.right - PLOT.left;
const PLOT_H = PLOT.bottom - PLOT.top;

const { isDark } = useData();
const activeViewId = ref<ChartViewId>("real_ctx");
const hoveredId = ref<string | null>(null);
const pinnedId = ref<string | null>(null);
const hoveredFamily = ref<string | null>(null);

const activeView = computed<ViewSpec>(
  () => VIEWS.find((v) => v.id === activeViewId.value) ?? VIEWS[0],
);

const systemMap = computed<Map<string, BenchmarkSystemEntry>>(() => {
  const m = new Map<string, BenchmarkSystemEntry>();
  for (const s of benchmarks.systems) m.set(s.id, s);
  return m;
});

/** 深浅双主题出版级配色（浅色 1:1 复刻 R5 3500X PNG 色值，深色提亮保持高对比） */
const palette = computed(() => {
  if (isDark.value) {
    return {
      pro_1t: "#3B82F6",
      v2_1t: "#60A5FA",
      v2_4t: "#38BDF8",
      msime: "#BC9DD4",
      zhiyi: "#E295B4",
      rime: "#79BDC5",
      tb_rerank: "#A9BE85",
      tb_b5: "#7EC4A7",
      domTop: "#2563EB",
      domTopOp: 0.2,
      domBot: "#0EA5E9",
      domBotOp: 0.04,
      domStroke: "#60A5FA",
      gridMajor: "#1E2D38",
      gridMinor: "#15222C",
      axis: "#334A5C",
      tick: "#8BA0B0",
      axisTitle: "#B5C5D2",
      halo: "#0E161D",
      markerStroke: "#0E161D",
      frame144: "#2DD4BF",
      frame60: "#FBBF24",
    };
  }
  return {
    pro_1t: "#1D4ED8",
    v2_1t: "#2563EB",
    v2_4t: "#0EA5E9",
    msime: "#9F81B2",
    zhiyi: "#C87D9B",
    rime: "#6E9CA3",
    tb_rerank: "#8FA66E",
    tb_b5: "#5FA287",
    domTop: "#D7E6FE",
    domTopOp: 0.72,
    domBot: "#EFF5FF",
    domBotOp: 0.44,
    domStroke: "#7AA0E6",
    gridMajor: "#E6ECF3",
    gridMinor: "#F1F5F9",
    axis: "#CBD5E1",
    tick: "#64748B",
    axisTitle: "#334155",
    halo: "#FFFFFF",
    markerStroke: "#FFFFFF",
    frame144: "#0D9488",
    frame60: "#D97706",
  };
});

function colorForSystem(id: string): string {
  const p = palette.value;
  if (id.startsWith("otoha-v2-pro") && id.includes("-1t-")) return p.pro_1t;
  if (id.startsWith("otoha-v2-") && id.includes("-1t-")) return p.v2_1t;
  if (id.startsWith("otoha-v2-")) return p.v2_4t;
  if (id.startsWith("msime")) return p.msime;
  if (id.startsWith("qingjian-zhiyi") || id === "qingjian-dict-pure") return p.zhiyi;
  if (id === "qingjian-tongbian-rerank") return p.tb_rerank;
  if (id === "qingjian-tongbian") return p.tb_b5;
  return p.rime;
}

function legendGroupForSystem(id: string): string {
  if (id.startsWith("otoha-v2-") && id.includes("-1t-")) return "otoha_1t";
  if (id.startsWith("otoha-v2-")) return "otoha_mt";
  if (id.startsWith("msime")) return "msime";
  if (id.startsWith("qingjian-zhiyi") || id === "qingjian-dict-pure") return "zhiyi";
  if (id.startsWith("qingjian-tongbian")) return "tongbian";
  return "rime";
}

function mapX(val: number): number {
  const v = activeView.value;
  const clamped = Math.max(v.xMin, Math.min(v.xMax, val));
  const ratio =
    (Math.log10(clamped) - Math.log10(v.xMin)) /
    (Math.log10(v.xMax) - Math.log10(v.xMin));
  return PLOT.left + ratio * PLOT_W;
}

function mapY(val: number): number {
  const v = activeView.value;
  const clamped = Math.max(v.yMin, Math.min(v.yMax, val));
  const ratio = (clamped - v.yMin) / (v.yMax - v.yMin);
  return PLOT.bottom - ratio * PLOT_H;
}

function starPoints(cx: number, cy: number, outerR = 7.6, innerR = 3.3): string {
  const pts: string[] = [];
  for (let i = 0; i < 10; i += 1) {
    const r = i % 2 === 0 ? outerR : innerR;
    const angle = (-90 + i * 36) * (Math.PI / 180);
    pts.push(`${(cx + r * Math.cos(angle)).toFixed(2)},${(cy + r * Math.sin(angle)).toFixed(2)}`);
  }
  return pts.join(" ");
}

function diamondPoints(cx: number, cy: number, r = 6.0): string {
  return `${cx.toFixed(2)},${(cy - r).toFixed(2)} ${(cx + r).toFixed(2)},${cy.toFixed(2)} ${cx.toFixed(2)},${(cy + r).toFixed(2)} ${(cx - r).toFixed(2)},${cy.toFixed(2)}`;
}

function packageHaloRadius(mib: number): number {
  return Math.min(26, Math.max(7.0, 3.8 + 0.95 * Math.sqrt(mib)));
}

interface CoordPoint {
  sys: BenchmarkSystemEntry;
  cx: number;
  cy: number;
  color: string;
  group: string;
  shape: "circle_hero" | "diamond_hero" | "star" | "circle";
  haloR: number;
}

/** 按当前视图返回 Otoha V2 1T / MT 展示节点列表 */
function otohaFrontierIds(vid: ChartViewId): { oneT: string[]; multiT: string[] } {
  if (vid === "memory") {
    return {
      oneT: [
        "otoha-v2-flash-1217-w4i4-1t-b3",
        "otoha-v2-flash-1217-w4dec-i8-1t-b3",
        "otoha-v2-flash-1217-w8-1t-b3",
        "otoha-v2-pro-w4i4-1t-b3",
        "otoha-v2-pro-w4i8-1t-b3",
        "otoha-v2-pro-w8-1t-b3",
      ],
      multiT: [],
    };
  }
  if (vid === "real_ctx") {
    return {
      oneT: [
        "otoha-v2-flash-1217-w4dec-i8-1t-b3",
        "otoha-v2-flash-1217-w8-1t-b3",
        "otoha-v2-pro-w4i8-1t-b3",
        "otoha-v2-pro-w8-1t-b3",
      ],
      multiT: [
        "otoha-v2-flash-1217-w4dec-i8-3t-b3",
        "otoha-v2-flash-1217-w8-4t-b3",
        "otoha-v2-pro-w4i8-4t-b3",
        "otoha-v2-pro-w8-4t-b3",
      ],
    };
  }
  return {
    oneT: [
      "otoha-v2-flash-1217-w4dec-i8-1t-b3",
      "otoha-v2-flash-1217-w8-1t-b3",
      "otoha-v2-pro-w4i8-1t-b3",
      "otoha-v2-pro-w8-1t-b3",
    ],
    multiT: [
      "otoha-v2-flash-1217-w4dec-i8-3t-b3",
      "otoha-v2-flash-1217-w8-4t-b3",
      "otoha-v2-pro-w4i8-4t-b3",
      "otoha-v2-pro-w8-4t-b3",
    ],
  };
}

const points = computed<CoordPoint[]>(() => {
  const v = activeView.value;
  const { oneT, multiT } = otohaFrontierIds(v.id);
  const compOrder: string[] = [
    "rime-luna-pinyin-simp",
    "rime-frost-no-gram",
    "rime-frost-wanxiang-gram",
    "rime-wanxiang-gram",
    "msime-engine-pure",
    "msime-onnx-6x256",
    "msime-onnx-8x448",
    "qingjian-dict-pure",
    "qingjian-zhiyi-feather",
    "qingjian-zhiyi-l12",
    "qingjian-tongbian-rerank",
    "qingjian-tongbian",
  ];
  const order = [...compOrder, ...multiT, ...oneT];
  const oneTSet = new Set(oneT);
  const multiTSet = new Set(multiT);

  const out: CoordPoint[] = [];
  for (const id of order) {
    const sys = systemMap.value.get(id);
    if (!sys) continue;
    let shape: CoordPoint["shape"] = "circle";
    if (oneTSet.has(id)) {
      shape = "circle_hero";
    } else if (multiTSet.has(id)) {
      shape = "diamond_hero";
    } else if (id === "qingjian-tongbian-rerank" || id === "qingjian-tongbian") {
      shape = "star";
    }
    out.push({
      sys,
      cx: mapX(v.getX(sys)),
      cy: mapY(v.getY(sys)),
      color: colorForSystem(id),
      group: legendGroupForSystem(id),
      shape,
      haloR: packageHaloRadius(sys.packageMib),
    });
  }
  return out;
});

const pointMap = computed<Map<string, CoordPoint>>(() => {
  const m = new Map<string, CoordPoint>();
  for (const pt of points.value) m.set(pt.sys.id, pt);
  return m;
});

/** 严格以 Otoha V2 单核 1T 非支配前沿为界的「斩杀线支配区」 */
const dominationZone = computed(() => {
  const v = activeView.value;
  const { oneT } = otohaFrontierIds(v.id);
  const raw = oneT
    .map((id) => pointMap.value.get(id))
    .filter((p): p is CoordPoint => Boolean(p))
    .sort((a, b) => a.cx - b.cx || a.cy - b.cy);

  if (!raw.length) return null;

  const nd: CoordPoint[] = [];
  let bestCy = Infinity;
  for (const pt of raw) {
    if (pt.cy < bestCy) {
      nd.push(pt);
      bestCy = pt.cy;
    }
  }
  if (!nd.length) return null;

  const first = nd[0];
  const last = nd[nd.length - 1];
  const poly = [
    `${first.cx.toFixed(1)},${PLOT.bottom.toFixed(1)}`,
    ...nd.map((p) => `${p.cx.toFixed(1)},${p.cy.toFixed(1)}`),
    `${PLOT.right.toFixed(1)},${last.cy.toFixed(1)}`,
    `${PLOT.right.toFixed(1)},${PLOT.bottom.toFixed(1)}`,
  ].join(" ");

  return {
    polygon: poly,
    vLine: { x: first.cx, y1: PLOT.bottom, y2: first.cy },
    hLine: { x1: last.cx, x2: PLOT.right, y: last.cy },
  };
});

interface TrajectoryLine {
  id: string;
  group: string;
  d: string;
  color: string;
  width: number;
  dashed?: string;
  glow?: "1t" | "4t";
}

function buildPath(ids: string[]): string {
  const coords = ids
    .map((id) => pointMap.value.get(id))
    .filter((p): p is CoordPoint => Boolean(p));
  if (coords.length < 2) return "";
  return coords
    .map((p, i) => `${i === 0 ? "M" : "L"} ${p.cx.toFixed(1)} ${p.cy.toFixed(1)}`)
    .join(" ");
}

const trajectories = computed<TrajectoryLine[]>(() => {
  const p = palette.value;
  const v = activeView.value.id;
  const { oneT, multiT } = otohaFrontierIds(v);

  const lines: TrajectoryLine[] = [
    {
      id: "rime",
      group: "rime",
      d: buildPath([
        "rime-luna-pinyin-simp",
        "rime-frost-no-gram",
        "rime-frost-wanxiang-gram",
        "rime-wanxiang-gram",
      ]),
      color: p.rime,
      width: 1.65,
    },
    {
      id: "msime",
      group: "msime",
      d: buildPath(["msime-engine-pure", "msime-onnx-6x256", "msime-onnx-8x448"]),
      color: p.msime,
      width: 1.65,
    },
    {
      id: "zhiyi",
      group: "zhiyi",
      d: buildPath(["qingjian-dict-pure", "qingjian-zhiyi-feather", "qingjian-zhiyi-l12"]),
      color: p.zhiyi,
      width: 1.65,
    },
  ];

  if (multiT.length >= 2) {
    lines.push({
      id: "otoha_mt",
      group: "otoha_mt",
      d: buildPath(multiT),
      color: p.v2_4t,
      width: 2.4,
      dashed: "5 3.5",
      glow: "4t",
    });
  }

  if (oneT.length >= 2) {
    lines.push({
      id: "otoha_1t",
      group: "otoha_1t",
      d: buildPath(oneT),
      color: p.v2_1t,
      width: 3.0,
      glow: "1t",
    });
  }

  return lines.filter((l) => Boolean(l.d));
});

interface TextAnnotation {
  key: string;
  group: string;
  x: number;
  y: number;
  anchor: "start" | "end" | "middle";
  text: string;
  color: string;
  size: number;
  weight: number;
}

/** 严格按四个视图逐点排布静态标签，确保零重叠与视觉主次分明 */
const annotations = computed<TextAnnotation[]>(() => {
  const pm = pointMap.value;
  const vid = activeView.value.id;
  const getY = activeView.value.getY;
  const out: TextAnnotation[] = [];

  const add = (
    id: string,
    dx: number,
    dy: number,
    anchor: "start" | "end" | "middle",
    text: string,
    size = 10.8,
    weight = 400,
    suffix = "",
  ) => {
    const pt = pm.get(id);
    if (!pt) return;
    out.push({
      key: `${id}-${suffix}`,
      group: pt.group,
      x: pt.cx + dx,
      y: pt.cy + dy,
      anchor,
      text,
      color: pt.color,
      size,
      weight,
    });
  };

  if (vid === "memory") {
    add("rime-luna-pinyin-simp", 10, 4, "start", "明月 (18M)", 10.7);
    add("rime-frost-no-gram", 12, 14, "start", "白霜 (72M)", 10.7);
    add("rime-frost-wanxiang-gram", -18, 22, "end", "白霜+LTS (413M)", 10.7);
    add("rime-wanxiang-gram", 0, 36, "middle", "万象 (437M)", 10.7);
    add("rime-wanxiang-gram", 0, 51, "middle", "Rime 统计词库", 12.0, 600, "fam");

    add("msime-engine-pure", 13, 12, "start", "水杉词图 (93M)", 10.7);
    add("msime-onnx-6x256", -15, -10, "end", "6x256 (101M)", 10.7);
    add("msime-onnx-8x448", 0, -21, "middle", "8x448 (123M)", 10.7);
    add("msime-onnx-8x448", 0, -36, "middle", "水杉 MSIME", 12.0, 600, "fam");

    add("qingjian-dict-pure", -14, 5, "end", "青简词图 (122M)", 10.7);
    add("qingjian-zhiyi-feather", -16, -4, "end", "Feather (195M)", 10.7);
    add("qingjian-zhiyi-l12", 22, 13, "start", "L12 (235M)", 10.7);
    add("qingjian-zhiyi-l12", 22, -2, "start", "青简 + 知意", 12.0, 600, "fam");

    add("qingjian-tongbian-rerank", -16, 24, "middle", "含章·通变重排 (166M)", 11.0, 500);
    add("qingjian-tongbian", -12, -10, "end", "含章·通变 B5 (44M)", 11.0, 500);

    add("otoha-v2-flash-1217-w4i4-1t-b3", -12, -16, "end", "Flash 1217 W4+I4", 11.4, 700, "l1");
    add("otoha-v2-flash-1217-w4i4-1t-b3", -12, -1, "end", "83.0 MiB · 权重 31.0M · 88.3%", 11.0, 600, "l2");
    add("otoha-v2-flash-1217-w4dec-i8-1t-b3", -10, 22, "end", "Flash 1217 W4Dec+I8 · 111.3M · 88.6%", 11.1, 600);
    add("otoha-v2-pro-w4i4-1t-b3", -14, -14, "end", "Pro 1215 W4+I4 · 170.3M", 11.1, 600);
    add("otoha-v2-pro-w4i8-1t-b3", 14, 18, "start", "Pro 1215 W4+I8 · 191.4M · 90.1%", 11.1, 600);
    add("otoha-v2-pro-w8-1t-b3", 14, -22, "start", "Otoha V2 Pro 1215 W8", 11.6, 700, "l1");
    add("otoha-v2-pro-w8-1t-b3", 14, -7, "start", "250.0 MiB · 权重 110.4M · 90.7%", 11.1, 600, "l2");
    return out;
  }

  // 竞品标签（按三个延迟视图精调防重叠）
  if (vid === "real_ctx") {
    add("rime-luna-pinyin-simp", 8, 5, "start", "明月");
    add("rime-frost-no-gram", -8, 4, "end", "白霜");
    add("rime-frost-wanxiang-gram", -8, -7, "end", "白霜+LTS");
    add("rime-frost-wanxiang-gram", -8, -22, "end", "Rime 统计词库", 12.2, 600, "fam");
    add("rime-wanxiang-gram", 8, 5, "start", "万象");

    add("msime-engine-pure", 8, 5, "start", "水杉词图");
    add("msime-onnx-6x256", -8, -7, "end", "6x256");
    add("msime-onnx-8x448", 9, 5, "start", "8x448");
    add("msime-onnx-8x448", 9, -11, "start", "水杉 MSIME", 12.2, 600, "fam");

    add("qingjian-dict-pure", 9, 4, "start", "青简词图");
    add("qingjian-zhiyi-feather", 9, 13, "start", "Feather");
    add("qingjian-zhiyi-l12", 9, -3, "start", "L12");
    add("qingjian-zhiyi-l12", 9, -18, "start", "青简 + 知意", 12.2, 600, "fam");

    add("qingjian-tongbian-rerank", 10, 14, "start", "含章·通变重排", 11.2, 500);
    add("qingjian-tongbian", -10, -8, "end", "含章·通变 B5", 11.2, 500);
  } else if (vid === "composite") {
    add("rime-luna-pinyin-simp", 8, 5, "start", "明月");
    add("rime-frost-no-gram", -8, 4, "end", "白霜");
    add("rime-frost-wanxiang-gram", -8, -7, "end", "白霜+LTS");
    add("rime-frost-wanxiang-gram", -8, -22, "end", "Rime 统计词库", 12.2, 600, "fam");
    add("rime-wanxiang-gram", 8, 5, "start", "万象");

    add("msime-engine-pure", 8, 5, "start", "水杉词图");
    add("msime-onnx-6x256", -8, -7, "end", "6x256");
    add("msime-onnx-8x448", 9, -2, "start", "8x448");
    add("msime-onnx-8x448", 9, -18, "start", "水杉 MSIME", 12.2, 600, "fam");

    add("qingjian-dict-pure", 9, 5, "start", "青简词图");
    add("qingjian-zhiyi-feather", 9, 13, "start", "Feather");
    add("qingjian-zhiyi-l12", 9, -2, "start", "L12");
    add("qingjian-zhiyi-l12", 9, -18, "start", "青简 + 知意", 12.2, 600, "fam");

    add("qingjian-tongbian-rerank", 10, -6, "start", "含章·通变重排", 11.2, 500);
    add("qingjian-tongbian", 10, 14, "start", "含章·通变 B5", 11.2, 500);
  } else {
    // ctx_disambig
    add("rime-luna-pinyin-simp", 0, 16, "middle", "明月");
    add("rime-frost-no-gram", -9, 13, "end", "白霜");
    add("rime-frost-wanxiang-gram", -6, -10, "end", "白霜+LTS");
    add("rime-frost-wanxiang-gram", -6, -25, "end", "Rime 统计词库", 12.2, 600, "fam");
    add("rime-wanxiang-gram", 9, 4, "start", "万象");

    add("msime-engine-pure", 9, 14, "start", "水杉词图");
    add("msime-onnx-6x256", -8, -8, "end", "6x256");
    add("msime-onnx-8x448", 10, 4, "start", "8x448");
    add("msime-onnx-8x448", 10, -12, "start", "水杉 MSIME", 12.2, 600, "fam");

    add("qingjian-dict-pure", 9, 12, "start", "青简词图");
    add("qingjian-zhiyi-feather", 10, 13, "start", "Feather");
    add("qingjian-zhiyi-l12", 10, -2, "start", "L12");
    add("qingjian-zhiyi-l12", 10, -18, "start", "青简 + 知意", 12.2, 600, "fam");

    add("qingjian-tongbian-rerank", 11, 5, "start", "含章·通变重排", 11.2, 500);
    add("qingjian-tongbian", -11, 5, "end", "含章·通变 B5", 11.2, 500);
  }

  // Otoha V2 主角标注（三大延迟视图通用防重叠排布）
  const rFlashMt = pm.get("otoha-v2-flash-1217-w4dec-i8-3t-b3")?.sys;
  if (rFlashMt) {
    add("otoha-v2-flash-1217-w4dec-i8-3t-b3", -12, -14, "end", "Flash 1217 W4Dec+I8", 12.0, 700, "l1");
    add(
      "otoha-v2-flash-1217-w4dec-i8-3t-b3",
      -12,
      1,
      "end",
      `3T 默认 · ${rFlashMt.latP50Ms.toFixed(2)}ms · ${getY(rFlashMt).toFixed(1)}%`,
      11.4,
      600,
      "l2",
    );
  }
  const rFlash1t = pm.get("otoha-v2-flash-1217-w4dec-i8-1t-b3")?.sys;
  if (rFlash1t) {
    add(
      "otoha-v2-flash-1217-w4dec-i8-1t-b3",
      -8,
      22,
      "end",
      `Flash W4Dec+I8 1T · ${rFlash1t.latP50Ms.toFixed(2)}ms`,
      11.1,
      600,
    );
  }
  const rFlashW8_1t = pm.get("otoha-v2-flash-1217-w8-1t-b3")?.sys;
  if (rFlashW8_1t) {
    add(
      "otoha-v2-flash-1217-w8-1t-b3",
      8,
      26,
      "start",
      `Flash W8 1T · ${rFlashW8_1t.latP50Ms.toFixed(2)}ms`,
      11.1,
      600,
    );
  }

  const proW4MtId = "otoha-v2-pro-w4i8-4t-b3";
  const proW41tId = "otoha-v2-pro-w4i8-1t-b3";
  const proW4Tag = "W4+I8";

  const rPmt = pm.get(proW4MtId)?.sys;
  if (rPmt) {
    add(proW4MtId, -16, -24, "end", `Otoha V2 Pro 1215 ${proW4Tag}`, 12.0, 700, "l1");
    add(
      proW4MtId,
      -16,
      -9,
      "end",
      `4T · ${rPmt.latP50Ms.toFixed(2)}ms · ${getY(rPmt).toFixed(1)}%`,
      11.4,
      600,
      "l2",
    );
  }
  const rPw8Mt = pm.get("otoha-v2-pro-w8-4t-b3")?.sys;
  if (rPw8Mt) {
    add(
      "otoha-v2-pro-w8-4t-b3",
      10,
      -15,
      "middle",
      `Pro 1215 W8 4T · ${rPw8Mt.latP50Ms.toFixed(2)}ms · ${getY(rPw8Mt).toFixed(1)}%`,
      11.1,
      600,
    );
  }
  const rP1t = pm.get(proW41tId)?.sys;
  if (rP1t) {
    add(
      proW41tId,
      10,
      20,
      "start",
      `Pro ${proW4Tag} 1T · ${rP1t.latP50Ms.toFixed(2)}ms`,
      11.1,
      600,
    );
  }
  const rPw8_1t = pm.get("otoha-v2-pro-w8-1t-b3")?.sys;
  if (rPw8_1t) {
    add("otoha-v2-pro-w8-1t-b3", 12, -22, "start", "Otoha V2 Pro 1215 W8 (1T)", 12.0, 700, "l1");
    add(
      "otoha-v2-pro-w8-1t-b3",
      12,
      -7,
      "start",
      `${rPw8_1t.latP50Ms.toFixed(1)}ms · ${getY(rPw8_1t).toFixed(2)}%`,
      11.4,
      600,
      "l2",
    );
  }

  return out;
});

const inspectedId = computed<string | null>(() => hoveredId.value ?? pinnedId.value);

const inspectedPoint = computed<CoordPoint | null>(() => {
  if (!inspectedId.value) return null;
  return pointMap.value.get(inspectedId.value) ?? null;
});

const activeGroup = computed<string | null>(() => {
  if (hoveredFamily.value) return hoveredFamily.value;
  if (inspectedPoint.value) return inspectedPoint.value.group;
  return null;
});

function isDimmed(group: string): boolean {
  if (!activeGroup.value) return false;
  return activeGroup.value !== group;
}

function togglePin(id: string) {
  pinnedId.value = pinnedId.value === id ? null : id;
}

const tooltipStyle = computed((): Record<string, string> => {
  const pt = inspectedPoint.value;
  if (!pt) return {};
  const leftPct = (pt.cx / SVG_W) * 100;
  const topPct = (pt.cy / SVG_H) * 100;
  const placeLeft = leftPct > 56;
  const placeAbove = topPct > 55;
  return {
    left: `${leftPct}%`,
    top: `${topPct}%`,
    transform: `translate(${placeLeft ? "calc(-100% - 16px)" : "16px"}, ${placeAbove ? "calc(-100% - 12px)" : "12px"})`,
  };
});

function switchView(id: ChartViewId) {
  activeViewId.value = id;
  hoveredId.value = null;
  pinnedId.value = null;
}

function isMajorX(t: number): boolean {
  return activeView.value.majorXTicks.includes(t);
}

const frameRefLines = computed(() => {
  if (activeView.value.id === "memory") return [];
  const p = palette.value;
  return [
    {
      id: "144hz",
      x: mapX(1000 / 144),
      labelX: mapX(1000 / 144) - 5,
      anchor: "end" as const,
      tag: "144Hz 单帧 (6.94ms)",
      color: p.frame144,
    },
    {
      id: "60hz",
      x: mapX(1000 / 60),
      labelX: mapX(1000 / 60) + 5,
      anchor: "start" as const,
      tag: "60Hz 单帧 (16.67ms)",
      color: p.frame60,
    },
  ];
});
</script>

<template>
  <div class="pub-pareto">
    <!-- 顶部出版级标题行 + 硬件标签 + 赛道切换 -->
    <div class="pub-header">
      <div class="pub-header-text">
        <div class="pub-title-row">
          <span class="pub-title-brand">{{ benchmarks.suite }}</span>
          <span class="pub-title-sub">{{ activeView.titleSub }}</span>
          <span class="pub-hw-pill otoha-num">AMD Ryzen 5 3500X · AVX2</span>
        </div>
        <p class="pub-subtitle">{{ activeView.subtitle }}</p>
      </div>

      <div class="pub-tabs" role="tablist" aria-label="切换评测维度">
        <button
          v-for="vw in VIEWS"
          :key="vw.id"
          type="button"
          role="tab"
          :aria-selected="activeViewId === vw.id"
          class="pub-tab"
          :class="{ 'is-active': activeViewId === vw.id }"
          @click="switchView(vw.id)"
        >
          {{ vw.tabLabel }}
        </button>
      </div>
    </div>

    <!-- 主 SVG 斩杀线画布 -->
    <div class="pub-stage" @mouseleave="hoveredId = null">
      <svg
        :viewBox="`0 0 ${SVG_W} ${SVG_H}`"
        class="pub-svg"
        role="img"
        :aria-label="`${benchmarks.suite} ${activeView.titleSub}`"
        @click.self="pinnedId = null"
      >
        <defs>
          <linearGradient id="otohaDomGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" :stop-color="palette.domTop" :stop-opacity="palette.domTopOp" />
            <stop offset="100%" :stop-color="palette.domBot" :stop-opacity="palette.domBotOp" />
          </linearGradient>
          <filter id="otohaHeroGlow1T" x="-30%" y="-30%" width="160%" height="160%">
            <feDropShadow
              dx="0"
              dy="2"
              stdDeviation="2.8"
              :flood-color="palette.v2_1t"
              flood-opacity="0.22"
            />
          </filter>
          <filter id="otohaHeroGlow4T" x="-30%" y="-30%" width="160%" height="160%">
            <feDropShadow
              dx="0"
              dy="2"
              stdDeviation="2.6"
              :flood-color="palette.v2_4t"
              flood-opacity="0.22"
            />
          </filter>
        </defs>

        <!-- Y 轴网格与刻度 -->
        <g>
          <template v-for="yt in activeView.yTicks" :key="`y-${yt}`">
            <line
              :x1="PLOT.left"
              :x2="PLOT.right"
              :y1="mapY(yt)"
              :y2="mapY(yt)"
              :stroke="palette.gridMajor"
              stroke-width="1"
            />
            <text
              :x="PLOT.left - 10"
              :y="mapY(yt) + 4"
              text-anchor="end"
              font-size="11.5"
              :fill="palette.tick"
              class="otoha-num"
            >
              {{ yt }}%
            </text>
          </template>
        </g>

        <!-- X 轴对数网格与刻度 -->
        <g>
          <template v-for="xt in activeView.xTicks" :key="`x-${xt}`">
            <line
              :x1="mapX(xt)"
              :x2="mapX(xt)"
              :y1="PLOT.top"
              :y2="PLOT.bottom"
              :stroke="isMajorX(xt) ? palette.gridMajor : palette.gridMinor"
              stroke-width="1"
            />
            <text
              :x="mapX(xt)"
              :y="PLOT.bottom + 20"
              text-anchor="middle"
              font-size="11.2"
              :font-weight="isMajorX(xt) ? 500 : 400"
              :fill="palette.tick"
              class="otoha-num"
            >
              {{ activeView.formatTickX(xt) }}
            </text>
          </template>
        </g>

        <!-- 坐标主轴 -->
        <line
          :x1="PLOT.left"
          :y1="PLOT.top"
          :x2="PLOT.left"
          :y2="PLOT.bottom"
          :stroke="palette.axis"
          stroke-width="1.1"
        />
        <line
          :x1="PLOT.left"
          :y1="PLOT.bottom"
          :x2="PLOT.right"
          :y2="PLOT.bottom"
          :stroke="palette.axis"
          stroke-width="1.1"
        />

        <!-- 斩杀线渐变支配区（严格以 Otoha V2 1T 单核前沿为界） -->
        <g v-if="dominationZone">
          <polygon :points="dominationZone.polygon" fill="url(#otohaDomGrad)" />
          <line
            :x1="dominationZone.vLine.x"
            :y1="dominationZone.vLine.y1"
            :x2="dominationZone.vLine.x"
            :y2="dominationZone.vLine.y2"
            :stroke="palette.domStroke"
            stroke-width="1.35"
            stroke-dasharray="5 4.5"
          />
          <line
            :x1="dominationZone.hLine.x1"
            :y1="dominationZone.hLine.y"
            :x2="dominationZone.hLine.x2"
            :y2="dominationZone.hLine.y"
            :stroke="palette.domStroke"
            stroke-width="1.35"
            stroke-dasharray="5 4.5"
          />
        </g>

        <!-- 144Hz / 60Hz 单帧延迟参考线（延迟视角显示） -->
        <g v-if="frameRefLines.length" class="pub-frame-refs">
          <template v-for="fl in frameRefLines" :key="fl.id">
            <line
              :x1="fl.x"
              :x2="fl.x"
              :y1="PLOT.top"
              :y2="PLOT.bottom"
              :stroke="fl.color"
              stroke-width="1.25"
              stroke-dasharray="5 4"
              stroke-opacity="0.62"
            />
            <text
              :x="fl.labelX"
              :y="PLOT.top - 12"
              :text-anchor="fl.anchor"
              font-size="10.6"
              font-weight="600"
              :fill="fl.color"
              class="pub-halo-text otoha-num"
              :style="{ stroke: palette.halo }"
            >
              {{ fl.tag }}
            </text>
          </template>
        </g>

        <!-- 家族演进轨迹折线 -->
        <g>
          <path
            v-for="tr in trajectories"
            :key="tr.id"
            :d="tr.d"
            fill="none"
            :stroke="tr.color"
            :stroke-width="tr.width"
            :stroke-dasharray="tr.dashed"
            stroke-linecap="round"
            :filter="
              tr.glow === '1t'
                ? 'url(#otohaHeroGlow1T)'
                : tr.glow === '4t'
                  ? 'url(#otohaHeroGlow4T)'
                  : undefined
            "
            class="pub-traj"
            :class="{ 'is-dimmed': isDimmed(tr.group) }"
          />
        </g>

        <!-- 静态出版级文字标注（带自适应主题光晕描边） -->
        <g pointer-events="none">
          <text
            v-for="ann in annotations"
            :key="ann.key"
            :x="ann.x"
            :y="ann.y"
            :text-anchor="ann.anchor"
            :font-size="ann.size"
            :font-weight="ann.weight"
            :fill="ann.color"
            class="pub-halo-text"
            :class="{ 'is-dimmed': isDimmed(ann.group) }"
            :style="{ stroke: palette.halo }"
          >
            {{ ann.text }}
          </text>
        </g>

        <!-- 交互数据节点 -->
        <g>
          <g
            v-for="pt in points"
            :key="pt.sys.id"
            class="pub-node"
            :class="{
              'is-dimmed': isDimmed(pt.group),
              'is-selected': inspectedId === pt.sys.id,
            }"
            tabindex="0"
            role="button"
            :aria-label="`${pt.sys.label}：${activeView.getY(pt.sys).toFixed(2)}%，${activeView.id === 'memory' ? pt.sys.peakRssMib.toFixed(1) + ' MiB' : pt.sys.latP50Ms.toFixed(2) + ' ms'}`"
            @mouseenter="hoveredId = pt.sys.id"
            @focus="hoveredId = pt.sys.id"
            @blur="hoveredId = null"
            @click.stop="togglePin(pt.sys.id)"
            @keydown.enter.prevent="togglePin(pt.sys.id)"
            @keydown.space.prevent="togglePin(pt.sys.id)"
          >
            <!-- 内存视图专属：浅色包体积平方根外环 -->
            <circle
              v-if="activeView.id === 'memory'"
              :cx="pt.cx"
              :cy="pt.cy"
              :r="pt.haloR"
              :fill="pt.color"
              fill-opacity="0.14"
              :stroke="pt.color"
              stroke-opacity="0.38"
              stroke-width="1"
            />

            <!-- 悬停/钉选焦点外环 -->
            <circle
              v-if="inspectedId === pt.sys.id"
              :cx="pt.cx"
              :cy="pt.cy"
              :r="pt.shape === 'circle_hero' || pt.shape === 'diamond_hero' ? 12.5 : 10"
              fill="none"
              :stroke="pt.color"
              stroke-width="1.8"
              stroke-opacity="0.7"
            />

            <!-- 各类系统标志几何体 -->
            <circle
              v-if="pt.shape === 'circle_hero'"
              :cx="pt.cx"
              :cy="pt.cy"
              r="5.6"
              :fill="pt.color"
              :stroke="palette.markerStroke"
              stroke-width="1.7"
              filter="url(#otohaHeroGlow1T)"
            />
            <polygon
              v-else-if="pt.shape === 'diamond_hero'"
              :points="diamondPoints(pt.cx, pt.cy, 6.0)"
              :fill="pt.color"
              :stroke="palette.markerStroke"
              stroke-width="1.5"
              filter="url(#otohaHeroGlow4T)"
            />
            <polygon
              v-else-if="pt.shape === 'star'"
              :points="starPoints(pt.cx, pt.cy, 7.8, 3.4)"
              :fill="pt.color"
              :stroke="palette.markerStroke"
              stroke-width="0.95"
            />
            <circle
              v-else
              :cx="pt.cx"
              :cy="pt.cy"
              r="3.9"
              :fill="pt.color"
              :stroke="palette.markerStroke"
              stroke-width="1.15"
            />

            <!-- 透明扩大命中热区 -->
            <circle :cx="pt.cx" :cy="pt.cy" r="14" fill="transparent" />
          </g>
        </g>

        <!-- 轴标题 -->
        <text
          :x="PLOT.left + PLOT_W / 2"
          :y="SVG_H - 10"
          text-anchor="middle"
          font-size="12.5"
          font-weight="500"
          :fill="palette.axisTitle"
        >
          {{ activeView.xLabel }}
        </text>
        <text
          x="18"
          :y="PLOT.top + PLOT_H / 2"
          text-anchor="middle"
          font-size="12.6"
          font-weight="500"
          :fill="palette.axisTitle"
          :transform="`rotate(-90 18 ${PLOT.top + PLOT_H / 2})`"
        >
          {{ activeView.yLabel }}
        </text>
      </svg>

      <!-- 交互详情浮层（悬停预览 / 点击固定） -->
      <div
        v-if="inspectedPoint"
        class="pub-tooltip"
        :style="tooltipStyle"
        role="status"
      >
        <div class="tt-head">
          <div>
            <strong>{{ inspectedPoint.sys.label }}</strong>
            <div class="tt-sub">{{ inspectedPoint.sys.familyLabel }}</div>
          </div>
          <span
            class="tt-ctx-tag"
            :class="inspectedPoint.sys.contextCapable ? 'is-yes' : 'is-no'"
          >
            {{ inspectedPoint.sys.contextCapable ? "支持上下文" : "零上下文" }}
          </span>
        </div>

        <dl class="tt-metrics otoha-num">
          <div>
            <dt>综合 P@1</dt>
            <dd :style="{ color: inspectedPoint.color }">
              {{ inspectedPoint.sys.compositeP1.toFixed(2) }}%
            </dd>
          </div>
          <div>
            <dt>真实前文</dt>
            <dd>{{ inspectedPoint.sys.realCtxP1.toFixed(2) }}%</dd>
          </div>
          <div>
            <dt>上下文消歧</dt>
            <dd>{{ inspectedPoint.sys.ctxDisambigP1.toFixed(2) }}%</dd>
          </div>
          <div>
            <dt>单句核心</dt>
            <dd>{{ inspectedPoint.sys.singleCoreP1.toFixed(2) }}%</dd>
          </div>
          <div>
            <dt>抗干扰</dt>
            <dd>{{ inspectedPoint.sys.ctxRobustnessP1.toFixed(2) }}%</dd>
          </div>
          <div>
            <dt>双翻 Pair-Flip</dt>
            <dd>{{ inspectedPoint.sys.pairFlipAcc.toFixed(1) }}%</dd>
          </div>
        </dl>

        <dl class="tt-hw otoha-num">
          <div>
            <dt>尾键 P50 / P95</dt>
            <dd>
              {{ inspectedPoint.sys.latP50Ms.toFixed(2) }} /
              {{ inspectedPoint.sys.latP95Ms.toFixed(1) }} ms
            </dd>
          </div>
          <div>
            <dt>峰值内存 VmHWM</dt>
            <dd>{{ inspectedPoint.sys.peakRssMib.toFixed(1) }} MiB</dd>
          </div>
          <div>
            <dt>模型 / 词库包</dt>
            <dd>{{ inspectedPoint.sys.packageMib.toFixed(1) }} MiB</dd>
          </div>
          <div v-if="inspectedPoint.sys.latColdP50Ms">
            <dt>冷前文 P50</dt>
            <dd>{{ inspectedPoint.sys.latColdP50Ms.toFixed(2) }} ms</dd>
          </div>
        </dl>

        <p class="tt-note">{{ inspectedPoint.sys.note }}</p>
      </div>
    </div>

    <!-- 出版级三行分组图例（悬停图例可高亮对应家族轨迹） -->
    <div class="pub-legend" @mouseleave="hoveredFamily = null">
      <div class="leg-row">
        <div class="leg-group">Otoha V2</div>
        <div class="leg-items">
          <span
            class="leg-item"
            @mouseenter="hoveredFamily = 'otoha_1t'"
          >
            <svg width="26" height="14" viewBox="0 0 26 14" aria-hidden="true">
              <line x1="2" y1="7" x2="24" y2="7" :stroke="palette.v2_1t" stroke-width="2.5" stroke-linecap="round" />
              <circle cx="13" cy="7" r="4.0" :fill="palette.v2_1t" :stroke="palette.markerStroke" stroke-width="1.1" />
            </svg>
            <span>纯 Rust SIMD · 严格单核 1T（Flash 1217 → Pro 1215）</span>
          </span>

          <span
            v-if="activeView.id !== 'memory'"
            class="leg-item"
            @mouseenter="hoveredFamily = 'otoha_mt'"
          >
            <svg width="26" height="14" viewBox="0 0 26 14" aria-hidden="true">
              <line x1="2" y1="7" x2="24" y2="7" :stroke="palette.v2_4t" stroke-width="2.2" stroke-dasharray="4 2.5" stroke-linecap="round" />
              <polygon points="13,2.2 17.8,7 13,11.8 8.2,7" :fill="palette.v2_4t" :stroke="palette.markerStroke" stroke-width="1.0" />
            </svg>
            <span>纯 Rust SIMD · 默认多核 3T/4T（同四档位）</span>
          </span>
        </div>
      </div>

      <div class="leg-row">
        <div class="leg-group">神经竞品 (1T)</div>
        <div class="leg-items">
          <span class="leg-item" @mouseenter="hoveredFamily = 'msime'">
            <svg width="26" height="14" viewBox="0 0 26 14" aria-hidden="true">
              <line x1="2" y1="7" x2="24" y2="7" :stroke="palette.msime" stroke-width="1.65" stroke-linecap="round" />
              <circle cx="13" cy="7" r="3.4" :fill="palette.msime" :stroke="palette.markerStroke" stroke-width="1.0" />
            </svg>
            <span>水杉 MSIME（词图 → ONNX 6x256 → 8x448）</span>
          </span>

          <span class="leg-item" @mouseenter="hoveredFamily = 'zhiyi'">
            <svg width="26" height="14" viewBox="0 0 26 14" aria-hidden="true">
              <line x1="2" y1="7" x2="24" y2="7" :stroke="palette.zhiyi" stroke-width="1.65" stroke-linecap="round" />
              <circle cx="13" cy="7" r="3.4" :fill="palette.zhiyi" :stroke="palette.markerStroke" stroke-width="1.0" />
            </svg>
            <span>青简 + 知意（词图 → Feather → L12）</span>
          </span>

          <span class="leg-item" @mouseenter="hoveredFamily = 'tongbian'">
            <svg width="16" height="14" viewBox="0 0 16 14" aria-hidden="true">
              <polygon :points="starPoints(8, 7, 5.8, 2.5)" :fill="palette.tb_rerank" :stroke="palette.markerStroke" stroke-width="0.6" />
            </svg>
            <span>含章·通变重排 / B5</span>
          </span>
        </div>
      </div>

      <div class="leg-row">
        <div class="leg-group">{{ activeView.id === "memory" ? "统计词库 (1T)" : "统计 / 帧线" }}</div>
        <div class="leg-items">
          <span class="leg-item" @mouseenter="hoveredFamily = 'rime'">
            <svg width="26" height="14" viewBox="0 0 26 14" aria-hidden="true">
              <line x1="2" y1="7" x2="24" y2="7" :stroke="palette.rime" stroke-width="1.65" stroke-linecap="round" />
              <circle cx="13" cy="7" r="3.4" :fill="palette.rime" :stroke="palette.markerStroke" stroke-width="1.0" />
            </svg>
            <span>Rime 统计词库（明月 → 白霜 → 白霜+LTS → 万象，1T）</span>
          </span>

          <template v-if="activeView.id !== 'memory'">
            <span class="leg-item is-static">
              <svg width="20" height="12" viewBox="0 0 20 12" aria-hidden="true">
                <line x1="1" y1="6" x2="19" y2="6" :stroke="palette.frame144" stroke-width="1.6" stroke-dasharray="4 3" />
              </svg>
              <span>144Hz 单帧 6.94ms</span>
            </span>
            <span class="leg-item is-static">
              <svg width="20" height="12" viewBox="0 0 20 12" aria-hidden="true">
                <line x1="1" y1="6" x2="19" y2="6" :stroke="palette.frame60" stroke-width="1.6" stroke-dasharray="4 3" />
              </svg>
              <span>60Hz 单帧 16.67ms</span>
            </span>
          </template>
        </div>
      </div>
    </div>

    <!-- 口径脚注 -->
    <div class="pub-footer">
      <p v-for="line in activeView.footerLines" :key="line">{{ line }}</p>
    </div>
  </div>
</template>

<style scoped>
.pub-pareto {
  border: 1px solid var(--otoha-border-strong);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  padding: 24px 26px 20px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.pub-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
}

.pub-header-text {
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}

.pub-title-row {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.pub-title-brand {
  font-size: 20px;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: var(--vp-c-text-1);
}

.pub-title-sub {
  font-size: 18px;
  font-weight: 450;
  color: var(--vp-c-text-2);
  letter-spacing: -0.01em;
}

.pub-hw-pill {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  border: 1px solid var(--otoha-accent-border);
  padding: 2px 9px;
  border-radius: 999px;
  white-space: nowrap;
}

.pub-subtitle {
  margin: 0 !important;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--vp-c-text-3);
  max-width: none !important;
}

.pub-tabs {
  display: inline-flex;
  padding: 3px;
  gap: 3px;
  border-radius: 7px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.pub-tab {
  padding: 5px 11px;
  border-radius: 5px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition:
    background-color 150ms var(--otoha-ease),
    color 150ms var(--otoha-ease),
    border-color 150ms var(--otoha-ease);
}

.pub-tab:hover {
  color: var(--vp-c-text-1);
}

.pub-tab.is-active {
  background-color: var(--otoha-surface);
  border-color: var(--otoha-border-strong);
  color: var(--otoha-accent);
  font-weight: 600;
}

.pub-stage {
  position: relative;
  width: 100%;
}

.pub-svg {
  display: block;
  width: 100%;
  height: auto;
  user-select: none;
}

.pub-halo-text {
  paint-order: stroke;
  stroke-width: 3.4px;
  stroke-linejoin: round;
  transition: opacity 150ms var(--otoha-ease);
}

.pub-traj,
.pub-node {
  transition: opacity 150ms var(--otoha-ease);
}

.pub-node {
  cursor: pointer;
  outline: none;
}

.is-dimmed {
  opacity: 0.24;
}

/* 悬停 / 钉选详情卡片 */
.pub-tooltip {
  position: absolute;
  z-index: 25;
  width: min(336px, calc(100vw - 44px));
  padding: 13px 15px;
  border-radius: 9px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--vp-c-bg-elv);
  box-shadow: var(--otoha-shadow-panel);
  pointer-events: none;
}

.tt-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
}

.tt-head strong {
  display: block;
  font-size: 13.5px;
  line-height: 1.35;
  color: var(--vp-c-text-1);
}

.tt-sub {
  font-size: 11.5px;
  color: var(--vp-c-text-3);
  margin-top: 2px;
}

.tt-ctx-tag {
  font-size: 11px;
  font-weight: 600;
  padding: 2px 7px;
  border-radius: 4px;
  white-space: nowrap;
  flex-shrink: 0;
}

.tt-ctx-tag.is-yes {
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
}

.tt-ctx-tag.is-no {
  background-color: var(--otoha-surface-subtle);
  color: var(--vp-c-text-3);
}

.tt-metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px 10px;
  margin: 0;
  padding: 9px 0;
  border-top: 1px solid var(--vp-c-divider);
  border-bottom: 1px solid var(--vp-c-divider);
}

.tt-hw {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 7px 10px;
  margin: 0;
  padding: 8px 0;
  border-bottom: 1px solid var(--vp-c-divider);
}

.tt-metrics dt,
.tt-hw dt {
  font-size: 10.5px;
  color: var(--vp-c-text-3);
}

.tt-metrics dd,
.tt-hw dd {
  margin: 1px 0 0;
  font-size: 12.5px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.tt-note {
  margin: 8px 0 0 !important;
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--vp-c-text-2);
  max-width: none !important;
}

/* 三行出版级分组图例 */
.pub-legend {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding-top: 6px;
}

.leg-row {
  display: flex;
  align-items: baseline;
  gap: 14px;
  font-size: 12.2px;
  color: var(--vp-c-text-2);
}

.leg-group {
  width: 86px;
  flex-shrink: 0;
  font-weight: 650;
  font-size: 12px;
  color: var(--vp-c-text-3);
}

.leg-items {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 18px;
}

.leg-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  cursor: pointer;
  transition: color 140ms var(--otoha-ease);
}

.leg-item.is-static {
  cursor: default;
}

.leg-item:hover {
  color: var(--vp-c-text-1);
}

.leg-item svg {
  flex-shrink: 0;
}

.pub-footer {
  border-top: 1px solid var(--vp-c-divider);
  padding-top: 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.pub-footer p {
  margin: 0 !important;
  font-size: 11.5px;
  line-height: 1.65;
  color: var(--vp-c-text-3);
  max-width: none !important;
}

@media (max-width: 720px) {
  .pub-pareto {
    padding: 16px 14px 14px;
  }

  .pub-title-brand {
    font-size: 17px;
  }

  .pub-title-sub {
    font-size: 15px;
  }

  .pub-tooltip {
    position: static;
    transform: none !important;
    width: 100%;
    margin-top: 10px;
  }

  .leg-row {
    flex-direction: column;
    gap: 4px;
  }

  .leg-group {
    width: auto;
  }
}
</style>
