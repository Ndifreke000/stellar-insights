import React from 'react';
import { StyleSheet, Text, View } from 'react-native';
import { useNavigation } from '@react-navigation/native';
import type { BottomTabNavigationProp } from '@react-navigation/bottom-tabs';
import { SearchFunctionality } from '@components/SearchFunctionality';
import { useCorridorsList } from '@hooks/useCorridorsList';
import { useAnchorsList } from '@hooks/useAnchorsList';
import type { MainTabParamList } from '@navigation/MainNavigator';

/** One searchable row: a corridor or an anchor from the API lists. */
export interface SearchEntry {
  id: string;
  kind: 'corridor' | 'anchor';
  title: string;
  subtitle: string;
  /** Extra text matched by the search but not shown (e.g. a Stellar account). */
  keywords: string;
}

/**
 * Search tab: searches the corridors and anchors the app already loads from
 * the API (same data, cache and offline fallback as the Corridors and
 * Anchors tabs) and opens the matching detail screen.
 */
export const SearchScreen: React.FC = () => {
  const navigation = useNavigation<BottomTabNavigationProp<MainTabParamList>>();
  const corridors = useCorridorsList();
  const anchors = useAnchorsList();

  const entries = React.useMemo<SearchEntry[]>(
    () => [
      ...corridors.corridors.map(c => ({
        id: c.id,
        kind: 'corridor' as const,
        title: `${c.source_asset} → ${c.destination_asset}`,
        subtitle: `Corridor · ${c.success_rate.toFixed(1)}% success`,
        keywords: c.id,
      })),
      ...anchors.anchors.map(a => ({
        id: a.id,
        kind: 'anchor' as const,
        title: a.name,
        subtitle: `Anchor · ${a.status}`,
        keywords: a.stellar_account,
      })),
    ],
    [corridors.corridors, anchors.anchors],
  );

  const loading = corridors.loading || anchors.loading;
  const warning = corridors.warning ?? anchors.warning;

  const openEntry = React.useCallback(
    (item: SearchEntry) => {
      if (item.kind === 'corridor') {
        navigation.navigate('Corridors', {
          screen: 'CorridorDetail',
          params: { corridorId: item.id },
        });
      } else {
        navigation.navigate('Anchors', {
          screen: 'AnchorDetail',
          params: { anchorId: item.id },
        });
      }
    },
    [navigation],
  );

  return (
    <View style={styles.container} testID="search-screen">
      {(loading || warning) && (
        <Text style={styles.status} accessibilityRole="text">
          {loading ? 'Loading corridors and anchors…' : warning}
        </Text>
      )}
      <SearchFunctionality
        data={entries}
        placeholder="Search corridors and anchors..."
        onItemPress={item => openEntry(item as SearchEntry)}
        renderItem={({ item }) => {
          const entry = item as SearchEntry;
          return (
            <View>
              <Text style={styles.title}>{entry.title}</Text>
              <Text style={styles.subtitle}>{entry.subtitle}</Text>
            </View>
          );
        }}
      />
    </View>
  );
};

const styles = StyleSheet.create({
  container: { flex: 1 },
  status: { fontSize: 12, color: '#666666', paddingHorizontal: 16, paddingTop: 8 },
  title: { fontSize: 14, fontWeight: '600', color: '#212121', marginBottom: 4 },
  subtitle: { fontSize: 12, color: '#666666' },
});
