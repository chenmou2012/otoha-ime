<script setup lang="ts">
/**
 * 1:1 复刻现行 Otoha 输入法（Fcitx5 / Weasel）悬浮候选窗与 Tab 原地整句轮换动画。
 *
 * 全部例句、Beam-5 / 多路径整句候选、差异注释与 #2–#7 候选均直接取自旗舰模型
 * `otoha-20261202y` 经本地 `otoha-runtime` 实测的真实推理输出：
 * - 默认 `inline_preedit = false`：宿主光标不抖动，编码固定显示在悬浮窗第一行并以 `'` 分隔音节；
 * - 默认 `candidate_page_size = 7`、`candidate_underline = true`：第 1 候选为带底线的整句，
 *   第 2–7 候选为词库验证前缀词（带神经底线）与经典词/单字；
 * - 默认 `beam_width = 5`（多路径切分时扩展至 6 路）：低分差停手后亮起单字符 `⇥`，
 *   按下 Tab 时仅第 1 候选原地切换并附带 `ranker.rs` 原生 `{k}/{n} · 旧→新` 差异注释。
 *
 * 许可证：GPL-3.0-or-later
 */

import { Moon, Pause, Play, Sun } from "lucide-vue-next";
import { useData } from "vitepress";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

interface SentenceVariant {
  text: string;
  preedit: string;
  /** 严格对齐 ranker.rs `format_sentence_diff_summary` 的真实差异注释（首句为空） */
  diffComment?: string;
}

interface PrefixCandidate {
  text: string;
  /** 对齐 OtohaCandidateWord：神经 Beam 提取的前缀词带有底线下划线标识 */
  neuralUnderline?: boolean;
}

interface DemoScene {
  id: string;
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
  /** 仅在音节分隔符 `'` 后允许折行，避免移动端把单个音节截断到两行 */
  breakAfter: boolean;
}

/**
 * 全部 3 组场景均来自 otoha-20261202y 旗舰模型本地实测输出（12–13 字黄金展示长度，单行编码、hint_eligible=true、完整 5–6 路整句与 7 候选）。
 */
const scenes: DemoScene[] = [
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
        diffComment: "3/6 · 他说这个周…→她说这个周…",
      },
      {
        text: "她说这个周末想去先看展览",
        preedit: "ta'shuo'zhe'ge'zhou'mo'xiang'qu'xian'kan'zhan'lan",
        diffComment: "4/6 · 他说→她说",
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
      "小鹤双拼自动在编码行展开全拼音节，同样支持 ⇥ 低分差提示与 5 路整句 Tab 轮换。",
  },
];

/** 计算相邻两次切换的字符差异区段，用于在切句瞬间柔和高亮发生变化的字 */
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
  while (pref < minLen && a[pref] === b[pref]) {
    pref += 1;
  }
  let suf = 0;
  while (pref + suf < minLen && a[a.length - 1 - suf] === b[b.length - 1 - suf]) {
    suf += 1;
  }
  const out: TextSegment[] = [];
  if (pref > 0) out.push({ text: b.slice(0, pref).join(""), changed: false });
  if (b.length - suf > pref) {
    out.push({ text: b.slice(pref, b.length - suf).join(""), changed: true });
  }
  if (suf > 0) out.push({ text: b.slice(b.length - suf).join(""), changed: false });
  return out;
}

