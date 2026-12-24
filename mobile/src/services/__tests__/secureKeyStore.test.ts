import AsyncStorage from '@react-native-async-storage/async-storage';
import * as Keychain from 'react-native-keychain';
import { Keypair } from '@stellar/stellar-sdk';

import {
  getSigningAccount,
  storeSigningSeed,
  wipeSigningKey,
  withSigningKey,
} from '../secureKeyStore';
import { storage } from '../storage';

jest.mock('react-native-keychain', () => ({
  setGenericPassword: jest.fn(),
  getGenericPassword: jest.fn(),
  resetGenericPassword: jest.fn(),
  ACCESSIBLE: { WHEN_PASSCODE_SET_THIS_DEVICE_ONLY: 'passcode-this-device' },
  ACCESS_CONTROL: { BIOMETRY_CURRENT_SET: 'current-biometrics' },
  SECURITY_LEVEL: { SECURE_HARDWARE: 'hardware' },
}));

jest.mock('../storage', () => {
  const values = new Map<string, string>();
  return {
    storage: {
      set: jest.fn((key: string, value: string) => values.set(key, value)),
      getString: jest.fn((key: string) => values.get(key)),
      delete: jest.fn((key: string) => values.delete(key)),
    },
  };
});

const mockSet = Keychain.setGenericPassword as jest.Mock;
const mockGet = Keychain.getGenericPassword as jest.Mock;
const mockReset = Keychain.resetGenericPassword as jest.Mock;

const SERVICE = 'com.payraider.sep10.signing';
const key = Keypair.fromRawEd25519Seed(new Uint8Array(32).fill(9) as Buffer);

describe('secureKeyStore', () => {
  beforeEach(async () => {
    jest.clearAllMocks();
    mockSet.mockResolvedValue({ service: SERVICE, storage: 'keychain' });
    await wipeSigningKey();
  });

  it('saves the seed behind current biometrics, on this device only', async () => {
    await expect(storeSigningSeed(` ${key.secret()} `)).resolves.toBe(key.publicKey());

    expect(mockSet).toHaveBeenCalledWith(key.publicKey(), key.secret(), {
      service: SERVICE,
      accessible: 'passcode-this-device',
      accessControl: 'current-biometrics',
      securityLevel: 'hardware',
    });
    expect(getSigningAccount()).toBe(key.publicKey());
  });

  it('keeps the seed out of MMKV and AsyncStorage', async () => {
    await storeSigningSeed(key.secret());

    const writes = JSON.stringify([
      (storage.set as jest.Mock).mock.calls,
      (AsyncStorage.setItem as jest.Mock).mock.calls,
    ]);
    expect(writes).toContain(key.publicKey());
    expect(writes).not.toContain(key.secret());
  });

  it.each(['', 'not a key', key.publicKey()])('rejects an invalid seed: "%s"', async seed => {
    await expect(storeSigningSeed(seed)).rejects.toThrow('not a valid Stellar secret key');
    expect(mockSet).not.toHaveBeenCalled();
  });

  it('does not remember the account when the keychain refuses to save', async () => {
    mockSet.mockResolvedValue(false);
    await expect(storeSigningSeed(key.secret())).rejects.toThrow('could not be saved');
    expect(getSigningAccount()).toBeNull();
  });

  it('unlocks the key with a prompt', async () => {
    mockGet.mockResolvedValue({ username: key.publicKey(), password: key.secret() });

    await expect(withSigningKey(k => k.publicKey())).resolves.toBe(key.publicKey());
    expect(mockGet).toHaveBeenCalledWith(
      expect.objectContaining({
        service: SERVICE,
        accessControl: 'current-biometrics',
        authenticationPrompt: expect.objectContaining({ title: 'Sign in to PayRaider' }),
      }),
    );
  });

  it('does not run the callback when the key is gone or the prompt is cancelled', async () => {
    const use = jest.fn();
    mockGet.mockResolvedValueOnce(false);
    await expect(withSigningKey(use)).rejects.toThrow('no longer on this device');
    mockGet.mockRejectedValueOnce(new Error('User canceled'));
    await expect(withSigningKey(use)).rejects.toThrow('User canceled');
    expect(use).not.toHaveBeenCalled();
  });

  it('wipes the key and the account', async () => {
    await storeSigningSeed(key.secret());
    await wipeSigningKey();
    expect(mockReset).toHaveBeenLastCalledWith({ service: SERVICE });
    expect(getSigningAccount()).toBeNull();
  });
});
