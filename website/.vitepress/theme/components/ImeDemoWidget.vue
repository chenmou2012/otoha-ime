<script setup lang="ts">
/**
 * 1:1 复刻 Otoha V2（Fcitx5 / Weasel）极光悬浮候选窗，涵盖五大真实交互演示：
 * 1. 上下文消歧（默认）：用户可直接点击切换前文语境，观察同一串拼音实时翻转首选结果；
 * 2. 离线工具箱（ORP v1）：展示数学计算、日期、人民币大写与直角引号等零网络即时结果；
 * 3. 复杂同音 / 4. 切分歧义 / 5. 小鹤双拼：完整保留 Tab 原地整句轮换与差异注释。
 *
 * 许可证：GPL-3.0-or-later
 */

import { Moon, Pause, Play, Sun } from "lucide-vue-next";
import { useData } from "vitepress";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

interface SentenceVariant {
  text: string;
  preedit: string;
  diffComment?: string;
}

interface PrefixCandidate {
  text: string;
  neuralUnderline?: boolean;
  comment?: string;
}

interface ContextOption {
  id: string;
  tag: string;
  contextText: string;
  topText: string;
  diffComment: string;
  prefixCandidates: PrefixCandidate[];
}

interface ContextPairGroup {
  id: string;
  label: string;
  pinyin: string;
  options: [ContextOption, ContextOption];
}

interface ToolboxCase {
  id: string;
  label: string;
  promptBefore: string;
  preedit: string;
  primaryText: string;
  primaryComment: string;
  prefixCandidates: PrefixCandidate[];
  note: string;
}

interface TabCycleScene {
  id: "homophone" | "segmentation" | "flypy";
  label: string;
  promptBefore: string;
  variants: SentenceVariant[];
  prefixCandidates: PrefixCandidate[];
  caption: string;
}

interface TextSegment {
  text: string;
  changed: boolean;
}

interface PreeditToken {
  text: string;
  changed: boolean;
  breakAfter: boolean;
}

type SceneId = "context" | "toolbox" | "homophone" | "segmentation" | "flypy";

const SCENE_TABS: { id: SceneId; label: string }[] = [
  { id: "context", label: "上下文消歧" },
  { id: "toolbox", label: "离线工具箱" },
  { id: "homophone", label: "复杂同音" },
  { id: "segmentation", label: "切分歧义" },
  { id: "flypy", label: "小鹤双拼" },
];

/** V2 上下文消歧两组真实反事实最小对（同一串拼音随前文语境实时翻转） */
const CONTEXT_GROUPS: ContextPairGroup[] = [
  {
    id: "yingxiang",
    label: "影像 ↔ 影响",
    pinyin: "kan'yi'xia'ying'xiang",
    options: [
      {
        id: "medical",
        tag: "医疗语境",
        contextText: "医院刚做完 CT MRI 肺部平扫，",
        topText: "看一下影像",
        diffComment: "上下文命中 · 影像",
        prefixCandidates: [
          { text: "看一下", neuralUnderline: true },
          { text: "影像", neuralUnderline: true },
          { text: "影响" },
          { text: "看" },
          { text: "坎" },
          { text: "勘" },
        ],
      },
      {
        id: "macro",
        tag: "宏观财经",
        contextText: "CPI GDP 降息政策落地后，",
        topText: "看一下影响",
        diffComment: "上下文命中 · 影响",
        prefixCandidates: [
          { text: "看一下", neuralUnderline: true },
          { text: "影响", neuralUnderline: true },
          { text: "影像" },
          { text: "看" },
          { text: "坎" },
          { text: "勘" },
        ],
      },
    ],
  },
  {
    id: "xiancun",
    label: "显存 ↔ 现存",
    pinyin: "xian'cun'yi'jing'man'le",
    options: [
      {
        id: "gpu",
        tag: "本地推理",
        contextText: "NVIDIA RTX CUDA 跑大模型，",
        topText: "显存已经满了",
        diffComment: "上下文命中 · 显存",
        prefixCandidates: [
          { text: "显存", neuralUnderline: true },
          { text: "现存" },
          { text: "已经", neuralUnderline: true },
          { text: "县村" },
          { text: "显" },
          { text: "现" },
        ],
      },
      {
        id: "warehouse",
        tag: "仓储盘点",
        contextText: "冷库盘点应急物资储备，",
        topText: "现存已经满了",
        diffComment: "上下文命中 · 现存",
        prefixCandidates: [
          { text: "现存", neuralUnderline: true },
          { text: "显存" },
          { text: "已经", neuralUnderline: true },
          { text: "县村" },
          { text: "现" },
          { text: "显" },
        ],
      },
    ],
  },
];

