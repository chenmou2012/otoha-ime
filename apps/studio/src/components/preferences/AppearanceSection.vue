<script setup lang="ts">
/** 常用输入手感与外观分区（Magpie SettingsGroup + SettingsCard 风格）。 */
import {
  Columns3,
  CornerDownLeft,
  Hash,
  Languages,
  Repeat,
  TextCursorInput,
} from "lucide-vue-next";
import SegmentedControl from "../ui/SegmentedControl.vue";
import SettingsCard from "../ui/SettingsCard.vue";
import SettingsGroup from "../ui/SettingsGroup.vue";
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
  <SettingsGroup title="常用输入手感">
    <SettingsCard
      title="每页候选词数量"
      description="支持数字键 1–9 快速选词，默认 7 个"
      :icon="Hash"
    >
      <template #action>
        <div class="inline-flex items-center gap-0.5 rounded-[8px] border border-border bg-bg-sunken p-0.5">
          <button
            v-for="n in [3, 4, 5, 6, 7, 8, 9]"
            :key="n"
            type="button"
            :disabled="!online || saving"
            class="mono-num h-7 w-7 rounded-[6px] text-xs font-semibold transition-all duration-150 disabled:opacity-45"
            :class="
              config.candidate_page_size === n
                ? 'bg-bg-elevated text-primary'
                : 'text-text-secondary hover:text-text'
            "
            :style="config.candidate_page_size === n ? { boxShadow: 'var(--shadow-segment)' } : undefined"
            @click="emit('patch-config', { candidate_page_size: n })"
          >
            {{ n }}
          </button>
        </div>
      </template>
    </SettingsCard>

    <SettingsCard
      title="候选栏排列与方向键"
      description="决定候选栏横排或竖排，以及方向键移动方式"
      :icon="Columns3"
    >
      <template #action>
        <SegmentedControl
          :model-value="config.candidate_nav_mode"
          :options="NAV_MODE_OPTIONS"
          :disabled="!online || saving"
          @update:model-value="(v) => emit('patch-config', { candidate_nav_mode: v })"
        />
      </template>
    </SettingsCard>

    <SettingsCard
      title="行内预编辑"
      description="关闭时候选窗固定不动，推荐保持关闭以获得更稳的视觉体验"
      :icon="TextCursorInput"
    >
      <template #action>
        <ToggleSwitch
          :model-value="config.inline_preedit"
          :disabled="!online || saving"
          label="行内预编辑"
          @update:model-value="(v) => emit('patch-config', { inline_preedit: v })"
        />
      </template>
    </SettingsCard>

    <SettingsCard
      title="中文标点一键顶屏"
      description="打字途中敲下所选标点，直接把首选整句连同中文标点一并上屏"
      :icon="CornerDownLeft"
    >
      <template #action>
        <ToggleSwitch
          :model-value="config.punct_auto_commit"
          :disabled="!online || saving"
          label="中文标点一键顶屏"
          @update:model-value="(v) => emit('patch-config', { punct_auto_commit: v })"
        />
      </template>
      <template v-if="config.punct_auto_commit" #footer>
        <div class="flex flex-wrap items-center gap-1.5">
          <span class="mr-1 text-[11.5px] text-text-muted">启用顶屏标点：</span>
          <button
            v-for="chip in PUNCT_CHIPS"
            :key="chip.key"
            type="button"
            :disabled="!online || saving"
            class="mono-num rounded-[7px] border px-2.5 py-1 text-xs transition-all duration-150 disabled:opacity-45"
            :class="
              config.punct_auto_commit_keys.includes(chip.key)
                ? 'border-primary/40 bg-primary-bg font-semibold text-primary'
                : 'border-border bg-bg-panel text-text-muted hover:border-border-strong hover:text-text'
            "
            @click="togglePunctKey(chip.key)"
          >
            {{ chip.key }} {{ chip.zh }}
          </button>
        </div>
      </template>
    </SettingsCard>

    <SettingsCard
      title="输出繁体中文"
      description="使用内置简繁词表实时将候选转换为繁体中文"
      :icon="Languages"
    >
      <template #action>
        <ToggleSwitch
          :model-value="config.traditional_chinese"
          :disabled="!online || saving"
          label="输出繁体中文"
          @update:model-value="(v) => emit('patch-config', { traditional_chinese: v })"
        />
      </template>
    </SettingsCard>

    <SettingsCard
      title="整句备选轮换快捷键"
      description="遇到同音整句时，按此键原地切换多条整句候选"
      :icon="Repeat"
    >
      <template #action>
        <SegmentedControl
          :model-value="config.sentence_cycle_key"
          :options="CYCLE_KEY_OPTIONS"
          :disabled="!online || saving"
          @update:model-value="(v) => emit('patch-config', { sentence_cycle_key: v })"
        />
      </template>
    </SettingsCard>
  </SettingsGroup>
</template>
