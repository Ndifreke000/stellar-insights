# PayRaider Mobile

React Native mobile application for PayRaider payment analytics.

## Current Status

[`mobile-ci.yml`](../../.github/workflows/mobile-ci.yml) runs `npm ci`, `npm run lint`, `npm run type-check` and `npm test -- --ci` on every PR that touches `mobile/`, and all three gates are green on `main`.

| Area | Status | Notes |
|---|---|---|
| Lint, type-check, unit tests | Passing in CI | Node 22 |
| SEP-10 authentication | Implemented | Challenge checked, signed and verified in `services/sep10.ts`; key held in `services/secureKeyStore.ts` |
| Token persistence | Implemented | `react-native-keychain` (Keychain / Keystore); no AsyncStorage for secrets |
| Biometric auth | Implemented | `services/biometricService.ts` |
| Network switching (testnet / mainnet) | Implemented | Settings, Current Network |
| Offline-first caching | Implemented | MMKV + AsyncStorage, offline queue flushed on reconnect |
| Push notifications, corridor watchlist | Implemented | Firebase FCM + Notifee, `services/watchlist.ts` |
| Shared logger | Implemented | `utils/logger.ts`; debug/info stripped in release |
| Native iOS / Android builds | Not verified | `ios/` and `android/` native projects are not committed (see Setup) |
| Production signing | Not verified | Needs signing certificates and Firebase credentials |

## Features

- 📱 Cross-platform (iOS & Android)
- 🔐 Secure authentication with SEP-10 ([Stellar Ecosystem Proposal 10](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0010.md))
- 🌐 Network switching (testnet/mainnet)
- 📴 Offline-first architecture
- 🔔 Push notifications with corridor watchlist alerts
- 🔒 Biometric authentication
- 🎨 Native UI patterns
- 📋 Corridor watchlist with configurable alert thresholds

## Prerequisites

- Node.js 22.19+ (`.nvmrc` at the repo root)
- React Native CLI
- Xcode (for iOS)
- Android Studio (for Android)
- CocoaPods (for iOS)

## Setup

1. Install dependencies:

```bash
npm install
```

2. Native projects: `ios/` and `android/` are not committed to this repo. `npm run ios` / `npm run android` need them generated for the React Native version in `package.json` first; for iOS, then run `cd ios && pod install && cd ..`.

3. Configure environment:

```bash
cp .env.example .env
# Edit .env with your configuration
```

For Stellar (SEP-10) sign-in, set `SEP10_HOME_DOMAIN` to the same value as on the
backend. If the backend sets `SEP10_WEB_AUTH_DOMAIN`, set that too. The app refuses
to sign a challenge for any other domain or network.

4. Run the app:

```bash
# iOS
npm run ios

# Android
npm run android
```

## Project Structure

```
mobile/
├── src/
│   ├── components/       # Reusable UI components
│   ├── screens/          # Screen components (main/, ErrorScreen)
│   ├── navigation/       # Navigation configuration
│   ├── services/         # API and business logic
│   │   ├── api.ts            # Axios HTTP client with token-refresh interceptor
│   │   ├── auth.ts           # Auth tokens — persisted in Keychain/Keystore
│   │   ├── storage.ts        # Encrypted MMKV instance
│   │   ├── network.ts        # NetInfo monitoring + offline-queue flush
│   │   ├── notifications.ts  # FCM / Notifee push setup
│   │   ├── watchlist.ts      # Corridor watchlist + push alert subscription
│   │   ├── database.ts       # Placeholder local DB (SQLite migration pending)
│   │   ├── initialization.ts # App boot sequence
│   │   ├── biometricService.ts # Biometric availability + prompt
│   │   ├── secureKeyStore.ts # Stellar signing key, protected by biometrics
│   │   └── sep10.ts          # SEP-10 challenge/response authentication
│   ├── store/            # State management (Zustand)
│   ├── hooks/            # Custom React hooks
│   ├── utils/
│   │   └── logger.ts     # Shared logger — debug/info stripped in release
│   ├── types/            # TypeScript types
│   ├── config/           # App configuration (constants, network)
│   └── App.tsx           # Root component
└── package.json
```

## Key Dependencies

- **React Native**: Cross-platform framework
- **React Navigation**: Navigation library
- **TanStack Query**: Data fetching and caching
- **Zustand**: State management
- **Axios**: HTTP client
- **MMKV**: Fast encrypted local storage
- **React Native Keychain**: Hardware-backed secure credential storage (Keychain / Keystore)
- **Notifee**: Rich local notifications
- **Firebase Messaging**: FCM push notifications
- **Zod**: Runtime schema validation for notification payloads