/** ORP v1 零网络离线实用工具箱演示 */
const TOOLBOX_CASES: ToolboxCase[] = [
  {
    id: "calc",
    label: "=sqrt(2)*100",
    promptBefore: "估算斜边长度：",
    preedit: "=sqrt(2)*100",
    primaryText: "141.4214",
    primaryComment: "ORP 本地求值",
    prefixCandidates: [
      { text: "141.42", comment: "两位小数" },
      { text: "141.421356", comment: "高精度" },
      { text: "=sqrt(2)*100", comment: "原式" },
    ],
    note: "输入 = 即可离线执行四则、幂次与常用数学函数求值，零网络、零外部进程。",
  },
  {
    id: "date",
    label: "date",
    promptBefore: "发布记录日期：",
    preedit: "date",
    primaryText: "2026-12-13",
    primaryComment: "ISO 日期",
    prefixCandidates: [
      { text: "2026年12月13日", comment: "中文日期" },
      { text: "2026/12/13" },
      { text: "星期日" },
      { text: "date", comment: "英文原文" },
    ],
    note: "ORP 规则包内置日期、时间与星期展开，按 1–5 直接上屏。",
  },
  {
    id: "rmb",
    label: "rmb",
    promptBefore: "报销单大写金额：",
    preedit: "rmb12345",
    primaryText: "壹万贰仟叁佰肆拾伍元整",
    primaryComment: "人民币大写",
    prefixCandidates: [
      { text: "¥12,345.00", comment: "千分位" },
      { text: "12345元" },
      { text: "rmb12345" },
    ],
    note: "输入 rmb + 数字即时转换财务规范人民币大写与千分位金额，全程本机计算。",
  },
  {
    id: "quote",
    label: "Shift+[",
    promptBefore: "技术文档排版：",
    preedit: "Shift + [",
    primaryText: "「」",
    primaryComment: "直角引号 · 光标居中",
    prefixCandidates: [
      { text: "『』", comment: "双直角引号" },
      { text: "【】" },
      { text: "《》" },
      { text: "〔〕" },
    ],
    note: "内置成对中文排版符号与直角引号快捷输出，方便技术写作与 Markdown 编辑。",
  },
];

const TAB_SCENES: TabCycleScene[] = [
  {
    id: "homophone",
    label: "复杂同音",
    promptBefore: "排查记录：",
    variants: [
      {
        text: "他在实验室做了好几次实验",
        preedit: "ta'zai'shi'yan'shi'zuo'le'hao'ji'ci'shi'yan",
      },
      {
        text: "他在实验室做了好几次试验",
        preedit: "ta'zai'shi'yan'shi'zuo'le'hao'ji'ci'shi'yan",
        diffComment: "2/5 · 实验→试验",
      },
      {
        text: "她在实验室做了好几次实验",
        preedit: "ta'zai'shi'yan'shi'zuo'le'hao'ji'ci'shi'yan",
        diffComment: "3/5 · 他在→她在",
      },
      {
        text: "她在实验室做了好几次试验",
        preedit: "ta'zai'shi'yan'shi'zuo'le'hao'ji'ci'shi'yan",
        diffComment: "4/5 · 他在→她在, 实验→试验",
      },
      {
        text: "他在实验室作了好几次实验",
        preedit: "ta'zai'shi'yan'shi'zuo'le'hao'ji'ci'shi'yan",
        diffComment: "5/5 · 做了→作了",
      },
    ],
    prefixCandidates: [
      { text: "他在", neuralUnderline: true },
      { text: "她在", neuralUnderline: true },
      { text: "它在" },
      { text: "他再" },
      { text: "他" },
      { text: "她" },
    ],
    caption:
      "同音多重歧义（实验/试验、他/她、做了/作了）：停手亮起 ⇥，按 Tab 原地遍历 5 路整句。",
  },
  {
    id: "segmentation",
    label: "切分歧义",
    promptBefore: "行程安排：",
    variants: [
      {
        text: "他说这个周末想去先看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xian'kan'zhan'lan",
      },
      {
        text: "他说这个周末想去西安看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xi'an'kan'zhan'lan",
        diffComment: "2/6 · 先→西安",
      },
      {
        text: "她说这个周末想去西安看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xi'an'kan'zhan'lan",
        diffComment: "3/6 · 他说→她说",
      },
      {
        text: "她说这个周末想去先看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xian'kan'zhan'lan",
        diffComment: "4/6 · 西安→先",
      },
      {
        text: "他说这个周末想去现看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xian'kan'zhan'lan",
        diffComment: "5/6 · 先看→现看",
      },
      {
        text: "她说这个周末想去现看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xian'kan'zhan'lan",
        diffComment: "6/6 · 他说→她说, 先看→现看",
      },
    ],
    prefixCandidates: [
      { text: "他说", neuralUnderline: true },
      { text: "她说", neuralUnderline: true },
      { text: "他说着" },
      { text: "她说着" },
      { text: "它说" },
      { text: "他" },
    ],
    caption:
      "连续无分隔键入 xian：多路径解码在 xian 与 xi'an 间实时重切音节并给出 6 路整句。",
  },
  {
    id: "flypy",
    label: "小鹤双拼",
    promptBefore: "会议纪要：",
    variants: [
      {
        text: "他在会上作了详细汇报和总结",
        preedit: "ta'zai'hui'shang'zuo'le'xiang'xi'hui'bao'he'zong'jie",
      },
      {
        text: "他在会上做了详细汇报和总结",
        preedit: "ta'zai'hui'shang'zuo'le'xiang'xi'hui'bao'he'zong'jie",
        diffComment: "2/5 · 作了→做了",
      },
      {
        text: "她在会上作了详细汇报和总结",
        preedit: "ta'zai'hui'shang'zuo'le'xiang'xi'hui'bao'he'zong'jie",
        diffComment: "3/5 · 他在→她在",
      },
      {
        text: "她在会上做了详细汇报和总结",
        preedit: "ta'zai'hui'shang'zuo'le'xiang'xi'hui'bao'he'zong'jie",
        diffComment: "4/5 · 他在→她在, 作了→做了",
      },
      {
        text: "他在会上作了详细回报和总结",
        preedit: "ta'zai'hui'shang'zuo'le'xiang'xi'hui'bao'he'zong'jie",
        diffComment: "5/5 · 汇报→回报",
      },
    ],
    prefixCandidates: [
      { text: "他在", neuralUnderline: true },
      { text: "她在", neuralUnderline: true },
      { text: "它在" },
      { text: "他再" },
      { text: "他" },
      { text: "她" },
    ],
    caption:
      "小鹤双拼自动在编码行展开全拼音节，同样支持上下文消歧、⇥ 提示与 5 路整句 Tab 轮换。",
  },
];

