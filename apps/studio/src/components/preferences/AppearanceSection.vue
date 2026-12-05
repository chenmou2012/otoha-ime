<script setup lang="ts">
/** 常用输入手感与外观分区：候选数、排布方向、行内预编辑、标点顶屏、繁简切换与整句轮换键。 */
import SegmentedControl from "../ui/SegmentedControl.vue";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type { RuntimeConfig, RuntimeConfigPatch } from "../../types/runtime";

const props = defineProps<{
  config: RuntimeConfig;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
}>();

const PUNCT_CHIPS = [
  { key: ",", zh: "，" },
  { key: ".", zh: "。" },
  { key: "?", zh: "？" },
  { key: "!", zh: "！" },
  { key: ";", zh: "；" },
  { key: ":", zh: "：" },
  { key: "\\", zh: "、" },
  { key: "^", zh: "……" },
];

const CYCLE_KEY_OPTIONS: { value: RuntimeConfig["sentence_cycle_key"]; label: string }[] = [
  { value: "tab", label: "Tab" },
  { value: "grave", label: "反引号 `" },
  { value: "off", label: "关闭" },
];

const NAV_MODE_OPTIONS: { value: RuntimeConfig["candidate_nav_mode"]; label: string }[] = [
  { value: "horizontal", label: "横排（←/→）" },
  { value: "vertical", label: "竖排（↑/↓）" },
];

function togglePunctKey(ch: string) {
  const cur = props.config.punct_auto_commit_keys;
  const next = cur.includes(ch) ? cur.filter((k) => k !== ch) : [...cur, ch];
  emit("patch-config", { punct_auto_commit_keys: next });
}
</script>

<template>
  <section class="panel-surface overflow-hidden">
    <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
      <h2 class="text-[13px] font-semibold text-text">常用输入手感</h2>
    </header>
    <div class="divide-y divide-border-subtle">
      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">每页候选词数量</div>
          <div class="mt-0.5 text-xs text-text-muted">支持数字键 1–9 快速选词，默认 7 个</div>
        </div>
        <div class="inline-flex items-center divide-x divide-border overflow-hidden rounded-[6px] border border-border bg-bg-sunken">
          <button
            v-for="n in [3, 4, 5, 6, 7, 8, 9]"
            :key="n"
            type="button"
            :disabled="!online || saving"
            class="mono-num h-7 w-7 text-xs font-semibold transition-colors disabled:opacity-45"
            :class="
              config.candidate_page_size === n
                ? 'bg-primary-bg text-primary'
                : 'text-text-secondary hover:bg-bg-panel/60 hover:text-text'
            "
            @click="emit('patch-config', { candidate_page_size: n })"
          >
            {{ n }}
          </button>
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">候选栏排列与方向键</div>
          <div class="mt-0.5 text-xs text-text-muted">决定候选栏横排或竖排，以及方向键移动方式</div>
        </div>
        <SegmentedControl
          :model-value="config.candidate_nav_mode"
          :options="NAV_MODE_OPTIONS"
          :disabled="!online || saving"
          @update:model-value="(v) => emit('patch-config', { candidate_nav_mode: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">行内预编辑</div>
          <div class="mt-0.5 text-xs text-text-muted">关闭时候选窗固定不动，推荐保持关闭以获得更稳的视觉体验</div>
        </div>
        <ToggleSwitch
          :model-value="config.inline_preedit"
          :disabled="!online || saving"
          label="行内预编辑"
          @update:model-value="(v) => emit('patch-config', { inline_preedit: v })"
        />
      </div>

      <div class="space-y-2.5 px-4 py-3">
        <div class="flex items-center justify-between gap-4">
          <div>
            <div class="text-[13px] font-semibold text-text">中文标点一键顶屏</div>
            <div class="mt-0.5 text-xs text-text-muted">打字途中敲下所选标点，直接把首选整句连同中文标点一并上屏</div>
          </div>
          <ToggleSwitch
            :model-value="config.punct_auto_commit"
            :disabled="!online || saving"
            label="中文标点一键顶屏"
            @update:model-value="(v) => emit('patch-config', { punct_auto_commit: v })"
          />
        </div>

        <div
          v-if="config.punct_auto_commit"
          class="inline-flex flex-wrap divide-x divide-border overflow-hidden rounded-[6px] border border-border bg-bg-sunken"
        >
          <button
            v-for="chip in PUNCT_CHIPS"
            :key="chip.key"
            type="button"
            :disabled="!online || saving"
            class="px-2.5 py-1 text-xs transition-colors"
            :class="
              config.punct_auto_commit_keys.includes(chip.key)
                ? 'bg-primary-bg font-semibold text-primary'
                : 'text-text-muted hover:text-text'
            "
            @click="togglePunctKey(chip.key)"
          >
            {{ chip.key }} {{ chip.zh }}
          </button>
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">输出繁体中文</div>
          <div class="mt-0.5 text-xs text-text-muted">使用内置简繁词表实时将候选转换为繁体中文</div>
        </div>
        <ToggleSwitch
          :model-value="config.traditional_chinese"
          :disabled="!online || saving"
          label="输出繁体中文"
          @update:model-value="(v) => emit('patch-config', { traditional_chinese: v })"
        />
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">整句备选轮换快捷键</div>
          <div class="mt-0.5 text-xs text-text-muted">遇到同音整句时，按此键原地切换多条整句候选</div>
        </div>
        <SegmentedControl
          :model-value="config.sentence_cycle_key"
          :options="CYCLE_KEY_OPTIONS"
          :disabled="!online || saving"
          @update:model-value="(v) => emit('patch-config', { sentence_cycle_key: v })"
        />
      </div>
    </div>
  </section>
</template>
