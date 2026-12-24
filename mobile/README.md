# Mobile

React Native app for PayRaider payment analytics (iOS and Android).

## Quick start

```bash
npm install
cd ios && pod install && cd ..
cp .env.example .env
npm run ios        # or: npm run android
npm test
npm run type-check
```

For Stellar (SEP-10) sign-in, set `SEP10_HOME_DOMAIN` (and `SEP10_WEB_AUTH_DOMAIN` if the backend sets it) to the same values as the backend.

## Documentation

- [Developer guide](docs/GUIDE.md) — current status, features, project structure, network switching, offline mode, push notifications, security, production builds and troubleshooting
- [Offline sync](docs/OFFLINE_SYNC.md)
- [Accessibility](docs/accessibility.md)
- [SEP-10 key storage](../docs/security/MOBILE_SEP10_KEY_STORAGE.md)
