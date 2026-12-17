<script setup lang="ts">
/** 官方扩展词库包（OLP）与可编程规则包（ORP）管理面板：支持在线安装、热升级、启停、叠加排序、动态参数配置与本地导入。 */
import { computed, reactive, ref, watch } from "vue";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Download,
  FolderInput,
  Package,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
} from "lucide-vue-next";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type {
  InstalledLexiconPack,
  InstalledRulePack,
  OrpSettingDef,
  RuntimeConfig,
} from "../../types/runtime";
import type {
  LexiconReleaseEntry,
  RuleReleaseEntry,
  UpdateProgressEvent,
  UpdaterStateSnapshot,
} from "../../types/updater";

const props = withDefaults(
  defineProps<{
    mode?: "all" | "lexicon" | "rule";
    config: RuntimeConfig | null;
    lexiconPacks: InstalledLexiconPack[];
    rulePacks: InstalledRulePack[];
    updaterState: UpdaterStateSnapshot | null;
    updateProgress: UpdateProgressEvent | null;
    checkingUpdates: boolean;
    loadingPacks: boolean;
    saving: boolean;
    online: boolean;
  }>(),
  {
    mode: "all",
  },
);

const emit = defineEmits<{
  (e: "refresh-packs"): void;
  (e: "check-updates"): void;
  (e: "import-lexicon", sourcePath: string, autoEnable: boolean): void;
  (e: "download-lexicon", lexiconId: string, autoEnable: boolean): void;
  (e: "download-lexicon-bundle", lexiconIds: string[]): void;
  (e: "remove-lexicon", lexiconId: string): void;
  (e: "toggle-lexicon", lexiconId: string, enabled: boolean): void;
  (e: "move-lexicon", lexiconId: string, direction: "up" | "down"): void;
  (e: "import-rule", sourcePath: string, autoEnable: boolean): void;
  (e: "download-rule", ruleId: string, autoEnable: boolean): void;
  (e: "remove-rule", ruleId: string): void;
  (e: "toggle-rule", ruleId: string, enabled: boolean): void;
  (e: "move-rule", ruleId: string, direction: "up" | "down"): void;
  (e: "save-rule-settings", ruleId: string, values: Record<string, unknown>): void;
}>();

const showOlpImport = ref(false);
const showOrpImport = ref(false);
const localOlpPath = ref("");
const localOrpPath = ref("");
const expandedSettingsPackId = ref<string | null>(null);
const settingsDraft = reactive<Record<string, unknown>>({});

const showLexiconSection = computed(() => props.mode === "all" || props.mode === "lexicon");
const showRuleSection = computed(() => props.mode === "all" || props.mode === "rule");

const ROLE_LABELS: Record<string, string> = {
  base: "基础词库",
  domain: "领域词库",
  patch: "纠错补丁",
  mapping: "映射扩展",
};

const PERMISSION_LABELS: Record<string, string> = {
  read_app_context: "读取焦点应用",
  read_surrounding_text: "读取光标周边文本",
  read_clock: "读取本地时钟",
  rewrite_commit: "改写上屏文本",
};

function parseSemver(ver: string): [number, number, number, string] | null {
  const clean = ver.trim().replace(/^v/i, "");
  const [core, pre = ""] = clean.split("-", 2);
  const parts = core.split(".");
  if (parts.length !== 3) return null;
  const nums = parts.map((p) => Number.parseInt(p, 10));
  if (nums.some((n) => !Number.isFinite(n) || n < 0)) return null;
  return [nums[0], nums[1], nums[2], pre];
}

