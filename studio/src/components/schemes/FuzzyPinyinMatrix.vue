<script setup lang="ts">
/** 模糊音矩阵：1px 发丝网格分隔 6 组声母与 5 组韵母模糊音开关，零嵌套卡片。 */
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type { FuzzyPinyinConfig } from "../../types/runtime";

const props = defineProps<{
  modelValue: FuzzyPinyinConfig;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  (e: "update", next: FuzzyPinyinConfig): void;
}>();

type FuzzyFlagKey = Exclude<keyof FuzzyPinyinConfig, "enabled">;

const INITIAL_PAIRS: { key: FuzzyFlagKey; label: string; example: string }[] = [
  { key: "z_zh", label: "z ↔ zh", example: "资/知" },
  { key: "c_ch", label: "c ↔ ch", example: "次/吃" },
  { key: "s_sh", label: "s ↔ sh", example: "四/十" },
  { key: "n_l", label: "n ↔ l", example: "南/兰" },
  { key: "r_l", label: "r ↔ l", example: "热/乐" },
  { key: "f_h", label: "f ↔ h", example: "发/花" },
];

const FINAL_PAIRS: { key: FuzzyFlagKey; label: string; example: string }[] = [
  { key: "an_ang", label: "an ↔ ang", example: "安/昂" },
  { key: "en_eng", label: "en ↔ eng", example: "陈/成" },
  { key: "in_ing", label: "in ↔ ing", example: "今/京" },
  { key: "ian_iang", label: "ian ↔ iang", example: "先/香" },
  { key: "uan_uang", label: "uan ↔ uang", example: "关/光" },
];

function toggleMaster(enabled: boolean) {
  emit("update", { ...props.modelValue, enabled });
}

function togglePair(key: FuzzyFlagKey, value: boolean) {
  emit("update", { ...props.modelValue, [key]: value });
}

function setAllPairs(value: boolean) {
  emit("update", {
    ...props.modelValue,
    enabled: value ? true : props.modelValue.enabled,
    z_zh: value,
    c_ch: value,
    s_sh: value,
    n_l: value,
    r_l: value,
    f_h: value,
    an_ang: value,
    en_eng: value,
    in_ing: value,
    ian_iang: value,
    uan_uang: value,
  });
}
</script>

<template>
  <section class="panel-surface overflow-hidden">
    <header class="flex h-8 items-center justify-between gap-3 border-b border-border bg-bg-sunken/70 px-3">
      <h3 class="text-xs font-semibold tracking-wide text-text-secondary">
        模糊音识别 · FUZZY PINYIN
      </h3>
      <div class="flex items-center gap-3">
        <button
          type="button"
          :disabled="disabled"
          class="text-[11px] text-text-muted hover:text-primary disabled:opacity-40"
          @click="setAllPairs(true)"
        >
          全选
        </button>
        <button
          type="button"
          :disabled="disabled"
          class="text-[11px] text-text-muted hover:text-text disabled:opacity-40"
          @click="setAllPairs(false)"
        >
          清空
        </button>
        <ToggleSwitch
          :model-value="modelValue.enabled"
          :disabled="disabled"
          label="启用模糊音"
          @update:model-value="toggleMaster"
        />
      </div>
    </header>

    <div
      class="grid grid-cols-1 divide-y divide-border md:grid-cols-2 md:divide-x md:divide-y-0"
      :class="modelValue.enabled ? 'opacity-100' : 'opacity-50'"
    >
      <div>
        <div class="border-b border-border-subtle bg-bg-sunken/40 px-3 py-1 text-[10px] uppercase tracking-wider text-text-muted">
          声母 INITIALS (6)
        </div>
        <div class="grid grid-cols-2 gap-px bg-border-subtle sm:grid-cols-3">
          <button
            v-for="item in INITIAL_PAIRS"
            :key="item.key"
            type="button"
            :disabled="disabled || !modelValue.enabled"
            class="flex items-center justify-between px-3 py-2 text-left transition-colors disabled:cursor-not-allowed"
            :class="
              modelValue[item.key] && modelValue.enabled
                ? 'bg-primary-bg text-primary'
                : 'bg-bg-panel text-text hover:bg-bg-sunken/60'
            "
            @click="togglePair(item.key, !modelValue[item.key])"
          >
            <div>
              <div class="text-xs font-semibold">{{ item.label }}</div>
              <div class="text-[10px] text-text-muted">{{ item.example }}</div>
            </div>
            <span
              class="text-[11px] font-bold"
              :class="modelValue[item.key] && modelValue.enabled ? 'text-primary' : 'text-text-muted/50'"
            >
              {{ modelValue[item.key] && modelValue.enabled ? "[×]" : "[ ]" }}
            </span>
          </button>
        </div>
      </div>

      <div>
        <div class="border-b border-border-subtle bg-bg-sunken/40 px-3 py-1 text-[10px] uppercase tracking-wider text-text-muted">
          韵母 FINALS (5)
        </div>
        <div class="grid grid-cols-2 gap-px bg-border-subtle sm:grid-cols-3">
          <button
            v-for="item in FINAL_PAIRS"
            :key="item.key"
            type="button"
            :disabled="disabled || !modelValue.enabled"
            class="flex items-center justify-between px-3 py-2 text-left transition-colors disabled:cursor-not-allowed"
            :class="
              modelValue[item.key] && modelValue.enabled
                ? 'bg-primary-bg text-primary'
                : 'bg-bg-panel text-text hover:bg-bg-sunken/60'
            "
            @click="togglePair(item.key, !modelValue[item.key])"
          >
            <div>
              <div class="text-xs font-semibold">{{ item.label }}</div>
              <div class="text-[10px] text-text-muted">{{ item.example }}</div>
            </div>
            <span
              class="text-[11px] font-bold"
              :class="modelValue[item.key] && modelValue.enabled ? 'text-primary' : 'text-text-muted/50'"
            >
              {{ modelValue[item.key] && modelValue.enabled ? "[×]" : "[ ]" }}
            </span>
          </button>
        </div>
      </div>
    </div>
  </section>
</template>
