<script setup lang="ts">
/** 手感与隐私设置页：首屏保留 6 项高频日常手感设置，其余 8 项精细参数与隐私排除名单收纳于折叠区。 */
import { ref, watch } from "vue";
import { Plus, X } from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type { RuntimeConfig } from "../types/runtime";

const props = defineProps<{
  config: RuntimeConfig | null;
  remoteShortLexiconFlag?: boolean;
  minimizeToTray?: boolean;
  autostartTray?: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: Partial<RuntimeConfig>): void;
  (e: "toggle-minimize-to-tray", enabled: boolean): void;
  (e: "toggle-autostart-tray", enabled: boolean): void;
}>();

const newExcludedApp = ref("");
const newStatsExcludedApp = ref("");
const hintMargin = ref(1.0);
const hintDelayMs = ref(500);

watch(
  () => props.config,
  (cfg) => {
    if (!cfg) return;
    hintMargin.value = cfg.sentence_cycle_hint_margin;
    hintDelayMs.value = cfg.sentence_cycle_hint_delay_ms;
  },
  { immediate: true, deep: true },
);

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
  if (!props.config) return;
  const cur = props.config.punct_auto_commit_keys;
  const next = cur.includes(ch) ? cur.filter((k) => k !== ch) : [...cur, ch];
  emit("patch-config", { punct_auto_commit_keys: next });
}

function addExcludedApp() {
  if (!props.config) return;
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
  if (!props.config) return;
  emit("patch-config", {
    excluded_apps: props.config.excluded_apps.filter((a) => a !== name),
  });
}

function addStatsExcludedApp() {
  if (!props.config) return;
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
  if (!props.config) return;
  const cur = props.config.stats_excluded_apps ?? [];
  emit("patch-config", {
    stats_excluded_apps: cur.filter((a) => a !== name),
  });
}
</script>

<template>
  <div class="space-y-4">
    <div class="border-b border-border pb-3">
      <h1 class="text-[18px] font-bold tracking-tight text-text">手感与隐私</h1>
      <p class="mt-0.5 text-xs text-text-muted">
        全部修改即时保存并生效，无需重启输入法
      </p>
    </div>

    <div v-if="!config" class="panel-surface px-4 py-8 text-center text-xs text-text-muted">
      {{ online ? "正在读取设置…" : "本地推理服务离线（下方 Studio 窗口与托盘偏好仍可独立调整）" }}
    </div>

    <template v-else>
      <!-- 首屏：6 项日常高频设置 -->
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

          <div
            v-if="remoteShortLexiconFlag || config.classic_short_lexicon_enabled"
            class="flex flex-wrap items-center justify-between gap-4 px-4 py-3"
          >
            <div>
              <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
                <span>短词优先传统词库</span>
                <span class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[10px] font-medium text-text-muted">
                  临时特性开关
                </span>
              </div>
              <div class="mt-0.5 text-xs text-text-muted">
                不超过所选字数的短输入跳过神经网络推理并直出内置词库，更长句子仍走神经网络整句推理；可按需关闭
              </div>
            </div>
            <div class="inline-flex items-center divide-x divide-border overflow-hidden rounded-[6px] border border-border bg-bg-sunken">
              <button
                type="button"
                :disabled="!online || saving"
                class="h-7 px-2.5 text-xs font-semibold transition-colors disabled:opacity-45"
                :class="
                  !config.classic_short_lexicon_enabled
                    ? 'bg-primary-bg text-primary'
                    : 'text-text-secondary hover:bg-bg-panel/60 hover:text-text'
                "
                @click="emit('patch-config', { classic_short_lexicon_enabled: false })"
              >
                关闭
              </button>
              <button
                v-for="n in [1, 2, 3, 4]"
                :key="n"
                type="button"
                :disabled="!online || saving"
                class="mono-num h-7 px-2.5 text-xs font-semibold transition-colors disabled:opacity-45"
                :class="
                  config.classic_short_lexicon_enabled && config.classic_short_lexicon_max_chars === n
                    ? 'bg-primary-bg text-primary'
                    : 'text-text-secondary hover:bg-bg-panel/60 hover:text-text'
                "
                @click="
                  emit('patch-config', {
                    classic_short_lexicon_enabled: true,
                    classic_short_lexicon_max_chars: n,
                  })
                "
              >
                {{ n }} 字
              </button>
            </div>
          </div>
        </div>
      </section>

      <!-- 渐进披露：8 项低频精细手感与隐私排除选项 -->
      <DisclosureSection
        title="高级手感与隐私选项"
        summary="翻页键 · 以词定字 · 轮换灵敏度 · 隐私直通与统计排除"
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
              <div class="text-[13px] font-semibold text-text">数字后自动半角标点</div>
              <div class="mt-0.5 text-xs text-text-muted">在数字后紧跟输入小数点或冒号时自动输出半角（如 3.14、12:30）</div>
            </div>
            <ToggleSwitch
              :model-value="config.smart_number_punct"
              :disabled="!online || saving"
              label="数字后自动半角标点"
              @update:model-value="(v) => emit('patch-config', { smart_number_punct: v })"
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
              <div class="text-[13px] font-semibold text-text">本地零明文打字统计</div>
              <div class="mt-0.5 text-xs text-text-muted">仅记录字数与耗时统计用于「统计概览」展示，绝不保存任何文字</div>
            </div>
            <ToggleSwitch
              :model-value="config.stats_enabled"
              :disabled="!online || saving"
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
                class="inline-flex items-center gap-1 rounded-[4px] border border-border-strong bg-bg-sunken px-2 py-0.5 text-xs text-text"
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
                placeholder="如 keepassxc、bitwarden、1password"
                class="flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary"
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
                class="inline-flex items-center gap-1 rounded-[4px] border border-border-strong bg-bg-sunken px-2 py-0.5 text-xs text-text"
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
                placeholder="如 wechat、slack、discord"
                class="flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary"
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

    <!-- Studio 独立偏好（不依赖本地推理守护进程在线） -->
    <section class="panel-surface overflow-hidden">
      <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <h2 class="text-[13px] font-semibold text-text">Otoha Studio 窗口与托盘行为</h2>
      </header>
      <div class="divide-y divide-border-subtle">
        <div class="flex items-center justify-between gap-4 px-4 py-3">
          <div>
            <div class="text-[13px] font-semibold text-text">关闭窗口时最小化到系统托盘</div>
            <div class="mt-0.5 text-xs text-text-muted">
              关闭此开关后，关闭 Otoha Studio 窗口会直接退出以释放内存（不影响后台输入法与定时更新）
            </div>
          </div>
          <ToggleSwitch
            :model-value="Boolean(minimizeToTray)"
            :disabled="saving"
            label="关闭窗口时最小化到系统托盘"
            @update:model-value="(v) => emit('toggle-minimize-to-tray', v)"
          />
        </div>

        <div class="flex items-center justify-between gap-4 px-4 py-3">
          <div>
            <div class="text-[13px] font-semibold text-text">开机自动最小化驻留托盘</div>
            <div class="mt-0.5 text-xs text-text-muted">
              默认关闭；开启后系统登录时自动在托盘驻留 Studio 快捷菜单
            </div>
          </div>
          <ToggleSwitch
            :model-value="Boolean(autostartTray)"
            :disabled="saving"
            label="开机自动最小化驻留托盘"
            @update:model-value="(v) => emit('toggle-autostart-tray', v)"
          />
        </div>
      </div>
    </section>
  </div>
</template>
