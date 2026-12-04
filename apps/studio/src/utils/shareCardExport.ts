/** 矢量分享卡片的 2× 高清 PNG 光栅化、剪贴板复制与安全文件名生成工具。 */
import type { StatsRange } from "../types/runtime";
import { CARD_DIMENSIONS, type ShareCardAspect } from "./shareCardSvg";

export interface RasterizedPng {
  blob: Blob;
  bytes: Uint8Array;
}

/** 将原生 SVG 字符串在离屏 Canvas 上按指定倍率（默认 2×）光栅化为高清 PNG。 */
export async function svgToPngBytes(
  svg: string,
  aspect: ShareCardAspect,
  scale = 2,
): Promise<RasterizedPng> {
  if (typeof document !== "undefined" && "fonts" in document) {
    try {
      await document.fonts.ready;
    } catch {
      // 字体就绪检测失败时继续按系统回退字体光栅化
    }
  }

  const { width, height } = CARD_DIMENSIONS[aspect];
  const svgBlob = new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(svgBlob);

  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("无法加载 SVG 图像进行光栅化"));
      el.src = url;
    });

    const canvas = document.createElement("canvas");
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      throw new Error("当前 WebView 不支持 2D Canvas 渲染");
    }
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "high";
    ctx.scale(scale, scale);
    ctx.drawImage(img, 0, 0, width, height);

    const blob = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error("生成 PNG 二进制数据失败"))),
        "image/png",
      );
    });
    const buf = await blob.arrayBuffer();
    return { blob, bytes: new Uint8Array(buf) };
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** 尝试将 PNG Blob 写入系统剪贴板；若当前平台 WebView 不支持图片剪贴板则返回 false。 */
export async function copyPngBlobToClipboard(blob: Blob): Promise<boolean> {
  if (
    typeof navigator === "undefined" ||
    !navigator.clipboard ||
    typeof navigator.clipboard.write !== "function" ||
    typeof ClipboardItem === "undefined"
  ) {
    return false;
  }
  try {
    await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
    return true;
  } catch {
    return false;
  }
}

/** 生成仅包含安全 ASCII 字符的导出文件名，供 Tauri 后端安全落盘。 */
export function buildShareCardFilename(
  range: StatsRange,
  aspect: ShareCardAspect,
  ext: "png" | "svg",
): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  const ratio = aspect === "portrait" ? "3x4" : "16x9";
  return `otoha-stats-${range}-${ratio}-${y}${m}${d}.${ext}`;
}
