<script setup lang="ts">
/**
 * 跨平台支持分级台账（Linux Tier 1 / Windows Tier 2 / macOS Tier 3）与维护者认领入口。
 * 采用无套娃卡片的细分隔线行式排版，供首页与 /guide/platform-support 共用。
 * 许可证：GPL-3.0-or-later
 */

import { ArrowUpRight, ArrowRight } from "lucide-vue-next";
import {
  buildMaintainerIssueUrl,
  PLATFORM_TIERS,
  SHARED_CORE_ADVANTAGE,
} from "../../../data/platforms";

withDefaults(
  defineProps<{
    compact?: boolean;
  }>(),
  {
    compact: false,
  },
);

function isExternal(href: string): boolean {
  return href.startsWith("http://") || href.startsWith("https://");
}
</script>

<template>
  <div class="ledger-root">
    <p class="ledger-shared">
      {{ SHARED_CORE_ADVANTAGE }}
    </p>

    <div class="ledger-list">
      <article
        v-for="tier in PLATFORM_TIERS"
        :key="tier.id"
        class="ledger-row"
        :class="`is-${tier.id}`"
      >
        <!-- 列 1：平台名 + 分级标识 + 技术栈 -->
        <div class="ledger-col-name">
          <div class="ledger-name-line">
            <h3 class="ledger-title">{{ tier.name }}</h3>
            <span class="ledger-tier otoha-num" :class="`is-${tier.id}`">
              {{ tier.tierCode }}
            </span>
          </div>
          <p class="ledger-stack otoha-num">{{ tier.frontendStack }}</p>
        </div>

        <!-- 列 2：坦诚边界说明与要点 -->
        <div class="ledger-col-desc">
          <p class="ledger-summary">{{ tier.summary }}</p>
          <p v-if="!compact" class="ledger-guarantee">{{ tier.guarantee }}</p>
          <p v-if="tier.recruitingSkills?.length" class="ledger-skills">
            需要熟悉：{{ tier.recruitingSkills.join(" / ") }}
          </p>
        </div>

        <!-- 列 3：明确可执行入口 -->
        <div class="ledger-col-actions">
          <a
            v-if="tier.recruiting && tier.id !== 'linux'"
            :href="buildMaintainerIssueUrl(tier.id)"
            class="ledger-action is-recruit"
            :class="`is-${tier.id}`"
            target="_blank"
            rel="noopener noreferrer"
          >
            <span>{{ tier.recruitingCta }}</span>
            <ArrowUpRight :size="14" :stroke-width="2" />
          </a>

          <a
            :href="tier.primaryActionHref"
            class="ledger-action"
            :class="tier.id === 'linux' ? 'is-primary' : 'is-secondary'"
            :target="isExternal(tier.primaryActionHref) ? '_blank' : undefined"
            :rel="isExternal(tier.primaryActionHref) ? 'noopener noreferrer' : undefined"
          >
            <span>{{ tier.primaryActionLabel }}</span>
            <ArrowUpRight
              v-if="isExternal(tier.primaryActionHref)"
              :size="14"
              :stroke-width="2"
            />
            <ArrowRight v-else :size="14" :stroke-width="2" />
          </a>
        </div>
      </article>
    </div>
  </div>
</template>

<style scoped>
.ledger-root {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.ledger-shared {
  margin: 0 !important;
  font-size: 14px;
  line-height: 1.7;
  color: var(--vp-c-text-2);
  max-width: 70ch;
}

.ledger-list {
  border-top: 1px solid var(--otoha-border-strong);
  border-bottom: 1px solid var(--otoha-border-strong);
}

.ledger-row {
  display: grid;
  grid-template-columns: minmax(200px, 0.85fr) minmax(0, 1.55fr) auto;
  gap: 24px;
  align-items: start;
  padding: 22px 0;
  border-top: 1px solid var(--vp-c-divider);
}

.ledger-row:first-child {
  border-top: none;
}

@media (max-width: 860px) {
  .ledger-row {
    grid-template-columns: 1fr;
    gap: 12px;
    padding: 20px 0;
  }
}

.ledger-col-name {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.ledger-name-line {
  display: flex;
  align-items: baseline;
  gap: 10px;
  flex-wrap: wrap;
}

.ledger-title {
  margin: 0 !important;
  font-size: 17px !important;
  font-weight: 650;
  letter-spacing: -0.015em;
  color: var(--vp-c-text-1);
}

.ledger-tier {
  font-size: 12px;
  font-weight: 650;
  letter-spacing: 0.01em;
}

.ledger-tier.is-linux {
  color: var(--otoha-accent);
}

.ledger-tier.is-windows {
  color: var(--otoha-warning);
}

.ledger-tier.is-macos {
  color: var(--vp-c-text-3);
}

.ledger-stack {
  margin: 0 !important;
  font-size: 12px;
  line-height: 1.5;
  color: var(--vp-c-text-3);
}

.ledger-col-desc {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ledger-summary {
  margin: 0 !important;
  font-size: 14.5px;
  line-height: 1.65;
  color: var(--vp-c-text-1);
  max-width: 60ch;
}

.ledger-guarantee {
  margin: 0 !important;
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
  max-width: 60ch;
}

.ledger-skills {
  margin: 0 !important;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--vp-c-text-3);
  max-width: 60ch;
}

.ledger-col-actions {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
  min-width: 156px;
}

@media (max-width: 860px) {
  .ledger-col-actions {
    flex-direction: row;
    align-items: center;
    flex-wrap: wrap;
    min-width: 0;
    margin-top: 4px;
  }
}

.ledger-action {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 13.5px;
  font-weight: 600;
  text-decoration: none !important;
  white-space: nowrap;
  transition:
    color 150ms var(--otoha-ease),
    background-color 150ms var(--otoha-ease),
    border-color 150ms var(--otoha-ease),
    transform 150ms var(--otoha-ease);
}

.ledger-action.is-primary {
  padding: 7px 13px;
  border-radius: 6px;
  background-color: var(--otoha-accent);
  color: var(--otoha-on-accent) !important;
}

.ledger-action.is-primary:hover {
  background-color: var(--otoha-accent-hover);
  transform: translateY(-1px);
}

.ledger-action.is-recruit {
  padding: 6px 12px;
  border-radius: 6px;
  border: 1px solid var(--otoha-border-strong);
  background-color: var(--otoha-surface);
  color: var(--vp-c-text-1) !important;
}

.ledger-action.is-recruit.is-windows {
  border-color: var(--otoha-warning-border);
  color: var(--otoha-warning) !important;
}

.ledger-action.is-recruit:hover {
  border-color: var(--otoha-accent);
  color: var(--otoha-accent) !important;
  transform: translateY(-1px);
}

.ledger-action.is-secondary {
  color: var(--vp-c-text-2) !important;
  padding: 2px 0;
}

.ledger-action.is-secondary:hover {
  color: var(--otoha-accent) !important;
  text-decoration: underline !important;
  text-underline-offset: 4px;
}
</style>
