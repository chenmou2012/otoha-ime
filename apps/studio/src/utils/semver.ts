/** SemVer 2.0 轻量比较工具（支持可选 `v` 前缀、忽略 `+build` 元数据，并按数字/字典序比较预发布段）。 */

function splitSemverParts(raw: string): { core: number[]; pre: string[] } | null {
  const withoutBuild = raw.trim().replace(/^v/i, "").split("+", 1)[0] ?? "";
  if (!withoutBuild) return null;
  const dashIdx = withoutBuild.indexOf("-");
  const coreStr = dashIdx >= 0 ? withoutBuild.slice(0, dashIdx) : withoutBuild;
  const preStr = dashIdx >= 0 ? withoutBuild.slice(dashIdx + 1) : "";
  const parts = coreStr.split(".");
  if (parts.length === 0 || parts.length > 3) return null;
  const core: number[] = [];
  for (const p of parts) {
    if (!/^\d+$/.test(p)) return null;
    core.push(Number.parseInt(p, 10));
  }
  while (core.length < 3) core.push(0);
  const pre = preStr ? preStr.split(".") : [];
  return { core, pre };
}

/** 比较两个 SemVer 字符串：a > b 返回正数，a < b 返回负数，相等返回 0。 */
export function compareSemver(a: string, b: string): number {
  const va = splitSemverParts(a);
  const vb = splitSemverParts(b);
  if (!va || !vb) {
    return a === b ? 0 : a > b ? 1 : -1;
  }
  for (let i = 0; i < 3; i++) {
    const diff = (va.core[i] ?? 0) - (vb.core[i] ?? 0);
    if (diff !== 0) return diff;
  }
  if (va.pre.length === 0 && vb.pre.length > 0) return 1;
  if (va.pre.length > 0 && vb.pre.length === 0) return -1;
  const len = Math.max(va.pre.length, vb.pre.length);
  for (let i = 0; i < len; i++) {
    const ia = va.pre[i];
    const ib = vb.pre[i];
    if (ia === undefined) return -1;
    if (ib === undefined) return 1;
    const na = /^\d+$/.test(ia) ? Number.parseInt(ia, 10) : null;
    const nb = /^\d+$/.test(ib) ? Number.parseInt(ib, 10) : null;
    if (na !== null && nb !== null) {
      if (na !== nb) return na - nb;
    } else if (na !== null) {
      return -1;
    } else if (nb !== null) {
      return 1;
    } else if (ia !== ib) {
      return ia < ib ? -1 : 1;
    }
  }
  return 0;
}

/** 判断 candidate 版本是否严格高于 current 版本。 */
export function isSemverNewer(candidate: string, current: string): boolean {
  const va = splitSemverParts(candidate);
  const vb = splitSemverParts(current);
  if (!va || !vb) return candidate.trim() !== current.trim();
  return compareSemver(candidate, current) > 0;
}
