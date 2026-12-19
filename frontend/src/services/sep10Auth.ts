import {
  Transaction,
  Operation,
} from '@stellar/stellar-sdk';
import { signTransaction } from '@stellar/freighter-api';
import { logger } from '@/lib/logger';

import { config } from '@/config';

const API_BASE_URL = config.apiUrl;

export interface ChallengeRequest {
  account: string;
  home_domain?: string;
  client_domain?: string;
  memo?: string;
}

export interface ChallengeResponse {
  /** SEP-10 challenge transaction (base64 XDR), signed by the server. */
  transaction: string;
  network_passphrase: string;
}

export interface VerificationRequest {
  /** The challenge transaction with the client's signature added. */
  transaction: string;
}

export interface VerificationResponse {
  token: string;
  expires_in: number;
}

export interface Sep10Info {
  authentication_endpoint: string;
  network_passphrase: string;
  signing_key: string;
  version: string;
}

interface FreighterApi {
  getPublicKey(): Promise<string>;
  signTransaction(
    xdr: string,
    opts: { network: string; networkPassphrase: string; accountToSign: string },
  ): Promise<string>;
}

interface AlbedoApi {
  publicKey(opts: Record<string, unknown>): Promise<{ pubkey: string }>;
  tx(opts: {
    xdr: string;
    network: string;
    pubkey: string;
  }): Promise<{ signed_envelope_xdr: string }>;
}

interface XBullSDKApi {
  signTransaction(opts: {
    xdr: string;
    network: string;
    publicKey: string;
  }): Promise<string>;
}

interface RabetApi {
  connect(): Promise<{ publicKey: string }>;
  sign(xdr: string, network: string): Promise<{ xdr: string }>;
}

declare global {
  interface Window {
    freighter?: FreighterApi;
    albedo?: AlbedoApi;
    xBullSDK?: XBullSDKApi;
    rabet?: RabetApi;
  }
}

/**
 * SEP-10 Authentication Service
 * Implements Stellar Web Authentication protocol
 */
export class Sep10AuthService {
  private apiBaseUrl: string;

  constructor(apiBaseUrl: string = API_BASE_URL) {
    this.apiBaseUrl = apiBaseUrl;
  }

  /**
   * Get SEP-10 server information
   */
  async getInfo(): Promise<Sep10Info> {
    const response = await fetch(`${this.apiBaseUrl}/api/sep10/info`);
    if (!response.ok) {
      throw new Error("Failed to fetch SEP-10 info");
    }
    return response.json();
  }

