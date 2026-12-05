<script setup lang="ts">
/** 自定义双拼方案编辑器弹窗：支持从内置方案导入初值、编辑 zh/ch/sh 与全部韵母键位并执行覆盖校验。 */
import { computed, reactive, ref, watch } from "vue";
import { AlertTriangle, Check, X } from "lucide-vue-next";
import type { DoublePinyinDef, SchemeMeta } from "../../types/runtime";

const props = defineProps<{
  open: boolean;
  initialKeymap: DoublePinyinDef | null;
  builtinSchemes: SchemeMeta[];
  saving: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "save", keymap: DoublePinyinDef): void;
}>();

const isWindowsPlatform =
  typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);
const customKeymapFilePath = isWindowsPlatform
  ? "%APPDATA%\\Otoha\\custom_double_pinyin.json"
  : "~/.config/otoha/custom_double_pinyin.json";

const ALL_KEYS = [
  "q", "w", "e", "r", "t", "y", "u", "i", "o", "p",
  "a", "s", "d", "f", "g", "h", "j", "k", "l", ";",
  "z", "x", "c", "v", "b", "n", "m",
];

const LETTER_KEYS = "abcdefghijklmnopqrstuvwxyz".split("");

const STANDARD_FINALS = [
  "a", "o", "e", "i", "u", "v",
  "ai", "ei", "ui", "ao", "ou", "iu", "ie", "ve",
  "an", "en", "in", "un",
  "ang", "eng", "ing", "ong",
  "ia", "iao", "ian", "iang", "iong",
  "ua", "uo", "uai", "uan", "uang",
];

function normalizeFinalToken(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/üe/g, "ve")
    .replace(/ü/g, "v");
}

const form = reactive({
  name: "自定义双拼",
  description: "用户自定义双拼键位映射",
  zero_initial_mode: "flypy_zrm" as DoublePinyinDef["zero_initial_mode"],
  zh_key: "v",
  ch_key: "i",
  sh_key: "u",
});

const finalsText = reactive<Record<string, string>>({});
const validationError = ref<string | null>(null);

function loadFromDef(def: DoublePinyinDef) {
  form.name = def.name || "自定义双拼";
  form.description = def.description || "用户自定义双拼键位映射";
  form.zero_initial_mode = def.zero_initial_mode || "flypy_zrm";
  form.zh_key = (def.zh_key || "v").toLowerCase();
  form.ch_key = (def.ch_key || "i").toLowerCase();
  form.sh_key = (def.sh_key || "u").toLowerCase();
  // 后端 DoublePinyinDef.finals 为「韵母 -> 按键列表」，前端表单按物理键位编辑，加载时需转置为「按键 -> 韵母列表」。
  const byKey: Record<string, string[]> = {};
  for (const k of ALL_KEYS) byKey[k] = [];
  const entries = Object.entries(def.finals ?? {});
  const veKeys = new Set(
    (def.finals?.ve ?? []).map((ch) => String(ch).toLowerCase()),
  );
  for (const [rawFinal, keys] of entries) {
    const fin = normalizeFinalToken(rawFinal);
    if (!fin || !Array.isArray(keys)) continue;
    for (const rawKey of keys) {
      const k = String(rawKey).toLowerCase();
      if (!(k in byKey)) continue;
      // ue 与 ve 共键时仅在编辑框显示 ve，保存时自动镜像回写 ue，避免重复干扰编辑。
      if (fin === "ue" && veKeys.has(k)) continue;
      if (!byKey[k].includes(fin)) {
        byKey[k].push(fin);
      }
    }
  }
  for (const k of ALL_KEYS) {
    finalsText[k] = byKey[k].join(", ");
  }
  validationError.value = null;
}

watch(
  () => [props.open, props.initialKeymap] as const,
  ([isOpen, km]) => {
    if (isOpen && km) {
      loadFromDef(km);
    }
  },
  { immediate: true },
);

