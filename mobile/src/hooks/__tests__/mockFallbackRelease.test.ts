/**
 * Release builds never fall back to MOCK_* data (#3001).
 */
import AsyncStorage from '@react-native-async-storage/async-storage';
import NetInfo from '@react-native-community/netinfo';
import { renderHook, waitFor } from '@testing-library/react-native';

import { ANCHORS_LIST_CACHE_KEY, generateMockAnchorsList, useAnchorsList } from '@hooks/useAnchorsList';
import { useCorridorsList } from '@hooks/useCorridorsList';
import { useDashboardScreen } from '@hooks/useDashboardScreen';
import { isMockFallbackAllowed } from '../../utils/mockFallback';

jest.mock('@services/api', () => ({
  apiClient: { get: jest.fn() },
}));

import { apiClient } from '@services/api';

const g = globalThis as unknown as { __DEV__: boolean };

describe('mock fallback in release builds', () => {
  const originalDev = g.__DEV__;

  beforeEach(async () => {
    jest.clearAllMocks();
    await AsyncStorage.clear();
    g.__DEV__ = false;
    (NetInfo.fetch as jest.Mock).mockResolvedValue({ isConnected: true, isInternetReachable: true });
    (apiClient.get as jest.Mock).mockRejectedValue(new Error('500'));
  });

  afterAll(() => {
    g.__DEV__ = originalDev;
  });

  it('gate follows __DEV__', () => {
    expect(isMockFallbackAllowed()).toBe(false);
    g.__DEV__ = true;
    expect(isMockFallbackAllowed()).toBe(true);
    g.__DEV__ = false;
  });

  it('anchors list shows an error instead of sample anchors', async () => {
    const { result } = await renderHook(() => useAnchorsList());
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.dataSource).toBeNull();
    expect(result.current.anchors).toEqual([]);
    expect(result.current.error).toMatch(/no saved data/i);
  });

  it('anchors list still uses the cache, with a visible warning', async () => {
    await AsyncStorage.setItem(ANCHORS_LIST_CACHE_KEY, JSON.stringify(generateMockAnchorsList()));
    const { result } = await renderHook(() => useAnchorsList());
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.dataSource).toBe('cache');
    expect(result.current.warning).toContain('saved anchors');
  });

  it('offline without cache reports offline error', async () => {
    (NetInfo.fetch as jest.Mock).mockResolvedValue({ isConnected: false, isInternetReachable: false });
    const { result } = await renderHook(() => useAnchorsList());
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.dataSource).toBeNull();
    expect(result.current.error).toMatch(/offline/i);
  });

  it('corridors list and dashboard never return mock data', async () => {
    const corridors = await renderHook(() => useCorridorsList());
    await waitFor(() => expect(corridors.result.current.loading).toBe(false));
    expect(corridors.result.current.dataSource).not.toBe('mock');
    expect(corridors.result.current.error).toBeTruthy();

    const dashboard = await renderHook(() => useDashboardScreen());
    await waitFor(() => expect(dashboard.result.current.loading).toBe(false));
    expect(dashboard.result.current.dataSource).not.toBe('mock');
    expect(dashboard.result.current.error).toBeTruthy();
  });
});
