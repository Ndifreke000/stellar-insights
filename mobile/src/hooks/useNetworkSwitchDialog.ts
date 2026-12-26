import React from 'react';
import { Platform } from 'react-native';
import { useAppStore } from '@store/appStore';
import { switchNetwork } from '@config/network';
import { StellarNetwork } from '@app-types/index';

export interface DialogState {
  isVisible: boolean;
  currentNetwork: StellarNetwork;
  targetNetwork: StellarNetwork;
  isLoading: boolean;
  error?: string;
}

export interface UseNetworkSwitchDialogResult extends DialogState {
  showDialog: () => void;
  hideDialog: () => void;
  /** Resolves `true` once the new network is active, `false` if it was refused or failed. */
  switchNetwork: (network: StellarNetwork) => Promise<boolean>;
  resetError: () => void;
  canSwitch: boolean;
}

/**
 * Hook for managing network switch dialog state and logic
 * Handles dialog visibility, network switching with validation and error handling
 */
export function useNetworkSwitchDialog(): UseNetworkSwitchDialogResult {
  const { network: currentNetwork, isOnline } = useAppStore();
  const [state, setState] = React.useState<DialogState>({
    isVisible: false,
    currentNetwork,
    targetNetwork: currentNetwork,
    isLoading: false,
  });

  const canSwitch = isOnline && !state.isLoading;

  const showDialog = React.useCallback(() => {
    setState(prev => ({
      ...prev,
      isVisible: true,
      targetNetwork: currentNetwork,
      error: undefined,
    }));
  }, [currentNetwork]);

  const hideDialog = React.useCallback(() => {
    setState(prev => ({
      ...prev,
      isVisible: false,
      error: undefined,
    }));
  }, []);

  const resetError = React.useCallback(() => {
    setState(prev => ({
      ...prev,
      error: undefined,
    }));
  }, []);

  const switchTo = React.useCallback(
    async (targetNetwork: StellarNetwork): Promise<boolean> => {
      if (!canSwitch) {
        setState(prev => ({
          ...prev,
          error: isOnline ? 'Network switch in progress' : 'You are offline',
        }));
        return false;
      }

      if (targetNetwork === currentNetwork) {
        setState(prev => ({
          ...prev,
          error: 'Already on this network',
        }));
        return false;
      }

      setState(prev => ({
        ...prev,
        isLoading: true,
        targetNetwork,
        error: undefined,
      }));

      try {
        // Persist the choice and make it active (API base URL, SEP-10
        // passphrase and cached queries all follow the app store).
        await switchNetwork(targetNetwork);

        // Update local state
        setState(prev => ({
          ...prev,
          isLoading: false,
          currentNetwork: targetNetwork,
          isVisible: false,
          error: undefined,
        }));
        return true;
      } catch (error) {
        const message = error instanceof Error ? error.message : 'Failed to switch network';
        setState(prev => ({
          ...prev,
          isLoading: false,
          error: message,
        }));
        return false;
      }
    },
    [canSwitch, currentNetwork, isOnline]
  );

  // Update current network when app store changes
  React.useEffect(() => {
    setState(prev => ({
      ...prev,
      currentNetwork,
    }));
  }, [currentNetwork]);

  return {
    ...state,
    showDialog,
    hideDialog,
    switchNetwork: switchTo,
    resetError,
    canSwitch,
  };
}

/**
 * Platform-specific configuration for dialog
 */
export const getDialogConfig = () => {
  return Platform.select({
    ios: {
      animationType: 'slide' as const,
      presentationStyle: 'pageSheet' as const,
    },
    android: {
      animationType: 'fade' as const,
      presentationStyle: 'overFullScreen' as const,
    },
    default: {
      animationType: 'slide' as const,
      presentationStyle: 'pageSheet' as const,
    },
  });
};