function isSemverNewer(candidate: string, current: string): boolean {
  const a = parseSemver(candidate);
  const b = parseSemver(current);
  if (!a || !b) return candidate !== current;
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  if (a[3] === b[3]) return false;
  if (a[3] === "") return true;
  if (b[3] === "") return false;
  return a[3] > b[3];
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

const packProgress = computed(() => {
  const prog = props.updateProgress;
  if (!prog || prog.stage === "done") return null;
  if (props.mode === "lexicon") return prog.kind === "lexicon" ? prog : null;
  if (props.mode === "rule") return prog.kind === "rule" ? prog : null;
  return prog.kind === "lexicon" || prog.kind === "rule" ? prog : null;
});

const enabledLexiconOrder = computed(() => props.config?.enabled_lexicon_packs ?? []);
const enabledRuleOrder = computed(() => props.config?.enabled_rule_packs ?? []);

/** 官方推荐默认词库组合（按优先级顺序：文史扩展在前、百万分页大底包在后）。 */
const RECOMMENDED_DEFAULT_LEXICONS = ["otoha-culture-zh", "otoha-base-zh-max"];

const missingRecommendedLexicons = computed<LexiconReleaseEntry[]>(() => {
  const installedIds = new Set(props.lexiconPacks.filter((p) => p.valid).map((p) => p.lexicon_id));
  const remoteById = new Map(
    (props.updaterState?.catalog?.lexicons?.releases ?? [])
      .filter((r) => !r.deprecated)
      .map((r) => [r.lexicon_id, r] as const),
  );
  const missing: LexiconReleaseEntry[] = [];
  for (const id of RECOMMENDED_DEFAULT_LEXICONS) {
    const rel = remoteById.get(id);
    if (rel && !installedIds.has(id)) {
      missing.push(rel);
    }
  }
  return missing;
});

function installRecommendedLexiconBundle() {
  if (missingRecommendedLexicons.value.length === 0) return;
  emit(
    "download-lexicon-bundle",
    missingRecommendedLexicons.value.map((r) => r.lexicon_id),
  );
}

interface MergedLexiconItem {
  id: string;
  installed: InstalledLexiconPack | null;
  remote: LexiconReleaseEntry | null;
  hasUpdate: boolean;
  displayName: string;
  description: string;
  role: string;
  domainTags: string[];
  license: string;
  sizeBytes: number;
}

const mergedLexicons = computed<MergedLexiconItem[]>(() => {
  const map = new Map<string, MergedLexiconItem>();
  for (const inst of props.lexiconPacks) {
    map.set(inst.lexicon_id, {
      id: inst.lexicon_id,
      installed: inst,
      remote: null,
      hasUpdate: false,
      displayName: inst.display_name || inst.lexicon_id,
      description: inst.description,
      role: inst.role,
      domainTags: inst.domain_tags,
      license: inst.license,
      sizeBytes: inst.size_bytes,
    });
  }
  for (const rel of props.updaterState?.catalog?.lexicons?.releases ?? []) {
    const existing = map.get(rel.lexicon_id);
    if (existing) {
      existing.remote = rel;
      existing.hasUpdate =
        !rel.deprecated &&
        Boolean(existing.installed?.valid) &&
        isSemverNewer(rel.version, existing.installed!.version);
      if (!existing.description && rel.summary) existing.description = rel.summary;
    } else if (!rel.deprecated) {
      map.set(rel.lexicon_id, {
        id: rel.lexicon_id,
        installed: null,
        remote: rel,
        hasUpdate: false,
        displayName: rel.display_name || rel.lexicon_id,
        description: rel.summary,
        role: rel.role,
        domainTags: rel.domain_tags,
        license: rel.license,
        sizeBytes: rel.size_bytes,
      });
    }
  }
  return Array.from(map.values()).sort((a, b) => {
    const aEn = a.installed?.enabled ? 0 : a.installed ? 1 : 2;
    const bEn = b.installed?.enabled ? 0 : b.installed ? 1 : 2;
    if (aEn !== bEn) return aEn - bEn;
    if (aEn === 0) {
      const aOrd = a.installed?.order_index ?? 9999;
      const bOrd = b.installed?.order_index ?? 9999;
      if (aOrd !== bOrd) return aOrd - bOrd;
    }
    return a.id.localeCompare(b.id);
  });
});

interface MergedRuleItem {
  id: string;
  installed: InstalledRulePack | null;
  remote: RuleReleaseEntry | null;
  hasUpdate: boolean;
  displayName: string;
  description: string;
  permissions: string[];
  license: string;
  sizeBytes: number;
  trippedScripts: { script_id: string; trip_reason?: string | null }[];
}

const mergedRules = computed<MergedRuleItem[]>(() => {
  const map = new Map<string, MergedRuleItem>();
  for (const inst of props.rulePacks) {
    map.set(inst.rule_id, {
      id: inst.rule_id,
      installed: inst,
      remote: null,
      hasUpdate: false,
      displayName: inst.display_name || inst.rule_id,
      description: inst.description,
      permissions: inst.permissions,
      license: inst.license,
      sizeBytes: inst.size_bytes,
      trippedScripts: inst.health.filter((h) => h.tripped),
    });
  }
  for (const rel of props.updaterState?.catalog?.rules?.releases ?? []) {
    const existing = map.get(rel.rule_id);
    if (existing) {
      existing.remote = rel;
      existing.hasUpdate =
        !rel.deprecated &&
        Boolean(existing.installed?.valid) &&
        isSemverNewer(rel.version, existing.installed!.version);
      if (!existing.description && rel.summary) existing.description = rel.summary;
    } else if (!rel.deprecated) {
      map.set(rel.rule_id, {
        id: rel.rule_id,
        installed: null,
        remote: rel,
        hasUpdate: false,
        displayName: rel.display_name || rel.rule_id,
        description: rel.summary,
        permissions: rel.permissions,
        license: rel.license,
        sizeBytes: rel.size_bytes,
        trippedScripts: [],
      });
    }
  }
  return Array.from(map.values()).sort((a, b) => {
    const aEn = a.installed?.enabled ? 0 : a.installed ? 1 : 2;
    const bEn = b.installed?.enabled ? 0 : b.installed ? 1 : 2;
    if (aEn !== bEn) return aEn - bEn;
    if (aEn === 0) {
      const aOrd = a.installed?.order_index ?? 9999;
      const bOrd = b.installed?.order_index ?? 9999;
      if (aOrd !== bOrd) return aOrd - bOrd;
    }
    return a.id.localeCompare(b.id);
  });
});

function loadSettingsDraft(pack: InstalledRulePack) {
  for (const k of Object.keys(settingsDraft)) {
    delete settingsDraft[k];
  }
  for (const def of pack.settings) {
    const val = pack.effective_settings?.[def.key];
    settingsDraft[def.key] = val !== undefined ? val : def.default;
  }
}

function toggleSettingsEditor(pack: InstalledRulePack) {
  if (expandedSettingsPackId.value === pack.rule_id) {
    expandedSettingsPackId.value = null;
    return;
  }
  expandedSettingsPackId.value = pack.rule_id;
  loadSettingsDraft(pack);
}

watch(
  () => props.rulePacks,
  (packs) => {
    if (!expandedSettingsPackId.value) return;
    const active = packs.find((p) => p.rule_id === expandedSettingsPackId.value);
    if (!active) {
      expandedSettingsPackId.value = null;
    }
  },
);

function resetRuleSettingsToDefault(pack: InstalledRulePack) {
  for (const def of pack.settings) {
    settingsDraft[def.key] = def.default;
  }
}

function coerceSettingValue(def: OrpSettingDef, raw: unknown): unknown {
  if (def.type === "bool") return Boolean(raw);
  if (def.type === "int") {
    let n = Math.round(Number(raw));
    if (!Number.isFinite(n)) n = Number(def.default) || 0;
    if (typeof def.min === "number") n = Math.max(def.min, n);
    if (typeof def.max === "number") n = Math.min(def.max, n);
    return n;
  }
  if (def.type === "float") {
    let n = Number(raw);
    if (!Number.isFinite(n)) n = Number(def.default) || 0;
    if (typeof def.min === "number") n = Math.max(def.min, n);
    if (typeof def.max === "number") n = Math.min(def.max, n);
    return n;
  }
  return String(raw ?? "");
}

function submitRuleSettings(pack: InstalledRulePack) {
  const payload: Record<string, unknown> = {};
  for (const def of pack.settings) {
    payload[def.key] = coerceSettingValue(def, settingsDraft[def.key]);
  }
  emit("save-rule-settings", pack.rule_id, payload);
}

function submitLocalOlp() {
  const path = localOlpPath.value.trim();
  if (!path) return;
  emit("import-lexicon", path, true);
  localOlpPath.value = "";
  showOlpImport.value = false;
}

function submitLocalOrp() {
  const path = localOrpPath.value.trim();
  if (!path) return;
  emit("import-rule", path, true);
  localOrpPath.value = "";
  showOrpImport.value = false;
}

function isFirstEnabled(id: string, list: string[]): boolean {
  return list.indexOf(id) <= 0;
}

function isLastEnabled(id: string, list: string[]): boolean {
  const idx = list.indexOf(id);
  return idx < 0 || idx >= list.length - 1;
}
</script>

<template>
  <div class="space-y-4">
    <!-- 顶部同步与下载进度条 -->
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-border bg-bg-panel px-4 py-2.5 text-xs">
      <div class="flex flex-wrap items-center gap-2 text-text-secondary">
        <span class="rounded-[4px] border border-primary/35 bg-primary-bg px-1.5 py-0.5 text-[11px] font-semibold text-primary">
          跨模型通用
        </span>
        <span v-if="mode === 'lexicon'">
          扩展词库包（<code class="font-mono text-text">.olp</code>）跨 OMP 模型自动叠加生效，卸载后自动回退模型内置基础词库；启用顺序决定优先级（靠前优先）。
        </span>
        <span v-else-if="mode === 'rule'">
          可编程规则包（<code class="font-mono text-text">.orp</code>）在沙箱内运行且跨 OMP 模型通用，脚本超预算自动安全熔断；启用顺序决定执行优先级。
        </span>
        <span v-else>
          官方扩展词库（<code class="font-mono text-text">.olp</code>）与可编程规则（<code class="font-mono text-text">.orp</code>）跨模型通用且经离线签名校验；启用顺序决定叠加优先级（靠前优先）。
        </span>
      </div>
      <div class="flex shrink-0 items-center gap-2">
        <button
          type="button"
          :disabled="!online || loadingPacks"
          class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-sunken px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('refresh-packs')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loadingPacks ? 'animate-spin' : ''" />
          刷新本地
        </button>
        <button
          v-if="updaterState?.settings.update_check_enabled"
          type="button"
          :disabled="checkingUpdates || saving"
          class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="emit('check-updates')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="checkingUpdates ? 'animate-spin' : ''" />
          同步官方目录
        </button>
      </div>
    </div>

    <div
      v-if="packProgress"
      class="space-y-1.5 rounded-[8px] border border-primary/40 bg-primary-bg/40 px-4 py-2.5 text-xs"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="font-medium text-text">{{ packProgress.message }}</span>
        <span class="mono-num text-primary">{{ packProgress.percent.toFixed(1) }}%</span>
      </div>
      <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
        <div
          class="h-full bg-primary transition-all duration-150"
          :style="{ width: `${Math.min(100, Math.max(0, packProgress.percent))}%` }"
        />
      </div>
    </div>

    <!-- 老用户升级引导：官方推荐默认词库组合一键安装横幅（不静默后台下载） -->
    <div
      v-if="showLexiconSection && missingRecommendedLexicons.length > 0"
      class="flex flex-wrap items-center justify-between gap-3 rounded-[8px] border border-primary/40 bg-primary-bg/70 px-4 py-3 text-xs"
    >
      <div class="space-y-0.5">
        <div class="flex items-center gap-1.5 font-semibold text-text">
          <Sparkles class="h-3.5 w-3.5 text-primary" />
          推荐安装官方默认词库组合
        </div>
        <p class="text-[11px] text-text-secondary">
          包含
          <span class="font-medium text-text">
            {{ missingRecommendedLexicons.map((r) => r.display_name || r.lexicon_id).join(" + ") }}
          </span>
          （约 {{ formatBytes(missingRecommendedLexicons.reduce((s, r) => s + r.size_bytes, 0)) }}），跨所有 OMP 模型共享，不会自动静默下载。
        </p>
      </div>
      <button
        type="button"
        :disabled="!online || saving"
        class="inline-flex shrink-0 items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
        @click="installRecommendedLexiconBundle"
      >
        <Download class="h-3.5 w-3.5" />
        一键安装推荐组合
      </button>
    </div>

    <!-- 官方扩展词库包（OLP） -->
    <section v-if="showLexiconSection" class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <div class="flex flex-wrap items-center gap-2">
          <Package class="h-4 w-4 text-primary" />
          <h2 class="text-[13px] font-semibold text-text">扩展词库包（OLP）</h2>
          <span class="rounded-[4px] border border-primary/35 bg-primary-bg px-1.5 py-0.5 text-[10px] font-semibold text-primary">
            跨模型通用
          </span>
          <span class="mono-num text-xs text-text-muted">
            已安装 {{ lexiconPacks.length }} · 已启用 {{ enabledLexiconOrder.length }}
          </span>
        </div>
        <button
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-primary/45 bg-primary-bg px-3 py-1 text-xs font-semibold text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
          @click="showOlpImport = !showOlpImport"
        >
          <FolderInput class="h-3.5 w-3.5" />
          导入本地 .olp
        </button>
      </header>

      <!-- 本地 .olp 手动导入条 -->
      <div
        v-if="showOlpImport"
        class="flex flex-wrap items-center gap-2 border-b border-border bg-bg-sunken/60 px-4 py-3"
      >
        <input
          v-model="localOlpPath"
          type="text"
          placeholder="输入本地 .olp 文件或已解包目录绝对路径…"
          class="min-w-[220px] flex-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="submitLocalOlp"
        />
        <button
          type="button"
          :disabled="!online || saving || !localOlpPath.trim()"
          class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="submitLocalOlp"
        >
          <FolderInput class="h-3.5 w-3.5" />
          校验并导入启用
        </button>
        <button
          type="button"
          class="rounded-[6px] border border-border p-1.5 text-text-muted hover:text-text"
          title="取消"
          @click="showOlpImport = false"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div v-if="mergedLexicons.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
        当前尚未安装扩展词库包，官方目录也暂未收录可用词库包；可点击右上角「同步官方目录」或「导入本地 .olp」。
      </div>

      <div v-else class="divide-y divide-border-subtle">
        <div
          v-for="item in mergedLexicons"
          :key="item.id"
          class="flex flex-wrap items-center justify-between gap-3 px-4 py-3 text-xs"
        >
          <div class="min-w-0 flex-1 space-y-1">
            <div class="flex flex-wrap items-center gap-1.5">
              <span
                v-if="item.installed?.enabled && item.installed.order_index !== null"
                class="mono-num rounded-[4px] bg-primary/15 px-1.5 py-0.5 text-[10px] font-semibold text-primary"
                title="词库叠加顺序（数字越小优先级越高）"
              >
                #{{ item.installed.order_index + 1 }}
              </span>
              <span class="text-[13px] font-semibold text-text">{{ item.displayName }}</span>
              <code class="rounded-[4px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-muted">
                {{ item.id }}
              </code>
              <span class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-secondary">
                {{ ROLE_LABELS[item.role] || item.role }}
              </span>
              <span
                v-for="tag in item.domainTags"
                :key="tag"
                class="rounded-[4px] bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-muted"
              >
                {{ tag }}
              </span>
              <span
                v-if="item.hasUpdate && item.remote"
                class="rounded-[4px] bg-signal-bg px-1.5 py-0.5 text-[10px] font-semibold text-signal"
              >
                可更新至 v{{ item.remote.version }}
              </span>
            </div>

            <div v-if="item.description" class="text-xs text-text-secondary">
              {{ item.description }}
            </div>

            <div class="mono-num flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-text-muted">
              <span v-if="item.installed">已装 v{{ item.installed.version }}</span>
              <span v-else-if="item.remote">官方版 v{{ item.remote.version }}</span>
              <span>{{ formatBytes(item.sizeBytes) }}</span>
              <span v-if="item.license">{{ item.license }}</span>
            </div>

            <div
              v-if="item.installed && !item.installed.valid"
              class="flex items-center gap-1.5 text-[11px] text-error"
            >
              <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
              <span>包校验异常：{{ item.installed.error || "文件损坏或不兼容" }}</span>
            </div>
          </div>

          <div class="flex shrink-0 flex-wrap items-center gap-2">
            <!-- 启用项上下排序 -->
            <div v-if="item.installed?.enabled" class="inline-flex items-center rounded-[6px] border border-border bg-bg-sunken">
              <button
                type="button"
                title="提高优先级"
                :disabled="!online || saving || isFirstEnabled(item.id, enabledLexiconOrder)"
                class="p-1 text-text-muted hover:text-text disabled:opacity-35"
                @click="emit('move-lexicon', item.id, 'up')"
              >
                <ArrowUp class="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                title="降低优先级"
                :disabled="!online || saving || isLastEnabled(item.id, enabledLexiconOrder)"
                class="border-l border-border p-1 text-text-muted hover:text-text disabled:opacity-35"
                @click="emit('move-lexicon', item.id, 'down')"
              >
                <ArrowDown class="h-3.5 w-3.5" />
              </button>
            </div>

            <!-- 安装或升级按钮 -->
            <button
              v-if="item.remote && (!item.installed || item.hasUpdate)"
              type="button"
              :disabled="!online || saving"
              class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="emit('download-lexicon', item.id, !item.installed || item.installed.enabled)"
            >
              <Download class="h-3.5 w-3.5" />
              {{ item.installed ? "更新" : "安装" }}
            </button>

            <!-- 启停开关 -->
            <ToggleSwitch
              v-if="item.installed && item.installed.valid"
              :model-value="item.installed.enabled"
              :disabled="!online || saving"
              :label="`启用词库包 ${item.displayName}`"
              @update:model-value="(v) => emit('toggle-lexicon', item.id, v)"
            />

            <!-- 卸载按钮 -->
            <button
              v-if="item.installed"
              type="button"
              title="卸载词库包"
              :disabled="!online || saving"
              class="rounded-[6px] border border-border bg-bg-panel p-1.5 text-text-muted hover:border-error/50 hover:bg-error-bg hover:text-error disabled:opacity-45"
              @click="emit('remove-lexicon', item.id)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>

    </section>

    <!-- 官方可编程规则包（ORP） -->
    <section v-if="showRuleSection" class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <div class="flex flex-wrap items-center gap-2">
          <Sparkles class="h-4 w-4 text-primary" />
          <h2 class="text-[13px] font-semibold text-text">可编程规则包（ORP）</h2>
          <span class="rounded-[4px] border border-primary/35 bg-primary-bg px-1.5 py-0.5 text-[10px] font-semibold text-primary">
            跨模型通用
          </span>
          <span class="mono-num text-xs text-text-muted">
            已安装 {{ rulePacks.length }} · 已启用 {{ enabledRuleOrder.length }}
          </span>
        </div>
        <button
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-primary/45 bg-primary-bg px-3 py-1 text-xs font-semibold text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
          @click="showOrpImport = !showOrpImport"
        >
          <FolderInput class="h-3.5 w-3.5" />
          导入本地 .orp
        </button>
      </header>

      <!-- 本地 .orp 手动导入条 -->
      <div
        v-if="showOrpImport"
        class="flex flex-wrap items-center gap-2 border-b border-border bg-bg-sunken/60 px-4 py-3"
      >
        <input
          v-model="localOrpPath"
          type="text"
          placeholder="输入本地 .orp 文件或已解包目录绝对路径…"
          class="min-w-[220px] flex-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="submitLocalOrp"
        />
        <button
          type="button"
          :disabled="!online || saving || !localOrpPath.trim()"
          class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="submitLocalOrp"
        >
          <FolderInput class="h-3.5 w-3.5" />
          校验并导入启用
        </button>
        <button
          type="button"
          class="rounded-[6px] border border-border p-1.5 text-text-muted hover:text-text"
          title="取消"
          @click="showOrpImport = false"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div v-if="mergedRules.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
        当前尚未安装规则包，官方目录也暂未收录可用规则包；可点击右上角「同步官方目录」或「导入本地 .orp」。
      </div>

      <div v-else class="divide-y divide-border-subtle">
        <div v-for="item in mergedRules" :key="item.id" class="px-4 py-3 text-xs">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="min-w-0 flex-1 space-y-1">
              <div class="flex flex-wrap items-center gap-1.5">
                <span
                  v-if="item.installed?.enabled && item.installed.order_index !== null"
                  class="mono-num rounded-[4px] bg-primary/15 px-1.5 py-0.5 text-[10px] font-semibold text-primary"
                  title="规则执行顺序（数字越小越先执行）"
                >
                  #{{ item.installed.order_index + 1 }}
                </span>
                <span class="text-[13px] font-semibold text-text">{{ item.displayName }}</span>
                <code class="rounded-[4px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-muted">
                  {{ item.id }}
                </code>
                <span
                  v-for="perm in item.permissions"
                  :key="perm"
                  class="rounded-[4px] border border-warning/35 bg-warning/10 px-1.5 py-0.5 text-[10px] text-warning"
                >
                  {{ PERMISSION_LABELS[perm] || perm }}
                </span>
                <span
                  v-if="item.hasUpdate && item.remote"
                  class="rounded-[4px] bg-signal-bg px-1.5 py-0.5 text-[10px] font-semibold text-signal"
                >
                  可更新至 v{{ item.remote.version }}
                </span>
              </div>

              <div v-if="item.description" class="text-xs text-text-secondary">
                {{ item.description }}
              </div>

              <div class="mono-num flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-text-muted">
                <span v-if="item.installed">
                  已装 v{{ item.installed.version }} · {{ item.installed.script_count }} 个脚本
                </span>
                <span v-else-if="item.remote">官方版 v{{ item.remote.version }}</span>
                <span>{{ formatBytes(item.sizeBytes) }}</span>
                <span v-if="item.license">{{ item.license }}</span>
              </div>

              <div
                v-if="item.installed && !item.installed.valid"
                class="flex items-center gap-1.5 text-[11px] text-error"
              >
                <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
                <span>规则包校验异常：{{ item.installed.error || "文件损坏或不兼容" }}</span>
              </div>

              <div
                v-if="item.trippedScripts.length > 0"
                class="mt-1 flex items-start gap-1.5 rounded-[6px] border border-warning/40 bg-warning/10 px-2.5 py-1.5 text-[11px] text-warning"
              >
                <ShieldAlert class="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <div>
                  以下脚本因超预算或运行异常已触发安全熔断（已自动旁路，不影响打字）：
                  <span
                    v-for="(s, idx) in item.trippedScripts"
                    :key="s.script_id"
                    class="font-mono"
                  >
                    {{ idx > 0 ? "、" : "" }}{{ s.script_id }}{{ s.trip_reason ? `（${s.trip_reason}）` : "" }}
                  </span>
                </div>
              </div>
            </div>

            <div class="flex shrink-0 flex-wrap items-center gap-2">
              <div v-if="item.installed?.enabled" class="inline-flex items-center rounded-[6px] border border-border bg-bg-sunken">
                <button
                  type="button"
                  title="提高执行优先级"
                  :disabled="!online || saving || isFirstEnabled(item.id, enabledRuleOrder)"
                  class="p-1 text-text-muted hover:text-text disabled:opacity-35"
                  @click="emit('move-rule', item.id, 'up')"
                >
                  <ArrowUp class="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  title="降低执行优先级"
                  :disabled="!online || saving || isLastEnabled(item.id, enabledRuleOrder)"
                  class="border-l border-border p-1 text-text-muted hover:text-text disabled:opacity-35"
                  @click="emit('move-rule', item.id, 'down')"
                >
                  <ArrowDown class="h-3.5 w-3.5" />
                </button>
              </div>

              <button
                v-if="item.installed && item.installed.valid && item.installed.settings.length > 0"
                type="button"
                class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary"
                @click="toggleSettingsEditor(item.installed)"
              >
                <SlidersHorizontal class="h-3.5 w-3.5" />
                参数
              </button>

              <button
                v-if="item.remote && (!item.installed || item.hasUpdate)"
                type="button"
                :disabled="!online || saving"
                class="inline-flex items-center gap-1 rounded-[6px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
                @click="emit('download-rule', item.id, !item.installed || item.installed.enabled)"
              >
                <Download class="h-3.5 w-3.5" />
                {{ item.installed ? "更新" : "安装" }}
              </button>

              <ToggleSwitch
                v-if="item.installed && item.installed.valid"
                :model-value="item.installed.enabled"
                :disabled="!online || saving"
                :label="`启用规则包 ${item.displayName}`"
                @update:model-value="(v) => emit('toggle-rule', item.id, v)"
              />

              <button
                v-if="item.installed"
                type="button"
                title="卸载规则包"
                :disabled="!online || saving"
                class="rounded-[6px] border border-border bg-bg-panel p-1.5 text-text-muted hover:border-error/50 hover:bg-error-bg hover:text-error disabled:opacity-45"
                @click="emit('remove-rule', item.id)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          <!-- 规则包动态参数配置面板 -->
          <div
            v-if="
              item.installed &&
              expandedSettingsPackId === item.id &&
              item.installed.settings.length > 0
            "
            class="mt-3 space-y-3 rounded-[6px] border border-border bg-bg-sunken/70 p-3.5"
          >
            <div class="flex items-center justify-between border-b border-border-subtle pb-2">
              <span class="text-xs font-semibold text-text">规则包参数配置</span>
              <button
                type="button"
                class="inline-flex items-center gap-1 text-[11px] text-text-muted hover:text-primary"
                @click="resetRuleSettingsToDefault(item.installed)"
              >
                <RotateCcw class="h-3 w-3" />
                恢复默认
              </button>
            </div>

            <div class="space-y-2.5">
              <div
                v-for="def in item.installed.settings"
                :key="def.key"
                class="flex flex-wrap items-center justify-between gap-3"
              >
                <div class="min-w-0 flex-1">
                  <div class="text-xs font-medium text-text">{{ def.label || def.key }}</div>
                  <div v-if="def.description" class="text-[11px] text-text-muted">
                    {{ def.description }}
                  </div>
                </div>

                <div class="shrink-0">
                  <ToggleSwitch
                    v-if="def.type === 'bool'"
                    :model-value="Boolean(settingsDraft[def.key])"
                    :disabled="!online || saving"
                    :label="def.label || def.key"
                    @update:model-value="(v) => (settingsDraft[def.key] = v)"
                  />

                  <select
                    v-else-if="def.type === 'enum'"
                    :value="String(settingsDraft[def.key] ?? def.default ?? '')"
                    :disabled="!online || saving"
                    class="rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text"
                    @change="(e) => (settingsDraft[def.key] = (e.target as HTMLSelectElement).value)"
                  >
                    <option v-for="opt in def.options" :key="opt" :value="opt">{{ opt }}</option>
                  </select>

                  <input
                    v-else-if="def.type === 'int' || def.type === 'float'"
                    :value="Number(settingsDraft[def.key] ?? def.default ?? 0)"
                    type="number"
                    :step="def.type === 'int' ? 1 : 'any'"
                    :min="def.min ?? undefined"
                    :max="def.max ?? undefined"
                    :disabled="!online || saving"
                    class="mono-num w-28 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1 text-right text-xs text-text"
                    @input="(e) => (settingsDraft[def.key] = Number((e.target as HTMLInputElement).value))"
                  />

                  <input
                    v-else
                    :value="String(settingsDraft[def.key] ?? def.default ?? '')"
                    type="text"
                    :disabled="!online || saving"
                    class="w-48 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text"
                    @input="(e) => (settingsDraft[def.key] = (e.target as HTMLInputElement).value)"
                  />
                </div>
              </div>
            </div>

            <div class="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                class="rounded-[6px] border border-border px-3 py-1 text-xs text-text-secondary hover:text-text"
                @click="expandedSettingsPackId = null"
              >
                收起
              </button>
              <button
                type="button"
                :disabled="!online || saving"
                class="rounded-[6px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
                @click="submitRuleSettings(item.installed)"
              >
                保存并热生效
              </button>
            </div>
          </div>
        </div>
      </div>

    </section>
  </div>
</template>
