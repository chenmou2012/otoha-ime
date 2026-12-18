<script setup lang="ts">
/** 高级手感、整句轮换灵敏度与隐私直通/统计排除分区（渐进披露折叠）。 */
import { ref, watch } from "vue";
import { Plus, SlidersHorizontal, X } from "lucide-vue-next";
import DisclosureSection from "../ui/DisclosureSection.vue";
import SegmentedControl from "../ui/SegmentedControl.vue";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type { BracePunctMode, RuntimeConfig, RuntimeConfigPatch } from "../../types/runtime";

const BRACE_PUNCT_OPTIONS: { value: BracePunctMode; label: string }[] = [
  { value: "corner", label: "「」单直角" },
  { value: "double_corner", label: "『』双直角" },
  { value: "halfwidth", label: "{} 半角" },
];

const props = defineProps<{
  config: RuntimeConfig;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
}>();

const newExcludedApp = ref("");
const newStatsExcludedApp = ref("");
const hintMargin = ref(1.0);
const hintDelayMs = ref(500);

const isWindowsPlatform =
  typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);
const isMacPlatform =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);

const excludedAppPlaceholder = isWindowsPlatform
  ? "如 KeePassXC.exe、Bitwarden.exe、1Password.exe"
  : isMacPlatform
    ? "如 org.keepassxc.keepassxc、com.bitwarden.desktop、com.1password.1password"
    : "如 keepassxc、bitwarden、1password";

const statsExcludedAppPlaceholder = isWindowsPlatform
  ? "如 WeChat.exe、Slack.exe、Discord.exe"
  : isMacPlatform
    ? "如 com.tencent.xinWeChat、com.tinyspeck.slackmacgap、com.hnc.Discord"
    : "如 wechat、slack、discord";

watch(
  () => props.config,
  (cfg) => {
    hintMargin.value = cfg.sentence_cycle_hint_margin;
    hintDelayMs.value = cfg.sentence_cycle_hint_delay_ms;
  },
  { immediate: true, deep: true },
);

function addExcludedApp() {
  if (!props.online || props.saving) return;
  const trimmed = newExcludedApp.value.trim();
  if (!trimmed) return;
  if (props.config.excluded_apps.includes(trimmed)) {
    newExcludedApp.value = "";
    return;
  }
  emit("patch-config", {
    excluded_apps: [...props.config.excluded_apps, trimmed],
  });
  newExcludedApp.value = "";
}

function removeExcludedApp(name: string) {
  emit("patch-config", {
    excluded_apps: props.config.excluded_apps.filter((a) => a !== name),
  });
}

function addStatsExcludedApp() {
  if (!props.online || props.saving) return;
  const trimmed = newStatsExcludedApp.value.trim();
  if (!trimmed) return;
  const cur = props.config.stats_excluded_apps ?? [];
  if (cur.includes(trimmed)) {
    newStatsExcludedApp.value = "";
    return;
  }
  emit("patch-config", {
    stats_excluded_apps: [...cur, trimmed],
  });
  newStatsExcludedApp.value = "";
}

function removeStatsExcludedApp(name: string) {
  const cur = props.config.stats_excluded_apps ?? [];
  emit("patch-config", {
    stats_excluded_apps: cur.filter((a) => a !== name),
  });
}
</script>

