<script setup lang="ts">
/** 手感与隐私偏好页：高密度单列配置项，包含每页候选数热切（3–9）、繁简、Tab 轮换、标点顶屏与隐私排除。 */
import { ref, watch } from "vue";
import { Plus, X } from "lucide-vue-next";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import type { RuntimeConfig } from "../types/runtime";

const props = defineProps<{
  config: RuntimeConfig | null;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: Partial<RuntimeConfig>): void;
}>();

const hintMargin = ref(1.0);
const hintDelayMs = ref(400);
const newExcludedApp = ref("");

watch(
  () => props.config,
  (cfg) => {
    if (!cfg) return;
    hintMargin.value = cfg.sentence_cycle_hint_margin;
    hintDelayMs.value = cfg.sentence_cycle_hint_delay_ms;
  },
  { immediate: true, deep: true },
);

const CYCLE_KEY_OPTIONS: { value: RuntimeConfig["sentence_cycle_key"]; label: string }[] = [
  { value: "tab", label: "Tab" },
  { value: "grave", label: "反引号 `" },
  { value: "off", label: "关闭" },
];

const NAV_MODE_OPTIONS: { value: RuntimeConfig["candidate_nav_mode"]; label: string }[] = [
  { value: "horizontal", label: "横排 ←/→" },
  { value: "vertical", label: "竖排 ↑/↓" },
];

const PUNCT_CHIPS: { key: string; zh: string }[] = [
  { key: ",", zh: "，" },
  { key: ".", zh: "。" },
  { key: ";", zh: "；" },
  { key: ":", zh: "：" },
  { key: "!", zh: "！" },
  { key: "?", zh: "？" },
  { key: "\\", zh: "、" },
  { key: "^", zh: "……" },
];

function togglePunctKey(key: string) {
  if (!props.config) return;
  const current = new Set(props.config.punct_auto_commit_keys);
  if (current.has(key)) current.delete(key);
  else current.add(key);
  emit("patch-config", { punct_auto_commit_keys: Array.from(current) });
}

function addExcludedApp() {
  if (!props.config) return;
  const raw = newExcludedApp.value.trim().toLowerCase();
  if (!raw) return;
  if (!props.config.excluded_apps.includes(raw)) {
    emit("patch-config", { excluded_apps: [...props.config.excluded_apps, raw] });
  }
  newExcludedApp.value = "";
}

