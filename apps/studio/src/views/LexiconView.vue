<script setup lang="ts">
/** 词库与短语页：提供自定义短语、自动学习词条管理、快捷工具与内置经典词库详情。 */
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  AlertTriangle,
  Check,
  Copy,
  EyeOff,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Trash2,
  Upload,
  X,
} from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import ExtensionPacksSection from "../components/lexicon/ExtensionPacksSection.vue";
import type {
  InstalledLexiconPack,
  InstalledRulePack,
  LearnedEntry,
  LearningStatus,
  LexiconInfo,
  RuntimeConfig,
  ToolsConfig,
  UserPhrase,
} from "../types/runtime";
import type { UpdateProgressEvent, UpdaterStateSnapshot } from "../types/updater";

const props = defineProps<{
  config: RuntimeConfig | null;
  lexicon: LexiconInfo | null;
  phrases: UserPhrase[];
  learningStatus?: LearningStatus | null;
  learnedEntries: LearnedEntry[];
  learnedTotal: number;
  learnedPrivacyBlocked: boolean;
  loadingLearned: boolean;
  lexiconPacks: InstalledLexiconPack[];
  rulePacks: InstalledRulePack[];
  loadingPacks: boolean;
  updaterState: UpdaterStateSnapshot | null;
  updateProgress: UpdateProgressEvent | null;
  checkingUpdates: boolean;
  activeSection?: "phrases" | "learned" | "packs";
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "update:active-section", section: "phrases" | "learned" | "packs"): void;
  (e: "update-tools", tools: ToolsConfig): void;
  (e: "save-phrases", phrases: UserPhrase[]): void;
  (e: "import-phrases", rawText: string, merge: boolean): void;
  (e: "refresh-learned", query: string): void;
  (e: "forget-learned", pinyinKey: string, word: string, query: string): void;
  (e: "clear-learning", includeStats: boolean): void;
  (e: "refresh-packs"): void;
  (e: "check-updates"): void;
  (e: "import-lexicon", sourcePath: string, autoEnable: boolean): void;
  (e: "download-lexicon", lexiconId: string, autoEnable: boolean): void;
  (e: "remove-lexicon", lexiconId: string): void;
  (e: "toggle-lexicon", lexiconId: string, enabled: boolean): void;
  (e: "move-lexicon", lexiconId: string, direction: "up" | "down"): void;
  (e: "import-rule", sourcePath: string, autoEnable: boolean): void;
  (e: "download-rule", ruleId: string, autoEnable: boolean): void;
  (e: "remove-rule", ruleId: string): void;
  (e: "toggle-rule", ruleId: string, enabled: boolean): void;
  (e: "move-rule", ruleId: string, direction: "up" | "down"): void;
  (e: "save-rule-settings", ruleId: string, values: Record<string, unknown>): void;
  (e: "notify", message: string): void;
}>();

const section = ref<"phrases" | "learned" | "packs">(props.activeSection ?? "phrases");
watch(
  () => props.activeSection,
  (next) => {
    if (next) section.value = next;
  },
);

const SECTION_OPTIONS: { value: "phrases" | "learned" | "packs"; label: string }[] = [
  { value: "phrases", label: "自定义短语" },
  { value: "learned", label: "自动学习词条" },
  { value: "packs", label: "扩展词库与规则" },
];

function switchSection(next: "phrases" | "learned" | "packs") {
  section.value = next;
  emit("update:active-section", next);
  if (next === "learned") {
    emit("refresh-learned", learnedQuery.value);
  } else if (next === "packs") {
    emit("refresh-packs");
  }
}

const searchQuery = ref("");
const learnedQuery = ref("");
let learnedSearchTimer: ReturnType<typeof setTimeout> | null = null;
const clearModalOpen = ref(false);
const clearIncludeStats = ref(false);
const editingId = ref<string | null>(null);
const showEditor = ref(false);
const importModalOpen = ref(false);
const importRawText = ref("");
const importMerge = ref(true);
const copiedBackup = ref(false);

function triggerLearnedSearch() {
  if (learnedSearchTimer) clearTimeout(learnedSearchTimer);
  learnedSearchTimer = setTimeout(() => {
    emit("refresh-learned", learnedQuery.value.trim());
  }, 220);
}

onBeforeUnmount(() => {
  if (learnedSearchTimer) {
    clearTimeout(learnedSearchTimer);
    learnedSearchTimer = null;
  }
});

