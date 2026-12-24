module.exports = {
  // react-native no longer ships jest-preset.js at its own package root
  // (and its exports map wouldn't allow that subpath even if it did) --
  // the preset moved to @react-native/jest-preset.
  preset: '@react-native/jest-preset',
  moduleFileExtensions: ['ts', 'tsx', 'js', 'jsx', 'json', 'node'],
  setupFilesAfterEnv: ['<rootDir>/jest.setup.js'],
  // *.testnet.test.ts hit the live Stellar testnet; keep them out of the
  // default (CI) run. Use `npm run test:testnet` to run them.
  testPathIgnorePatterns: [
    '/node_modules/',
    ...(process.env.RUN_TESTNET_TESTS === '1' ? [] : ['\\.testnet\\.test\\.[jt]sx?$']),
  ],
  transformIgnorePatterns: [
    'node_modules/(?!(react-native|@react-native|@react-native-async-storage|@react-navigation|@notifee|@stellar|@noble|@exodus|uint8array-extras)/)',
  ],
  moduleNameMapper: {
    '^@/(.*)$': '<rootDir>/src/$1',
    '^@components/(.*)$': '<rootDir>/src/components/$1',
    '^@screens/(.*)$': '<rootDir>/src/screens/$1',
    '^@services/(.*)$': '<rootDir>/src/services/$1',
    '^@hooks/(.*)$': '<rootDir>/src/hooks/$1',
    '^@utils/(.*)$': '<rootDir>/src/utils/$1',
    '^@app-types/(.*)$': '<rootDir>/src/types/$1',
    '^@store/(.*)$': '<rootDir>/src/store/$1',
    '^@config/(.*)$': '<rootDir>/src/config/$1',
    '^@navigation/(.*)$': '<rootDir>/src/navigation/$1',
  },
  collectCoverageFrom: [
    'src/components/AnchorDetail.tsx',
    'src/hooks/useAnchorDetail.ts',
    'src/components/SyncStatusBanner.tsx',
    'src/hooks/useAssets.ts',
    'src/services/database.ts',
  ],
  coverageThreshold: {
    global: {
      branches: 80,
      functions: 80,
      lines: 80,
      statements: 80,
    },
  },
};
