<script setup lang="ts">
/**
 * 极简单色技术原理示意（原生 SVG）：
 * 直观区分「零网络本地输入链路」与「独立按需联网控制面」，零嵌套卡片、自适应深浅主题。
 * 许可证：GPL-3.0-or-later
 */
</script>

<template>
  <figure class="schematic-wrap">
    <svg
      viewBox="0 0 540 236"
      class="schematic-svg"
      role="img"
      aria-label="Otoha 物理断网输入链路与独立控制面示意"
    >
      <!-- 6-Crate 零网络域外框（轻虚线） -->
      <rect
        x="1"
        y="1"
        width="538"
        height="142"
        rx="6"
        class="sch-offline-frame"
      />
      <text x="14" y="21" class="sch-zone-label is-accent">
        编译期零网络依赖层 · CI 审计 6 个核心与客户端 Crate
      </text>

      <!-- 节点 1：平台前端 -->
      <rect x="14" y="36" width="136" height="90" rx="5" class="sch-box" />
      <text x="26" y="56" class="sch-box-title">Linux 原生前端</text>
      <text x="26" y="76" class="sch-mono">Fcitx5 (Tier 1)</text>
      <text x="26" y="94" class="sch-sub">环绕文本 · 极光面板</text>
      <text x="26" y="112" class="sch-mono is-muted">Unix Socket</text>

      <!-- 箭头 1 -->
      <line x1="150" y1="81" x2="188" y2="81" class="sch-line" />
      <polyline points="183,76 189,81 183,86" class="sch-line" />
      <text x="169" y="72" text-anchor="middle" class="sch-edge-label">C99</text>

      <!-- 节点 2：otoha-session -->
      <rect x="192" y="36" width="132" height="90" rx="5" class="sch-box" />
      <text x="204" y="56" class="sch-mono sch-box-title">otoha-session</text>
      <text x="204" y="76" class="sch-sub">纯 std 会话状态机</text>
      <text x="204" y="94" class="sch-sub">前文窗口 · Tab 轮换</text>
      <text x="204" y="112" class="sch-sub">零外部 crate 依赖</text>

      <!-- 箭头 2 -->
      <line x1="324" y1="81" x2="362" y2="81" class="sch-line" />
      <polyline points="357,76 363,81 357,86" class="sch-line" />
      <text x="343" y="72" text-anchor="middle" class="sch-edge-label">IPC</text>

      <!-- 节点 3：otoha-rt + otoha-storage -->
      <rect x="366" y="36" width="160" height="90" rx="5" class="sch-box is-accent" />
      <text x="378" y="56" class="sch-mono sch-box-title">otoha-rt / storage</text>
      <text x="378" y="76" class="sch-sub">纯 Rust Native SIMD</text>
      <text x="378" y="94" class="sch-mono is-accent">OMP v2 · SAE · OLP · ORP</text>
      <text x="378" y="112" class="sch-mono is-muted">user_learning.db</text>

      <!-- 独立客户端与联网隔离模块分隔行 -->
      <rect x="1" y="160" width="256" height="74" rx="6" class="sch-box" />
      <text x="14" y="181" class="sch-mono sch-box-title">Studio &amp; otohactl</text>
      <text x="14" y="200" class="sch-sub">零网络面板与薄 CLI · 关窗即退出</text>
      <text x="14" y="218" class="sch-mono is-muted">直连 otoha-runtime Unix Socket</text>

      <line x1="257" y1="197" x2="298" y2="197" class="sch-line is-muted" />
      <polyline points="293,192 299,197 293,202" class="sch-line is-muted" />
      <text x="278" y="188" text-anchor="middle" class="sch-edge-label">IPC</text>

      <rect x="302" y="160" width="237" height="74" rx="6" class="sch-box" />
      <text x="315" y="181" class="sch-mono sch-box-title">otoha-updater (Opt-in)</text>
      <text x="315" y="200" class="sch-sub">唯一隔离联网库 · 内置 6h 轮询</text>
      <text x="315" y="218" class="sch-sub">Ed25519 + OpenPGP 双签验包</text>
    </svg>
  </figure>
</template>

<style scoped>
.schematic-wrap {
  margin: 0;
  width: 100%;
}

.schematic-svg {
  display: block;
  width: 100%;
  height: auto;
  user-select: none;
}

.sch-offline-frame {
  fill: var(--otoha-surface);
  stroke: var(--otoha-accent-border);
  stroke-width: 1.2;
  stroke-dasharray: 4 4;
}

.sch-box {
  fill: var(--otoha-surface-subtle);
  stroke: var(--otoha-border-strong);
  stroke-width: 1;
}

.sch-box.is-accent {
  fill: var(--otoha-accent-soft);
  stroke: var(--otoha-accent-border);
}

.sch-zone-label {
  font-size: 11px;
  font-weight: 600;
  fill: var(--vp-c-text-3);
}

.sch-zone-label.is-accent {
  fill: var(--otoha-accent);
}

.sch-box-title {
  font-size: 12.5px;
  font-weight: 650;
  fill: var(--vp-c-text-1);
}

.sch-sub {
  font-size: 11px;
  fill: var(--vp-c-text-2);
}

.sch-mono {
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  fill: var(--vp-c-text-2);
}

.sch-mono.sch-box-title {
  font-size: 12px;
  fill: var(--vp-c-text-1);
}

.sch-mono.is-muted {
  fill: var(--vp-c-text-3);
}

.sch-mono.is-accent {
  fill: var(--otoha-accent);
  font-weight: 600;
}

.sch-line {
  fill: none;
  stroke: var(--otoha-accent);
  stroke-width: 1.3;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.sch-line.is-muted {
  stroke: var(--vp-c-text-3);
}

.sch-edge-label {
  font-family: var(--vp-font-family-mono);
  font-size: 10px;
  fill: var(--vp-c-text-3);
}
</style>