function originLabel(origin: string): string {
  switch (origin) {
    case "oov_segment":
    case "segment":
      return "分段造词";
    case "oov_correct":
      return "纠错新词";
    case "oov_pair":
    case "pair":
      return "凑对造词";
    case "rare_lex":
      return "冷门专名";
    default:
      return "个人新词";
  }
}

function isEntryActive(entry: LearnedEntry): boolean {
  return entry.stage === "active" || entry.explicit_count >= (entry.required_count || 2);
}

function formatDbSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
  return `${(bytes / 1024).toFixed(1)} KiB`;
}

function formatTimestamp(sec: number): string {
  if (!sec || !Number.isFinite(sec)) return "—";
  const d = new Date(sec * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function openClearModal() {
  clearIncludeStats.value = false;
  clearModalOpen.value = true;
}

function confirmClearLearning() {
  emit("clear-learning", clearIncludeStats.value);
  clearModalOpen.value = false;
}

const draft = reactive({
  code: "",
  text: "",
  weight: 100,
  scheme_filter: "all",
  enabled: true,
});

const TOOL_ITEMS: {
  key: keyof ToolsConfig;
  title: string;
  trigger: string;
  desc: string;
}[] = [
  {
    key: "datetime",
    title: "日期、时间与时间戳",
    trigger: "date / time / datetime / timestamp / utc · =ts() / =week / =date±N",
    desc: "输出本地日期时间、UTC ISO 时间、Unix 时间戳及双向解码与日期偏移",
  },
  {
    key: "lunar",
    title: "离线农历与二十四节气",
    trigger: "lunar",
    desc: "本地推算干支纪年、生肖、闰月与当日二十四节气，支持短语模板 $lunar",
  },
  {
    key: "calculator",
    title: "科学计算与进制",
    trigger: "=sqrt(144) / =0xff+1 / =hex(255)",
    desc: "支持四则、幂、常用数学函数、常量 pi/e 与十六/二/八进制互转",
  },
  {
    key: "converter",
    title: "单位换算与人民币大写",
    trigger: "=100km>mi / =37c>f / =rmb(1234.56) / =cn(1234)",
    desc: "无空格换算长度/质量/温度/存储/面积/速度，支持财务大写金额与中文数字",
  },
  {
    key: "symbols",
    title: "分类符号快选面板",
    trigger: "=fh / =sx / =jt / =xh / =lm / =xl / =sb / =xb / =dw / =bq / =help",
    desc: "打开标点引号、数学、箭头、序号、希腊字母、上下标与颜文字面板，数字键直接选入",
  },
  {
    key: "emoji",
    title: "Emoji 与常用符号联想",
    trigger: "自动联想",
    desc: "输入常用词时附带对应 Emoji 或数学/标点符号候选",
  },
  {
    key: "uuid",
    title: "随机 UUID",
    trigger: "uuid",
    desc: "基于系统安全熵源生成标准与紧凑格式 UUID v4",
  },
  {
    key: "random",
    title: "随机令牌、ULID 与强密码",
    trigger: "hex / =ulid / =pwd(20) / =rhex(16)",
    desc: "离线生成安全随机 Hex 令牌、时间有序 ULID 与指定长度随机强密码",
  },
  {
    key: "unicode",
    title: "Unicode 码点",
    trigger: "u+4e2d",
    desc: "按十六进制码点直接输入指定 Unicode 字符",
  },
];

const filteredPhrases = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return props.phrases;
  return props.phrases.filter(
    (p) =>
      p.code.toLowerCase().includes(q) ||
      p.text.toLowerCase().includes(q) ||
      p.scheme_filter.toLowerCase().includes(q),
  );
});

const lexiconSummary = computed(() => {
  if (!props.lexicon?.loaded) return "未加载（请先导入 .omp 模型）";
  const total = props.lexicon.single_chars + props.lexicon.phrases_2_4;
  return `已就绪 · 约 ${(total / 10000).toFixed(1)} 万词条 · ${formatSizeMiB(props.lexicon.size_bytes)}`;
});

function formatSizeMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

function toggleTool(key: keyof ToolsConfig, value: boolean) {
  if (!props.config) return;
  emit("update-tools", { ...props.config.tools_enabled, [key]: value });
}

