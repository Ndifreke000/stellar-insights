import React from 'react';
import type { NavigatorScreenParams } from '@react-navigation/native';
import { createBottomTabNavigator } from '@react-navigation/bottom-tabs';
import { createNativeStackNavigator } from '@react-navigation/native-stack';
import { View, Text } from 'react-native';
import { DashboardScreen } from '@components/DashboardScreen';
import { CorridorsList } from '@components/CorridorsList';
import { AnchorsList } from '@components/AnchorsList';
import { SettingsScreen } from '@screens/main/SettingsScreen';
import { CorridorDetail } from '@components/CorridorDetail';
import { AnchorDetail } from '@components/AnchorDetail';
import { NetworkSwitchButton } from '@components/NetworkSwitchDialog';
import { SearchFunctionality } from '@components/SearchFunctionality';
import type { SearchableItem } from '@hooks/useSearchFunctionality';

export type CorridorsStackParamList = {
  CorridorsList: undefined;
  CorridorDetail: {
    corridorId: string;
  };
};

export type AnchorsStackParamList = {
  AnchorsList: undefined;
  AnchorDetail: {
    anchorId: string;
  };
};

export type MainTabParamList = {
  Dashboard: undefined;
  Corridors: NavigatorScreenParams<CorridorsStackParamList> | undefined;
  Anchors: NavigatorScreenParams<AnchorsStackParamList> | undefined;
  NetworkSwitchDialog: undefined;
  SearchFunctionality: undefined;
  Settings: undefined;
};

const Tab = createBottomTabNavigator<MainTabParamList>();
const CorridorsStack = createNativeStackNavigator<CorridorsStackParamList>();
const AnchorsStack = createNativeStackNavigator<AnchorsStackParamList>();

function CorridorsNavigator() {
  return (
    <CorridorsStack.Navigator>
      <CorridorsStack.Screen
        name="CorridorsList"
        component={CorridorsList}
        options={{ title: 'Corridors', headerShown: false }}
      />
      <CorridorsStack.Screen
        name="CorridorDetail"
        component={CorridorDetail}
        options={{ title: 'Corridor Detail' }}
      />
    </CorridorsStack.Navigator>
  );
}

function AnchorsNavigator() {
  return (
    <AnchorsStack.Navigator>
      <AnchorsStack.Screen
        name="AnchorsList"
        component={AnchorsList}
        options={{ title: 'Anchors', headerShown: false }}
      />
      <AnchorsStack.Screen
        name="AnchorDetail"
        component={AnchorDetail}
        options={{ title: 'Anchor Detail' }}
      />
    </AnchorsStack.Navigator>
  );
}

// Wrapper component for Network Switch
const NetworkSwitchScreen = () => {
  const [, setDialogVisible] = React.useState(true);

  return (
    <View style={{ flex: 1, justifyContent: 'center', alignItems: 'center' }}>
      <NetworkSwitchButton onPress={() => setDialogVisible(true)} />
    </View>
  );
};

// Wrapper component for Search Functionality
const SearchFunctionalityScreen = () => {
  const [searchData] = React.useState<SearchableItem[]>([
    {
      id: '1',
      name: 'Stellar Development Foundation',
      description: 'Official Stellar organization',
    },
    { id: '2', name: 'Stellar Lumens', description: 'Cryptocurrency token' },
    { id: '3', name: 'Stellar Protocol', description: 'Blockchain protocol' },
    { id: '4', name: 'Stellar Quest', description: 'Learning platform' },
    { id: '5', name: 'Stellar Anchor', description: 'Bridge between different networks' },
  ]);

  return (
    <SearchFunctionality
      data={searchData}
      renderItem={({ item }) => (
        <View>
          <Text style={{ fontSize: 14, fontWeight: '600', color: '#212121', marginBottom: 4 }}>
            {(item as { name: string }).name}
          </Text>
          <Text style={{ fontSize: 12, color: '#666666' }}>
            {(item as { description: string }).description}
          </Text>
        </View>
      )}
      placeholder="Search Stellar resources..."
    />
  );
};

export function MainNavigator() {
  return (
    <Tab.Navigator screenOptions={{ headerShown: true }}>
      <Tab.Screen name="Dashboard" component={DashboardScreen} />
      <Tab.Screen
        name="Corridors"
        component={CorridorsNavigator}
        options={{ headerShown: false }}
      />
      <Tab.Screen name="Anchors" component={AnchorsNavigator} options={{ headerShown: false }} />
      <Tab.Screen
        name="NetworkSwitchDialog"
        component={NetworkSwitchScreen}
        options={{ title: 'Network Switch' }}
      />
      <Tab.Screen
        name="SearchFunctionality"
        component={SearchFunctionalityScreen}
        options={{ title: 'Search' }}
      />
      <Tab.Screen name="Settings" component={SettingsScreen} />
    </Tab.Navigator>
  );
}