function removeExcludedApp(app: string) {
  if (!props.config) return;
  emit("patch-config", {
    excluded_apps: props.config.excluded_apps.filter((a) => a !== app),
  });
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap items-baseline gap-2.5 border-b border-border pb-2.5">
      <h1 class="text-[17px] font-bold text-text">手感与隐私</h1>
      <span class="hidden text-xs text-text-muted sm:inline">
        // ~/.config/otoha/config.json · 实时生效
      </span>
    </div>

    <div v-if="!config" class="panel-surface px-3 py-10 text-center text-xs text-text-muted">
      {{ online ? "loading config.json ..." : "[OFFLINE] OtohaRuntime 离线" }}
    </div>

    <template v-else>
      <!-- 候选栏与标点交互 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            候选栏与标点交互 · CANDIDATES &amp; PUNCTUATION
          </h2>
        </header>
        <div class="divide-y divide-border-subtle">
          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                每页候选词数量 <span class="font-normal text-text-muted">candidate_page_size</span>
              </div>
              <div class="text-[11px] text-text-muted">默认 7，支持数字键 1–9 选词，起句前即时生效</div>
            </div>
            <div class="inline-flex items-center divide-x divide-border overflow-hidden rounded-[3px] border border-border bg-bg-sunken">
              <button
                v-for="n in [3, 4, 5, 6, 7, 8, 9]"
                :key="n"
                type="button"
                :disabled="!online || saving"
                class="h-7 w-7 text-xs font-semibold transition-colors disabled:opacity-45"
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

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                候选栏方向键导航 <span class="font-normal text-text-muted">candidate_nav_mode</span>
              </div>
              <div class="text-[11px] text-text-muted">控制候选栏方向键导航与排列方向（Windows 自动同步至小狼毫，Linux 与 Fcitx5 保持一致）</div>
            </div>
            <SegmentedControl
              :model-value="config.candidate_nav_mode"
              :options="NAV_MODE_OPTIONS"
              :disabled="!online || saving"
              @update:model-value="(v) => emit('patch-config', { candidate_nav_mode: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                行内预编辑 <span class="font-normal text-text-muted">inline_preedit</span>
              </div>
              <div class="text-[11px] text-text-muted">默认关闭：编码固定显示在悬浮候选窗内，打字时候选框位置不移动</div>
            </div>
            <ToggleSwitch
              :model-value="config.inline_preedit"
              :disabled="!online || saving"
              label="行内预编辑"
              @update:model-value="(v) => emit('patch-config', { inline_preedit: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                神经候选下划线标记 <span class="font-normal text-text-muted">candidate_underline</span>
              </div>
              <div class="text-[11px] text-text-muted">为神经网络整句与拆词预测绘制底线下划线，直观区分神经与经典词库来源</div>
            </div>
            <ToggleSwitch
              :model-value="config.candidate_underline"
              :disabled="!online || saving"
              label="神经候选下划线标记"
              @update:model-value="(v) => emit('patch-config', { candidate_underline: v })"
            />
          </div>

          <div class="space-y-2 px-3 py-2.5">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="text-xs font-semibold text-text">
                  高频中文标点一键顶屏 <span class="font-normal text-text-muted">punct_auto_commit</span>
                </div>
                <div class="text-[11px] text-text-muted">输入中按标点直接将首选整句与中文标点一并上屏</div>
              </div>
              <ToggleSwitch
                :model-value="config.punct_auto_commit"
                :disabled="!online || saving"
                label="高频中文标点一键顶屏"
                @update:model-value="(v) => emit('patch-config', { punct_auto_commit: v })"
              />
            </div>

            <div
              class="inline-flex flex-wrap divide-x divide-border overflow-hidden rounded-[3px] border border-border bg-bg-sunken"
              :class="config.punct_auto_commit ? 'opacity-100' : 'opacity-40'"
            >
              <button
                v-for="chip in PUNCT_CHIPS"
                :key="chip.key"
                type="button"
                :disabled="!online || saving || !config.punct_auto_commit"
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

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                数字后自动半角标点 <span class="font-normal text-text-muted">smart_number_punct</span>
              </div>
              <div class="text-[11px] text-text-muted">在数字 0–9 后紧跟输入 . 或 : 时自动输出半角（如 3.14、12:30），汉字后仍输出中文标点</div>
            </div>
            <ToggleSwitch
              :model-value="config.smart_number_punct"
              :disabled="!online || saving"
              label="数字后自动半角标点"
              @update:model-value="(v) => emit('patch-config', { smart_number_punct: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                逗号 <kbd class="rounded-[2px] border border-border bg-bg-sunken px-1 py-px text-[11px] font-medium text-text">,</kbd> 与句号 <kbd class="rounded-[2px] border border-border bg-bg-sunken px-1 py-px text-[11px] font-medium text-text">.</kbd> 翻页 <span class="font-normal text-text-muted">comma_period_paging</span>
              </div>
              <div class="text-[11px] text-text-muted">关闭时使用 - / = 翻页，释放 , / . 给标点顶屏</div>
            </div>
            <ToggleSwitch
              :model-value="config.comma_period_paging"
              :disabled="!online || saving"
              label="逗号与句号翻页"
              @update:model-value="(v) => emit('patch-config', { comma_period_paging: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                方括号 <kbd class="rounded-[2px] border border-border bg-bg-sunken px-1 py-px text-[11px] font-medium text-text">[</kbd> / <kbd class="rounded-[2px] border border-border bg-bg-sunken px-1 py-px text-[11px] font-medium text-text">]</kbd> 以词定字 <span class="font-normal text-text-muted">select_char_brackets</span>
              </div>
              <div class="text-[11px] text-text-muted">按 [ 上屏当前候选首字，按 ] 上屏末字</div>
            </div>
            <ToggleSwitch
              :model-value="config.select_char_brackets"
              :disabled="!online || saving"
              label="方括号以词定字"
              @update:model-value="(v) => emit('patch-config', { select_char_brackets: v })"
            />
          </div>
        </div>
      </section>

      <!-- 繁简与整句备选轮换 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            繁简与整句轮换 · S2T &amp; SENTENCE CYCLE
          </h2>
        </header>
        <div class="divide-y divide-border-subtle">
          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                输出繁体中文 <span class="font-normal text-text-muted">traditional_chinese</span>
              </div>
              <div class="text-[11px] text-text-muted">通过内置 OpenCC s2t 映射表实时转换候选</div>
            </div>
            <ToggleSwitch
              :model-value="config.traditional_chinese"
              :disabled="!online || saving"
              label="输出繁体中文"
              @update:model-value="(v) => emit('patch-config', { traditional_chinese: v })"
            />
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                整句备选轮换键 <span class="font-normal text-text-muted">sentence_cycle_key</span>
              </div>
              <div class="text-[11px] text-text-muted">输入中原地循环切换多条神经网络整句候选</div>
            </div>
            <SegmentedControl
              :model-value="config.sentence_cycle_key"
              :options="CYCLE_KEY_OPTIONS"
              :disabled="!online || saving"
              @update:model-value="(v) => emit('patch-config', { sentence_cycle_key: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                轮换差异字标亮 <span class="font-normal text-text-muted">sentence_cycle_diff_badge</span>
              </div>
              <div class="text-[11px] text-text-muted">在注释栏标示备选整句相对首选句的字词差异</div>
            </div>
            <ToggleSwitch
              :model-value="config.sentence_cycle_diff_badge"
              :disabled="!online || saving || config.sentence_cycle_key === 'off'"
              label="轮换差异字标亮"
              @update:model-value="(v) => emit('patch-config', { sentence_cycle_diff_badge: v })"
            />
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                低分差 ⇥ 触发阈值 <span class="font-normal text-text-muted">sentence_cycle_hint_margin</span>
              </div>
              <div class="text-[11px] text-text-muted">Top1–Top2 分差低于该阈值时提示可轮换（0=关闭）</div>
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
              <span class="w-12 text-right text-xs font-bold text-text">
                {{ hintMargin === 0 ? "OFF" : hintMargin.toFixed(1) }}
              </span>
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                低分差 ⇥ 停手防抖 <span class="font-normal text-text-muted">sentence_cycle_hint_delay_ms</span>
              </div>
              <div class="text-[11px] text-text-muted">停手满此毫秒数后再亮起单字符 ⇥ 轻提示</div>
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
              <span class="w-12 text-right text-xs font-bold text-text">{{ hintDelayMs }}ms</span>
            </div>
          </div>
        </div>
      </section>

      <!-- 隐私边界 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            隐私与零明文边界 · PRIVACY
          </h2>
        </header>
        <div class="divide-y divide-border-subtle">
          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="text-xs font-semibold text-text">
                本地零明文统计 <span class="font-normal text-text-muted">stats_enabled</span>
              </div>
              <div class="text-[11px] text-text-muted">仅累积数字与分桶直方图，绝不保存任何汉字或拼音明文</div>
            </div>
            <ToggleSwitch
              :model-value="config.stats_enabled"
              :disabled="!online || saving"
              label="本地零明文统计"
              @update:model-value="(v) => emit('patch-config', { stats_enabled: v })"
            />
          </div>

          <div class="space-y-2 px-3 py-2.5">
            <div class="text-xs font-semibold text-text">
              排除统计应用 <span class="font-normal text-text-muted">excluded_apps</span>
            </div>
            <div class="flex flex-wrap gap-1.5">
              <span
                v-for="app in config.excluded_apps"
                :key="app"
                class="inline-flex items-center gap-1 rounded-[2px] border border-border-strong bg-bg-sunken px-2 py-0.5 text-xs text-text"
              >
                {{ app }}
                <button type="button" class="text-text-muted hover:text-error" @click="removeExcludedApp(app)">
                  <X class="h-3 w-3" />
                </button>
              </span>
              <span v-if="config.excluded_apps.length === 0" class="text-[11px] text-text-muted">
                (none)
              </span>
            </div>
            <div class="flex max-w-sm items-center gap-1.5">
              <input
                v-model="newExcludedApp"
                type="text"
                placeholder="keepassxc / bitwarden"
                class="flex-1 rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1 text-xs text-text placeholder:text-text-muted focus:border-primary"
                @keydown.enter.prevent="addExcludedApp"
              />
              <button
                type="button"
                :disabled="!online || !newExcludedApp.trim() || saving"
                class="inline-flex items-center gap-1 rounded-[3px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
                @click="addExcludedApp"
              >
                <Plus class="h-3 w-3" />
                添加
              </button>
            </div>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>