function importFromBuiltin(schemeId: string) {
  const sc = props.builtinSchemes.find((s) => s.id === schemeId);
  if (!sc || sc.kind !== "double_pinyin") return;
  let zh = "v";
  let ch = "i";
  let sh = "u";
  // 从 SchemeMeta.keymap（按键 -> 展示韵母）还原为后端 DoublePinyinDef.finals（韵母 -> 按键列表）。
  const finals: Record<string, string[]> = {};
  const addFinal = (fin: string, key: string) => {
    if (!finals[fin]) finals[fin] = [];
    if (!finals[fin].includes(key)) finals[fin].push(key);
  };
  for (const cap of sc.keymap) {
    const k = cap.key.toLowerCase();
    if (cap.initial === "zh") zh = k;
    if (cap.initial === "ch") ch = k;
    if (cap.initial === "sh") sh = k;
    for (const dispFinal of cap.finals) {
      const fin = normalizeFinalToken(dispFinal);
      if (!fin) continue;
      addFinal(fin, k);
      if (fin === "ve") addFinal("ue", k);
    }
  }
  const zeroMode: DoublePinyinDef["zero_initial_mode"] =
    schemeId === "abc" || schemeId === "ziguang"
      ? "fixed_o"
      : schemeId === "mspy" || schemeId === "sogou" || schemeId === "jiajia"
        ? "o_or_self_prefix"
        : "flypy_zrm";

  loadFromDef({
    id: "custom",
    name: `${sc.name}（自定义改版）`,
    description: `基于${sc.name}修改的个人双拼方案`,
    zero_initial_mode: zeroMode,
    zh_key: zh,
    ch_key: ch,
    sh_key: sh,
    finals,
  });
}

const missingFinals = computed(() => {
  const present = new Set<string>();
  for (const k of ALL_KEYS) {
    const tokens = (finalsText[k] ?? "")
      .split(/[,，\s/]+/)
      .map(normalizeFinalToken)
      .filter(Boolean);
    for (const t of tokens) present.add(t);
  }
  return STANDARD_FINALS.filter((f) => !present.has(f));
});

