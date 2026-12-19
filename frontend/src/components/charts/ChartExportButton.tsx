'use client';

import { useEffect, useId, useRef, useState } from 'react';
import { Download, Image, FileImage, FileSpreadsheet } from 'lucide-react';
import { exportChart, ExportFormat } from '@/lib/chart-export';
import { downloadCsv, inferColumns, slugifyFilename, toCsv, type CsvColumn } from '@/lib/csv';
import { logger } from '@/lib/logger';

interface ChartExportButtonProps<Row extends object = Record<string, unknown>> {
  chartRef: React.RefObject<HTMLDivElement | null>;
  chartName: string;
  className?: string;
  /** Rows behind the chart; when given, a CSV option is offered. */
  data?: Row[];
  /** CSV columns; inferred from the first row when omitted. */
  columns?: CsvColumn<Row>[];
}

type Action = ExportFormat | 'csv';

export function ChartExportButton<Row extends object = Record<string, unknown>>({
  chartRef,
  chartName,
  className = '',
  data,
  columns,
}: ChartExportButtonProps<Row>) {
  const [isExporting, setIsExporting] = useState(false);
  const [showMenu, setShowMenu] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const menuId = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const filenameBase = `${slugifyFilename(chartName)}-${new Date().toISOString().split('T')[0]}`;
  const canCsv = !!data && data.length > 0;

  // Move focus into the menu when it opens; Escape closes and restores focus.
  useEffect(() => {
    if (!showMenu) return;
    menuRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setShowMenu(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [showMenu]);

  const handleExport = async (action: Action) => {
    setShowMenu(false);
    setError(null);
    if (action === 'csv') {
      if (!data) return;
      downloadCsv(toCsv(data, columns ?? inferColumns(data)), filenameBase);
      return;
    }
    if (!chartRef.current || isExporting) return;
    setIsExporting(true);
    try {
      await exportChart(chartRef.current, filenameBase, action);
    } catch (err) {
      logger.error('Export failed:', err instanceof Error ? err : new Error(String(err)));
      setError('Export failed');
    } finally {
      setIsExporting(false);
    }
  };

  const onMenuKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const items = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? []);
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = e.key === 'ArrowDown' ? (idx + 1) % items.length : (idx - 1 + items.length) % items.length;
    items[next]?.focus();
  };

  const itemClass =
    'w-full flex items-center gap-2 px-4 py-2.5 text-[10px] font-mono uppercase tracking-wider text-left transition-colors hover:bg-slate-100 focus:bg-slate-100 focus:outline-none dark:hover:bg-slate-800 dark:focus:bg-slate-800';

  return (
    <div className="relative" data-export-ignore="">
      <button
        ref={triggerRef}
        onClick={() => setShowMenu(!showMenu)}
        disabled={isExporting}
        className={`flex items-center gap-2 px-3 py-1.5 text-[10px] font-mono uppercase tracking-wider
          bg-white hover:bg-slate-50 border border-slate-200 text-slate-700
          dark:bg-slate-900/50 dark:hover:bg-slate-800/50 dark:border-white/10 dark:text-slate-200
          hover:border-accent/50 rounded-lg transition-all duration-200
          disabled:opacity-50 disabled:cursor-not-allowed ${className}`}
        aria-label={`Export ${chartName}`}
        aria-expanded={showMenu}
        aria-haspopup="menu"
        aria-controls={showMenu ? menuId : undefined}
      >
        <Download className="w-3 h-3" aria-hidden="true" />
        {isExporting ? 'Exporting...' : 'Export'}
      </button>
      {error && (
        <span role="status" className="absolute right-0 top-full mt-1 whitespace-nowrap text-[10px] text-rose-500">
          {error}
        </span>
      )}

      {showMenu && (
        <>
          <div className="fixed inset-0 z-10" onClick={() => setShowMenu(false)} aria-hidden="true" />
          <div
            id={menuId}
            ref={menuRef}
            onKeyDown={onMenuKeyDown}
            className="absolute right-0 top-full mt-2 z-20 min-w-[150px] overflow-hidden rounded-lg border shadow-xl
              bg-white border-slate-200 text-slate-800 dark:bg-slate-900 dark:border-white/10 dark:text-slate-100"
            role="menu"
            aria-label={`Export ${chartName}`}
          >
            <button onClick={() => handleExport('png')} className={itemClass} role="menuitem">
              {/* eslint-disable-next-line jsx-a11y/alt-text -- lucide-react icon, not an <img> */}
              <Image className="w-3 h-3 text-accent" aria-hidden="true" />
              PNG Image
            </button>
            <button onClick={() => handleExport('svg')} className={`${itemClass} border-t border-slate-100 dark:border-white/5`} role="menuitem">
              <FileImage className="w-3 h-3 text-accent" aria-hidden="true" />
              SVG Vector
            </button>
            {canCsv && (
              <button onClick={() => handleExport('csv')} className={`${itemClass} border-t border-slate-100 dark:border-white/5`} role="menuitem">
                <FileSpreadsheet className="w-3 h-3 text-accent" aria-hidden="true" />
                CSV Data
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}