function openCreateForm() {
  editingId.value = null;
  draft.code = "";
  draft.text = "";
  draft.weight = 100;
  draft.scheme_filter = "all";
  draft.enabled = true;
  showEditor.value = true;
}

function openEditForm(p: UserPhrase) {
  editingId.value = p.id;
  draft.code = p.code;
  draft.text = p.text;
  draft.weight = p.weight;
  draft.scheme_filter = p.scheme_filter || "all";
  draft.enabled = p.enabled;
  showEditor.value = true;
}

function submitPhraseForm() {
  const code = draft.code.trim().toLowerCase();
  const text = draft.text.trim();
  if (!code || !text) return;
  if (!/^[a-z0-9;]{1,32}$/.test(code)) {
    emit("notify", "触发编码仅支持 1～32 位小写字母、数字或分号");
    return;
  }
  if (text.length > 256) {
    emit("notify", "候选文本长度不能超过 256 字符");
    return;
  }

  const weight = Number.isFinite(draft.weight) ? Math.max(0, Math.round(draft.weight)) : 100;
  const next = [...props.phrases];
  if (editingId.value) {
    const idx = next.findIndex((p) => p.id === editingId.value);
    if (idx >= 0) {
      next[idx] = {
        ...next[idx],
        code,
        text,
        weight,
        scheme_filter: draft.scheme_filter || "all",
        enabled: draft.enabled,
      };
    }
  } else {
    const id = `up_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
    next.unshift({
      id,
      code,
      text,
      weight,
      scheme_filter: draft.scheme_filter || "all",
      enabled: draft.enabled,
    });
  }
  emit("save-phrases", next);
  showEditor.value = false;
}

function togglePhraseEnabled(id: string, enabled: boolean) {
  const next = props.phrases.map((p) => (p.id === id ? { ...p, enabled } : p));
  emit("save-phrases", next);
}

function deletePhrase(id: string) {
  const next = props.phrases.filter((p) => p.id !== id);
  emit("save-phrases", next);
}

function escapeBackupText(raw: string): string {
  // 与后端 parse_import_text 反转义规则严格对称，防止多行或含制表符的短语在备份导出后破坏行结构。
  return raw.replace(/\\/g, "\\\\").replace(/\n/g, "\\n").replace(/\t/g, "\\t");
}

async function copyBackupTsv() {
  const lines = props.phrases.map((p) => `${escapeBackupText(p.text)}\t${p.code}\t${p.weight}`);
  try {
    await navigator.clipboard.writeText(lines.join("\n"));
    copiedBackup.value = true;
    emit("notify", `已复制 ${lines.length} 条短语至剪贴板`);
    setTimeout(() => {
      copiedBackup.value = false;
    }, 1800);
  } catch {
    emit("notify", "剪贴板写入失败");
  }
}

function submitImport() {
  if (!importRawText.value.trim()) return;
  emit("import-phrases", importRawText.value, importMerge.value);
  importRawText.value = "";
  importModalOpen.value = false;
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-end justify-between gap-3 border-b border-border pb-3">
      <div>
        <h1 class="text-[18px] font-bold tracking-tight text-text">词库与短语</h1>
        <p class="mt-0.5 text-xs text-text-muted">
          管理个人自定义短语、本地自动学习词条与输入快捷工具，经典词库随模型自动加载
        </p>
      </div>
      <SegmentedControl
        :model-value="section"
        :options="SECTION_OPTIONS"
        @update:model-value="(v) => switchSection(v)"
      />
    </div>

    <!-- 官方扩展词库包（OLP）与规则包（ORP）管理 -->
    <ExtensionPacksSection
      v-if="section === 'packs'"
      :config="config"
      :lexicon-packs="lexiconPacks"
      :rule-packs="rulePacks"
      :updater-state="updaterState"
      :update-progress="updateProgress"
      :checking-updates="checkingUpdates"
      :loading-packs="loadingPacks"
      :saving="saving"
      :online="online"
      @refresh-packs="emit('refresh-packs')"
      @check-updates="emit('check-updates')"
      @import-lexicon="(p, en) => emit('import-lexicon', p, en)"
      @download-lexicon="(id, en) => emit('download-lexicon', id, en)"
      @remove-lexicon="(id) => emit('remove-lexicon', id)"
      @toggle-lexicon="(id, en) => emit('toggle-lexicon', id, en)"
      @move-lexicon="(id, dir) => emit('move-lexicon', id, dir)"
      @import-rule="(p, en) => emit('import-rule', p, en)"
      @download-rule="(id, en) => emit('download-rule', id, en)"
      @remove-rule="(id) => emit('remove-rule', id)"
      @toggle-rule="(id, en) => emit('toggle-rule', id, en)"
      @move-rule="(id, dir) => emit('move-rule', id, dir)"
      @save-rule-settings="(id, vals) => emit('save-rule-settings', id, vals)"
    />

    <!-- 自动学习词条管理 -->
    <section v-if="section === 'learned'" class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="text-[13px] font-semibold text-text">自动学习词条</h2>
          <span v-if="!(learnedPrivacyBlocked || config?.privacy_mode)" class="mono-num text-xs text-text-muted">
            <template v-if="learningStatus">
              已生效 {{ learningStatus.active_count.toLocaleString() }} 条 · 待确认 {{ learningStatus.observing_count.toLocaleString() }} 条 · {{ formatDbSize(learningStatus.db_bytes) }}
            </template>
            <template v-else>
              {{ learnedTotal.toLocaleString() }} 条词条
            </template>
          </span>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <div class="relative">
            <Search class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-text-muted" />
            <input
              v-model="learnedQuery"
              type="text"
              :disabled="learnedPrivacyBlocked || Boolean(config?.privacy_mode)"
              placeholder="按词条或拼音筛选…"
              class="w-44 rounded-[6px] border border-border bg-bg-panel py-1 pl-7 pr-2.5 text-xs text-text placeholder:text-text-muted focus:border-primary disabled:opacity-45"
              @input="triggerLearnedSearch"
              @keydown.enter.prevent="emit('refresh-learned', learnedQuery.trim())"
            />
          </div>
          <button
            type="button"
            :disabled="loadingLearned"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
            @click="emit('refresh-learned', learnedQuery.trim())"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="loadingLearned ? 'animate-spin' : ''" />
            刷新
          </button>
          <button
            type="button"
            :disabled="saving"
            class="inline-flex items-center gap-1 rounded-[6px] border border-error/45 bg-error-bg px-2.5 py-1 text-xs font-semibold text-error hover:bg-error/15 disabled:opacity-45"
            @click="openClearModal"
          >
            <Trash2 class="h-3.5 w-3.5" />
            清空全部
          </button>
        </div>
      </header>

      <div
        v-if="learnedPrivacyBlocked || config?.privacy_mode"
        class="flex flex-col items-center justify-center gap-2 px-6 py-10 text-center"
      >
        <EyeOff class="h-6 w-6 text-primary" />
        <div class="text-xs font-semibold text-text">隐私模式（严格无痕 ZDR）已开启</div>
        <div class="max-w-md text-xs text-text-muted">
          当前不读取也不展示本地学习库内容；关闭隐私模式后即可浏览、遗忘单条词条或继续学习。如需彻底删除历史学习记录，仍可直接点击右上角「清空全部」。
        </div>
      </div>

      <div v-else-if="loadingLearned && learnedEntries.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
        正在读取自动学习词条…
      </div>

      <div v-else-if="learnedEntries.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
        {{
          learnedQuery.trim()
            ? "未找到匹配的已学习词条"
            : "当前暂无自动学习词条。仅当输入词库外新词（2 次确认）或冷门专名（3 次确认）纠正模型时才会自动记录，不收录单字与常见词。"
        }}
      </div>

      <div v-else class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/40 text-xs text-text-muted">
              <th class="px-4 py-2 font-medium">词条</th>
              <th class="px-4 py-2 font-medium">规范拼音</th>
              <th class="px-3 py-2 font-medium">状态</th>
              <th class="px-3 py-2 font-medium">来源</th>
              <th class="px-3 py-2 text-right font-medium">确认 / 回退</th>
              <th class="px-3 py-2 font-medium">更新时间</th>
              <th class="px-4 py-2 text-right font-medium">操作</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr
              v-for="entry in learnedEntries"
              :key="`${entry.pinyin_key}::${entry.word}`"
              class="hover:bg-bg-sunken/40"
            >
              <td class="px-4 py-2.5 font-semibold text-text">{{ entry.word }}</td>
              <td class="mono-num px-4 py-2.5 text-primary">
                <span>{{ entry.pinyin_key }}</span>
                <span
                  v-if="entry.abbr_key"
                  class="ml-1.5 rounded-[4px] border border-border bg-bg-sunken px-1 py-0.5 text-[10px] text-text-muted"
                >
                  {{ entry.abbr_key }}
                </span>
              </td>
              <td class="px-3 py-2.5">
                <span
                  v-if="isEntryActive(entry)"
                  class="rounded-[4px] border border-primary/40 bg-primary-bg px-1.5 py-0.5 text-[11px] font-medium text-primary"
                >
                  已生效
                </span>
                <span
                  v-else
                  title="观察态仅在精确输入该词拼音时显示在第 2 位，确认达标后自动融入整句；14 天未再用自动清理"
                  class="mono-num rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[11px] text-text-muted"
                >
                  待确认 {{ entry.explicit_count }}/{{ entry.required_count || 2 }}
                </span>
              </td>
              <td class="px-3 py-2.5">
                <span class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[11px] text-text-secondary">
                  {{ originLabel(entry.origin) }}
                </span>
              </td>
              <td class="mono-num px-3 py-2.5 text-right text-text-secondary">
                <span>{{ entry.explicit_count }}/{{ entry.required_count || 2 }}</span>
                <span v-if="entry.reject_count > 0" class="ml-1.5 text-warning">
                  (回退 {{ entry.reject_count }})
                </span>
              </td>
              <td class="mono-num px-3 py-2.5 text-text-muted">
                {{ formatTimestamp(entry.updated_at) }}
              </td>
              <td class="px-4 py-2.5 text-right">
                <button
                  type="button"
                  title="遗忘该词条并阻止后续自动学回"
                  :disabled="saving"
                  class="inline-flex items-center gap-1 rounded-[4px] border border-border bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-error/50 hover:bg-error-bg hover:text-error disabled:opacity-45"
                  @click="emit('forget-learned', entry.pinyin_key, entry.word, learnedQuery.trim())"
                >
                  <Trash2 class="h-3 w-3" />
                  遗忘
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- 主角 1：用户自定义短语 -->
    <template v-if="section === 'phrases'">
    <section class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <div class="flex items-center gap-2">
          <h2 class="text-[13px] font-semibold text-text">自定义短语</h2>
          <span class="mono-num text-xs text-text-muted">{{ phrases.length }} 条</span>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <div class="relative">
            <Search class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-text-muted" />
            <input
              v-model="searchQuery"
              type="text"
              placeholder="搜索编码或内容…"
              class="w-40 rounded-[6px] border border-border bg-bg-panel py-1 pl-7 pr-2.5 text-xs text-text placeholder:text-text-muted focus:border-primary"
            />
          </div>
          <button
            type="button"
            :disabled="!online || phrases.length === 0"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
            @click="copyBackupTsv"
          >
            <Check v-if="copiedBackup" class="h-3.5 w-3.5 text-signal" />
            <Copy v-else class="h-3.5 w-3.5" />
            导出备份
          </button>
          <button
            type="button"
            :disabled="!online"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
            @click="importModalOpen = true"
          >
            <Upload class="h-3.5 w-3.5" />
            批量导入
          </button>
          <button
            type="button"
            :disabled="!online"
            class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
            @click="openCreateForm"
          >
            <Plus class="h-3.5 w-3.5" />
            新增短语
          </button>
        </div>
      </header>

      <div v-if="showEditor" class="border-b border-border bg-bg-sunken/60 p-4">
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-12">
          <label class="sm:col-span-3">
            <span class="block text-xs text-text-muted">触发编码</span>
            <input
              v-model="draft.code"
              type="text"
              placeholder="如 yx / addr"
              class="mt-1 w-full rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-5">
            <span class="block text-xs text-text-muted">展开内容</span>
            <input
              v-model="draft.text"
              type="text"
              placeholder="如常用邮箱或地址"
              class="mt-1 w-full rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-2">
            <span class="block text-xs text-text-muted">排序权重</span>
            <input
              v-model.number="draft.weight"
              type="number"
              min="0"
              max="9999"
              class="mono-num mt-1 w-full rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-2">
            <span class="block text-xs text-text-muted">生效方案</span>
            <select
              v-model="draft.scheme_filter"
              class="mt-1 w-full rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text"
            >
              <option value="all">全部方案</option>
              <option value="full_pinyin">全拼</option>
              <option value="flypy">小鹤双拼</option>
              <option value="zrm">自然码</option>
              <option value="mspy">微软双拼</option>
              <option value="sogou">搜狗双拼</option>
              <option value="abc">智能 ABC</option>
              <option value="ziguang">紫光双拼</option>
              <option value="jiajia">拼音加加</option>
              <option value="custom">自定义双拼</option>
            </select>
          </label>
        </div>
        <div class="mt-3 flex items-center justify-end gap-2">
          <button
            type="button"
            class="rounded-[6px] border border-border px-3 py-1 text-xs text-text-secondary hover:text-text"
            @click="showEditor = false"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="!draft.code.trim() || !draft.text.trim() || saving"
            class="rounded-[6px] bg-primary px-3.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
            @click="submitPhraseForm"
          >
            {{ editingId ? "保存修改" : "添加" }}
          </button>
        </div>
      </div>

      <div v-if="filteredPhrases.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
        {{ phrases.length === 0 ? "还没有自定义短语，点击右上角「新增短语」或导入 Rime / 搜狗词条" : "未找到匹配的短语" }}
      </div>
      <div v-else class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/40 text-xs text-text-muted">
              <th class="px-4 py-2 font-medium">触发编码</th>
              <th class="px-4 py-2 font-medium">短语内容</th>
              <th class="px-3 py-2 text-right font-medium">权重</th>
              <th class="px-3 py-2 text-center font-medium">启用</th>
              <th class="px-4 py-2 text-right font-medium">操作</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr v-for="p in filteredPhrases" :key="p.id" class="hover:bg-bg-sunken/40">
              <td class="mono-num px-4 py-2.5 font-semibold text-primary">{{ p.code }}</td>
              <td class="max-w-[360px] truncate px-4 py-2.5 text-text">{{ p.text }}</td>
              <td class="mono-num px-3 py-2.5 text-right text-text-secondary">{{ p.weight }}</td>
              <td class="px-3 py-2.5 text-center">
                <ToggleSwitch
                  :model-value="p.enabled"
                  :disabled="!online || saving"
                  :label="`启用 ${p.code}`"
                  @update:model-value="(v) => togglePhraseEnabled(p.id, v)"
                />
              </td>
              <td class="px-4 py-2.5 text-right">
                <div class="inline-flex items-center gap-1">
                  <button
                    type="button"
                    title="编辑"
                    :disabled="!online || saving"
                    class="rounded-[4px] p-1 text-text-muted hover:bg-bg-sunken hover:text-primary disabled:opacity-45"
                    @click="openEditForm(p)"
                  >
                    <Pencil class="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    title="删除"
                    :disabled="!online || saving"
                    class="rounded-[4px] p-1 text-text-muted hover:bg-error-bg hover:text-error disabled:opacity-45"
                    @click="deletePhrase(p.id)"
                  >
                    <Trash2 class="h-3.5 w-3.5" />
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- 主角 2：常用输入快捷工具 -->
    <section v-if="config" class="panel-surface overflow-hidden">
      <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <h2 class="text-[13px] font-semibold text-text">输入快捷工具</h2>
      </header>
      <div class="divide-y divide-border-subtle">
        <div
          v-for="item in TOOL_ITEMS"
          :key="item.key"
          class="flex items-center justify-between gap-4 px-4 py-3"
        >
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2 text-[13px]">
              <span class="font-semibold text-text">{{ item.title }}</span>
              <code class="rounded-[4px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[11px] text-primary">
                {{ item.trigger }}
              </code>
            </div>
            <div class="mt-0.5 text-xs text-text-muted">{{ item.desc }}</div>
          </div>
          <ToggleSwitch
            :model-value="config.tools_enabled[item.key]"
            :disabled="!online || saving"
            :label="item.title"
            @update:model-value="(v) => toggleTool(item.key, v)"
          />
        </div>
      </div>
    </section>

    <!-- 渐进披露：内置经典词库内部统计 -->
    <DisclosureSection title="内置经典词库详情" :summary="lexiconSummary">
      <div v-if="lexicon?.loaded" class="divide-y divide-border-subtle">
        <div class="grid grid-cols-2 divide-x divide-y divide-border-subtle sm:grid-cols-3 lg:grid-cols-6 lg:divide-y-0">
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">文件体积</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ formatSizeMiB(lexicon.size_bytes) }}</div>
          </div>
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">有效音节</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ lexicon.syllables.toLocaleString() }}</div>
          </div>
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">单字表</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ lexicon.single_chars.toLocaleString() }}</div>
          </div>
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">2–4 字词</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ lexicon.phrases_2_4.toLocaleString() }}</div>
          </div>
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">繁简映射</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ lexicon.s2t_entries.toLocaleString() }}</div>
          </div>
          <div class="px-4 py-3">
            <div class="text-xs text-text-muted">Emoji 条目</div>
            <div class="mono-num mt-0.5 text-sm font-semibold text-text">{{ lexicon.emoji_entries.toLocaleString() }}</div>
          </div>
        </div>
        <div class="flex flex-wrap items-center justify-between gap-2 bg-bg-sunken/40 px-4 py-2 text-xs text-text-muted">
          <span class="mono-num truncate">{{ lexicon.path }}</span>
          <span class="mono-num">SHA-256 前缀：{{ lexicon.sha256_prefix }}</span>
        </div>
      </div>
      <div v-else class="px-4 py-5 text-center text-xs text-text-muted">
        经典词库随 .omp 模型包一同加载，请先前往「模型管理」下载或导入模型。
      </div>
    </DisclosureSection>
    </template>

    <Teleport to="body">
      <div
        v-if="clearModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="clearModalOpen = false"
      >
        <div
          class="flex w-full max-w-[480px] flex-col overflow-hidden rounded-[8px] border border-border-strong bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-4 py-3">
            <div class="flex items-center gap-2">
              <AlertTriangle class="h-4 w-4 text-error" />
              <h3 class="text-sm font-semibold text-text">确认清除全部个人学习记录</h3>
            </div>
            <button
              type="button"
              class="rounded-[4px] p-1 text-text-muted hover:text-text"
              @click="clearModalOpen = false"
            >
              <X class="h-4 w-4" />
            </button>
          </header>
          <div class="space-y-3 p-4 text-xs leading-relaxed text-text-secondary">
            <p>
              此操作将不可恢复地物理删除本机 <code class="font-mono text-text">user_learning.db</code>（含 WAL / SHM 附属文件）并清零内存与缓存。
            </p>
            <div class="rounded-[6px] border border-border bg-bg-sunken/70 px-3 py-2 text-text-muted">
              您手动维护的自定义短语（<code class="font-mono">user_phrases.json</code>）将被完整保留。
            </div>
            <label class="flex cursor-pointer items-center gap-2 pt-1 text-xs text-text">
              <input v-model="clearIncludeStats" type="checkbox" class="accent-primary" />
              同时清空本地零明文打字统计（<code class="font-mono">stats.sqlite3</code>）
            </label>
          </div>
          <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
              @click="clearModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="saving"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-error px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:opacity-90 disabled:opacity-45"
              @click="confirmClearLearning"
            >
              <Trash2 class="h-3.5 w-3.5" />
              确认彻底清除
            </button>
          </footer>
        </div>
      </div>
    </Teleport>

    <Teleport to="body">
      <div
        v-if="importModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="importModalOpen = false"
      >
        <div
          class="flex w-full max-w-[520px] flex-col overflow-hidden rounded-[8px] border border-border-strong bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-4 py-3">
            <h3 class="text-sm font-semibold text-text">批量导入自定义短语（Rime / 搜狗格式）</h3>
            <button
              type="button"
              class="rounded-[4px] p-1 text-text-muted hover:text-text"
              @click="importModalOpen = false"
            >
              <X class="h-4 w-4" />
            </button>
          </header>
          <div class="space-y-3 p-4">
            <textarea
              v-model="importRawText"
              rows="8"
              placeholder="name@example.com	yx	100&#10;addr,1=上海市浦东新区..."
              class="w-full rounded-[6px] border border-border-strong bg-bg-sunken p-3 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
            />
            <label class="flex items-center gap-2 text-xs text-text-secondary">
              <input v-model="importMerge" type="checkbox" class="accent-primary" />
              合并到现有短语（取消勾选将覆盖现有短语）
            </label>
          </div>
          <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
              @click="importModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="!importRawText.trim() || saving"
              class="rounded-[6px] bg-primary px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="submitImport"
            >
              开始导入
            </button>
          </footer>
        </div>
      </div>
    </Teleport>
  </div>
</template>
