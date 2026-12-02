<script setup lang="ts">
/** 内置词库与扩展工具页：平铺发丝统计条展示 OLEX v1、5 项原生工具与用户短语表。 */
import { computed, reactive, ref } from "vue";
import {
  Check,
  Copy,
  Pencil,
  Plus,
  Search,
  Trash2,
  Upload,
  X,
} from "lucide-vue-next";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type {
  LexiconInfo,
  RuntimeConfig,
  ToolsConfig,
  UserPhrase,
} from "../types/runtime";

const props = defineProps<{
  config: RuntimeConfig | null;
  lexicon: LexiconInfo | null;
  phrases: UserPhrase[];
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "update-tools", tools: ToolsConfig): void;
  (e: "save-phrases", phrases: UserPhrase[]): void;
  (e: "import-phrases", rawText: string, merge: boolean): void;
  (e: "notify", message: string): void;
}>();

const searchQuery = ref("");
const editingId = ref<string | null>(null);
const showEditor = ref(false);
const importModalOpen = ref(false);
const importRawText = ref("");
const importMerge = ref(true);
const copiedBackup = ref(false);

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
  { key: "datetime", title: "日期与时间戳", trigger: "date / time / week / ts", desc: "即时输出日期、时间、星期或 Unix 时间戳" },
  { key: "uuid", title: "随机 UUID", trigger: "uuid", desc: "生成标准 v4 UUID 候选字符串" },
  { key: "calculator", title: "内联计算器", trigger: "=12*(3+4)", desc: "等号前缀直接求值并上屏算式结果" },
  { key: "unicode", title: "Unicode 码点", trigger: "u+4e2d", desc: "按十六进制码点输出对应字符" },
  { key: "emoji", title: "Emoji 联想", trigger: "auto", desc: "按神经短词自动附带 Emoji 备选项" },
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

