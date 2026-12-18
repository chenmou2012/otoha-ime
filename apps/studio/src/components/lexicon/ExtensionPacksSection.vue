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
import { isSemverNewer } from "../../utils/semver";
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
  if (!props.online || props.saving) return;
  const path = localOlpPath.value.trim();
  if (!path) return;
  emit("import-lexicon", path, true);
  localOlpPath.value = "";
  showOlpImport.value = false;
}

function submitLocalOrp() {
  if (!props.online || props.saving) return;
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
function handleRefreshPacks() {
  emit("refresh-packs");
  if (props.updaterState?.settings.update_check_enabled) {
    emit("check-updates");
  }
}

const isRefreshingPacks = computed(() => props.loadingPacks || props.checkingUpdates);
</script>

<template>
  <div class="space-y-4">
    <div
      v-if="packProgress"
      class="panel-surface space-y-1.5 px-5 py-3 text-xs"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="font-medium text-text">{{ packProgress.message }}</span>
        <span class="mono-num font-semibold text-primary">{{ packProgress.percent.toFixed(1) }}%</span>
      </div>
      <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
        <div
          class="h-full rounded-full bg-primary transition-all duration-150"
          :style="{ width: `${Math.min(100, Math.max(0, packProgress.percent))}%` }"
        />
      </div>
    </div>

    <!-- 老用户升级引导：官方推荐默认词库组合一键安装横幅（不静默后台下载） -->
    <div
      v-if="showLexiconSection && missingRecommendedLexicons.length > 0"
      class="flex flex-wrap items-center justify-between gap-3 rounded-[8px] border border-primary/35 bg-primary-bg/50 px-5 py-3 text-xs"
    >
      <div class="space-y-0.5">
        <div class="flex items-center gap-1.5 font-semibold text-text">
          <Sparkles class="h-3.5 w-3.5 text-primary" />
          推荐安装官方默认词库组合
        </div>
        <p class="text-[11.5px] text-text-secondary">
          {{ missingRecommendedLexicons.map((r) => r.display_name || r.lexicon_id).join(" + ") }}
          （约 {{ formatBytes(missingRecommendedLexicons.reduce((s, r) => s + r.size_bytes, 0)) }}）
        </p>
      </div>
      <button
        type="button"
        :disabled="!online || saving || Boolean(updaterState?.busy_task)"
        class="otoha-btn-primary shrink-0 px-3 py-1.5 text-xs"
        @click="installRecommendedLexiconBundle"
      >
        <Download class="h-3.5 w-3.5" />
        安装推荐组合
      </button>
    </div>

    <!-- 官方扩展词库包（OLP） -->
    <section v-if="showLexiconSection" class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle px-5 py-3">
        <div class="flex flex-wrap items-center gap-2.5">
          <Package class="h-4 w-4 text-text-secondary" />
          <h2 class="text-[13.5px] font-semibold text-text">扩展词库包</h2>
          <span class="mono-num text-xs text-text-muted">
            已启用 {{ enabledLexiconOrder.length }} / {{ lexiconPacks.length }} · 跨模型生效
          </span>
        </div>
        <div class="flex items-center gap-2">
          <button
            type="button"
            :disabled="!online || saving"
            class="otoha-btn-secondary px-3 py-1.5 text-xs"
            @click="showOlpImport = !showOlpImport"
          >
            <FolderInput class="h-3.5 w-3.5" />
            导入 .olp
          </button>
          <button
            type="button"
            :disabled="!online || isRefreshingPacks"
            title="刷新本地与官方目录"
            class="otoha-btn-secondary h-8 w-8 p-0"
            @click="handleRefreshPacks"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="isRefreshingPacks ? 'animate-spin' : ''" />
          </button>
        </div>
      </header>

      <!-- 本地 .olp 手动导入条 -->
      <div
        v-if="showOlpImport"
        class="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-sunken/40 px-5 py-3"
      >
        <input
          v-model="localOlpPath"
          type="text"
          placeholder="输入本地 .olp 文件或已解包目录绝对路径…"
          class="otoha-input min-w-[220px] flex-1 px-3 py-1.5 font-mono text-xs placeholder:text-text-muted"
          @keydown.enter.prevent="submitLocalOlp"
        />
        <button
          type="button"
          :disabled="!online || saving || !localOlpPath.trim()"
          class="otoha-btn-primary px-3 py-1.5 text-xs"
          @click="submitLocalOlp"
        >
          导入并启用
        </button>
        <button
          type="button"
          class="otoha-btn-ghost p-1.5 text-text-muted"
          title="取消"
          @click="showOlpImport = false"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div v-if="mergedLexicons.length === 0" class="px-5 py-10 text-center text-xs text-text-muted">
        暂无扩展词库包，可点击右上角刷新目录或导入本地 .olp。
      </div>

      <div v-else class="divide-y divide-border-subtle">
        <div
          v-for="item in mergedLexicons"
          :key="item.id"
          class="flex flex-wrap items-center justify-between gap-4 px-5 py-3.5 text-xs"
          :title="`ID：${item.id}${item.license ? ` · ${item.license}` : ''}`"
        >
          <div class="min-w-0 flex-1 space-y-1">
            <div class="flex flex-wrap items-center gap-2">
              <span
                v-if="item.installed?.enabled && item.installed.order_index !== null"
                class="mono-num text-[11px] font-semibold text-primary"
                title="叠加顺序（数字越小优先级越高）"
              >
                #{{ item.installed.order_index + 1 }}
              </span>
              <span class="text-[13.5px] font-medium text-text">{{ item.displayName }}</span>
              <span class="text-[11.5px] text-text-muted">
                {{ ROLE_LABELS[item.role] || item.role }}
              </span>
              <span
                v-if="item.hasUpdate && item.remote"
                class="rounded-full bg-signal-bg px-2 py-0.5 text-[10.5px] font-medium text-signal"
              >
                可更新 v{{ item.remote.version }}
              </span>
            </div>

            <div v-if="item.description" class="text-[12px] leading-relaxed text-text-muted">
              {{ item.description }}
            </div>

            <div class="mono-num flex flex-wrap items-center gap-x-2 text-[11px] text-text-muted/85">
              <span v-if="item.installed">v{{ item.installed.version }}</span>
              <span v-else-if="item.remote">v{{ item.remote.version }}</span>
              <span>·</span>
              <span>{{ formatBytes(item.sizeBytes) }}</span>
              <template v-if="item.domainTags.length > 0">
                <span>·</span>
                <span class="font-sans">{{ item.domainTags.join(" / ") }}</span>
              </template>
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
              :disabled="!online || saving || Boolean(updaterState?.busy_task)"
              class="otoha-btn-primary px-3 py-1 text-xs"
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
              class="otoha-btn-ghost p-1.5 text-text-muted hover:bg-error-bg hover:text-error"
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
      <header class="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle px-5 py-3">
        <div class="flex flex-wrap items-center gap-2.5">
          <Sparkles class="h-4 w-4 text-text-secondary" />
          <h2 class="text-[13.5px] font-semibold text-text">可编程规则包</h2>
          <span class="mono-num text-xs text-text-muted">
            已启用 {{ enabledRuleOrder.length }} / {{ rulePacks.length }} · 沙箱运行
          </span>
        </div>
        <div class="flex items-center gap-2">
          <button
            type="button"
            :disabled="!online || saving"
            class="otoha-btn-secondary px-3 py-1.5 text-xs"
            @click="showOrpImport = !showOrpImport"
          >
            <FolderInput class="h-3.5 w-3.5" />
            导入 .orp
          </button>
          <button
            type="button"
            :disabled="!online || isRefreshingPacks"
            title="刷新本地与官方目录"
            class="otoha-btn-secondary h-8 w-8 p-0"
            @click="handleRefreshPacks"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="isRefreshingPacks ? 'animate-spin' : ''" />
          </button>
        </div>
      </header>

      <!-- 本地 .orp 手动导入条 -->
      <div
        v-if="showOrpImport"
        class="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-sunken/40 px-5 py-3"
      >
        <input
          v-model="localOrpPath"
          type="text"
          placeholder="输入本地 .orp 文件或已解包目录绝对路径…"
          class="otoha-input min-w-[220px] flex-1 px-3 py-1.5 font-mono text-xs placeholder:text-text-muted"
          @keydown.enter.prevent="submitLocalOrp"
        />
        <button
          type="button"
          :disabled="!online || saving || !localOrpPath.trim()"
          class="otoha-btn-primary px-3 py-1.5 text-xs"
          @click="submitLocalOrp"
        >
          导入并启用
        </button>
        <button
          type="button"
          class="otoha-btn-ghost p-1.5 text-text-muted"
          title="取消"
          @click="showOrpImport = false"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div v-if="mergedRules.length === 0" class="px-5 py-10 text-center text-xs text-text-muted">
        暂无规则包，可点击右上角刷新目录或导入本地 .orp。
      </div>

      <div v-else class="divide-y divide-border-subtle">
        <div
          v-for="item in mergedRules"
          :key="item.id"
          class="px-5 py-3.5 text-xs"
          :title="`ID：${item.id}${item.license ? ` · ${item.license}` : ''}`"
        >
          <div class="flex flex-wrap items-center justify-between gap-4">
            <div class="min-w-0 flex-1 space-y-1">
              <div class="flex flex-wrap items-center gap-2">
                <span
                  v-if="item.installed?.enabled && item.installed.order_index !== null"
                  class="mono-num text-[11px] font-semibold text-primary"
                  title="规则执行顺序（数字越小越先执行）"
                >
                  #{{ item.installed.order_index + 1 }}
                </span>
                <span class="text-[13.5px] font-medium text-text">{{ item.displayName }}</span>
                <span
                  v-if="item.hasUpdate && item.remote"
                  class="rounded-full bg-signal-bg px-2 py-0.5 text-[10.5px] font-medium text-signal"
                >
                  可更新 v{{ item.remote.version }}
                </span>
              </div>

              <div v-if="item.description" class="text-[12px] leading-relaxed text-text-muted">
                {{ item.description }}
              </div>

              <div class="mono-num flex flex-wrap items-center gap-x-2 text-[11px] text-text-muted/85">
                <span v-if="item.installed">
                  v{{ item.installed.version }} · {{ item.installed.script_count }} 脚本
                </span>
                <span v-else-if="item.remote">v{{ item.remote.version }}</span>
                <span>·</span>
                <span>{{ formatBytes(item.sizeBytes) }}</span>
                <template v-if="item.permissions.length > 0">
                  <span>·</span>
                  <span class="font-sans">
                    权限：{{ item.permissions.map((p) => PERMISSION_LABELS[p] || p).join("、") }}
                  </span>
                </template>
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
                :disabled="!online || saving || Boolean(updaterState?.busy_task)"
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
                    :value="settingsDraft[def.key] ?? def.default ?? 0"
                    type="number"
                    :step="def.type === 'int' ? 1 : 'any'"
                    :min="def.min ?? undefined"
                    :max="def.max ?? undefined"
                    :disabled="!online || saving"
                    class="mono-num w-28 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1 text-right text-xs text-text"
                    @input="(e) => (settingsDraft[def.key] = (e.target as HTMLInputElement).value)"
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
