'use client';

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useRouter, usePathname } from 'next/navigation';
import {
  LayoutDashboard,
  ArrowRightLeft,
  Anchor as AnchorIcon,
  Award,
  BarChart3,
  Search,
  Moon,
  Sun,
  Bell,
  RefreshCw,
  Keyboard,
  X,
  History,
  Loader2,
  Coins,
} from 'lucide-react';
import { useCommandPalette } from '@/contexts/CommandPaletteContext';
import { useKeyboardShortcuts } from '@/contexts/KeyboardShortcutsContext';
import { useTheme } from '@/contexts/ThemeContext';
import { useGlobalSearch } from '@/hooks/useGlobalSearch';
import {
  clearRecent,
  loadRecent,
  matchScore,
  pushRecent,
  type EntityResult,
} from '@/lib/global-search';

type Group = 'Recent' | 'Corridors' | 'Anchors' | 'Assets' | 'Commands';

interface PaletteItem {
  id: string;
  group: Group;
  label: string;
  description?: string;
  icon: React.ReactNode;
  action: () => void;
  keywords?: string[];
}

const GROUP_ORDER: Group[] = ['Recent', 'Corridors', 'Anchors', 'Assets', 'Commands'];

/** Group items in display order; the flat index drives keyboard navigation. */
export function groupItems(items: PaletteItem[]): { group: Group; items: PaletteItem[] }[] {
  return GROUP_ORDER.map((group) => ({ group, items: items.filter((i) => i.group === group) })).filter(
    (g) => g.items.length > 0,
  );
}

export function CommandPalette() {
  const { isOpen } = useCommandPalette();
  // Mounting the panel only while open keeps search requests off every page
  // load and resets the query each time the palette opens.
  return isOpen ? <CommandPalettePanel /> : null;
}

function entityIcon(kind: EntityResult['kind']) {
  if (kind === 'corridor') return <ArrowRightLeft className="w-4 h-4" aria-hidden="true" />;
  if (kind === 'asset') return <Coins className="w-4 h-4" aria-hidden="true" />;
  return <AnchorIcon className="w-4 h-4" aria-hidden="true" />;
}