function computeDiffSegments(prev: string, curr: string): TextSegment[] {
  if (!prev || prev === curr) {
    return [{ text: curr, changed: false }];
  }
  const a = Array.from(prev);
  const b = Array.from(curr);

  if (a.length === b.length) {
    const out: TextSegment[] = [];
    let i = 0;
    while (i < b.length) {
      const diff = a[i] !== b[i];
      let j = i + 1;
      while (j < b.length && (a[j] !== b[j]) === diff) {
        j += 1;
      }
      out.push({ text: b.slice(i, j).join(""), changed: diff });
      i = j;
    }
    return out;
  }

  const minLen = Math.min(a.length, b.length);
  let pref = 0;
  while (pref < minLen && a[pref] === b[pref]) pref += 1;
  let suf = 0;
  while (pref + suf < minLen && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf += 1;
  const out: TextSegment[] = [];
  if (pref > 0) out.push({ text: b.slice(0, pref).join(""), changed: false });
  if (b.length - suf > pref) out.push({ text: b.slice(pref, b.length - suf).join(""), changed: true });
  if (suf > 0) out.push({ text: b.slice(b.length - suf).join(""), changed: false });
  return out;
}

function buildPreeditTokens(prev: string, curr: string): PreeditToken[] {
  if (!curr.includes("'")) {
    return [{ text: curr, changed: Boolean(prev && prev !== curr), breakAfter: false }];
  }
  const prevParts = prev ? prev.split("'") : [];
  const currParts = curr.split("'");

  let pref = 0;
  let suf = 0;
  const hasChange = Boolean(prev && prev !== curr);
  if (hasChange) {
    const minLen = Math.min(prevParts.length, currParts.length);
    while (pref < minLen && prevParts[pref] === currParts[pref]) pref += 1;
    while (
      pref + suf < minLen &&
      prevParts[prevParts.length - 1 - suf] === currParts[currParts.length - 1 - suf]
    ) {
      suf += 1;
    }
  }

  const changeEnd = currParts.length - suf;
  return currParts.map((part, idx) => {
    const isLast = idx === currParts.length - 1;
    const isChanged = hasChange && idx >= pref && idx < changeEnd;
    return {
      text: isLast ? part : `${part}'`,
      changed: isChanged,
      breakAfter: !isLast,
    };
  });
}

const { isDark } = useData();
const activeSceneId = ref<SceneId>("context");

// 上下文消歧状态
const ctxGroupIdx = ref<number>(0);
const ctxOptIdx = ref<0 | 1>(0);

// 工具箱状态
const toolboxIdx = ref<number>(0);

// 传统 Tab 整句轮换状态
const cycleIndex = ref<number>(0);
const prevText = ref<string>("");
const prevPreedit = ref<string>("");
const transitionEpoch = ref<number>(0);
const dwellDurationMs = ref<number>(2600);
const dwellEpoch = ref<number>(0);
const hintRevealed = ref<boolean>(true);
const tabPressed = ref<boolean>(false);
const rimActive = ref<boolean>(false);
const isPlaying = ref<boolean>(true);
const candidateTheme = ref<"dark" | "light">("dark");

let stepTimer: ReturnType<typeof setTimeout> | null = null;
let keyReleaseTimer: ReturnType<typeof setTimeout> | null = null;
let switchLeadTimer: ReturnType<typeof setTimeout> | null = null;
let rimTimer: ReturnType<typeof setTimeout> | null = null;

const currentCtxGroup = computed<ContextPairGroup>(
  () => CONTEXT_GROUPS[ctxGroupIdx.value] ?? CONTEXT_GROUPS[0],
);
const currentCtxOpt = computed<ContextOption>(
  () => currentCtxGroup.value.options[ctxOptIdx.value],
);
const currentToolbox = computed<ToolboxCase>(
  () => TOOLBOX_CASES[toolboxIdx.value] ?? TOOLBOX_CASES[0],
);
const currentTabScene = computed<TabCycleScene>(
  () => TAB_SCENES.find((s) => s.id === activeSceneId.value) ?? TAB_SCENES[0],
);
const activeTabVariant = computed<SentenceVariant>(
  () => currentTabScene.value.variants[cycleIndex.value] ?? currentTabScene.value.variants[0],
);

/** 统一输出当前候选窗视图模型，保持同一极光候选窗外观 */
const displayPrompt = computed<string>(() => {
  if (activeSceneId.value === "context") return currentCtxOpt.value.contextText;
  if (activeSceneId.value === "toolbox") return currentToolbox.value.promptBefore;
  return currentTabScene.value.promptBefore;
});

const displayPreedit = computed<string>(() => {
  if (activeSceneId.value === "context") return currentCtxGroup.value.pinyin;
  if (activeSceneId.value === "toolbox") return currentToolbox.value.preedit;
  return activeTabVariant.value.preedit;
});

const displayPrimaryText = computed<string>(() => {
  if (activeSceneId.value === "context") return currentCtxOpt.value.topText;
  if (activeSceneId.value === "toolbox") return currentToolbox.value.primaryText;
  return activeTabVariant.value.text;
});

const displayPrimaryComment = computed<string>(() => {
  if (activeSceneId.value === "context") return currentCtxOpt.value.diffComment;
  if (activeSceneId.value === "toolbox") return currentToolbox.value.primaryComment;
  if (cycleIndex.value > 0) return activeTabVariant.value.diffComment ?? "";
  return hintRevealed.value ? "⇥" : "";
});

const displayPrefixCandidates = computed<PrefixCandidate[]>(() => {
  if (activeSceneId.value === "context") return currentCtxOpt.value.prefixCandidates;
  if (activeSceneId.value === "toolbox") return currentToolbox.value.prefixCandidates;
  return currentTabScene.value.prefixCandidates;
});

const displayCaption = computed<string>(() => {
  if (activeSceneId.value === "context") {
    return "点击上方不同前文：同一串拼音在本地上下文编码器作用下实时翻转首选词，无需云端联想。";
  }
  if (activeSceneId.value === "toolbox") return currentToolbox.value.note;
  return currentTabScene.value.caption;
});

const sentenceSegments = computed<TextSegment[]>(() =>
  computeDiffSegments(prevText.value, displayPrimaryText.value),
);

const preeditTokens = computed<PreeditToken[]>(() =>
  buildPreeditTokens(prevPreedit.value, displayPreedit.value),
);

function clearTimers() {
  if (stepTimer) {
    clearTimeout(stepTimer);
    stepTimer = null;
  }
  if (keyReleaseTimer) {
    clearTimeout(keyReleaseTimer);
    keyReleaseTimer = null;
  }
  if (switchLeadTimer) {
    clearTimeout(switchLeadTimer);
    switchLeadTimer = null;
  }
  if (rimTimer) {
    clearTimeout(rimTimer);
    rimTimer = null;
  }
}

function flashRim() {
  rimActive.value = true;
  if (rimTimer) clearTimeout(rimTimer);
  rimTimer = setTimeout(() => {
    rimActive.value = false;
  }, 540);
}

function selectContextOption(optIndex: 0 | 1, fromManual: boolean) {
  if (fromManual) {
    isPlaying.value = false;
    clearTimers();
  }
  if (optIndex === ctxOptIdx.value) return;
  prevText.value = displayPrimaryText.value;
  prevPreedit.value = displayPreedit.value;
  ctxOptIdx.value = optIndex;
  transitionEpoch.value += 1;
  flashRim();
}

function selectContextGroup(groupIndex: number, fromManual: boolean) {
  if (fromManual) {
    isPlaying.value = false;
    clearTimers();
  }
  prevText.value = "";
  prevPreedit.value = "";
  ctxGroupIdx.value = groupIndex;
  ctxOptIdx.value = 0;
  transitionEpoch.value += 1;
  flashRim();
}

function selectToolboxCase(index: number, fromManual: boolean) {
  if (fromManual) {
    isPlaying.value = false;
    clearTimers();
  }
  if (index === toolboxIdx.value) return;
  prevText.value = "";
  prevPreedit.value = "";
  toolboxIdx.value = index;
  transitionEpoch.value += 1;
  flashRim();
}

function applyVariantSwitch(nextIndex: number, resetHintOnWrap: boolean) {
  prevText.value = activeTabVariant.value.text;
  prevPreedit.value = activeTabVariant.value.preedit;
  cycleIndex.value = nextIndex;
  hintRevealed.value = nextIndex === 0 ? !resetHintOnWrap : false;
  transitionEpoch.value += 1;
  flashRim();
}

function triggerTabTo(nextIndex: number, leadMs: number, resetHintOnWrap: boolean) {
  tabPressed.value = true;
  if (keyReleaseTimer) clearTimeout(keyReleaseTimer);
  keyReleaseTimer = setTimeout(() => {
    tabPressed.value = false;
  }, leadMs > 0 ? 360 : 240);

  if (switchLeadTimer) {
    clearTimeout(switchLeadTimer);
    switchLeadTimer = null;
  }

  if (leadMs > 0) {
    switchLeadTimer = setTimeout(() => {
      applyVariantSwitch(nextIndex, resetHintOnWrap);
    }, leadMs);
  } else {
    applyVariantSwitch(nextIndex, resetHintOnWrap);
  }
}

function scheduleNextFrame() {
  if (stepTimer) {
    clearTimeout(stepTimer);
    stepTimer = null;
  }
  if (!isPlaying.value) return;

  if (activeSceneId.value === "context") {
    dwellDurationMs.value = 2800;
    dwellEpoch.value += 1;
    stepTimer = setTimeout(() => {
      if (ctxOptIdx.value === 0) {
        selectContextOption(1, false);
      } else {
        const nextGroup = (ctxGroupIdx.value + 1) % CONTEXT_GROUPS.length;
        selectContextGroup(nextGroup, false);
      }
      scheduleNextFrame();
    }, 2800);
    return;
  }

  if (activeSceneId.value === "toolbox") {
    dwellDurationMs.value = 2600;
    dwellEpoch.value += 1;
    stepTimer = setTimeout(() => {
      selectToolboxCase((toolboxIdx.value + 1) % TOOLBOX_CASES.length, false);
      scheduleNextFrame();
    }, 2600);
    return;
  }

  if (cycleIndex.value === 0 && !hintRevealed.value) {
    dwellDurationMs.value = 2400;
    dwellEpoch.value += 1;
    stepTimer = setTimeout(() => {
      hintRevealed.value = true;
      stepTimer = setTimeout(() => {
        const total = currentTabScene.value.variants.length;
        triggerTabTo(1 % total, 120, false);
        stepTimer = setTimeout(() => {
          scheduleNextFrame();
        }, 160);
      }, 1550);
    }, 850);
    return;
  }

  const total = currentTabScene.value.variants.length;
  const dwellMs = cycleIndex.value === 0 ? 1650 : 2250;
  dwellDurationMs.value = dwellMs;
  dwellEpoch.value += 1;

  stepTimer = setTimeout(() => {
    const next = (cycleIndex.value + 1) % total;
    triggerTabTo(next, 120, next === 0);
    stepTimer = setTimeout(() => {
      scheduleNextFrame();
    }, 160);
  }, dwellMs);
}

function selectScene(id: SceneId) {
  clearTimers();
  activeSceneId.value = id;
  cycleIndex.value = 0;
  prevText.value = "";
  prevPreedit.value = "";
  tabPressed.value = false;
  rimActive.value = false;
  hintRevealed.value = !isPlaying.value;
  transitionEpoch.value += 1;
  if (isPlaying.value) {
    scheduleNextFrame();
  }
}

function handleManualTab() {
  isPlaying.value = false;
  if (stepTimer) {
    clearTimeout(stepTimer);
    stepTimer = null;
  }
  const total = currentTabScene.value.variants.length;
  triggerTabTo((cycleIndex.value + 1) % total, 0, false);
}

function jumpToVariant(index: number) {
  if (index === cycleIndex.value) return;
  isPlaying.value = false;
  if (stepTimer) {
    clearTimeout(stepTimer);
    stepTimer = null;
  }
  triggerTabTo(index, 0, false);
}

function togglePlayback() {
  isPlaying.value = !isPlaying.value;
  if (isPlaying.value) {
    scheduleNextFrame();
  } else {
    clearTimers();
    tabPressed.value = false;
    rimActive.value = false;
    if (cycleIndex.value === 0) hintRevealed.value = true;
  }
}

function toggleTheme() {
  candidateTheme.value = candidateTheme.value === "dark" ? "light" : "dark";
}

onMounted(() => {
  candidateTheme.value = isDark.value ? "dark" : "light";
  const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  if (reduced) {
    isPlaying.value = false;
    hintRevealed.value = true;
  } else {
    hintRevealed.value = false;
    scheduleNextFrame();
  }
});

watch(isDark, (val) => {
  candidateTheme.value = val ? "dark" : "light";
});

onBeforeUnmount(() => {
  clearTimers();
});
</script>

<template>
  <div class="ime-demo">
    <div class="ime-demo-bar">
      <div class="ime-scene-tabs" role="tablist" aria-label="Otoha V2 核心能力演示场景">
        <button
          v-for="tab in SCENE_TABS"
          :key="tab.id"
          type="button"
          role="tab"
          :aria-selected="activeSceneId === tab.id"
          class="ime-scene-tab"
          :class="{ 'is-active': activeSceneId === tab.id }"
          @click="selectScene(tab.id)"
        >
          {{ tab.label }}
        </button>
      </div>

      <div class="ime-bar-tools">
        <button
          type="button"
          class="ime-tool-btn"
          :title="isPlaying ? '暂停自动演示' : '播放自动演示'"
          :aria-label="isPlaying ? '暂停自动演示' : '播放自动演示'"
          @click="togglePlayback"
        >
          <Pause v-if="isPlaying" :size="13" :stroke-width="2" />
          <Play v-else :size="13" :stroke-width="2" />
        </button>

        <button
          type="button"
          class="ime-tool-btn"
          :title="candidateTheme === 'dark' ? '切换候选窗为极光浅色' : '切换候选窗为极光深色'"
          @click="toggleTheme"
        >
          <Sun v-if="candidateTheme === 'dark'" :size="13" :stroke-width="1.9" />
          <Moon v-else :size="13" :stroke-width="1.9" />
          <span>{{ candidateTheme === "dark" ? "极光深" : "极光浅" }}</span>
        </button>
      </div>
    </div>

    <div class="ime-editor-canvas">
      <!-- 场景 1 专属交互条：可点击切换前文语境与最小对 -->
      <div v-if="activeSceneId === 'context'" class="ime-ctx-controls">
        <div class="ime-ctx-pair-row">
          <span class="ime-ctx-label">点击切换前文语境</span>
          <div class="ime-ctx-groups">
            <button
              v-for="(grp, gi) in CONTEXT_GROUPS"
              :key="grp.id"
              type="button"
              class="ime-mini-pill"
              :class="{ 'is-active': ctxGroupIdx === gi }"
              @click="selectContextGroup(gi, true)"
            >
              {{ grp.label }}
            </button>
          </div>
        </div>

        <div class="ime-ctx-options" role="radiogroup" aria-label="选择不同前文">
          <button
            v-for="(opt, oi) in currentCtxGroup.options"
            :key="opt.id"
            type="button"
            role="radio"
            :aria-checked="ctxOptIdx === oi"
            class="ime-ctx-opt-btn"
            :class="{ 'is-active': ctxOptIdx === oi }"
            @click="selectContextOption(oi as 0 | 1, true)"
          >
            <span class="ime-ctx-opt-tag">{{ opt.tag }}</span>
            <span class="ime-ctx-opt-text">{{ opt.contextText }}</span>
          </button>
        </div>
      </div>

      <!-- 场景 2 专属交互条：离线工具箱快捷触发词 -->
      <div v-else-if="activeSceneId === 'toolbox'" class="ime-toolbox-pills" role="tablist" aria-label="离线工具箱示例">
        <button
          v-for="(tc, ti) in TOOLBOX_CASES"
          :key="tc.id"
          type="button"
          role="tab"
          :aria-selected="toolboxIdx === ti"
          class="ime-mini-pill otoha-num"
          :class="{ 'is-active': toolboxIdx === ti }"
          @click="selectToolboxCase(ti, true)"
        >
          {{ tc.label }}
        </button>
      </div>

      <!-- 宿主编辑器输入行 -->
      <div class="ime-editor-line">
        <span class="ime-committed">{{ displayPrompt }}</span>
        <span class="ime-caret" aria-hidden="true"></span>
      </div>

      <!-- 1:1 极光悬浮候选窗 -->
      <div
        class="ime-floating-popup"
        :class="candidateTheme === 'dark' ? 'is-popup-dark' : 'is-popup-light'"
      >
        <div class="ime-popup-preedit otoha-num">
          <template v-for="(tok, ti) in preeditTokens" :key="`${transitionEpoch}-p-${ti}`">
            <span class="ime-preedit-syl" :class="{ 'ime-diff-flash-preedit': tok.changed }">{{
              tok.text
            }}</span
            ><wbr v-if="tok.breakAfter" />
          </template>
        </div>

        <ol class="ime-candidate-row">
          <li class="ime-cand-primary-row">
            <div class="ime-cand-primary" :class="{ 'is-rim-active': rimActive }">
              <span class="ime-cand-index is-primary-idx otoha-num">1</span>
              <span class="ime-cand-primary-body">
                <span class="ime-cand-text" :class="{ 'is-neural-ul': activeSceneId !== 'toolbox' }">
                  <template
                    v-for="(seg, si) in sentenceSegments"
                    :key="`${transitionEpoch}-s-${si}`"
                  >
                    <span :class="{ 'ime-diff-flash': seg.changed }">{{ seg.text }}</span>
                  </template>
                </span>
                <span
                  v-if="displayPrimaryComment"
                  :key="`${transitionEpoch}-c-${displayPrimaryComment}`"
                  class="ime-cand-comment"
                  :class="displayPrimaryComment === '⇥' ? 'is-hint-glyph' : 'is-diff-badge'"
                >
                  {{ displayPrimaryComment }}
                </span>
              </span>
            </div>
          </li>

          <li
            v-for="(item, idx) in displayPrefixCandidates"
            :key="`${activeSceneId}-${idx}-${item.text}`"
            class="ime-cand-normal"
          >
            <span class="ime-cand-index otoha-num">{{ idx + 2 }}</span>
            <span
              class="ime-cand-text"
              :class="{ 'is-neural-ul-muted': item.neuralUnderline }"
            >
              {{ item.text }}
            </span>
            <span v-if="item.comment" class="ime-cand-subcomment">{{ item.comment }}</span>
          </li>
        </ol>
      </div>

      <!-- 底部实体 Tab 键帽（仅 Tab 轮换场景显示） -->
      <div
        v-if="activeSceneId === 'homophone' || activeSceneId === 'segmentation' || activeSceneId === 'flypy'"
        class="ime-key-footer"
      >
        <button
          type="button"
          class="ime-tab-keycap"
          :class="{ 'is-pressed': tabPressed }"
          @click="handleManualTab"
        >
          <span class="ime-keycap-face otoha-num">
            <span>Tab</span>
            <span class="ime-keycap-glyph" aria-hidden="true">⇥</span>
          </span>
          <span class="ime-keycap-label">点击试按，原地轮换整句</span>
        </button>

        <div class="ime-step-cluster">
          <span class="ime-step-counter otoha-num">
            {{ cycleIndex + 1 }} / {{ currentTabScene.variants.length }}
          </span>
          <div class="ime-step-dots" role="group" aria-label="切换整句候选位置">
            <button
              v-for="(_, i) in currentTabScene.variants"
              :key="i"
              type="button"
              class="ime-step-dot"
              :class="{ 'is-active': i === cycleIndex }"
              :aria-label="`切换到第 ${i + 1} 路整句候选`"
              :aria-current="i === cycleIndex ? 'step' : undefined"
              @click="jumpToVariant(i)"
            >
              <span
                v-if="i === cycleIndex && isPlaying"
                :key="dwellEpoch"
                class="ime-step-dot-fill"
                :style="{ animationDuration: `${dwellDurationMs}ms` }"
              />
            </button>
          </div>
        </div>
      </div>

      <p class="ime-demo-note">{{ displayCaption }}</p>
    </div>
  </div>
</template>

<style scoped>
.ime-demo {
  border: 1px solid var(--otoha-border);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  overflow: hidden;
}

.ime-demo-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 9px 12px;
  border-bottom: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.ime-scene-tabs {
  display: flex;
  align-items: center;
  gap: 3px;
  flex-wrap: wrap;
}

.ime-scene-tab {
  padding: 4px 9px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition:
    background-color 160ms var(--otoha-ease),
    color 160ms var(--otoha-ease),
    border-color 160ms var(--otoha-ease);
}

.ime-scene-tab:hover {
  color: var(--vp-c-text-1);
}

.ime-scene-tab.is-active {
  color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  border-color: var(--otoha-accent-border);
  font-weight: 600;
}

.ime-bar-tools {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.ime-tool-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 8px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-2);
  font-size: 12px;
  cursor: pointer;
  transition:
    border-color 160ms var(--otoha-ease),
    color 160ms var(--otoha-ease);
}

