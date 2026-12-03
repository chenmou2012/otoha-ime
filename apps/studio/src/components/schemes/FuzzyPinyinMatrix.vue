<script setup lang="ts">
/** 模糊音设置面板：关闭时保持单行收起，开启后按声母与韵母两组展开供按需点选。 */
import { computed } from "vue";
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
  { key: "z_zh", label: "z ↔ zh", example: "资 / 知" },
  { key: "c_ch", label: "c ↔ ch", example: "次 / 吃" },
  { key: "s_sh", label: "s ↔ sh", example: "四 / 十" },
  { key: "n_l", label: "n ↔ l", example: "南 / 兰" },
  { key: "r_l", label: "r ↔ l", example: "热 / 乐" },
  { key: "f_h", label: "f ↔ h", example: "发 / 花" },
];

const FINAL_PAIRS: { key: FuzzyFlagKey; label: string; example: string }[] = [
  { key: "an_ang", label: "an ↔ ang", example: "安 / 昂" },
  { key: "en_eng", label: "en ↔ eng", example: "陈 / 成" },
  { key: "in_ing", label: "in ↔ ing", example: "今 / 京" },
  { key: "ian_iang", label: "ian ↔ iang", example: "先 / 香" },
  { key: "uan_uang", label: "uan ↔ uang", example: "关 / 光" },
];

const activeCount = computed(() => {
  return [...INITIAL_PAIRS, ...FINAL_PAIRS].filter((p) => props.modelValue[p.key]).length;
});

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
    <div class="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
      <div>
        <div class="text-[13px] font-semibold text-text">模糊音识别</div>
        <div class="mt-0.5 text-xs text-text-muted">
          {{
            modelValue.enabled
              ? `已启用 ${activeCount} / 11 组模糊音规则`
              : "开启后可按平翘舌、前后鼻音等 11 组习惯单独配置"
          }}
        </div>
      </div>

      <div class="flex items-center gap-3">
        <template v-if="modelValue.enabled">
          <button
            type="button"
            :disabled="disabled"
            class="text-xs text-text-muted hover:text-primary disabled:opacity-40"
            @click="setAllPairs(true)"
          >
            全选
          </button>
          <button
            type="button"
            :disabled="disabled"
            class="text-xs text-text-muted hover:text-text disabled:opacity-40"
            @click="setAllPairs(false)"
          >
            清空
          </button>
        </template>
        <ToggleSwitch
          :model-value="modelValue.enabled"
          :disabled="disabled"
          label="启用模糊音"
          @update:model-value="toggleMaster"
        />
      </div>
    </div>

    <div
      v-if="modelValue.enabled"
      class="grid grid-cols-1 divide-y divide-border border-t border-border md:grid-cols-2 md:divide-x md:divide-y-0"
    >
      <div>
        <div class="border-b border-border-subtle bg-bg-sunken/50 px-3.5 py-1.5 text-xs font-medium text-text-muted">
          声母（6 组）
        </div>
        <div class="grid grid-cols-2 gap-px bg-border-subtle sm:grid-cols-3">
          <button
            v-for="item in INITIAL_PAIRS"
            :key="item.key"
            type="button"
            :disabled="disabled"
            class="flex items-center justify-between px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed"
            :class="
              modelValue[item.key]
                ? 'bg-primary-bg text-primary'
                : 'bg-bg-panel text-text hover:bg-bg-sunken/60'
            "
            @click="togglePair(item.key, !modelValue[item.key])"
          >
            <div>
              <div class="mono-num text-xs font-semibold">{{ item.label }}</div>
              <div class="text-[11px] text-text-muted">{{ item.example }}</div>
            </div>
            <span
              class="text-xs font-semibold"
              :class="modelValue[item.key] ? 'text-primary' : 'text-border-strong'"
            >
              {{ modelValue[item.key] ? "✓" : "·" }}
            </span>
          </button>
        </div>
      </div>

      <div>
        <div class="border-b border-border-subtle bg-bg-sunken/50 px-3.5 py-1.5 text-xs font-medium text-text-muted">
          韵母（5 组）
        </div>
        <div class="grid grid-cols-2 gap-px bg-border-subtle sm:grid-cols-3">
          <button
            v-for="item in FINAL_PAIRS"
            :key="item.key"
            type="button"
            :disabled="disabled"
            class="flex items-center justify-between px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed"
            :class="
              modelValue[item.key]
                ? 'bg-primary-bg text-primary'
                : 'bg-bg-panel text-text hover:bg-bg-sunken/60'
            "
            @click="togglePair(item.key, !modelValue[item.key])"
          >
            <div>
              <div class="mono-num text-xs font-semibold">{{ item.label }}</div>
              <div class="text-[11px] text-text-muted">{{ item.example }}</div>
            </div>
            <span
              class="text-xs font-semibold"
              :class="modelValue[item.key] ? 'text-primary' : 'text-border-strong'"
            >
              {{ modelValue[item.key] ? "✓" : "·" }}
            </span>
          </button>
        </div>
      </div>
    </div>
  </section>
</template>
