<script setup lang="ts">
/** 词库与短语页：将用户自定义短语与快捷工具置顶，内置词库技术参数收纳进可展开折叠区。 */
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
import DisclosureSection from "../components/ui/DisclosureSection.vue";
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
  { key: "datetime", title: "日期与时间", trigger: "date / time / week", desc: "直接输出当前日期、时间或星期" },
  { key: "calculator", title: "内联计算器", trigger: "=12*(3+4)", desc: "输入等号前缀直接计算算式结果" },
  { key: "emoji", title: "Emoji 联想", trigger: "自动联想", desc: "输入常用词时附带对应 Emoji 候选" },
  { key: "uuid", title: "随机 UUID", trigger: "uuid", desc: "生成标准随机 UUID 字符串" },
  { key: "unicode", title: "Unicode 码点", trigger: "u+4e2d", desc: "按十六进制码点输入指定字符" },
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
  <div class="space-y-4">
    <div class="border-b border-border pb-3">
      <h1 class="text-[18px] font-bold tracking-tight text-text">词库与短语</h1>
      <p class="mt-0.5 text-xs text-text-muted">
        管理个人常用自定义短语与输入快捷工具，经典词库随模型自动加载
      </p>
    </div>

    <!-- 主角 1：用户自定义短语 -->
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