.ime-tool-btn:hover {
  border-color: var(--otoha-accent);
  color: var(--vp-c-text-1);
}

.ime-editor-canvas {
  padding: 16px 18px 15px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

/* 上下文消歧前文选择区 */
.ime-ctx-controls {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.ime-ctx-pair-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.ime-ctx-label {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--vp-c-text-3);
}

.ime-ctx-groups,
.ime-toolbox-pills {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
}

.ime-mini-pill {
  padding: 3px 9px;
  border-radius: 5px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  color: var(--vp-c-text-2);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
  transition:
    border-color 150ms var(--otoha-ease),
    background-color 150ms var(--otoha-ease),
    color 150ms var(--otoha-ease);
}

.ime-mini-pill:hover {
  border-color: var(--otoha-accent);
  color: var(--vp-c-text-1);
}

.ime-mini-pill.is-active {
  border-color: var(--otoha-accent-border);
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
  font-weight: 650;
}

.ime-ctx-options {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px;
}

@media (max-width: 560px) {
  .ime-ctx-options {
    grid-template-columns: 1fr;
  }
}

.ime-ctx-opt-btn {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 3px;
  padding: 8px 10px;
  border-radius: 7px;
  border: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  text-align: left;
  cursor: pointer;
  transition:
    border-color 150ms var(--otoha-ease),
    background-color 150ms var(--otoha-ease);
}

.ime-ctx-opt-btn:hover {
  border-color: var(--otoha-border-strong);
}

.ime-ctx-opt-btn.is-active {
  border-color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
}

.ime-ctx-opt-tag {
  font-size: 11px;
  font-weight: 650;
  color: var(--vp-c-text-3);
}

.ime-ctx-opt-btn.is-active .ime-ctx-opt-tag {
  color: var(--otoha-accent);
}

.ime-ctx-opt-text {
  font-size: 12.5px;
  line-height: 1.45;
  color: var(--vp-c-text-1);
}

.ime-editor-line {
  font-size: 15.5px;
  line-height: 1.5;
  color: var(--vp-c-text-1);
  display: flex;
  align-items: center;
  flex-wrap: wrap;
}

.ime-committed {
  color: var(--vp-c-text-1);
}

.ime-caret {
  display: inline-block;
  width: 2px;
  height: 1.12em;
  margin-left: 2px;
  background-color: var(--otoha-accent);
  animation: otoha-caret-blink 1.15s steps(1) infinite;
}

@keyframes otoha-caret-blink {
  0%,
  55% {
    opacity: 1;
  }
  56%,
  100% {
    opacity: 0;
  }
}

.ime-floating-popup {
  border-radius: 9px;
  padding: 12px 14px;
  border: 1px solid;
  display: flex;
  flex-direction: column;
  gap: 10px;
  transition:
    background-color 220ms var(--otoha-ease),
    border-color 220ms var(--otoha-ease),
    box-shadow 220ms var(--otoha-ease);
}

.ime-floating-popup.is-popup-dark {
  background-color: #0e161d;
  border-color: #213340;
  color: #e5ebf0;
  box-shadow: 0 3px 10px rgba(0, 0, 0, 0.38);
}

.ime-floating-popup.is-popup-light {
  background-color: #ffffff;
  border-color: #dce2e6;
  color: #1f2937;
  box-shadow: 0 3px 10px rgba(15, 23, 42, 0.11);
}

.ime-popup-preedit {
  font-size: 12.5px;
  font-weight: 500;
  line-height: 1.5;
  letter-spacing: 0.005em;
  word-break: normal;
  overflow-wrap: break-word;
}

.ime-preedit-syl {
  white-space: nowrap;
}

.is-popup-dark .ime-popup-preedit {
  color: #ffffff;
}

.is-popup-light .ime-popup-preedit {
  color: #0f172a;
}

.ime-candidate-row {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 9px 14px;
}

.ime-cand-primary-row {
  flex: 1 0 100%;
  min-width: 0;
}

.ime-cand-primary {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  max-width: 100%;
  padding: 5px 10px 6px 8px;
  border-radius: 6px;
  border: 1px solid;
  font-size: 14.5px;
  line-height: 1.45;
  transition:
    border-color 360ms cubic-bezier(0.22, 1, 0.36, 1),
    box-shadow 360ms cubic-bezier(0.22, 1, 0.36, 1),
    background-color 220ms cubic-bezier(0.22, 1, 0.36, 1);
}

.ime-cand-primary-body {
  display: inline;
  min-width: 0;
}

.is-popup-dark .ime-cand-primary {
  background-color: #11303b;
  border-color: #1a4e5a;
  color: #2dd4bf;
}

.is-popup-light .ime-cand-primary {
  background-color: #ecfaf8;
  border-color: #ccfbf1;
  color: #0d9488;
}

.is-popup-dark .ime-cand-primary.is-rim-active {
  border-color: #2dd4bf;
  box-shadow: 0 0 0 2px rgba(45, 212, 191, 0.14);
}

.is-popup-light .ime-cand-primary.is-rim-active {
  border-color: #0d9488;
  box-shadow: 0 0 0 2px rgba(13, 148, 136, 0.14);
}

.ime-cand-normal {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  font-size: 13.5px;
  line-height: 1.35;
  white-space: nowrap;
}

.ime-cand-subcomment {
  font-size: 11px;
  opacity: 0.65;
  margin-left: 2px;
}

.ime-cand-index {
  font-size: 11.5px;
  flex-shrink: 0;
}

.is-popup-dark .ime-cand-index {
  color: #6b7b8c;
}

.is-popup-light .ime-cand-index {
  color: #9ca3af;
}

.is-popup-dark .ime-cand-index.is-primary-idx {
  color: #2dd4bf;
}

.is-popup-light .ime-cand-index.is-primary-idx {
  color: #0d9488;
}

.ime-cand-text {
  font-weight: 500;
}

.ime-cand-text.is-neural-ul {
  text-decoration-line: underline;
  text-decoration-thickness: 1px;
  text-underline-offset: 3px;
}

.is-popup-dark .ime-cand-text.is-neural-ul {
  text-decoration-color: rgba(45, 212, 191, 0.55);
}

.is-popup-light .ime-cand-text.is-neural-ul {
  text-decoration-color: rgba(13, 148, 136, 0.5);
}

.ime-cand-text.is-neural-ul-muted {
  text-decoration-line: underline;
  text-decoration-thickness: 1px;
  text-underline-offset: 3px;
}

.is-popup-dark .ime-cand-text.is-neural-ul-muted {
  text-decoration-color: rgba(229, 235, 240, 0.35);
}

.is-popup-light .ime-cand-text.is-neural-ul-muted {
  text-decoration-color: rgba(31, 41, 55, 0.32);
}

.ime-diff-flash {
  border-radius: 3px;
  padding: 0 1px;
  animation: otoha-diff-sweep-dark 1100ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
}

.is-popup-light .ime-diff-flash {
  animation-name: otoha-diff-sweep-light;
}

@keyframes otoha-diff-sweep-dark {
  0% {
    background-color: rgba(45, 212, 191, 0.34);
    color: #f0fdfa;
  }
  40% {
    background-color: rgba(45, 212, 191, 0.18);
    color: #99f6e4;
  }
  100% {
    background-color: transparent;
    color: inherit;
  }
}

@keyframes otoha-diff-sweep-light {
  0% {
    background-color: rgba(13, 148, 136, 0.24);
    color: #064e3b;
  }
  40% {
    background-color: rgba(13, 148, 136, 0.13);
    color: #0f766e;
  }
  100% {
    background-color: transparent;
    color: inherit;
  }
}

.ime-diff-flash-preedit {
  border-radius: 3px;
  padding: 0 2px;
  animation: otoha-preedit-sweep-dark 1000ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
}

.is-popup-light .ime-diff-flash-preedit {
  animation-name: otoha-preedit-sweep-light;
}

@keyframes otoha-preedit-sweep-dark {
  0% {
    background-color: rgba(45, 212, 191, 0.3);
    color: #5eead4;
  }
  100% {
    background-color: transparent;
    color: inherit;
  }
}

@keyframes otoha-preedit-sweep-light {
  0% {
    background-color: rgba(13, 148, 136, 0.18);
    color: #0f766e;
  }
  100% {
    background-color: transparent;
    color: inherit;
  }
}

.ime-cand-comment {
  display: inline-block;
  font-size: 11.5px;
  font-weight: 500;
  margin-left: 7px;
  white-space: nowrap;
}

.is-popup-dark .ime-cand-comment {
  color: #67b8b0;
}

.is-popup-light .ime-cand-comment {
  color: #5e9e98;
}

.ime-cand-comment.is-hint-glyph,
.ime-cand-comment.is-diff-badge {
  animation: otoha-comment-in 260ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

@keyframes otoha-comment-in {
  0% {
    opacity: 0;
    transform: translateX(4px);
  }
  100% {
    opacity: 1;
    transform: translateX(0);
  }
}

.ime-key-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding-top: 2px;
  flex-wrap: wrap;
}

.ime-tab-keycap {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  padding: 0;
  border: none;
  background: transparent;
  cursor: pointer;
  color: var(--vp-c-text-2);
}

.ime-keycap-face {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 11px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface-subtle);
  color: var(--vp-c-text-1);
  font-size: 12.5px;
  font-weight: 600;
  box-shadow: 0 2.5px 0 var(--otoha-border-strong);
  transform: translateY(0);
  transition:
    transform 180ms var(--otoha-ease),
    box-shadow 180ms var(--otoha-ease),
    border-color 160ms ease,
    background-color 160ms ease,
    color 160ms ease;
}

