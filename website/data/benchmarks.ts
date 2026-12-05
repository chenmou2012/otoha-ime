/**
 * OtohaBench v1.5 评测基准与 V2 模型档位强类型定义。
 * 数据来源：同目录下 benchmarks.json（Otoha-V2-Pro 评测完成后仅需更新该 JSON 即可全站刷新）。
 * 许可证：GPL-3.0-or-later
 */

import rawBenchmarks from "./benchmarks.json";

export type BenchmarkFamily =
  | "otoha_v2_1t"
  | "otoha_v2_4t"
  | "otoha_v1"
  | "suzu"
  | "msime"
  | "zhiyi"
  | "tongbian"
  | "rime"
  | "llm";

export interface BenchmarkSystemEntry {
  id: string;
  label: string;
  shortLabel: string;
  family: BenchmarkFamily;
  familyLabel: string;
  contextCapable: boolean;
  localOnly: boolean;
  featured: boolean;
  packageMib: number;
  peakRssMib: number;
  latP50Ms: number;
  latP95Ms: number;
  latColdP50Ms?: number;
  compositeP1: number;
  composite0CtxP1: number;
  singleCoreP1: number;
  realCtxP1: number;
  ctxDisambigP1: number;
  pairFlipAcc: number;
  ctxRobustnessP1: number;
  note: string;
}

export interface V2ModelTierSpec {
  id: "flash" | "pro";
  badge: string;
  name: string;
  params: string;
  quant_note: string;
  latency_display: string;
  latency_detail: string;
  accuracy_display: string;
  accuracy_detail: string;
  memory_display: string;
  recommended: boolean;
  summary: string;
  highlights: string[];
}

export interface BenchmarksDataset {
  suite: string;
  suite_size: number;
  hardware: string;
  protocol: string;
  updated_at: string;
  v2_tiers: V2ModelTierSpec[];
  systems: BenchmarkSystemEntry[];
}

export const benchmarks = rawBenchmarks as BenchmarksDataset;