function CommandPalettePanel() {
  const { close } = useCommandPalette();
  const { showHelp } = useKeyboardShortcuts();
  const { theme, setThemePreference } = useTheme();
  const router = useRouter();
  const pathname = usePathname();
  const locale = pathname.split('/')[1] || 'en';

  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const [recent, setRecent] = useState<EntityResult[]>(() => loadRecent());
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const previousFocus = useRef<Element | null>(null);

  const search = useGlobalSearch(query, true);

  useEffect(() => {
    previousFocus.current = document.activeElement;
    inputRef.current?.focus();
    return () => {
      // Return focus to whatever opened the palette.
      (previousFocus.current as HTMLElement | null)?.focus?.();
    };
  }, []);

  const go = useCallback((path: string) => router.push(`/${locale}${path}`), [router, locale]);

  const openEntity = useCallback(
    (entity: EntityResult) => {
      setRecent(pushRecent(entity));
      go(entity.href);
    },
    [go],
  );

  const commands = useMemo<PaletteItem[]>(
    () => [
      { id: 'go-dashboard', group: 'Commands', label: 'Go to Dashboard', description: 'Main overview', icon: <LayoutDashboard className="w-4 h-4" aria-hidden="true" />, action: () => go('/dashboard'), keywords: ['dashboard', 'home', 'overview'] },
      { id: 'go-corridors', group: 'Commands', label: 'Go to Corridors', description: 'Payment corridors', icon: <ArrowRightLeft className="w-4 h-4" aria-hidden="true" />, action: () => go('/corridors'), keywords: ['corridors', 'payments', 'routes'] },
      { id: 'go-anchors', group: 'Commands', label: 'Go to Anchors', description: 'Anchor directory', icon: <AnchorIcon className="w-4 h-4" aria-hidden="true" />, action: () => go('/anchors'), keywords: ['anchors', 'directory'] },
      { id: 'go-scorecards', group: 'Commands', label: 'Go to Anchor Scorecards', description: 'Ranked health scores', icon: <Award className="w-4 h-4" aria-hidden="true" />, action: () => go('/anchors/scorecards'), keywords: ['scorecards', 'ranking', 'health', 'score', 'grade'] },
      { id: 'go-analytics', group: 'Commands', label: 'Go to Analytics', description: 'Data analytics', icon: <BarChart3 className="w-4 h-4" aria-hidden="true" />, action: () => go('/analytics'), keywords: ['analytics', 'charts', 'data', 'stats'] },
      { id: 'go-alerts', group: 'Commands', label: 'Go to Alerts', description: 'Rules and history', icon: <Bell className="w-4 h-4" aria-hidden="true" />, action: () => go('/alerts'), keywords: ['alerts', 'rules', 'history', 'notify'] },
      {
        id: 'toggle-theme',
        group: 'Commands',
        label: theme === 'dark' ? 'Switch to Light Theme' : 'Switch to Dark Theme',
        icon: theme === 'dark' ? <Sun className="w-4 h-4" aria-hidden="true" /> : <Moon className="w-4 h-4" aria-hidden="true" />,
        action: () => setThemePreference(theme === 'dark' ? 'light' : 'dark'),
        keywords: ['theme', 'dark', 'light', 'mode'],
      },
      {
        id: 'open-notifications',
        group: 'Commands',
        label: 'Open Notifications',
        icon: <Bell className="w-4 h-4" aria-hidden="true" />,
        action: () => document.querySelector<HTMLButtonElement>('[data-notification-button]')?.click(),
        keywords: ['notifications', 'bell'],
      },
      { id: 'refresh-data', group: 'Commands', label: 'Refresh Data', icon: <RefreshCw className="w-4 h-4" aria-hidden="true" />, action: () => window.location.reload(), keywords: ['refresh', 'reload', 'update'] },
      { id: 'keyboard-shortcuts', group: 'Commands', label: 'Keyboard Shortcuts', description: 'View all shortcuts', icon: <Keyboard className="w-4 h-4" aria-hidden="true" />, action: () => showHelp(), keywords: ['keyboard', 'shortcuts', 'hotkeys', 'help'] },
    ],
    [go, theme, setThemePreference, showHelp],
  );

  const items = useMemo<PaletteItem[]>(() => {
    const q = query.trim();
    const toItem = (group: Group) => (e: EntityResult): PaletteItem => ({
      id: `${group.toLowerCase()}-${e.kind}-${e.id}`,
      group,
      label: e.label,
      description: e.sublabel,
      icon: group === 'Recent' ? <History className="w-4 h-4" aria-hidden="true" /> : entityIcon(e.kind),
      action: () => openEntity(e),
    });

    if (!q) return [...recent.map(toItem('Recent')), ...commands];

    const matchedCommands = commands
      .map((c) => ({
        c,
        s: Math.max(
          matchScore(q, c.label),
          matchScore(q, c.description ?? '') - 10,
          ...(c.keywords ?? []).map((k) => matchScore(q, k) - 5),
        ),
      }))
      .filter((x) => x.s > 0)
      .sort((a, b) => b.s - a.s)
      .map((x) => x.c);

    return [...search.corridors.map(toItem('Corridors')), ...search.anchors.map(toItem('Anchors')), ...search.assets.map(toItem('Assets')), ...matchedCommands];
  }, [query, recent, commands, search.corridors, search.anchors, search.assets, openEntity]);

  const groups = useMemo(() => groupItems(items), [items]);
  // Flat order must match render order for arrow-key navigation.
  const flat = useMemo(() => groups.flatMap((g) => g.items), [groups]);
  const safeIndex = Math.min(activeIndex, Math.max(flat.length - 1, 0));

  useEffect(() => {
    const el = listRef.current?.querySelector<HTMLElement>(`[data-index="${safeIndex}"]`);
    el?.scrollIntoView?.({ block: 'nearest' });
  }, [safeIndex]);

  const runItem = useCallback(
    (item: PaletteItem) => {
      close();
      item.action();
    },
    [close],
  );

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActiveIndex(Math.min(safeIndex + 1, flat.length - 1));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActiveIndex(Math.max(safeIndex - 1, 0));
    } else if (e.key === 'Home') {
      e.preventDefault();
      setActiveIndex(0);
    } else if (e.key === 'End') {
      e.preventDefault();
      setActiveIndex(Math.max(flat.length - 1, 0));
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (flat[safeIndex]) runItem(flat[safeIndex]);
    } else if (e.key === 'Escape') {
      close();
    }
  };

  const hasQuery = query.trim().length > 0;
  const statusText = search.isSearching
    ? 'Searching…'
    : hasQuery
      ? `${flat.length} result${flat.length === 1 ? '' : 's'}`
      : '';

  let flatIndex = -1;

  return (
    <div role="dialog" aria-modal="true" aria-label="Command palette" className="fixed inset-0 z-50 flex items-start justify-center pt-[10vh] sm:pt-[15vh] px-4">
      <div className="absolute inset-0 bg-black/50 backdrop-blur-sm" onClick={close} aria-hidden="true" />

      <div className="relative w-full max-w-xl rounded-xl border border-border bg-background shadow-2xl overflow-hidden">
        <div className="flex items-center gap-3 px-4 py-3 border-b border-border">
          {search.isSearching ? (
            <Loader2 className="w-4 h-4 text-muted-foreground shrink-0 animate-spin" aria-hidden="true" />
          ) : (
            <Search className="w-4 h-4 text-muted-foreground shrink-0" aria-hidden="true" />
          )}
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="command-palette-list"
            aria-activedescendant={flat[safeIndex] ? `cmd-${flat[safeIndex].id}` : undefined}
            aria-autocomplete="list"
            placeholder="Search corridors, anchors and commands…"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            onKeyDown={handleKeyDown}
            className="flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground"
          />
          <button onClick={close} aria-label="Close command palette" className="text-muted-foreground hover:text-foreground transition-colors">
            <X className="w-4 h-4" />
          </button>
        </div>

        <p className="sr-only" role="status" aria-live="polite">{statusText}</p>

        <div id="command-palette-list" ref={listRef} role="listbox" aria-label="Results" className="max-h-[60vh] sm:max-h-96 overflow-y-auto py-2">
          {flat.length === 0 ? (
            <div className="px-4 py-6 text-center text-sm text-muted-foreground" role="option" aria-selected="false">
              {search.isSearching ? 'Searching…' : `No results for “${query.trim()}”`}
            </div>
          ) : (
            groups.map((g) => (
              <div key={g.group} role="group" aria-labelledby={`cmd-group-${g.group}`}>
                <div id={`cmd-group-${g.group}`} className="flex items-center justify-between px-4 pt-2 pb-1 text-[10px] font-semibold uppercase tracking-widest text-muted-foreground">
                  <span>{g.group}</span>
                  {g.group === 'Recent' && (
                    <button
                      type="button"
                      className="normal-case tracking-normal hover:text-foreground"
                      onClick={() => {
                        clearRecent();
                        setRecent([]);
                        inputRef.current?.focus();
                      }}
                    >
                      Clear
                    </button>
                  )}
                </div>
                {g.items.map((item) => {
                  flatIndex += 1;
                  const i = flatIndex;
                  const active = i === safeIndex;
                  return (
                    <div
                      key={item.id}
                      id={`cmd-${item.id}`}
                      data-index={i}
                      role="option"
                      aria-selected={active}
                      className={`flex items-center gap-3 px-4 py-2.5 cursor-pointer text-sm transition-colors ${
                        active ? 'bg-accent/10 text-foreground' : 'text-muted-foreground hover:bg-accent/5 hover:text-foreground'
                      }`}
                      onMouseEnter={() => setActiveIndex(i)}
                      onClick={() => runItem(item)}
                    >
                      <span className="shrink-0 text-muted-foreground">{item.icon}</span>
                      <span className="flex-1 truncate font-medium">{item.label}</span>
                      {item.description && <span className="hidden sm:inline truncate text-xs text-muted-foreground">{item.description}</span>}
                    </div>
                  );
                })}
              </div>
            ))
          )}
          {search.searchError && (
            <p className="px-4 py-2 text-xs text-amber-600 dark:text-amber-400">Search is unavailable right now; commands still work.</p>
          )}
        </div>

        <div className="flex items-center gap-4 px-4 py-2 border-t border-border text-xs text-muted-foreground">
          <span><kbd className="font-mono">↑↓</kbd> navigate</span>
          <span><kbd className="font-mono">↵</kbd> open</span>
          <span><kbd className="font-mono">Esc</kbd> close</span>
        </div>
      </div>
    </div>
  );
}
