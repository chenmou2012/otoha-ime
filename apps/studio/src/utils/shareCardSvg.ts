/** 纯原生 SVG 本地打字统计分享卡片生成器（零外链资源、零 foreignObject、纯脱敏数字）。 */
import type {
  DailyPoint,
  HourlyPoint,
  SourceBreakdown,
  StatsRange,
  StatsReport,
} from "../types/runtime";

export type ShareCardTheme = "dark" | "light";
export type ShareCardAspect = "landscape" | "portrait";

export interface ShareCardOptions {
  theme: ShareCardTheme;
  aspect: ShareCardAspect;
  showScheme: boolean;
  showModel: boolean;
  showSignature: boolean;
  signature: string;
  appVersion: string;
}

export interface ShareCardDimensions {
  width: number;
  height: number;
}

export const CARD_DIMENSIONS: Record<ShareCardAspect, ShareCardDimensions> = {
  landscape: { width: 1200, height: 675 },
  portrait: { width: 900, height: 1200 },
};

const FONT_SANS =
  "'Geist Variable', 'PingFang SC', 'Noto Sans CJK SC', 'Source Han Sans SC', 'Microsoft YaHei', -apple-system, BlinkMacSystemFont, sans-serif";
const FONT_MONO =
  "'Geist Mono Variable', 'JetBrains Mono', ui-monospace, SFMono-Regular, 'Noto Sans CJK SC', monospace";

const SCHEME_LABELS: Record<string, string> = {
  full_pinyin: "全拼",
  flypy: "小鹤双拼",
  zrm: "自然码双拼",
  mspy: "微软双拼",
  sogou: "搜狗双拼",
  abc: "智能 ABC",
  ziguang: "紫光双拼",
  jiajia: "拼音加加",
  custom: "自定义双拼",
  otoha_double_pinyin_flypy: "小鹤双拼",
  otoha_rime_ice: "全拼",
};

const RANGE_LABELS: Record<StatsRange, string> = {
  today: "今日统计",
  "7d": "近 7 天",
  "30d": "近 30 天",
  all: "全部累计",
};

interface Palette {
  bgPage: string;
  bgCard: string;
  bgSubCard: string;
  bgHeroAccent: string;
  border: string;
  borderSubtle: string;
  borderAccent: string;
  text: string;
  textSecondary: string;
  textMuted: string;
  primary: string;
  primarySoft: string;
  primaryPillBg: string;
  barTop: string;
  barBottom: string;
  barMuted: string;
  amber: string;
  rose: string;
  indigo: string;
  glowOpacity: string;
}

const PALETTES: Record<ShareCardTheme, Palette> = {
  dark: {
    bgPage: "#080E13",
    bgCard: "#0E161D",
    bgSubCard: "#121E28",
    bgHeroAccent: "#0F262E",
    border: "#1E2D38",
    borderSubtle: "#16232D",
    borderAccent: "#1F5759",
    text: "#E5EBF0",
    textSecondary: "#A5B5C2",
    textMuted: "#7C8A97",
    primary: "#2DD4BF",
    primarySoft: "#5EEAD4",
    primaryPillBg: "#11303B",
    barTop: "#2DD4BF",
    barBottom: "#0F5156",
    barMuted: "#1B3340",
    amber: "#FBBF24",
    rose: "#FB7185",
    indigo: "#818CF8",
    glowOpacity: "0.18",
  },
  light: {
    bgPage: "#F2F7F7",
    bgCard: "#FFFFFF",
    bgSubCard: "#F6FAFA",
    bgHeroAccent: "#ECFAF8",
    border: "#DCE2E6",
    borderSubtle: "#E7EEF0",
    borderAccent: "#99DED5",
    text: "#0F172A",
    textSecondary: "#374151",
    textMuted: "#5B6672",
    primary: "#0F766E",
    primarySoft: "#0D9488",
    primaryPillBg: "#E3F6F3",
    barTop: "#0F766E",
    barBottom: "#7AD6CB",
    barMuted: "#D4E8E6",
    amber: "#B45309",
    rose: "#BE123C",
    indigo: "#4F46E5",
    glowOpacity: "0.14",
  },
};