async function copyBackupTsv() {
  const lines = props.phrases.map((p) => `${p.text}\t${p.code}\t${p.weight}`);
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
  <div class="space-y-3">
    <div class="flex flex-wrap items-baseline gap-2.5 border-b border-border pb-2.5">
      <h1 class="text-[17px] font-bold text-text">词库与工具</h1>
      <span class="hidden text-xs text-text-muted sm:inline">
        // OLEX v1 常驻内存词库 · 随 OMP v1.0 模型包一体加载
      </span>
    </div>

    <!-- OLEX v1 内存词库：单行 6 格发丝遥测带 -->
    <section class="panel-surface overflow-hidden">
      <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
        <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
          OLEX v1 内置内存词库
        </h2>
        <span
          class="inline-flex items-center gap-1.5 text-[11px] font-semibold"
          :class="lexicon?.loaded ? 'text-signal' : 'text-error'"
        >
          <span class="h-1.5 w-1.5 rounded-full" :class="lexicon?.loaded ? 'bg-signal' : 'bg-error'" />
          {{ lexicon?.loaded ? "LOADED" : "MISSING" }}
        </span>
      </header>

      <div v-if="lexicon?.loaded" class="divide-y divide-border-subtle">
        <div class="grid grid-cols-2 divide-x divide-y divide-border-subtle sm:grid-cols-3 lg:grid-cols-6 lg:divide-y-0">
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">SIZE</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ formatSizeMiB(lexicon.size_bytes) }}</div>
          </div>
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">SYLLABLES</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ lexicon.syllables.toLocaleString() }}</div>
          </div>
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">SINGLE CHARS</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ lexicon.single_chars.toLocaleString() }}</div>
          </div>
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">PHRASES 2-4</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ lexicon.phrases_2_4.toLocaleString() }}</div>
          </div>
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">OPENCC S2T</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ lexicon.s2t_entries.toLocaleString() }}</div>
          </div>
          <div class="px-3 py-2.5">
            <div class="text-[10px] uppercase tracking-wider text-text-muted">EMOJI</div>
            <div class="mt-0.5 text-sm font-bold text-text">{{ lexicon.emoji_entries.toLocaleString() }}</div>
          </div>
        </div>
        <div class="flex flex-wrap items-center justify-between gap-2 bg-bg-sunken/40 px-3 py-1.5 text-[11px] text-text-muted">
          <span class="truncate">{{ lexicon.path }}</span>
          <span>sha256:{{ lexicon.sha256_prefix }}</span>
        </div>
      </div>
      <div v-else class="px-3 py-5 text-center text-xs text-text-muted">
        待机状态：经典词库已随 OMP v1.0 模型包一体化封装，请在「本地模型」页导入 .omp 模型包后自动加载
      </div>
    </section>

    <!-- 5 项原生工具 -->
    <section v-if="config" class="panel-surface overflow-hidden">
      <header class="flex h-8 items-center border-b border-border bg-bg-sunken/70 px-3">
        <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
          原生快捷工具 · RUST TOOLS
        </h2>
      </header>
      <div class="divide-y divide-border-subtle">
        <div
          v-for="item in TOOL_ITEMS"
          :key="item.key"
          class="flex items-center justify-between gap-4 px-3 py-2.5"
        >
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2 text-xs">
              <span class="font-semibold text-text">{{ item.title }}</span>
              <code class="rounded-[2px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[11px] text-primary">
                {{ item.trigger }}
              </code>
              <span class="hidden text-[11px] text-text-muted md:inline">— {{ item.desc }}</span>
            </div>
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

    <!-- 用户自定义短语 -->
    <section class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/70 px-3 py-1.5">
        <div class="flex items-center gap-2">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            用户自定义短语 · USER PHRASES
          </h2>
          <span class="text-[11px] text-text-muted">[{{ phrases.length }}]</span>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <div class="relative">
            <Search class="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-text-muted" />
            <input
              v-model="searchQuery"
              type="text"
              placeholder="过滤..."
              class="w-36 rounded-[3px] border border-border bg-bg-panel py-1 pl-6 pr-2 text-xs text-text placeholder:text-text-muted focus:border-primary"
            />
          </div>
          <button
            type="button"
            :disabled="!online || phrases.length === 0"
            class="inline-flex items-center gap-1 rounded-[3px] border border-border bg-bg-panel px-2 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
            @click="copyBackupTsv"
          >
            <Check v-if="copiedBackup" class="h-3 w-3 text-signal" />
            <Copy v-else class="h-3 w-3" />
            TSV
          </button>
          <button
            type="button"
            :disabled="!online"
            class="inline-flex items-center gap-1 rounded-[3px] border border-border bg-bg-panel px-2 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
            @click="importModalOpen = true"
          >
            <Upload class="h-3 w-3" />
            导入
          </button>
          <button
            type="button"
            :disabled="!online"
            class="inline-flex items-center gap-1 rounded-[3px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
            @click="openCreateForm"
          >
            <Plus class="h-3 w-3" />
            新增
          </button>
        </div>
      </header>

      <div v-if="showEditor" class="border-b border-border bg-bg-sunken/70 p-3">
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-12">
          <label class="sm:col-span-3">
            <span class="block text-[10px] uppercase tracking-wider text-text-muted">CODE</span>
            <input
              v-model="draft.code"
              type="text"
              placeholder="yx / addr"
              class="mt-1 w-full rounded-[3px] border border-border-strong bg-bg-panel px-2 py-1 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-5">
            <span class="block text-[10px] uppercase tracking-wider text-text-muted">TEXT</span>
            <input
              v-model="draft.text"
              type="text"
              placeholder="name@example.com"
              class="mt-1 w-full rounded-[3px] border border-border-strong bg-bg-panel px-2 py-1 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-2">
            <span class="block text-[10px] uppercase tracking-wider text-text-muted">WEIGHT</span>
            <input
              v-model.number="draft.weight"
              type="number"
              min="0"
              max="9999"
              class="mt-1 w-full rounded-[3px] border border-border-strong bg-bg-panel px-2 py-1 text-xs text-text"
            />
          </label>
          <label class="sm:col-span-2">
            <span class="block text-[10px] uppercase tracking-wider text-text-muted">SCOPE</span>
            <select
              v-model="draft.scheme_filter"
              class="mt-1 w-full rounded-[3px] border border-border-strong bg-bg-panel px-2 py-1 text-xs text-text"
            >
              <option value="all">all</option>
              <option value="full_pinyin">full_pinyin</option>
              <option value="flypy">flypy</option>
              <option value="zrm">zrm</option>
              <option value="mspy">mspy</option>
              <option value="sogou">sogou</option>
              <option value="abc">abc</option>
              <option value="ziguang">ziguang</option>
              <option value="jiajia">jiajia</option>
              <option value="custom">custom</option>
            </select>
          </label>
        </div>
        <div class="mt-2.5 flex items-center justify-end gap-2">
          <button
            type="button"
            class="rounded-[3px] border border-border px-2.5 py-1 text-xs text-text-secondary hover:text-text"
            @click="showEditor = false"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="!draft.code.trim() || !draft.text.trim() || saving"
            class="rounded-[3px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
            @click="submitPhraseForm"
          >
            {{ editingId ? "保存" : "添加" }}
          </button>
        </div>
      </div>

      <div v-if="filteredPhrases.length === 0" class="px-3 py-6 text-center text-xs text-text-muted">
        {{ phrases.length === 0 ? "暂无自定义短语（支持新增或批量导入 Rime / 搜狗 txt）" : "无匹配结果" }}
      </div>
      <div v-else class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/50 text-[11px] text-text-muted">
              <th class="px-3 py-2 font-medium">CODE</th>
              <th class="px-3 py-2 font-medium">TEXT</th>
              <th class="px-3 py-2 text-right font-medium">WEIGHT</th>
              <th class="px-3 py-2 font-medium">SCOPE</th>
              <th class="px-3 py-2 text-center font-medium">ON</th>
              <th class="px-3 py-2 text-right font-medium">ACTION</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr v-for="p in filteredPhrases" :key="p.id" class="hover:bg-bg-sunken/40">
              <td class="px-3 py-2 font-semibold text-primary">{{ p.code }}</td>
              <td class="max-w-[320px] truncate px-3 py-2 text-text">{{ p.text }}</td>
              <td class="px-3 py-2 text-right text-text-secondary">{{ p.weight }}</td>
              <td class="px-3 py-2 text-text-muted">{{ p.scheme_filter || "all" }}</td>
              <td class="px-3 py-2 text-center">
                <ToggleSwitch
                  :model-value="p.enabled"
                  :disabled="!online || saving"
                  :label="`启用 ${p.code}`"
                  @update:model-value="(v) => togglePhraseEnabled(p.id, v)"
                />
              </td>
              <td class="px-3 py-2 text-right">
                <div class="inline-flex items-center gap-1">
                  <button
                    type="button"
                    title="编辑"
                    class="rounded-[2px] p-1 text-text-muted hover:bg-bg-sunken hover:text-primary"
                    @click="openEditForm(p)"
                  >
                    <Pencil class="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    title="删除"
                    class="rounded-[2px] p-1 text-text-muted hover:bg-error-bg hover:text-error"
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

    <Teleport to="body">
      <div
        v-if="importModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="importModalOpen = false"
      >
        <div
          class="flex w-full max-w-[520px] flex-col overflow-hidden rounded-[4px] border border-border-strong bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-3.5 py-2.5">
            <h3 class="text-xs font-semibold text-text">批量导入自定义短语（Rime TSV / 搜狗格式）</h3>
            <button
              type="button"
              class="rounded-[2px] p-1 text-text-muted hover:text-text"
              @click="importModalOpen = false"
            >
              <X class="h-3.5 w-3.5" />
            </button>
          </header>
          <div class="space-y-3 p-3.5">
            <textarea
              v-model="importRawText"
              rows="8"
              placeholder="name@example.com	yx	100&#10;addr,1=上海市浦东新区..."
              class="w-full rounded-[3px] border border-border-strong bg-bg-sunken p-2.5 text-xs text-text placeholder:text-text-muted focus:border-primary"
            />
            <label class="flex items-center gap-2 text-xs text-text-secondary">
              <input v-model="importMerge" type="checkbox" class="accent-primary" />
              合并到现有短语表
            </label>
          </div>
          <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-3.5 py-2">
            <button
              type="button"
              class="rounded-[3px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:text-text"
              @click="importModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="!importRawText.trim() || saving"
              class="rounded-[3px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="submitImport"
            >
              导入
            </button>
          </footer>
        </div>
      </div>
    </Teleport>
  </div>
</template>
