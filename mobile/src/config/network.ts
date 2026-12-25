import AsyncStorage from '@react-native-async-storage/async-storage';
import { useAppStore } from '@store/appStore';
import { STORAGE_KEYS } from './constants';

export interface NetworkConfig {
  id: 'testnet' | 'mainnet';
  name: string;
  apiBaseUrl: string;
  horizonUrl: string;
  networkPassphrase: string;
}

export const NETWORKS: Record<'testnet' | 'mainnet', NetworkConfig> = {
  testnet: {
    id: 'testnet',
    name: 'Testnet',
    apiBaseUrl: process.env.EXPO_PUBLIC_TESTNET_API_URL || 'http://localhost:3000',
    horizonUrl: 'https://horizon-testnet.stellar.org',
    networkPassphrase: 'Test SDF Network ; September 2015',
  },
  mainnet: {
    id: 'mainnet',
    name: 'Mainnet',
    apiBaseUrl: process.env.EXPO_PUBLIC_MAINNET_API_URL || 'https://api.payraider.com',
    horizonUrl: 'https://horizon.stellar.org',
    networkPassphrase: 'Public Global Stellar Network ; September 2015',
  },
};

const DEFAULT_NETWORK_ID = (process.env.EXPO_PUBLIC_DEFAULT_NETWORK || 'testnet') as 'testnet' | 'mainnet';

export async function getCurrentNetwork(): Promise<NetworkConfig> {
  try {
    const stored = await AsyncStorage.getItem(STORAGE_KEYS.NETWORK_PREFERENCE);
    if (stored === 'mainnet' || stored === 'testnet') {
      return NETWORKS[stored];
    }
  } catch (error) {
    console.error('Failed to get network preference:', error);
  }
  return NETWORKS[DEFAULT_NETWORK_ID];
}

/**
 * Persist the network choice and make it the active one. The app store's
 * `network` is the single source of truth: the API client reads it per
 * request (base URL + X-Stellar-Network) and SEP-10 reads its passphrase.
 * App.tsx restores the persisted choice at start-up.
 */
export async function switchNetwork(networkId: 'testnet' | 'mainnet'): Promise<void> {
  await AsyncStorage.setItem(STORAGE_KEYS.NETWORK_PREFERENCE, networkId);
  useAppStore.getState().setNetwork(networkId);
}