/** 按音节拆分编码行并在切分路径变化（如 xian ↔ xi'an）时高亮完整受影响音节段 */
function buildPreeditTokens(prev: string, curr: string): PreeditToken[] {
  const prevParts = prev ? prev.split("'") : [];
  const currParts = curr.split("'");

  let pref = 0;
  let suf = 0;
  const hasChange = Boolean(prev && prev !== curr);
  if (hasChange) {
    const minLen = Math.min(prevParts.length, currParts.length);
    while (pref < minLen && prevParts[pref] === currParts[pref]) {
      pref += 1;
    }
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
const activeSceneId = ref<string>(scenes[0].id);
const cycleIndex = ref<number>(0);
const prevText = ref<string>("");
const prevPreedit = ref<string>("");
const transitionEpoch = ref<number>(0);
const dwellDurationMs = ref<number>(2200);
const dwellEpoch = ref<number>(0);
const hintRevealed = ref<boolean>(true);
const tabPressed = ref<boolean>(false);
const rimActive = ref<boolean>(false);
const isPlaying = ref<boolean>(true);
const candidateTheme = ref<"dark" | "light">("light");

let stepTimer: ReturnType<typeof setTimeout> | null = null;
let keyReleaseTimer: ReturnType<typeof setTimeout> | null = null;
let switchLeadTimer: ReturnType<typeof setTimeout> | null = null;
let rimTimer: ReturnType<typeof setTimeout> | null = null;

const currentScene = computed<DemoScene>(
  () => scenes.find((s) => s.id === activeSceneId.value) ?? scenes[0],
);

const activeVariant = computed<SentenceVariant>(
  () => currentScene.value.variants[cycleIndex.value] ?? currentScene.value.variants[0],
);

const sentenceSegments = computed<TextSegment[]>(() =>
  computeDiffSegments(prevText.value, activeVariant.value.text),
);

const preeditTokens = computed<PreeditToken[]>(() =>
  buildPreeditTokens(prevPreedit.value, activeVariant.value.preedit),
);

/** 第 1 候选末尾注释：首句在停手防抖后亮起单字符 `⇥`，轮换态展示 `{k}/{n} · 旧→新` */
const primaryComment = computed<string>(() => {
  if (cycleIndex.value > 0) {
    return activeVariant.value.diffComment ?? "";
  }
  return hintRevealed.value ? "⇥" : "";
});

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

function applyVariantSwitch(nextIndex: number, resetHintOnWrap: boolean) {
  prevText.value = activeVariant.value.text;
  prevPreedit.value = activeVariant.value.preedit;
  cycleIndex.value = nextIndex;
  hintRevealed.value = nextIndex === 0 ? !resetHintOnWrap : false;
  transitionEpoch.value += 1;

  rimActive.value = true;
  if (rimTimer) clearTimeout(rimTimer);
  rimTimer = setTimeout(() => {
    rimActive.value = false;
  }, 560);
}

function triggerTabTo(nextIndex: number, leadMs: number, resetHintOnWrap: boolean) {
  tabPressed.value = true;
  if (keyReleaseTimer) clearTimeout(keyReleaseTimer);
  keyReleaseTimer = setTimeout(() => {
    tabPressed.value = false;
  }, leadMs > 0 ? 380 : 250);

  if (switchLeadTimer) {
    clearTimeout(switchLeadTimer);
    switchLeadTimer = null;
  }

  // 自动演示时键帽提前 120ms 按下，使视线先捕捉 Tab 按键再自然跟进第 1 候选原地变化；手动操作即时响应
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

  // 舒缓自然的阅读节奏：初态停顿 -> 防抖点亮 ⇥ -> 依次按 Tab 遍历全部 5–6 路整句 -> 柔和回环
  if (cycleIndex.value === 0 && !hintRevealed.value) {
    dwellDurationMs.value = 850 + 1650;
    dwellEpoch.value += 1;
    stepTimer = setTimeout(() => {
      hintRevealed.value = true;
      stepTimer = setTimeout(() => {
        const total = currentScene.value.variants.length;
        triggerTabTo(1 % total, 120, false);
        stepTimer = setTimeout(() => {
          scheduleNextFrame();
        }, 160);
      }, 1650);
    }, 850);
    return;
  }

  const total = currentScene.value.variants.length;
  const comment = activeVariant.value.diffComment ?? "";
  let dwellMs = 2250;
  if (cycleIndex.value === 0) {
    dwellMs = 1650;
  } else if (cycleIndex.value === 1) {
    dwellMs = 2500;
  } else if (comment.includes(",")) {
    dwellMs = 2400;
  }

  dwellDurationMs.value = dwellMs;
  dwellEpoch.value += 1;

  stepTimer = setTimeout(() => {
    const next = (cycleIndex.value + 1) % total;
    const willWrap = next === 0;
    triggerTabTo(next, 120, willWrap);
    stepTimer = setTimeout(() => {
      scheduleNextFrame();
    }, 160);
  }, dwellMs);
}

function selectScene(id: string) {
  clearTimers();
  activeSceneId.value = id;
  cycleIndex.value = 0;
  prevText.value = "";
  prevPreedit.value = "";
  tabPressed.value = false;
  rimActive.value = false;
  hintRevealed.value = !isPlaying.value;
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
  const total = currentScene.value.variants.length;
  const next = (cycleIndex.value + 1) % total;
  triggerTabTo(next, 0, false);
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
    if (cycleIndex.value === 0) {
      hintRevealed.value = true;
    }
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
      <div class="ime-scene-tabs" role="tablist" aria-label="Tab 整句轮换实测场景">
        <button
          v-for="scene in scenes"
          :key="scene.id"
          type="button"
          role="tab"
          :aria-selected="activeSceneId === scene.id"
          class="ime-scene-tab"
          :class="{ 'is-active': activeSceneId === scene.id }"
          @click="selectScene(scene.id)"
        >
          {{ scene.label }}
        </button>
      </div>

      <div class="ime-bar-tools">
        <button
          type="button"
          class="ime-tool-btn"
          :title="isPlaying ? '暂停自动轮换' : '播放自动轮换'"
          :aria-label="isPlaying ? '暂停自动轮换' : '播放自动轮换'"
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
      <!-- 现行输入法默认 inline_preedit=false：编辑器光标稳定，编码固定在悬浮候选窗内 -->
      <div class="ime-editor-line">
        <span class="ime-committed">{{ currentScene.promptBefore }}</span>
        <span class="ime-caret" aria-hidden="true"></span>
      </div>

      <!-- 1:1 复刻 Fcitx5 otoha-dark / otoha-light 与 Windows Weasel 固定悬浮候选窗（每页 7 候选） -->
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
          <!-- 第 1 候选独占稳定首行：避免轮换注释变长时导致第 2–7 候选来回跳行 -->
          <li class="ime-cand-primary-row">
            <div
              class="ime-cand-primary"
              :class="{ 'is-rim-active': rimActive }"
            >
              <span class="ime-cand-index is-primary-idx otoha-num">1</span>
              <span class="ime-cand-primary-body">
                <span class="ime-cand-text is-neural-ul">
                  <template
                    v-for="(seg, si) in sentenceSegments"
                    :key="`${transitionEpoch}-s-${si}`"
                  >
                    <span :class="{ 'ime-diff-flash': seg.changed }">{{ seg.text }}</span>
                  </template>
                </span>
                <span
                  v-if="primaryComment"
                  :key="`${transitionEpoch}-c-${primaryComment}`"
                  class="ime-cand-comment"
                  :class="primaryComment === '⇥' ? 'is-hint-glyph' : 'is-diff-badge'"
                >
                  {{ primaryComment }}
                </span>
              </span>
            </div>
          </li>

          <!-- 第 2–7 候选：稳居下方同行，对齐默认 candidate_page_size=7 -->
          <li
            v-for="(item, idx) in currentScene.prefixCandidates"
            :key="item.text"
            class="ime-cand-normal"
          >
            <span class="ime-cand-index otoha-num">{{ idx + 2 }}</span>
            <span
              class="ime-cand-text"
              :class="{ 'is-neural-ul-muted': item.neuralUnderline }"
            >
              {{ item.text }}
            </span>
          </li>
        </ol>
      </div>

      <!-- 实体 Tab 键帽交互条 + 带平滑节拍指示的完整 5–6 路进度点 -->
      <div class="ime-key-footer">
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
            {{ cycleIndex + 1 }} / {{ currentScene.variants.length }}
          </span>
          <div class="ime-step-dots" role="group" aria-label="切换整句候选位置">
            <button
              v-for="(_, i) in currentScene.variants"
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

      <p class="ime-demo-note">{{ currentScene.caption }}</p>
    </div>
  </div>
</template>

<style scoped>
.ime-demo {
  border: 1px solid var(--otoha-border-strong);
  border-radius: 10px;
  background-color: var(--otoha-surface);
  box-shadow: var(--otoha-shadow-panel);
  overflow: hidden;
}

.ime-demo-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--otoha-border);
  background-color: var(--otoha-surface-subtle);
  flex-wrap: wrap;
}

.ime-scene-tabs {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-wrap: wrap;
}

.ime-scene-tab {
  padding: 5px 10px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition:
    background-color 180ms var(--otoha-ease),
    color 180ms var(--otoha-ease),
    border-color 180ms var(--otoha-ease);
}

.ime-scene-tab:hover {
  color: var(--vp-c-text-1);
}

.ime-scene-tab.is-active {
  color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  border-color: var(--otoha-border-strong);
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
    border-color 180ms var(--otoha-ease),
    color 180ms var(--otoha-ease);
}

.ime-tool-btn:hover {
  border-color: var(--otoha-accent);
  color: var(--vp-c-text-1);
}

.ime-editor-canvas {
  padding: 18px 18px 16px;
  display: flex;
  flex-direction: column;
  gap: 13px;
}

.ime-editor-line {
  font-size: 16px;
  line-height: 1.5;
  color: var(--vp-c-text-1);
  display: flex;
  align-items: center;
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

/* 1:1 极光悬浮候选窗：严格对齐 Fcitx5 theme.conf / panel.svg / highlight.svg 与 Windows weasel.yaml */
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

/* 首句整句占满一行容器（内部胶囊按内容自适应），保证 #2–#7 切换时纹丝不动 */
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
    border-color 380ms cubic-bezier(0.22, 1, 0.36, 1),
    box-shadow 380ms cubic-bezier(0.22, 1, 0.36, 1),
    background-color 240ms cubic-bezier(0.22, 1, 0.36, 1);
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

/* 切句瞬间胶囊边框柔和点亮，无上下抖动 */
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
  font-size: 14px;
  line-height: 1.35;
  white-space: nowrap;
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

/* 对齐 Fcitx5 candidate_underline=true 神经预测底线下划线 */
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

/* 仅对发生变化的那几个字施加柔顺的极光高亮扫过，随后淡回原生高亮文字，长句里一眼可见变化处 */
.ime-diff-flash {
  border-radius: 3px;
  padding: 0 1px;
  animation: otoha-diff-sweep-dark 1150ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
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
  animation: otoha-preedit-sweep-dark 1100ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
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

/* 对应 Fcitx5 HighlightCandidateCommentColor（80% 字号），切句同帧顺滑入场 */
.ime-cand-comment {
  display: inline-block;
  font-size: 12px;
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

.ime-cand-comment.is-hint-glyph {
  font-size: 12.5px;
  animation: otoha-comment-in 320ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

.ime-cand-comment.is-diff-badge {
  animation: otoha-comment-in 240ms cubic-bezier(0.22, 1, 0.36, 1) both;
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

/* 实体 Tab 键帽交互条 + 带平滑节拍指示的完整 5–6 路进度点 */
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
    transform 220ms cubic-bezier(0.34, 1.56, 0.64, 1),
    box-shadow 220ms cubic-bezier(0.22, 1, 0.36, 1),
    border-color 180ms ease,
    background-color 180ms ease,
    color 180ms ease;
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
    0 0 0 3.5px var(--otoha-accent-soft);
  border-color: var(--otoha-accent);
  background-color: var(--otoha-accent-soft);
  color: var(--otoha-accent);
  transition:
    transform 110ms cubic-bezier(0.22, 1, 0.36, 1),
    box-shadow 140ms cubic-bezier(0.22, 1, 0.36, 1),
    border-color 120ms ease,
    background-color 120ms ease,
    color 120ms ease;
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

.ime-step-dot:hover {
  background-color: var(--vp-c-text-3);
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