<template>
  <DisclosureSection
    title="高级手感与隐私选项"
    summary="翻页键 · 直角引号 · 以词定字 · 轮换灵敏度 · 隐私直通与统计排除"
    :icon="SlidersHorizontal"
  >
    <div class="divide-y divide-border-subtle">
      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">逗号与句号翻页（, / .）</div>
          <div class="mt-0.5 text-xs text-text-muted">关闭时使用减号与等号（- / =）翻页，把逗号和句号留给标点顶屏</div>
        </div>
        <ToggleSwitch
          :model-value="config.comma_period_paging"
          :disabled="!online || saving"
          label="逗号与句号翻页"
          @update:model-value="(v) => emit('patch-config', { comma_period_paging: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">数字与协议前缀后自动半角标点</div>
          <div class="mt-0.5 text-xs text-text-muted">在数字后紧跟 . 或 :（如 3.14、12:30）以及 https / localhost 等协议前缀后输入 : 时自动保持半角</div>
        </div>
        <ToggleSwitch
          :model-value="config.smart_number_punct"
          :disabled="!online || saving"
          label="数字与协议前缀后自动半角标点"
          @update:model-value="(v) => emit('patch-config', { smart_number_punct: v })"
        />
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">中文标点下 Shift + [ / ] 输出（花括号键）</div>
          <div class="mt-0.5 text-xs text-text-muted">复刻雾凇拼音习惯：默认输出「」，可在全角中文标点态一键打出直角引号，半角标点态下始终保留 {}</div>
        </div>
        <SegmentedControl
          :model-value="config.brace_punct_mode"
          :options="BRACE_PUNCT_OPTIONS"
          :disabled="!online || saving"
          @update:model-value="(v) => emit('patch-config', { brace_punct_mode: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">方括号以词定字（[ / ]）</div>
          <div class="mt-0.5 text-xs text-text-muted">按 [ 上屏当前候选第一个字，按 ] 上屏最后一个字</div>
        </div>
        <ToggleSwitch
          :model-value="config.select_char_brackets"
          :disabled="!online || saving"
          label="方括号以词定字"
          @update:model-value="(v) => emit('patch-config', { select_char_brackets: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">神经候选下划线标记</div>
          <div class="mt-0.5 text-xs text-text-muted">为神经网络预测结果添加下划线，便于区分模型推理与词库直出</div>
        </div>
        <ToggleSwitch
          :model-value="config.candidate_underline"
          :disabled="!online || saving"
          label="神经候选下划线标记"
          @update:model-value="(v) => emit('patch-config', { candidate_underline: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">整句轮换差异字标亮</div>
          <div class="mt-0.5 text-xs text-text-muted">在备选整句旁标示与首选句不同的字词</div>
        </div>
        <ToggleSwitch
          :model-value="config.sentence_cycle_diff_badge"
          :disabled="!online || saving || config.sentence_cycle_key === 'off'"
          label="整句轮换差异字标亮"
          @update:model-value="(v) => emit('patch-config', { sentence_cycle_diff_badge: v })"
        />
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">低把握轮换提示阈值</div>
          <div class="mt-0.5 text-xs text-text-muted">前两条整句分差低于该值时亮起 ⇥ 提示（0 为关闭）</div>
        </div>
        <div class="flex w-52 items-center gap-3">
          <input
            v-model.number="hintMargin"
            type="range"
            min="0"
            max="3"
            step="0.1"
            :disabled="!online || saving || config.sentence_cycle_key === 'off'"
            class="otoha-range flex-1"
            @change="emit('patch-config', { sentence_cycle_hint_margin: hintMargin })"
          />
          <span class="mono-num w-12 text-right text-xs font-semibold text-text">
            {{ hintMargin === 0 ? "关闭" : hintMargin.toFixed(1) }}
          </span>
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">轮换提示停手延迟</div>
          <div class="mt-0.5 text-xs text-text-muted">停止击键满此时间后再显示轻提示，避免打字过程闪烁</div>
        </div>
        <div class="flex w-52 items-center gap-3">
          <input
            v-model.number="hintDelayMs"
            type="range"
            min="0"
            max="1000"
            step="50"
            :disabled="!online || saving || config.sentence_cycle_key === 'off'"
            class="otoha-range flex-1"
            @change="emit('patch-config', { sentence_cycle_hint_delay_ms: hintDelayMs })"
          />
          <span class="mono-num w-12 text-right text-xs font-semibold text-text">{{ hintDelayMs }} ms</span>
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
            <span>本地零明文打字统计</span>
            <span
              v-if="config.privacy_mode"
              class="rounded-full border border-border bg-bg-sunken px-2 py-0.5 text-[10.5px] font-medium text-text-muted"
            >
              已由隐私模式暂停
            </span>
          </div>
          <div class="mt-0.5 text-xs text-text-muted">仅记录字数与耗时统计用于「统计概览」展示，绝不保存任何文字</div>
        </div>
        <ToggleSwitch
          :model-value="config.stats_enabled"
          :disabled="!online || saving || config.privacy_mode"
          label="本地零明文打字统计"
          @update:model-value="(v) => emit('patch-config', { stats_enabled: v })"
        />
      </div>

      <div class="space-y-2.5 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">隐私直通应用（禁用中文输入）</div>
          <div class="mt-0.5 text-xs text-text-muted">
            在密码管理器等敏感应用窗口内直接透传英文，完全绕过输入法引擎且零统计
          </div>
        </div>
        <div v-if="config.excluded_apps.length > 0" class="flex flex-wrap gap-1.5">
          <span
            v-for="app in config.excluded_apps"
            :key="app"
            class="inline-flex items-center gap-1.5 rounded-full border border-border bg-bg-sunken px-2.5 py-0.5 text-xs text-text"
          >
            {{ app }}
            <button
              type="button"
              :disabled="!online || saving"
              class="text-text-muted hover:text-error disabled:opacity-45"
              @click="removeExcludedApp(app)"
            >
              <X class="h-3 w-3" />
            </button>
          </span>
        </div>
        <div class="flex max-w-sm items-center gap-2">
          <input
            v-model="newExcludedApp"
            type="text"
            :disabled="!online || saving"
            :placeholder="excludedAppPlaceholder"
            class="flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary disabled:opacity-45"
            @keydown.enter.prevent="addExcludedApp"
          />
          <button
            type="button"
            :disabled="!online || !newExcludedApp.trim() || saving"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="addExcludedApp"
          >
            <Plus class="h-3.5 w-3.5" />
            添加
          </button>
        </div>
      </div>

      <div class="space-y-2.5 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">仅排除统计的应用</div>
          <div class="mt-0.5 text-xs text-text-muted">
            照常使用中文输入法，仅在这些应用窗口内暂停记录本地打字计数
          </div>
        </div>
        <div v-if="(config.stats_excluded_apps ?? []).length > 0" class="flex flex-wrap gap-1.5">
          <span
            v-for="app in config.stats_excluded_apps"
            :key="app"
            class="inline-flex items-center gap-1.5 rounded-full border border-border bg-bg-sunken px-2.5 py-0.5 text-xs text-text"
          >
            {{ app }}
            <button
              type="button"
              :disabled="!online || saving"
              class="text-text-muted hover:text-error disabled:opacity-45"
              @click="removeStatsExcludedApp(app)"
            >
              <X class="h-3 w-3" />
            </button>
          </span>
        </div>
        <div class="flex max-w-sm items-center gap-2">
          <input
            v-model="newStatsExcludedApp"
            type="text"
            :disabled="!online || saving"
            :placeholder="statsExcludedAppPlaceholder"
            class="flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary disabled:opacity-45"
            @keydown.enter.prevent="addStatsExcludedApp"
          />
          <button
            type="button"
            :disabled="!online || !newStatsExcludedApp.trim() || saving"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="addStatsExcludedApp"
          >
            <Plus class="h-3.5 w-3.5" />
            添加
          </button>
        </div>
      </div>
    </div>
  </DisclosureSection>
</template>