## Development

### Running Tests

```bash
npm test
```

### Type Checking

```bash
npm run type-check
```

### Linting

```bash
npm run lint
```

## Network Switching

The app supports runtime network switching between testnet and mainnet:

1. Go to Settings
2. Tap "Current Network"
3. Select desired network
4. App will clear cache and reconnect

The choice is persisted (`@network_preference`) and restored at start-up.
`useAppStore().network` is the single source of truth: the API client picks
the base URL and `X-Stellar-Network` header from it per request, SEP-10 uses
its passphrase, React Query caches are reset on change, and the corridor and
anchor lists refetch and keep a separate offline cache per network.

## Search

The Search tab searches the corridors and anchors loaded from the API (same
data, offline cache and fallbacks as the Corridors and Anchors tabs) and
opens the matching detail screen. Deep link: `payraider://search`.

## Offline Mode

The app works offline with cached data:

- Cached data is marked with staleness indicators
- Write operations are queued in MMKV
- Watchlist add/remove changes are queued and replayed on reconnect
- Automatic sync when connection is restored

## Push Notifications & Corridor Watchlist

### Corridor watchlist

Users can watch payment corridors and receive push alerts on status changes.

```
Add corridor:    services/watchlist.ts → addToWatchlist('USDC:NGN', 'any_change')
Remove corridor: services/watchlist.ts → removeFromWatchlist('USDC:NGN')
```

Alert thresholds:
| Threshold | Trigger |
|---|---|
| `any_change` | Any health/status change |
| `down_only` | Corridor goes down or recovers |
| `health_below_50` | Health score drops below 50 % |

### Firebase setup

Configure Firebase for push notifications:

1. Add `google-services.json` (Android) to `android/app/`
2. Add `GoogleService-Info.plist` (iOS) to `ios/`
3. Set Firebase credentials in `.env`

### Token Lifecycle & Backend Targeting

- **Registration on Setup & Login**: When the user launches the app and grants notification permissions, or signs in (via SEP-10 or auth session), `mobile/src/services/notifications.ts` registers the device FCM token with the backend at `POST /api/v1/notifications/devices`.
- **Token Refresh**: The `onTokenRefresh` listener automatically re-registers new tokens with the backend when Firebase rotates them.
- **Deregistration on Logout**: When the user signs out (`clearAuthTokens`), the device token is deregistered via `DELETE /api/v1/notifications/devices/:device_token` to prevent alerts from reaching former sessions.

## Accessibility

[`mobile/docs/accessibility.md`](accessibility.md) has the rules for labels, text size
and contrast, the audit results, and the steps for a screen reader check.
`src/__tests__/accessibilityAudit.test.tsx` checks the rules in CI.

## Security

### Threat model

| Attack surface | Before | After (issue #2628) |
|---|---|---|
| AsyncStorage secrets | ❌ Readable on rooted/compromised devices | ✅ Migrated to Keychain/Keystore |
| expo-secure-store fallback (Android < API 23) | ❌ Fell back to SharedPreferences (cleartext) | ✅ `react-native-keychain` — hardware Keystore only |
| Source code token leakage | ❌ Hardcoded MMKV encryption key | ✅ Random 32-byte key stored in Keychain |
| Log leakage | ❌ `console.log` in production exposed tokens/state | ✅ `utils/logger.ts` strips debug/info in release |

### Storage summary

| Data type | Storage | Encrypted |
|---|---|---|
| Auth tokens (accessToken, refreshToken) | iOS Keychain / Android Keystore | ✅ Hardware-backed |
| MMKV encryption key | iOS Keychain / Android Keystore | ✅ Hardware-backed |
| User preferences, cache | MMKV | ✅ Random device key |
| API response cache | AsyncStorage | ❌ (non-secret cache data only) |

**NEVER** log `accessToken`, `refreshToken`, Stellar secret seeds (`S...`), or full PII.  Use `logger.warn`/`logger.error` with opaque status strings only.

## Building for Production

### iOS

```bash
cd ios
xcodebuild -workspace PayRaider.xcworkspace -scheme PayRaider -configuration Release
```

### Android

```bash
cd android
./gradlew assembleRelease
```

## Troubleshooting

### Metro bundler issues

```bash
npm start -- --reset-cache
```

### iOS build issues

```bash
cd ios
pod deintegrate
pod install
```

### Android build issues

```bash
cd android
./gradlew clean
```

## Contributing

See main repository CONTRIBUTING.md

## License

See main repository LICENSE
