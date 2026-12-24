/**
 * Storage for the Stellar key that signs SEP-10 challenges.
 *
 * The secret seed lives in the device keychain behind biometrics. The operating
 * system, not this app, decides when to release it, and drops it if the enrolled
 * biometrics change. See docs/security/MOBILE_SEP10_KEY_STORAGE.md.
 *
 * Never log the seed or keep it in state: read it, sign, and let it go.
 */
import * as Keychain from 'react-native-keychain';
import { Keypair, StrKey } from '@stellar/stellar-sdk';

import { STORAGE_KEYS } from '@config/constants';
import { storage } from './storage';

const SERVICE = 'com.payraider.sep10.signing';

/**
 * Save a Stellar secret seed for signing in.
 *
 * @param seed - Secret seed (`S...`).
 * @returns The public key (`G...`) of the saved account.
 * @throws When the seed is not valid or the device cannot protect it.
 */
export async function storeSigningSeed(seed: string): Promise<string> {
  const secret = seed.trim();
  if (!StrKey.isValidEd25519SecretSeed(secret)) {
    throw new Error('This is not a valid Stellar secret key.');
  }
  const account = Keypair.fromSecret(secret).publicKey();

  const saved = await Keychain.setGenericPassword(account, secret, {
    service: SERVICE,
    accessible: Keychain.ACCESSIBLE.WHEN_PASSCODE_SET_THIS_DEVICE_ONLY,
    accessControl: Keychain.ACCESS_CONTROL.BIOMETRY_CURRENT_SET,
    securityLevel: Keychain.SECURITY_LEVEL.SECURE_HARDWARE,
  });
  if (!saved) {
    throw new Error('The key could not be saved on this device.');
  }

  // Only the public key is kept outside the keychain, so the app can show the
  // account and request a challenge without a biometric prompt.
  storage.set(STORAGE_KEYS.SEP10_ACCOUNT, account);
  return account;
}

/** Public key of the saved signing account, or `null`. Does not prompt. */
export function getSigningAccount(): string | null {
  try {
    return storage.getString(STORAGE_KEYS.SEP10_ACCOUNT) ?? null;
  } catch {
    // Storage is not ready. The login screen must still open.
    return null;
  }
}

/**
 * Unlock the signing key with a biometric prompt and pass it to `run`.
 *
 * @returns Whatever `run` returns.
 * @throws When the user cancels or the key is no longer available.
 */
export async function withSigningKey<T>(run: (key: Keypair) => T): Promise<T> {
  const item = await Keychain.getGenericPassword({
    service: SERVICE,
    accessControl: Keychain.ACCESS_CONTROL.BIOMETRY_CURRENT_SET,
    authenticationPrompt: { title: 'Sign in to PayRaider', cancel: 'Cancel' },
  });
  if (!item) {
    throw new Error('Your Stellar key is no longer on this device. Add it again.');
  }
  return run(Keypair.fromSecret(item.password));
}

/** Delete the signing key and the saved account. */
export async function wipeSigningKey(): Promise<void> {
  await Keychain.resetGenericPassword({ service: SERVICE });
  storage.delete(STORAGE_KEYS.SEP10_ACCOUNT);
}