function esc(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

function safeNum(v: number, fallback = 0): number {
  return Number.isFinite(v) ? v : fallback;
}

function fmtInt(v: number): string {
  return Math.max(0, Math.round(safeNum(v))).toLocaleString("en-US");
}

function fmtPct(v: number, digits = 1): string {
  return `${Math.max(0, Math.min(100, safeNum(v))).toFixed(digits)}%`;
}

function fmtFixed(v: number, digits = 1): string {
  return Math.max(0, safeNum(v)).toFixed(digits);
}

function fmtDateSpan(report: StatsReport): string {
  const days = report.daily
    .map((d) => d.day)
    .filter((d) => /^\d{4}-\d{2}-\d{2}$/.test(d))
    .sort();
  if (days.length === 0) {
    const now = new Date();
    const y = now.getFullYear();
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const d = String(now.getDate()).padStart(2, "0");
    return `${y}.${m}.${d}`;
  }
  const first = days[0].replace(/-/g, ".");
  const last = days[days.length - 1].replace(/-/g, ".");
  return first === last ? first : `${first} – ${last}`;
}

function topSchemeLabel(report: StatsReport): string | null {
  if (!report.schemes || report.schemes.length === 0) return null;
  const sorted = [...report.schemes].sort((a, b) => b.chars - a.chars);
  const top = sorted[0];
  if (!top || top.chars <= 0) return null;
  return SCHEME_LABELS[top.scheme] ?? top.scheme;
}

function formatReadableModelName(rawId: string): string {
  const trimmed = rawId.trim();
  if (!trimmed || trimmed === "unknown") return "";
  // 将标准检查点代号 otoha-20261202y-... 精简为可读名 Otoha-1202y
  const m = trimmed.match(/^otoha-(\d{4})(\d{4}[a-z]?)(?:-|$)/i);
  if (m) {
    return `Otoha-${m[2]}`;
  }
  if (trimmed.length <= 22) return trimmed;
  return `${trimmed.slice(0, 20)}…`;
}

function topModelLabel(report: StatsReport): string | null {
  if (!report.models || report.models.length === 0) return null;
  const sorted = [...report.models].sort((a, b) => b.chars - a.chars);
  for (const row of sorted) {
    if (row.chars <= 0) continue;
    const label = formatReadableModelName(row.model_id);
    if (label) return label;
  }
  return null;
}

function sanitizeSignature(raw: string): string {
  return raw
    .replace(/[\r\n\t\u0000-\u001F\u007F]/g, " ")
    .trim()
    .slice(0, 32);
}

/** 估算中英混排字符串在指定字号下的近似像素宽度，用于胶囊自适应定位。 */
function estimateTextWidth(text: string, fontSize: number): number {
  let units = 0;
  for (const ch of text) {
    units += ch.charCodeAt(0) > 127 ? 1.0 : 0.58;
  }
  return Math.ceil(units * fontSize);
}

/** 渲染 Otoha 精简矢量徽标（无外链、极光色）。 */
function renderBrandMark(x: number, y: number, size: number, p: Palette): string {
  const scale = size / 40;
  return `
    <g transform="translate(${x}, ${y}) scale(${scale.toFixed(4)})">
      <rect x="0" y="0" width="40" height="40" rx="11" fill="${p.primaryPillBg}" stroke="${p.borderAccent}" stroke-width="1.2"/>
      <path d="M11 27.5 C12.5 16.5, 19.5 10.5, 29.5 10 C27.2 18.8, 22.2 25.2, 13.8 28.4 Z" fill="${p.primary}" fill-opacity="0.92"/>
      <path d="M13 28.5 C17.5 23.2, 22.8 18.2, 28.5 11.5" stroke="${p.bgCard}" stroke-width="2" stroke-linecap="round" fill="none"/>
      <circle cx="28.2" cy="27.2" r="3" fill="${p.primarySoft}"/>
    </g>
  `;
}

/** 渲染每日字数柱状趋势图（取最近最多 maxBars 天）。 */
function renderDailyChart(
  daily: DailyPoint[],
  x: number,
  y: number,
  w: number,
  h: number,
  maxBars: number,
  p: Palette,
): string {
  const sorted = [...daily]
    .filter((d) => /^\d{4}-\d{2}-\d{2}$/.test(d.day))
    .sort((a, b) => a.day.localeCompare(b.day));
  const slice = sorted.slice(-maxBars);
  const padX = 22;
  const headerY = y + 26;
  const plotTop = y + 46;
  const plotBottom = y + h - 28;
  const plotH = Math.max(24, plotBottom - plotTop);
  const plotW = w - padX * 2;

  if (slice.length === 0) {
    return `
      <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
      <text x="${x + padX}" y="${headerY}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">每日输入字数趋势</text>
      <text x="${x + w / 2}" y="${y + h / 2 + 12}" text-anchor="middle" font-family="${FONT_SANS}" font-size="13" fill="${p.textMuted}">暂无多日趋势数据</text>
    `;
  }

  let peakIdx = 0;
  let peakVal = 0;
  slice.forEach((d, idx) => {
    if (d.chars > peakVal) {
      peakVal = d.chars;
      peakIdx = idx;
    }
  });
  const maxVal = Math.max(peakVal, 1);
  const peakDayShort = slice[peakIdx].day.slice(5);
  const peakBadge = `单日最高 ${peakDayShort} · ${fmtInt(peakVal)} 字`;

  const n = slice.length;
  const gap = n > 20 ? 5 : n > 10 ? 8 : 12;
  const rawBarW = (plotW - gap * Math.max(0, n - 1)) / n;
  const barW = Math.min(34, Math.max(4, rawBarW));
  const totalBarsW = barW * n + gap * Math.max(0, n - 1);
  const startX = x + padX + (plotW - totalBarsW) / 2;

  const bars: string[] = [];
  const labels: string[] = [];
  const stepLabel = n <= 7 ? 1 : n <= 14 ? 2 : Math.ceil(n / 6);

  slice.forEach((d, i) => {
    const ratio = d.chars / maxVal;
    const bh = d.chars > 0 ? Math.max(4, Math.round(ratio * plotH)) : 2;
    const bx = startX + i * (barW + gap);
    const by = plotBottom - bh;
    const fill = i === peakIdx && d.chars > 0 ? p.primary : "url(#otohaBarGrad)";
    const opacity = d.chars > 0 ? (i === peakIdx ? "1" : "0.78") : "0.25";
    bars.push(
      `<rect x="${bx.toFixed(1)}" y="${by.toFixed(1)}" width="${barW.toFixed(1)}" height="${bh}" rx="${Math.min(4, barW / 2).toFixed(1)}" fill="${fill}" fill-opacity="${opacity}"/>`,
    );
    if (i === 0 || i === n - 1 || i % stepLabel === 0) {
      labels.push(
        `<text x="${(bx + barW / 2).toFixed(1)}" y="${y + h - 10}" text-anchor="middle" font-family="${FONT_MONO}" font-size="11" fill="${p.textMuted}">${esc(d.day.slice(5))}</text>`,
      );
    }
  });

  return `
    <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
    <text x="${x + padX}" y="${headerY}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">每日输入字数趋势（${slice.length} 天）</text>
    <text x="${x + w - padX}" y="${headerY}" text-anchor="end" font-family="${FONT_MONO}" font-size="12" font-weight="600" fill="${p.primary}">${esc(peakBadge)}</text>
    <line x1="${x + padX}" y1="${plotBottom}" x2="${x + w - padX}" y2="${plotBottom}" stroke="${p.border}" stroke-width="1"/>
    <line x1="${x + padX}" y1="${(plotTop + plotH / 2).toFixed(1)}" x2="${x + w - padX}" y2="${(plotTop + plotH / 2).toFixed(1)}" stroke="${p.borderSubtle}" stroke-width="1" stroke-dasharray="3 4"/>
    ${bars.join("\n")}
    ${labels.join("\n")}
  `;
}

/** 渲染 24 小时活跃节律柱状图。 */
function renderHourlyChart(
  hourly: HourlyPoint[],
  x: number,
  y: number,
  w: number,
  h: number,
  p: Palette,
): string {
  const padX = 22;
  const headerY = y + 26;
  const plotTop = y + 46;
  const plotBottom = y + h - 28;
  const plotH = Math.max(24, plotBottom - plotTop);
  const plotW = w - padX * 2;

  const buckets = new Array<number>(24).fill(0);
  for (const pt of hourly) {
    if (pt.hour >= 0 && pt.hour < 24) {
      buckets[pt.hour] += Math.max(0, safeNum(pt.chars));
    }
  }
  let peakHour = 0;
  let peakVal = 0;
  buckets.forEach((v, idx) => {
    if (v > peakVal) {
      peakVal = v;
      peakHour = idx;
    }
  });
  const maxVal = Math.max(peakVal, 1);
  const peakText =
    peakVal > 0
      ? `最活跃 ${String(peakHour).padStart(2, "0")}:00 · ${fmtInt(peakVal)} 字`
      : "暂无时段记录";

  const gap = 6;
  const barW = (plotW - gap * 23) / 24;
  const bars: string[] = [];
  const ticks: string[] = [];

  buckets.forEach((v, hr) => {
    const bx = x + padX + hr * (barW + gap);
    const bh = v > 0 ? Math.max(4, Math.round((v / maxVal) * plotH)) : 2;
    const by = plotBottom - bh;
    const fill = hr === peakHour && v > 0 ? p.primary : "url(#otohaBarGrad)";
    const opacity = v > 0 ? (hr === peakHour ? "1" : "0.72") : "0.24";
    bars.push(
      `<rect x="${bx.toFixed(1)}" y="${by.toFixed(1)}" width="${barW.toFixed(1)}" height="${bh}" rx="${Math.min(4, barW / 2).toFixed(1)}" fill="${fill}" fill-opacity="${opacity}"/>`,
    );
    if (hr === 0 || hr === 6 || hr === 12 || hr === 18 || hr === 23) {
      ticks.push(
        `<text x="${(bx + barW / 2).toFixed(1)}" y="${y + h - 10}" text-anchor="middle" font-family="${FONT_MONO}" font-size="11" fill="${p.textMuted}">${String(hr).padStart(2, "0")}h</text>`,
      );
    }
  });

  return `
    <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
    <text x="${x + padX}" y="${headerY}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">24 小时打字节律分布</text>
    <text x="${x + w - padX}" y="${headerY}" text-anchor="end" font-family="${FONT_MONO}" font-size="12" font-weight="600" fill="${p.primary}">${esc(peakText)}</text>
    <line x1="${x + padX}" y1="${plotBottom}" x2="${x + w - padX}" y2="${plotBottom}" stroke="${p.border}" stroke-width="1"/>
    ${bars.join("\n")}
    ${ticks.join("\n")}
  `;
}

/** 渲染竖版海报底部的候选来源占比条。 */
function renderSourceBreakdown(
  sources: SourceBreakdown,
  x: number,
  y: number,
  w: number,
  h: number,
  p: Palette,
): string {
  const padX = 22;
  const groups = [
    { label: "神经首选", count: Math.max(0, safeNum(sources.otoha_top1)), color: p.primary },
    {
      label: "备选与前缀",
      count: Math.max(0, safeNum(sources.otoha_alt) + safeNum(sources.otoha_word)),
      color: p.indigo,
    },
    {
      label: "短语与工具",
      count: Math.max(0, safeNum(sources.user_phrase) + safeNum(sources.utility)),
      color: p.amber,
    },
    { label: "词库直出", count: Math.max(0, safeNum(sources.rime_fallback)), color: p.textMuted },
  ];
  const total = groups.reduce((acc, g) => acc + g.count, 0);
  const barX = x + padX;
  const barY = y + 44;
  const barW = w - padX * 2;
  const barH = 14;

  const segs: string[] = [];
  let cursor = barX;
  if (total > 0) {
    groups.forEach((g, idx) => {
      if (g.count <= 0) return;
      const segW = idx === groups.length - 1 ? Math.max(2, barX + barW - cursor) : (g.count / total) * barW;
      segs.push(
        `<rect x="${cursor.toFixed(1)}" y="${barY}" width="${Math.max(2, segW).toFixed(1)}" height="${barH}" fill="${g.color}"/>`,
      );
      cursor += segW;
    });
  } else {
    segs.push(`<rect x="${barX}" y="${barY}" width="${barW}" height="${barH}" fill="${p.barMuted}"/>`);
  }

  const colW = barW / 4;
  const legends = groups.map((g, i) => {
    const lx = barX + i * colW;
    const ly = barY + 38;
    const pct = total > 0 ? ((g.count / total) * 100).toFixed(1) : "0.0";
    return `
      <g>
        <circle cx="${(lx + 5).toFixed(1)}" cy="${ly - 4}" r="4.5" fill="${g.color}"/>
        <text x="${(lx + 15).toFixed(1)}" y="${ly}" font-family="${FONT_SANS}" font-size="12" fill="${p.textSecondary}">${esc(g.label)}</text>
        <text x="${(lx + 15).toFixed(1)}" y="${ly + 19}" font-family="${FONT_MONO}" font-size="13" font-weight="700" fill="${p.text}">${pct}%</text>
      </g>
    `;
  });

  return `
    <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
    <text x="${x + padX}" y="${y + 26}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">上屏来源构成</text>
    <text x="${x + w - padX}" y="${y + 26}" text-anchor="end" font-family="${FONT_MONO}" font-size="12" fill="${p.textMuted}">共 ${fmtInt(total)} 次上屏</text>
    <clipPath id="otohaSourceBarClip">
      <rect x="${barX}" y="${barY}" width="${barW}" height="${barH}" rx="7"/>
    </clipPath>
    <g clip-path="url(#otohaSourceBarClip)">
      ${segs.join("\n")}
    </g>
    ${legends.join("\n")}
  `;
}

function buildKpiItems(report: StatsReport) {
  const ov = report.overview;
  const fourth =
    ov.tab_cycles_total >= 5
      ? {
          label: "Tab 整句救回",
          value: fmtFixed(ov.tab_rescue_rate_pct, 1),
          unit: "%",
          sub: `缓存命中 ${fmtPct(ov.cache_hit_rate_pct)}`,
        }
      : {
          label: "缓存命中率",
          value: fmtFixed(ov.cache_hit_rate_pct, 1),
          unit: "%",
          sub: `剪枝省算 ${fmtPct(ov.beam_pruned_pct)}`,
        };
  return [
    {
      label: "平均字速",
      value: fmtFixed(ov.cpm, 1),
      unit: "字/分",
      sub: `10 秒峰值 ${fmtFixed(ov.peak_cpm, 1)} 字/分`,
    },
    {
      label: "平均码长",
      value: fmtFixed(ov.avg_code_length, 2),
      unit: "键/字",
      sub: `退格率 ${fmtPct(ov.backspace_rate_pct)}`,
    },
    {
      label: "本地推理延迟",
      value: fmtFixed(ov.p50_latency_ms, 1),
      unit: "ms",
      sub: `P95 ${fmtFixed(ov.p95_latency_ms, 1)} ms`,
    },
    fourth,
  ];
}

function renderFooterTags(
  report: StatsReport,
  opts: ShareCardOptions,
  x: number,
  y: number,
  w: number,
  p: Palette,
): string {
  const envParts: string[] = [];
  if (opts.showScheme) {
    const s = topSchemeLabel(report);
    if (s) envParts.push(s);
  }
  if (opts.showModel) {
    const m = topModelLabel(report);
    if (m) envParts.push(m);
  }

  const leftText =
    envParts.length > 0
      ? `纯本地零明文聚合 · ${envParts.join(" · ")}`
      : "纯本地零明文聚合 · 物理零联网推理";

  const sig = opts.showSignature ? sanitizeSignature(opts.signature) : "";
  const ver = opts.appVersion.trim();
  const brandTail = ver ? `Otoha IME v${ver}` : "Otoha IME";
  const rightText = sig ? `${sig} · ${brandTail}` : brandTail;

  return `
    <g>
      <circle cx="${x + 5}" cy="${y - 4}" r="4" fill="${p.primary}"/>
      <text x="${x + 16}" y="${y}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textMuted}">${esc(leftText)}</text>
      <text x="${x + w}" y="${y}" text-anchor="end" font-family="${FONT_MONO}" font-size="12.5" font-weight="600" fill="${p.textSecondary}">${esc(rightText)}</text>
    </g>
  `;
}

function renderHeader(
  report: StatsReport,
  x: number,
  y: number,
  w: number,
  p: Palette,
): string {
  const rangeLabel = RANGE_LABELS[report.range] ?? report.range;
  const dateSpan = fmtDateSpan(report);
  const pillW = estimateTextWidth(rangeLabel, 13) + 26;
  const pillX = x + w - pillW;

  return `
    <g>
      ${renderBrandMark(x, y, 42, p)}
      <text x="${x + 56}" y="${y + 20}" font-family="${FONT_SANS}" font-size="22" font-weight="700" fill="${p.text}">音羽输入报告</text>
      <text x="${x + 56}" y="${y + 39}" font-family="${FONT_MONO}" font-size="11" letter-spacing="1.4" fill="${p.textMuted}">OTOHA LOCAL TYPING REPORT</text>
      <rect x="${pillX}" y="${y + 1}" width="${pillW}" height="24" rx="12" fill="${p.primaryPillBg}" stroke="${p.borderAccent}" stroke-width="1"/>
      <text x="${pillX + pillW / 2}" y="${y + 17.5}" text-anchor="middle" font-family="${FONT_SANS}" font-size="12" font-weight="600" fill="${p.primary}">${esc(rangeLabel)}</text>
      <text x="${x + w}" y="${y + 42}" text-anchor="end" font-family="${FONT_MONO}" font-size="12" fill="${p.textMuted}">${esc(dateSpan)}</text>
    </g>
  `;
}

function renderSvgShell(width: number, height: number, p: Palette, inner: string): string {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
  <defs>
    <radialGradient id="otohaGlow" cx="12%" cy="8%" r="65%">
      <stop offset="0%" stop-color="${p.primary}" stop-opacity="${p.glowOpacity}"/>
      <stop offset="100%" stop-color="${p.bgPage}" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="otohaBarGrad" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="${p.barTop}"/>
      <stop offset="100%" stop-color="${p.barBottom}"/>
    </linearGradient>
  </defs>
  <rect x="0" y="0" width="${width}" height="${height}" fill="${p.bgPage}"/>
  <rect x="0" y="0" width="${width}" height="${height}" fill="url(#otohaGlow)"/>
  <rect x="28" y="28" width="${width - 56}" height="${height - 56}" rx="20" fill="${p.bgCard}" stroke="${p.border}" stroke-width="1.2"/>
  ${inner}
</svg>`;
}

function renderLandscapeCard(report: StatsReport, opts: ShareCardOptions, p: Palette): string {
  const { width, height } = CARD_DIMENSIONS.landscape;
  const pad = 64;
  const contentW = width - pad * 2; // 1072
  const ov = report.overview;

  // 1. 双主视觉 Hero 卡片（2 列，间距 20）
  const heroGap = 20;
  const heroW = (contentW - heroGap) / 2;
  const heroY = 132;
  const heroH = 142;

  const charsStr = fmtInt(ov.chars_total);
  const charsMeta = `连续活跃 ${ov.streak_days} 天 · 累计 ${ov.active_days} 天 · ${fmtInt(ov.commits_total)} 次上屏`;
  const hitStr = fmtPct(ov.top1_hit_rate_pct);
  const hitMeta = `神经整句辅助 ${fmtPct(ov.neural_assist_rate_pct)} · ${fmtInt(ov.predict_calls)} 次本地预测`;

  const heroSection = `
    <g>
      <rect x="${pad}" y="${heroY}" width="${heroW}" height="${heroH}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
      <text x="${pad + 24}" y="${heroY + 30}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">累计输入字数</text>
      <text x="${pad + 24}" y="${heroY + 92}" font-family="${FONT_MONO}" font-size="50" font-weight="700" fill="${p.text}">${esc(charsStr)}<tspan dx="8" font-family="${FONT_SANS}" font-size="18" font-weight="500" fill="${p.textMuted}">字</tspan></text>
      <text x="${pad + 24}" y="${heroY + 122}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textMuted}">${esc(charsMeta)}</text>

      <rect x="${pad + heroW + heroGap}" y="${heroY}" width="${heroW}" height="${heroH}" rx="14" fill="${p.bgHeroAccent}" stroke="${p.borderAccent}" stroke-width="1"/>
      <text x="${pad + heroW + heroGap + 24}" y="${heroY + 30}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.primary}">神经首选命中率（P@1）</text>
      <text x="${pad + heroW + heroGap + 24}" y="${heroY + 92}" font-family="${FONT_MONO}" font-size="50" font-weight="700" fill="${p.primary}">${esc(hitStr)}</text>
      <text x="${pad + heroW + heroGap + 24}" y="${heroY + 122}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textSecondary}">${esc(hitMeta)}</text>
    </g>
  `;

  // 2. 四格 KPI 指标条
  const kpiY = 294;
  const kpiH = 92;
  const kpiGap = 16;
  const kpiW = (contentW - kpiGap * 3) / 4;
  const kpiCards = buildKpiItems(report)
    .map((item, idx) => {
      const kx = pad + idx * (kpiW + kpiGap);
      return `
        <g>
          <rect x="${kx.toFixed(1)}" y="${kpiY}" width="${kpiW.toFixed(1)}" height="${kpiH}" rx="12" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
          <text x="${(kx + 18).toFixed(1)}" y="${kpiY + 26}" font-family="${FONT_SANS}" font-size="12" fill="${p.textMuted}">${esc(item.label)}</text>
          <text x="${(kx + 18).toFixed(1)}" y="${kpiY + 56}" font-family="${FONT_MONO}" font-size="23" font-weight="700" fill="${p.text}">${esc(item.value)}<tspan dx="${item.unit === "%" ? "2" : "5"}" font-family="${item.unit === "%" || item.unit === "ms" ? FONT_MONO : FONT_SANS}" font-size="13" font-weight="500" fill="${p.textMuted}">${esc(item.unit)}</tspan></text>
          <text x="${(kx + 18).toFixed(1)}" y="${kpiY + 78}" font-family="${FONT_SANS}" font-size="11.5" fill="${p.textMuted}">${esc(item.sub)}</text>
        </g>
      `;
    })
    .join("\n");

  // 3. 主视觉趋势图（今日看 24 小时节律，多日看每日趋势）
  const chartY = 406;
  const chartH = 168;
  const useHourly = report.range === "today" || report.daily.length <= 1;
  const chartSection = useHourly
    ? renderHourlyChart(report.hourly, pad, chartY, contentW, chartH, p)
    : renderDailyChart(report.daily, pad, chartY, contentW, chartH, 30, p);

  const inner = `
    ${renderHeader(report, pad, 62, contentW, p)}
    <line x1="${pad}" y1="116" x2="${pad + contentW}" y2="116" stroke="${p.borderSubtle}" stroke-width="1"/>
    ${heroSection}
    ${kpiCards}
    ${chartSection}
    ${renderFooterTags(report, opts, pad, 616, contentW, p)}
  `;

  return renderSvgShell(width, height, p, inner);
}

function renderPortraitCard(report: StatsReport, opts: ShareCardOptions, p: Palette): string {
  const { width, height } = CARD_DIMENSIONS.portrait;
  const pad = 60;
  const contentW = width - pad * 2; // 780
  const ov = report.overview;

  // 1. 双主视觉 Hero 卡片
  const heroGap = 18;
  const heroW = (contentW - heroGap) / 2;
  const heroY = 140;
  const heroH = 152;

  const charsStr = fmtInt(ov.chars_total);
  const charsMeta = `连续 ${ov.streak_days} 天 · 累计 ${ov.active_days} 天`;
  const hitStr = fmtPct(ov.top1_hit_rate_pct);
  const hitMeta = `神经辅助 ${fmtPct(ov.neural_assist_rate_pct)}`;

  const heroSection = `
    <g>
      <rect x="${pad}" y="${heroY}" width="${heroW}" height="${heroH}" rx="14" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
      <text x="${pad + 22}" y="${heroY + 30}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.textSecondary}">累计输入字数</text>
      <text x="${pad + 22}" y="${heroY + 94}" font-family="${FONT_MONO}" font-size="44" font-weight="700" fill="${p.text}">${esc(charsStr)}<tspan dx="6" font-family="${FONT_SANS}" font-size="16" font-weight="500" fill="${p.textMuted}">字</tspan></text>
      <text x="${pad + 22}" y="${heroY + 128}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textMuted}">${esc(charsMeta)}</text>

      <rect x="${pad + heroW + heroGap}" y="${heroY}" width="${heroW}" height="${heroH}" rx="14" fill="${p.bgHeroAccent}" stroke="${p.borderAccent}" stroke-width="1"/>
      <text x="${pad + heroW + heroGap + 22}" y="${heroY + 30}" font-family="${FONT_SANS}" font-size="13" font-weight="600" fill="${p.primary}">神经首选命中率（P@1）</text>
      <text x="${pad + heroW + heroGap + 22}" y="${heroY + 94}" font-family="${FONT_MONO}" font-size="44" font-weight="700" fill="${p.primary}">${esc(hitStr)}</text>
      <text x="${pad + heroW + heroGap + 22}" y="${heroY + 128}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textSecondary}">${esc(hitMeta)}</text>
    </g>
  `;

  // 2. 2×2 KPI 网格
  const kpiY = 312;
  const kpiGap = 16;
  const kpiW = (contentW - kpiGap) / 2;
  const kpiH = 92;
  const kpiCards = buildKpiItems(report)
    .map((item, idx) => {
      const col = idx % 2;
      const row = Math.floor(idx / 2);
      const kx = pad + col * (kpiW + kpiGap);
      const ky = kpiY + row * (kpiH + kpiGap);
      return `
        <g>
          <rect x="${kx.toFixed(1)}" y="${ky}" width="${kpiW.toFixed(1)}" height="${kpiH}" rx="12" fill="${p.bgSubCard}" stroke="${p.borderSubtle}" stroke-width="1"/>
          <text x="${(kx + 20).toFixed(1)}" y="${ky + 26}" font-family="${FONT_SANS}" font-size="12.5" fill="${p.textMuted}">${esc(item.label)}</text>
          <text x="${(kx + 20).toFixed(1)}" y="${ky + 57}" font-family="${FONT_MONO}" font-size="25" font-weight="700" fill="${p.text}">${esc(item.value)}<tspan dx="${item.unit === "%" ? "2" : "6"}" font-family="${item.unit === "%" || item.unit === "ms" ? FONT_MONO : FONT_SANS}" font-size="13.5" font-weight="500" fill="${p.textMuted}">${esc(item.unit)}</tspan></text>
          <text x="${(kx + 20).toFixed(1)}" y="${ky + 79}" font-family="${FONT_SANS}" font-size="12" fill="${p.textMuted}">${esc(item.sub)}</text>
        </g>
      `;
    })
    .join("\n");

  // 3. 每日趋势图 + 24 小时节律图 + 来源分布条
  const dailySection = renderDailyChart(report.daily, pad, 534, contentW, 184, 21, p);
  const hourlySection = renderHourlyChart(report.hourly, pad, 738, contentW, 168, p);
  const sourceSection = renderSourceBreakdown(report.sources, pad, 926, contentW, 128, p);

  const inner = `
    ${renderHeader(report, pad, 64, contentW, p)}
    <line x1="${pad}" y1="120" x2="${pad + contentW}" y2="120" stroke="${p.borderSubtle}" stroke-width="1"/>
    ${heroSection}
    ${kpiCards}
    ${dailySection}
    ${hourlySection}
    ${sourceSection}
    <line x1="${pad}" y1="1084" x2="${pad + contentW}" y2="1084" stroke="${p.borderSubtle}" stroke-width="1"/>
    ${renderFooterTags(report, opts, pad, 1126, contentW, p)}
  `;

  return renderSvgShell(width, height, p, inner);
}

/** 根据脱敏统计报告与选项生成自包含的矢量 SVG 分享卡片字符串。 */
export function buildShareCardSvg(report: StatsReport, opts: ShareCardOptions): string {
  const palette = PALETTES[opts.theme] ?? PALETTES.dark;
  return opts.aspect === "portrait"
    ? renderPortraitCard(report, opts, palette)
    : renderLandscapeCard(report, opts, palette);
}