.ime-tab-keycap:hover .ime-keycap-face {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent);
}

.ime-tab-keycap.is-pressed .ime-keycap-face,
.ime-tab-keycap:active .ime-keycap-face {
  transform: translateY(2.5px);
  box-shadow:
    0 0 0 var(--otoha-border-strong),
    0 0 0 3px var(--otoha-accent-soft);
  border-color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
}

.ime-keycap-glyph {
  font-size: 13px;
  opacity: 0.85;
}

.ime-keycap-label {
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.ime-tab-keycap:hover .ime-keycap-label {
  color: var(--vp-c-text-1);
}

.ime-step-cluster {
  display: inline-flex;
  align-items: center;
  gap: 9px;
}

.ime-step-counter {
  font-size: 11.5px;
  color: var(--vp-c-text-3);
}

.ime-step-dots {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.ime-step-dot {
  position: relative;
  overflow: hidden;
  width: 6px;
  height: 6px;
  padding: 0;
  border: none;
  border-radius: 999px;
  background-color: var(--otoha-border-strong);
  cursor: pointer;
  transition:
    width 240ms cubic-bezier(0.22, 1, 0.36, 1),
    background-color 220ms ease;
}

.ime-step-dot.is-active {
  width: 24px;
  background-color: var(--otoha-accent-soft);
}

.ime-step-dot.is-active:not(:has(.ime-step-dot-fill)) {
  background-color: var(--otoha-accent);
}

.ime-step-dot-fill {
  position: absolute;
  inset: 0;
  border-radius: 999px;
  background-color: var(--otoha-accent);
  transform-origin: left center;
  animation: otoha-dwell-progress linear forwards;
}

@keyframes otoha-dwell-progress {
  0% {
    transform: scaleX(0);
  }
  100% {
    transform: scaleX(1);
  }
}

.ime-demo-note {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--vp-c-text-3);
}

@media (prefers-reduced-motion: reduce) {
  .ime-caret,
  .ime-diff-flash,
  .ime-diff-flash-preedit,
  .ime-cand-comment.is-hint-glyph,
  .ime-cand-comment.is-diff-badge,
  .ime-step-dot-fill {
    animation: none;
  }
}
</style>
