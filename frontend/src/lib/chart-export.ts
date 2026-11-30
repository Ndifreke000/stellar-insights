import * as htmlToImage from 'html-to-image';
import { logger } from '@/lib/logger';

export type ExportFormat = 'png' | 'jpeg' | 'svg';

const DARK_FALLBACK = '#0f172a';
const LIGHT_FALLBACK = '#ffffff';

function isTransparent(color: string): boolean {
  return (
    !color ||
    color === 'transparent' ||
    /^rgba\(\s*\d+\s*,\s*\d+\s*,\s*\d+\s*,\s*0\s*\)$/.test(color)
  );
}

/**
 * Pick the background a chart is actually shown on: the first opaque
 * background from the element up through its ancestors, otherwise a
 * default for the active theme. Previously exports were always dark,
 * which made light-theme PNGs unreadable.
 */
export function resolveExportBackground(element: HTMLElement): string {
  let node: HTMLElement | null = element;
  while (node) {
    const bg = window.getComputedStyle(node).backgroundColor;
    if (!isTransparent(bg)) return bg;
    node = node.parentElement;
  }
  return document.documentElement.classList.contains('dark') ? DARK_FALLBACK : LIGHT_FALLBACK;
}

/** Leave export controls and anything marked `data-export-ignore` out of the image. */
export function exportNodeFilter(node: HTMLElement): boolean {
  return !(node instanceof HTMLElement && node.dataset?.exportIgnore !== undefined);
}

export async function exportChart(
  chartElement: HTMLElement,
  filename: string,
  format: ExportFormat = 'png',
): Promise<void> {
  try {
    const options = {
      backgroundColor: resolveExportBackground(chartElement),
      filter: exportNodeFilter,
      // Sharper images on high-DPI screens without huge files.
      pixelRatio: Math.min(window.devicePixelRatio || 1, 2),
    };

    let dataUrl: string;
    switch (format) {
      case 'jpeg':
        dataUrl = await htmlToImage.toJpeg(chartElement, { ...options, quality: 0.95 });
        break;
      case 'svg':
        dataUrl = await htmlToImage.toSvg(chartElement, options);
        break;
      case 'png':
      default:
        dataUrl = await htmlToImage.toPng(chartElement, options);
        break;
    }

    const link = document.createElement('a');
    link.download = `${filename}.${format}`;
    link.href = dataUrl;
    link.click();
  } catch (error) {
    logger.error('Error exporting chart:', error instanceof Error ? error : new Error(String(error)));
    throw new Error('Failed to export chart image');
  }
}
