import { z } from 'zod';

/**
 * Stellar address validation helpers.
 *
 * G... = public key (ed25519, StrKey encoded)
 * M... = muxed account (M... address)
 */

const BASE32_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';

function isBase32(value: string): boolean {
  if (value.length === 0) return false;
  for (const char of value) {
    if (!BASE32_ALPHABET.includes(char)) return false;
  }
  return true;
}

/**
 * Validate a Stellar public key (G...) or muxed account (M...) address.
 *
 * G addresses are 56 chars (1 version byte + 32 key bytes + 4 CRC bytes,
 * base32 encoded). M addresses are 69 chars (2 version bytes + 32 key bytes
 * + 8 id bytes + 4 CRC bytes).
 */
export function isValidStellarAddress(address: string): boolean {
  if (typeof address !== 'string') return false;
  const trimmed = address.trim();
  if (trimmed.length === 0) return false;

  if (trimmed.startsWith('G')) {
    return trimmed.length === 56 && isBase32(trimmed);
  }

  if (trimmed.startsWith('M')) {
    return trimmed.length === 69 && isBase32(trimmed);
  }

  return false;
}

export function isValidPublicKey(address: string): boolean {
  if (typeof address !== 'string') return false;
  const trimmed = address.trim();
  return trimmed.startsWith('G') && trimmed.length === 56 && isBase32(trimmed);
}

export function isValidMuxedAddress(address: string): boolean {
  if (typeof address !== 'string') return false;
  const trimmed = address.trim();
  return trimmed.startsWith('M') && trimmed.length === 69 && isBase32(trimmed);
}

/** Zod schema for a Stellar G/M address. */
export const stellarAddressSchema = z
  .string()
  .trim()
  .min(1, 'Address is required')
  .refine(isValidStellarAddress, {
    message: 'Enter a valid Stellar address (G... or M...)',
  });

/** Zod schema for an HTTPS anchor URL. */
export const httpsUrlSchema = z
  .string()
  .trim()
  .min(1, 'URL is required')
  .refine(
    (value) => {
      try {
        const url = new URL(value);
        return url.protocol === 'https:' && url.hostname.length > 0;
      } catch {
        return false;
      }
    },
    { message: 'Enter a valid HTTPS URL' },
  );

/** Zod schema for a positive numeric amount. */
export const positiveAmountSchema = z
  .string()
  .trim()
  .min(1, 'Amount is required')
  .refine(
    (value) => {
      const num = Number(value);
      return Number.isFinite(num) && num > 0;
    },
    { message: 'Enter a positive amount' },
  );
