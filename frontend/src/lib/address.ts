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

// ── Legacy helpers (G/M display + validation messages) ──────────────────────

export const G_ADDRESS_LEN = 56;
export const MUXED_ADDRESS_LEN = 69;

/**
 * Returns true if the string is a Stellar muxed account (M-address).
 * M-addresses are 69 characters and start with 'M'.
 */
export function isMuxedAddress(addr: string): boolean {
  if (!addr || typeof addr !== "string") return false;
  const s = addr.trim();
  return (
    s.length === MUXED_ADDRESS_LEN &&
    s.startsWith("M") &&
    /^[A-Z0-9]+$/.test(s)
  );
}

/**
 * Returns true if the string is a Stellar public key (G-address).
 * G-addresses are 56 characters and start with 'G'.
 */
export function isGAddress(addr: string): boolean {
  if (!addr || typeof addr !== "string") return false;
  const s = addr.trim();
  return s.length === G_ADDRESS_LEN && s.startsWith("G") && /^[A-Z0-9]+$/.test(s);
}

/**
 * Returns true if the string is a valid Stellar account address (G or M).
 */
export function isStellarAccountAddress(addr: string): boolean {
  return isGAddress(addr) || isMuxedAddress(addr);
}

/**
 * Truncate an address for display (G or M).
 * G: 56 chars -> "GXXX...XXX"
 * M: 69 chars -> "MXXX...XXX"
 */
export function formatAddressShort(
  address: string,
  startChars = 8,
  endChars = 8
): string {
  if (!address) return "";
  const s = address.trim();
  if (s.length <= startChars + endChars) return s;
  return `${s.slice(0, startChars)}...${s.slice(-endChars)}`;
}

/**
 * Format address for display: short by default, with optional full on hover/tooltip.
 * Use formatAddressShort for consistent truncation of G and M addresses.
 */
export function formatAddress(
  address: string,
  options?: { short?: boolean; maxLength?: number }
): string {
  if (!address) return "";
  const s = address.trim();
  if (options?.short ?? true) {
    const max = options?.maxLength ?? 20;
    if (s.length <= max) return s;
    return formatAddressShort(s, 6, 6);
  }
  return s;
}

/**
 * Validation message for address inputs (anchors, account lookups).
 */
export function getAddressValidationError(addr: string): string | null {
  const s = addr?.trim() ?? "";
  if (!s) return "Address is required.";
  if (isGAddress(s)) return null;
  if (isMuxedAddress(s)) return null;
  if (s.startsWith("G"))
    return "Invalid G-address: must be 56 characters (A-Z, 0-9).";
  if (s.startsWith("M"))
    return "Invalid M-address: must be 69 characters (muxed account).";
  return "Invalid address: must start with G (account) or M (muxed account).";
}