function handleSave() {
  validationError.value = null;
  if (
    form.zh_key === form.ch_key ||
    form.zh_key === form.sh_key ||
    form.ch_key === form.sh_key
  ) {
    validationError.value = "zh、ch、sh 三个翘舌声母必须映射到不同的按键。";
    return;
  }

  // 将表单中的「按键 -> 韵母列表」转置回后端所需的「韵母 -> 按键列表」。
  const finals: Record<string, string[]> = {};
  const addFinal = (fin: string, key: string) => {
    if (!finals[fin]) finals[fin] = [];
    if (!finals[fin].includes(key)) finals[fin].push(key);
  };
  for (const k of ALL_KEYS) {
    const tokens = (finalsText[k] ?? "")
      .split(/[,，\s/]+/)
      .map(normalizeFinalToken)
      .filter(Boolean);
    for (const tok of tokens) {
      if (!/^[a-z]{1,4}$/.test(tok)) {
        validationError.value = `按键 ${k.toUpperCase()} 包含无效韵母「${tok}」，仅支持 1–4 位拼音字母。`;
        return;
      }
      addFinal(tok, k);
    }
  }
  // ve 未单独配置 ue 时自动镜像，保证 jue/que/xue/yue 与 nve/lve 均能正常切分。
  if (finals.ve && !finals.ue) {
    finals.ue = [...finals.ve];
  }
  if (Object.keys(finals).length < 15) {
    validationError.value = "已配置的韵母数量过少，请至少补全常用韵母映射。";
    return;
  }

  emit("save", {
    id: "custom",
    name: form.name.trim() || "自定义双拼",
    description: form.description.trim() || "用户自定义双拼键位映射",
    zero_initial_mode: form.zero_initial_mode,
    zh_key: form.zh_key,
    ch_key: form.ch_key,
    sh_key: form.sh_key,
    finals,
  });
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
      @click.self="emit('close')"
    >
      <div
        class="flex max-h-[88vh] w-full max-w-[780px] flex-col overflow-hidden rounded-[4px] border border-border-strong bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
      >
        <header class="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
          <div class="flex items-baseline gap-2">
            <h2 class="text-xs font-semibold text-text">编辑自定义双拼键位表</h2>
            <span class="hidden text-[11px] text-text-muted sm:inline">
              {{ customKeymapFilePath }}
            </span>
          </div>
          <button
            type="button"
            class="rounded-[3px] p-1 text-text-muted hover:bg-bg-sunken hover:text-text"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <div class="flex-1 space-y-3.5 overflow-y-auto p-4">
          <!-- 快速导入模板 -->
          <div class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-border bg-bg-sunken px-3 py-2">
            <span class="text-[11px] text-text-muted">FROM_TEMPLATE:</span>
            <div class="flex flex-wrap gap-1">
              <button
                v-for="sc in builtinSchemes.filter((s) => s.kind === 'double_pinyin' && s.id !== 'custom')"
                :key="sc.id"
                type="button"
                class="rounded-[2px] border border-border bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary"
                @click="importFromBuiltin(sc.id)"
              >
                {{ sc.name }}
              </button>
            </div>
          </div>

          <!-- 基础元信息与声母键位 -->
          <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label class="space-y-1">
              <span class="text-[11px] uppercase tracking-wider text-text-muted">方案名称</span>
              <input
                v-model="form.name"
                type="text"
                class="w-full rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text focus:border-primary"
              />
            </label>
            <label class="space-y-1">
              <span class="text-[11px] uppercase tracking-wider text-text-muted">零声母规则</span>
              <select
                v-model="form.zero_initial_mode"
                class="w-full rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text focus:border-primary"
              >
                <option value="flypy_zrm">小鹤 / 自然码（单韵母双写，双字母直接打，三字母首字母+韵母键）</option>
                <option value="o_or_self_prefix">微软 / 搜狗 / 拼音加加（O 引导，a/e 开头兼容首字母引导）</option>
                <option value="fixed_o">智能 ABC / 紫光（统一固定 O 引导零声母）</option>
              </select>
            </label>
          </div>

          <div class="grid grid-cols-3 gap-3">
            <label class="space-y-1">
              <span class="text-[11px] text-text-muted">声母 <span class="text-signal">zh</span></span>
              <select
                v-model="form.zh_key"
                class="w-full rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs uppercase text-text"
              >
                <option v-for="ch in LETTER_KEYS" :key="ch" :value="ch">{{ ch.toUpperCase() }}</option>
              </select>
            </label>
            <label class="space-y-1">
              <span class="text-[11px] text-text-muted">声母 <span class="text-signal">ch</span></span>
              <select
                v-model="form.ch_key"
                class="w-full rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs uppercase text-text"
              >
                <option v-for="ch in LETTER_KEYS" :key="ch" :value="ch">{{ ch.toUpperCase() }}</option>
              </select>
            </label>
            <label class="space-y-1">
              <span class="text-[11px] text-text-muted">声母 <span class="text-signal">sh</span></span>
              <select
                v-model="form.sh_key"
                class="w-full rounded-[3px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs uppercase text-text"
              >
                <option v-for="ch in LETTER_KEYS" :key="ch" :value="ch">{{ ch.toUpperCase() }}</option>
              </select>
            </label>
          </div>

          <!-- 27 键韵母映射发丝矩阵 -->
          <div>
            <div class="mb-1.5 flex items-center justify-between text-[11px]">
              <span class="text-text-secondary">
                韵母键位映射（逗号分隔，如 <span class="text-primary">iu, ua, ia</span>）
              </span>
              <span class="text-text-muted">留空即不映射</span>
            </div>
            <div class="grid grid-cols-2 gap-px overflow-hidden rounded-[3px] border border-border bg-border sm:grid-cols-3 md:grid-cols-4">
              <label
                v-for="k in ALL_KEYS"
                :key="k"
                class="flex items-center gap-2 bg-bg-panel px-2 py-1.5 focus-within:bg-bg-sunken"
              >
                <span class="w-4 shrink-0 text-center text-xs font-bold uppercase text-primary">
                  {{ k }}
                </span>
                <input
                  v-model="finalsText[k]"
                  type="text"
                  placeholder="-"
                  class="min-w-0 flex-1 bg-transparent text-xs text-text outline-none placeholder:text-text-muted/40"
                />
              </label>
            </div>
          </div>

          <!-- 缺失韵母提示 -->
          <div
            v-if="missingFinals.length > 0"
            class="flex items-start gap-2 rounded-[3px] border border-warning/40 bg-warning-bg px-3 py-2 text-xs text-warning"
          >
            <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <div>
              尚有 {{ missingFinals.length }} 个常见韵母未映射：{{ missingFinals.join(", ") }}
            </div>
          </div>

          <div
            v-if="validationError"
            class="rounded-[3px] border border-error/45 bg-error-bg px-3 py-2 text-xs text-error"
          >
            {{ validationError }}
          </div>
        </div>

        <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
          <button
            type="button"
            class="rounded-[3px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
            @click="emit('close')"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="saving"
            class="inline-flex items-center gap-1.5 rounded-[3px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-50"
            @click="handleSave"
          >
            <Check class="h-3.5 w-3.5" />
            {{ saving ? "保存中..." : "保存并启用" }}
          </button>
        </footer>
      </div>
    </div>
  </Teleport>
</template>