  /**
   * Request a challenge transaction from the server
   */
  async requestChallenge(
    request: ChallengeRequest,
  ): Promise<ChallengeResponse> {
    const response = await fetch(`${this.apiBaseUrl}/api/sep10/auth`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
      },
      body: JSON.stringify(request),
    });

    if (!response.ok) {
      const error = await response.json();
      throw new Error(error.error || "Failed to request challenge");
    }

    return response.json();
  }

  /**
   * Sign the SEP-10 challenge transaction with the account's key and return
   * the signed envelope XDR. The challenge is a standard SEP-10 transaction
   * (server-signed, sequence 0, ManageData ops), so any wallet's
   * signTransaction works; Freighter is used here.
   */
  async signChallenge(
    challengeXdr: string,
    networkPassphrase: string,
    publicKey: string,
  ): Promise<string> {
    const result = await signTransaction(challengeXdr, {
      networkPassphrase,
      address: publicKey,
    });

    if (result.error || !result.signedTxXdr) {
      logger.error("Freighter signing failed:", result.error);
      throw new Error(
        result.error?.message ||
          "Could not sign the login challenge. Install or unlock the Freighter wallet and try again.",
      );
    }

    if (result.signerAddress && result.signerAddress !== publicKey) {
      throw new Error("The wallet signed with a different account than the one requested.");
    }

    return result.signedTxXdr;
  }

  /**
   * Submit the signed challenge transaction to the server
   */
  async verifyChallenge(signedChallengeXdr: string): Promise<VerificationResponse> {
    const response = await fetch(`${this.apiBaseUrl}/api/sep10/verify`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        transaction: signedChallengeXdr,
      } satisfies VerificationRequest),
    });

    if (!response.ok) {
      const error = await response.json();
      throw new Error(error.error || "Failed to verify challenge");
    }

    return response.json();
  }

  /**
   * Complete SEP-10 authentication flow
   * This is the main method to authenticate a user
   */
  async authenticate(
    publicKey: string,
    options?: {
      homeDomain?: string;
      clientDomain?: string;
      memo?: string;
    },
  ): Promise<VerificationResponse> {
    // Step 1: Get server info
    const info = await this.getInfo();

    // Step 2: Request challenge
    const challengeRequest: ChallengeRequest = {
      account: publicKey,
      home_domain: options?.homeDomain,
      client_domain: options?.clientDomain,
      memo: options?.memo,
    };

    const challengeResponse = await this.requestChallenge(challengeRequest);

    // Step 3: Check the challenge really is a SEP-10 challenge from this
    // server before asking the wallet to sign it.
    if (
      options?.homeDomain &&
      !this.validateChallengeTransaction(
        challengeResponse.transaction,
        info.signing_key,
        challengeResponse.network_passphrase,
        options.homeDomain,
        publicKey,
      )
    ) {
      throw new Error("The server returned an invalid SEP-10 challenge.");
    }

    // Step 4: Sign challenge transaction with wallet
    const signedChallenge = await this.signChallenge(
      challengeResponse.transaction,
      challengeResponse.network_passphrase,
      publicKey,
    );

    // Step 5: Submit the signed challenge
    const verificationResponse = await this.verifyChallenge(signedChallenge);

    return verificationResponse;
  }

  /**
   * Logout and invalidate session
   */
  async logout(token: string): Promise<void> {
    const response = await fetch(`${this.apiBaseUrl}/api/sep10/logout`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      },
    });

    if (!response.ok) {
      const error = await response.json();
      throw new Error(error.error || "Failed to logout");
    }
  }

  /**
   * Validate a transaction is a valid SEP-10 challenge
   * This is a client-side validation before signing
   */
  validateChallengeTransaction(
    challengeXdr: string,
    serverPublicKey: string,
    networkPassphrase: string,
    homeDomain: string,
    clientPublicKey: string,
  ): boolean {
    try {
      const transaction = new Transaction(challengeXdr, networkPassphrase);

      // Check source account is server
      if (transaction.source !== serverPublicKey) {
        logger.error("Invalid source account");
        return false;
      }

      // Check sequence number is 0
      if (transaction.sequence !== "0") {
        logger.error("Invalid sequence number");
        return false;
      }

      // Check time bounds exist
      if (!transaction.timeBounds) {
        logger.error("Missing time bounds");
        return false;
      }

      // Check time bounds are valid
      const now = Math.floor(Date.now() / 1000);
      if (
        now < parseInt(transaction.timeBounds.minTime) ||
        now > parseInt(transaction.timeBounds.maxTime)
      ) {
        logger.error("Transaction expired or not yet valid");
        return false;
      }

      // Check first operation is ManageData
      if (transaction.operations.length === 0) {
        logger.error("No operations found");
        return false;
      }

      const firstOp = transaction.operations[0];
      if (firstOp.type !== "manageData") {
        logger.error("First operation must be ManageData");
        return false;
      }

      // Check operation source is client
      const manageDataOp = firstOp as Operation.ManageData;
      if (manageDataOp.source !== clientPublicKey) {
        logger.error("Invalid operation source");
        return false;
      }

      // Check data name contains home domain
      if (!manageDataOp.name.includes(homeDomain)) {
        logger.error("Invalid data name");
        return false;
      }

      return true;
    } catch (error) {
      logger.error("Challenge validation error:", error);
      return false;
    }
  }
}

// Export singleton instance
export const sep10AuthService = new Sep10AuthService();
