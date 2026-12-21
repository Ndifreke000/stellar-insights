import React from 'react';
import type { NavigatorScreenParams } from '@react-navigation/native';
import { createNativeStackNavigator } from '@react-navigation/native-stack';
import { useAuthStore } from '@store/authStore';
import { SplashScreen } from '@components/SplashScreen';
import { AuthNavigator, type AuthStackParamList } from './AuthNavigator';
import { MainNavigator, type MainTabParamList } from './MainNavigator';
import { ErrorScreen } from '../screens/ErrorScreen';

export type RootStackParamList = {
  Auth: NavigatorScreenParams<AuthStackParamList> | undefined;
  Main: NavigatorScreenParams<MainTabParamList> | undefined;
  Error: { message: string };
};

const Stack = createNativeStackNavigator<RootStackParamList>();

export function RootNavigator() {
  const { isAuthenticated, isLoading } = useAuthStore();

  if (isLoading) {
    return <SplashScreen />;
  }

  return (
    <Stack.Navigator screenOptions={{ headerShown: false }}>
      {isAuthenticated ? (
        <Stack.Screen name="Main" component={MainNavigator} />
      ) : (
        <Stack.Screen name="Auth" component={AuthNavigator} />
      )}
      <Stack.Screen
        name="Error"
        component={ErrorScreen}
        options={{ headerShown: true, title: 'Error' }}
      />
    </Stack.Navigator>
  );
}
