import React from 'react';
import { Dimensions, StyleSheet } from 'react-native';
import { render } from '@testing-library/react-native';

import { AnchorsList } from '@components/AnchorsList';
import { CorridorsList } from '@components/CorridorsList';
import { DashboardScreen } from '@components/DashboardScreen';

const mockAnchors = jest.fn();
const mockCorridors = jest.fn();
const mockDashboard = jest.fn();

jest.mock('@hooks/useAnchorsList', () => ({ useAnchorsList: () => mockAnchors() }));
jest.mock('@hooks/useCorridorsList', () => ({ useCorridorsList: () => mockCorridors() }));
jest.mock('@hooks/useDashboardScreen', () => ({ useDashboardScreen: () => mockDashboard() }));
jest.mock('@react-navigation/native', () => ({ useNavigation: () => ({ navigate: jest.fn() }) }));

/** WCAG 2.1 AA minimum for normal-size text. */
const MIN_CONTRAST = 4.5;

interface Node {
  type: string;
  props: Record<string, any>;
  children: (Node | string)[] | null;
}

function luminance(hex: string): number {
  const digits = hex.length === 4 ? hex.replace(/[^#]/g, '$&$&') : hex;
  const [r, g, b] = [1, 3, 5].map(i => {
    const c = parseInt(digits.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

/** Visit every host element with the background and ancestors it is shown in. */
function walk(
  node: Node | Node[] | string | null,
  visit: (node: Node, background: string, ancestors: Node[]) => void,
  background = '#FFFFFF',
  ancestors: Node[] = [],
): void {
  if (!node || typeof node === 'string') return;
  if (Array.isArray(node)) {
    node.forEach(child => walk(child, visit, background, ancestors));
    return;
  }
  const own = StyleSheet.flatten(node.props.style)?.backgroundColor ?? background;
  visit(node, own, ancestors);
  node.children?.forEach(child => walk(child as Node, visit, own, [...ancestors, node]));
}

const text = (node: Node): string =>
  (node.children ?? []).map(c => (typeof c === 'string' ? c : text(c))).join('');

const base = {
  total: 1,
  loading: false,
  error: null,
  warning: null,
  dataSource: 'live',
  refetch: jest.fn(),
};
const anchor = (status: string) => ({
  id: status,
  name: `Anchor ${status}`,
  stellar_account: 'GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN',
  reliability_score: 99.2,
  asset_coverage: 5,
  failure_rate: 0.8,
  total_transactions: 12450,
  successful_transactions: 12350,
  failed_transactions: 100,
  status,
});
const corridor = (health_score: number) => ({
  id: `USDC-PHP-${health_score}`,
  source_asset: 'USDC',
  destination_asset: 'PHP',
  success_rate: 98.5,
  health_score,
  liquidity_depth_usd: 2_500_000,
  successful_payments: 985,
  total_attempts: 1000,
  average_latency_ms: 420,
});
const stats = {
  volume_24h: 1_200_000,
  volume_growth: 5.2,
  avg_success_rate: 97.1,
  success_rate_growth: -1.3,
  active_corridors: 12,
  corridors_growth: 0,
};
const performance = [95, 80, 50].map(health => ({
  corridor: `USDC → PHP${health}`,
  success_rate: 98.5,
  volume: 500_000,
  health,
}));

const list = (key: string, items: unknown[]) => ({
  data: { ...base, [key]: items },
  empty: { ...base, [key]: [], total: 0 },
});
const anchors = list('anchors', ['green', 'yellow', 'red', 'other'].map(anchor));
const corridors = list('corridors', [95, 80, 50].map(corridor));
const dashboard = {
  data: { ...base, stats, corridorPerformance: performance },
  empty: { ...base, stats: null, corridorPerformance: [] },
};

const SCREENS = [
  { name: 'AnchorsList', mock: mockAnchors, states: anchors, element: <AnchorsList /> },
  { name: 'CorridorsList', mock: mockCorridors, states: corridors, element: <CorridorsList /> },
  { name: 'DashboardScreen', mock: mockDashboard, states: dashboard, element: <DashboardScreen onCorridorPress={jest.fn()} /> },
];

const CASES = SCREENS.flatMap(({ name, mock, states, element }) =>
  [
    ['data', states.data],
    ['empty', states.empty],
    ['loading', { ...states.empty, loading: true }],
    ['error', { ...states.empty, error: 'Could not load' }],
    ['sample data', { ...states.data, dataSource: 'mock', warning: 'Showing samples.' }],
    ['cached data', { ...states.data, dataSource: 'cache', warning: 'Offline.' }],
  ].map(([state, value]) => ({ name, state: state as string, mock, value, element })),
);

const setFontScale = (fontScale: number) => {
  const size = { width: 360, height: 800, scale: 2, fontScale };
  Dimensions.set({ window: size, screen: size });
};

describe('accessibility audit', () => {
  beforeEach(() => setFontScale(1));

  describe.each(CASES)('$name with $state', ({ mock, value, element }) => {
    const nodes = async () => {
      mock.mockReturnValue(value);
      const found: { node: Node; background: string; ancestors: Node[] }[] = [];
      walk((await render(element)).toJSON() as unknown as Node, (node, background, ancestors) =>
        found.push({ node, background, ancestors }),
      );
      return found;
    };

    it('has readable text contrast', async () => {
      const low = (await nodes())
        .filter(({ node }) => node.type === 'Text')
        .map(({ node, background }) => {
          const color = StyleSheet.flatten(node.props.style).color as string;
          return { text: text(node), color, background, ratio: contrast(color, background) };
        })
        .filter(({ ratio }) => ratio < MIN_CONTRAST);
      expect(low).toEqual([]);
    });

    it('lets text grow with the system font size', async () => {
      const fixed = (await nodes()).filter(
        ({ node }) =>
          node.props.allowFontScaling === false ||
          node.props.maxFontSizeMultiplier > 0 ||
          (node.type === 'Text' && node.props.numberOfLines > 0),
      );
      expect(fixed.map(({ node }) => text(node))).toEqual([]);
    });

    // An accessible parent hides everything inside it from VoiceOver.
    it('does not hide a control inside another accessible element', async () => {
      const hidden = (await nodes()).filter(
        ({ node, ancestors }) =>
          node.props.accessible === true && ancestors.some(a => a.props.accessible === true),
      );
      expect(hidden.map(({ node }) => node.props.accessibilityLabel)).toEqual([]);
    });

    it('gives every control a role, a name and a large enough target', async () => {
      const controls = (await nodes()).filter(({ node }) => node.props.accessibilityRole === 'button');
      for (const { node } of controls) {
        expect(node.props.accessibilityLabel).toBeTruthy();
        expect(StyleSheet.flatten(node.props.style).minHeight).toBeGreaterThanOrEqual(44);
      }
    });
  });

  it('reads out every figure on a card', async () => {
    mockAnchors.mockReturnValue(anchors.data);
    const list1 = await render(<AnchorsList />);
    expect(
      list1.getByLabelText(
        'Anchor green, Healthy, reliability 99.2 percent, uptime 99.2 percent, 5 assets, 12.3K of 12.4K transactions successful, failure rate 0.8 percent',
      ),
    ).toBeTruthy();

    mockCorridors.mockReturnValue(corridors.data);
    const list2 = await render(<CorridorsList />);
    expect(
      list2.getByLabelText(
        'USDC to PHP, Healthy, success rate 98.5 percent, health score 95, liquidity $2.5M, 985 of 1,000 payments successful, average latency 420 milliseconds',
      ),
    ).toBeTruthy();
  });

  it.each(SCREENS)('$name reads out that sample data is only a preview', async ({ mock, states, element }) => {
    mock.mockReturnValue({ ...states.data, dataSource: 'mock', warning: 'Showing samples.' });
    const screen = await render(element);
    expect(screen.getByLabelText(/^Showing samples\. .*for preview only/)).toBeTruthy();
  });

  it.each(SCREENS)('$name stacks its rows only when text is large', async ({ mock, states, element }) => {
    mock.mockReturnValue(states.data);
    const rows = async () => {
      let count = 0;
      walk((await render(element)).toJSON() as unknown as Node, node => {
        const style = StyleSheet.flatten(node.props.style);
        if (style?.flexDirection === 'row' && style.flexWrap !== 'wrap') count += 1;
      });
      return count;
    };
    expect(await rows()).toBeGreaterThan(0);
    setFontScale(2);
    expect(await rows()).toBe(0);
  });
});
