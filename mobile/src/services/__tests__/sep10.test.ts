import {
  Account,
  Asset,
  Keypair,
  Memo,
  Operation,
  TransactionBuilder,
  WebAuth,
} from '@stellar/stellar-sdk';

import {
  getServerInfo,
  requestChallenge,
  signChallenge,
  signIn,
  verifyChallenge,
  logout,
  Sep10Error,
} from '../sep10';
import { apiClient } from '../api';
import { storeAuthTokens, clearAuthTokens } from '../auth';
import { withSigningKey } from '../secureKeyStore';
import { useAppStore } from '@store/appStore';

// ---------------------------------------------------------------------------
// Mocks
// ---------------------------------------------------------------------------

jest.mock('../api', () => ({
  apiClient: {
    get: jest.fn(),
    post: jest.fn(),
  },
}));

jest.mock('../auth', () => ({
  storeAuthTokens: jest.fn(),
  clearAuthTokens: jest.fn(),
}));

jest.mock('../secureKeyStore', () => ({ withSigningKey: jest.fn() }));

const mockWithSigningKey = withSigningKey as jest.Mock;
const mockGet = apiClient.get as jest.Mock;
const mockPost = apiClient.post as jest.Mock;
const mockStore = storeAuthTokens as jest.Mock;
const mockClear = clearAuthTokens as jest.Mock;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

const VALID_ACCOUNT = 'GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN';

const SERVER_INFO = {
  authentication_endpoint: '/api/sep10/auth',
  network_passphrase: 'Test SDF Network ; September 2015',
  signing_key: VALID_ACCOUNT,
  version: '1.0.0',
};

const CHALLENGE_RESPONSE = {
  transaction: 'base64encodedchallenge==',
  network_passphrase: 'Test SDF Network ; September 2015',
};

const VERIFICATION_RESPONSE = {
  token: 'session-token-abc',
  expires_in: 604800, // 7 days in seconds
};

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

beforeEach(() => {
  jest.clearAllMocks();
  mockStore.mockResolvedValue(undefined);
  mockClear.mockResolvedValue(undefined);
});

describe('getServerInfo', () => {
  it('returns server info on success', async () => {
    mockGet.mockResolvedValue(SERVER_INFO);

    const result = await getServerInfo();

    expect(mockGet).toHaveBeenCalledWith('/api/sep10/info');
    expect(result).toEqual(SERVER_INFO);
  });

  it('wraps API error in Sep10Error', async () => {
    mockGet.mockRejectedValue(makeAxiosError(500, 'Internal error'));

    await expect(getServerInfo()).rejects.toBeInstanceOf(Sep10Error);
    await expect(getServerInfo()).rejects.toMatchObject({
      status: 500,
    });
  });
});

describe('requestChallenge', () => {
  it('requests a challenge for a valid account', async () => {
    mockPost.mockResolvedValue(CHALLENGE_RESPONSE);

    const result = await requestChallenge({ account: VALID_ACCOUNT });

    expect(mockPost).toHaveBeenCalledWith('/api/sep10/auth', { account: VALID_ACCOUNT });
    expect(result).toEqual(CHALLENGE_RESPONSE);
  });

  it('throws Sep10Error immediately for invalid account format', async () => {
    await expect(
      requestChallenge({ account: 'INVALID' }),
    ).rejects.toBeInstanceOf(Sep10Error);

    // apiClient.post should not be called
    expect(mockPost).not.toHaveBeenCalled();
  });

  it('includes optional fields in the request body', async () => {
    mockPost.mockResolvedValue(CHALLENGE_RESPONSE);

    await requestChallenge({
      account: VALID_ACCOUNT,
      home_domain: 'payraider.com',
      client_domain: 'mobile.payraider.com',
      memo: '12345',
    });

    expect(mockPost).toHaveBeenCalledWith('/api/sep10/auth', {
      account: VALID_ACCOUNT,
      home_domain: 'payraider.com',
      client_domain: 'mobile.payraider.com',
      memo: '12345',
    });
  });

  it('wraps a 400 API error in Sep10Error with the server message', async () => {
    mockPost.mockRejectedValue(
      makeAxiosError(400, 'Challenge generation failed: Invalid home domain'),
    );

    const err = await requestChallenge({ account: VALID_ACCOUNT }).catch(e => e);
    expect(err).toBeInstanceOf(Sep10Error);
    expect(err.status).toBe(400);
    expect(err.message).toContain('Challenge generation failed');
  });

  it('wraps a rate-limit 429 error', async () => {
    mockPost.mockRejectedValue(makeAxiosError(429, 'Too many requests'));

    const err = await requestChallenge({ account: VALID_ACCOUNT }).catch(e => e);
    expect(err).toBeInstanceOf(Sep10Error);
    expect(err.status).toBe(429);
  });
});

describe('verifyChallenge', () => {
  it('posts the signed transaction and stores tokens on success', async () => {
    mockPost.mockResolvedValue(VERIFICATION_RESPONSE);
    const beforeCall = Date.now();

    const result = await verifyChallenge('signed-transaction==');

    expect(mockPost).toHaveBeenCalledWith('/api/sep10/verify', {
      transaction: 'signed-transaction==',
    });
    expect(result).toEqual(VERIFICATION_RESPONSE);

    // Tokens should have been persisted
    expect(mockStore).toHaveBeenCalledTimes(1);
    const storedTokens = mockStore.mock.calls[0][0];
    expect(storedTokens.accessToken).toBe(VERIFICATION_RESPONSE.token);
    expect(storedTokens.refreshToken).toBe('');
    expect(storedTokens.expiresAt).toBeGreaterThanOrEqual(
      beforeCall + VERIFICATION_RESPONSE.expires_in * 1000,
    );
  });

  it('throws Sep10Error for an empty transaction string', async () => {
    await expect(verifyChallenge('')).rejects.toBeInstanceOf(Sep10Error);
    expect(mockPost).not.toHaveBeenCalled();
  });

  it('wraps a 401 from the server in Sep10Error', async () => {
    mockPost.mockRejectedValue(makeAxiosError(401, 'Verification failed: bad signature'));

    const err = await verifyChallenge('signed==').catch(e => e);
    expect(err).toBeInstanceOf(Sep10Error);
    expect(err.status).toBe(401);
    expect(mockStore).not.toHaveBeenCalled();
  });

  it('wraps an expired challenge 401 in Sep10Error', async () => {
    mockPost.mockRejectedValue(
      makeAxiosError(401, 'Challenge transaction has expired'),
    );

    const err = await verifyChallenge('expired==').catch(e => e);
    expect(err).toBeInstanceOf(Sep10Error);
    expect(err.status).toBe(401);
  });
});

describe('signing a challenge', () => {
  const TESTNET = 'Test SDF Network ; September 2015';
  const MAINNET = 'Public Global Stellar Network ; September 2015';
  const HOME = 'payraider.com';
  const NOW = 1_800_000_010;

  // Test-only keys made from fixed bytes.
  const server = Keypair.fromRawEd25519Seed(new Uint8Array(32).fill(7) as Buffer);
  const client = Keypair.fromRawEd25519Seed(new Uint8Array(32).fill(9) as Buffer);
  const other = Keypair.fromRawEd25519Seed(new Uint8Array(32).fill(3) as Buffer);

  // Made by `build_challenge` in backend/src/auth/sep10_simple.rs with the keys
  // above. Valid from 1800000000 for 300 seconds.
  const FIXTURE =
    'AAAAAgAAAADqSmxj4pxSCr71UHsTLsX5lUd2rr6+e5JCHuppFEbSLAAAAMgAAAAAAAAAAAAAAAEAAAAAa0nSAAAAAABrSdMsAAAAAAAAAAIAAAABAAAAAP0XJDhaoMdbZPt4zWAvodmR/ev3axPFjtcC6sg16fYYAAAACgAAABJwYXlyYWlkZXIuY29tIGF1dGgAAAAAAAEAAABAQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRgAAAAEAAAAA6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iwAAAAKAAAAD3dlYl9hdXRoX2RvbWFpbgAAAAABAAAADXBheXJhaWRlci5jb20AAAAAAAAAAAAAARRG0iwAAABABgK1Xzk4w05OxyolbHnWoxLuCYLKvkSNvpVj6K355jOI6K1htGrVDmV3Wn95uSuyMdK6KZ+OcEZwvRnS8TmHAA==';

  const challenge = (transaction = FIXTURE, network_passphrase = TESTNET) => ({
    transaction,
    network_passphrase,
  });
  const sign = (c = challenge(), account = client.publicKey()) =>
    signChallenge(c, account, server.publicKey());

  /** A challenge-shaped transaction signed by the server, with one part changed. */
  const serverSigned = (sequence: string, operation: ReturnType<typeof Operation.payment>) => {
    const tx = new TransactionBuilder(new Account(server.publicKey(), sequence), {
      fee: '100',
      networkPassphrase: TESTNET,
      timebounds: { minTime: NOW - 10, maxTime: NOW + 290 },
      memo: Memo.none(),
    })
      .addOperation(operation)
      .build();
    tx.sign(server);
    return tx.toXDR();
  };

  beforeEach(() => {
    jest.spyOn(Date, 'now').mockReturnValue(NOW * 1000);
    useAppStore.setState({ network: 'testnet' });
    mockWithSigningKey.mockImplementation(async use => use(client));
  });

  afterEach(() => {
    jest.restoreAllMocks();
  });

  it('signs the backend challenge so that both signatures verify', async () => {
    const signed = await sign();

    expect(
      WebAuth.verifyChallengeTxSigners(
        signed,
        server.publicKey(),
        TESTNET,
        [client.publicKey()],
        HOME,
        HOME,
      ),
    ).toEqual([client.publicKey()]);
  });

  // Each of these must fail before the user is asked for biometrics.
  it.each<[string, () => Promise<string>, RegExp]>([
    ['the server reports another network', () => sign(challenge(FIXTURE, MAINNET)), /different Stellar network/],
    [
      'the app is on another network than the one signed for',
      () => {
        useAppStore.setState({ network: 'mainnet' });
        return sign(challenge(FIXTURE, MAINNET));
      },
      /not signed by server/,
    ],
    ['it was signed by another server', () => signChallenge(challenge(), client.publicKey(), other.publicKey()), /source account/],
    ['it was issued to another account', () => sign(challenge(), other.publicKey()), /different account/],
    [
      'it has expired',
      () => {
        jest.spyOn(Date, 'now').mockReturnValue((NOW + 3600) * 1000);
        return sign();
      },
      /expired/,
    ],
    [
      'it is for another home domain',
      () =>
        sign(
          challenge(
            WebAuth.buildChallengeTx(server, client.publicKey(), 'evil.example', 300, TESTNET, HOME),
          ),
        ),
      /home domain/,
    ],
    [
      'it is a payment in disguise',
      () =>
        sign(
          challenge(
            serverSigned(
              '-1',
              Operation.payment({
                source: client.publicKey(),
                destination: other.publicKey(),
                asset: Asset.native(),
                amount: '100',
              }),
            ),
          ),
        ),
      /manageData/,
    ],
    [
      'it could be submitted to the network',
      () =>
        sign(
          challenge(
            serverSigned(
              '41',
              Operation.manageData({
                source: client.publicKey(),
                name: `${HOME} auth`,
                value: 'x'.repeat(64),
              }),
            ),
          ),
        ),
      /sequence number should be zero/,
    ],
    ['it is not a transaction', () => sign(challenge('not-xdr')), /unable to deserialize/],
  ])('refuses without prompting when %s', async (_name, run, message) => {
    const error = await run().catch(e => e);

    expect(error).toBeInstanceOf(Sep10Error);
    expect(error.message).toMatch(message);
    expect(mockWithSigningKey).not.toHaveBeenCalled();
  });

  it('refuses to sign with a key for another account', async () => {
    mockWithSigningKey.mockImplementation(async use => use(other));
    await expect(sign()).rejects.toThrow(/different account/);
  });

  it('signs in: requests, signs, verifies and stores the session', async () => {
    mockGet.mockResolvedValue({ ...SERVER_INFO, signing_key: server.publicKey() });
    mockPost.mockResolvedValueOnce(challenge()).mockResolvedValueOnce(VERIFICATION_RESPONSE);

    await expect(signIn(client.publicKey())).resolves.toEqual(VERIFICATION_RESPONSE);

    expect(mockPost).toHaveBeenNthCalledWith(1, '/api/sep10/auth', {
      account: client.publicKey(),
      home_domain: HOME,
    });
    expect(mockPost).toHaveBeenNthCalledWith(2, '/api/sep10/verify', {
      transaction: await sign(),
    });
    expect(mockStore).toHaveBeenCalledTimes(1);
  });

  it('sends nothing to /verify when the user cancels the prompt', async () => {
    mockGet.mockResolvedValue({ ...SERVER_INFO, signing_key: server.publicKey() });
    mockPost.mockResolvedValueOnce(challenge());
    mockWithSigningKey.mockRejectedValue(new Error('User canceled'));

    await expect(signIn(client.publicKey())).rejects.toThrow('User canceled');

    expect(mockPost).toHaveBeenCalledTimes(1);
    expect(mockStore).not.toHaveBeenCalled();
  });
});

describe('logout', () => {
  it('calls server logout and clears local tokens', async () => {
    mockPost.mockResolvedValue({});

    await logout();

    expect(mockPost).toHaveBeenCalledWith('/api/sep10/logout', {});
    expect(mockClear).toHaveBeenCalledTimes(1);
  });

  it('clears local tokens even if the server request fails', async () => {
    mockPost.mockRejectedValue(new Error('network error'));

    // Should not throw
    await expect(logout()).resolves.toBeUndefined();
    // Local clear must still run
    expect(mockClear).toHaveBeenCalledTimes(1);
  });
});

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeAxiosError(status: number, serverMessage: string) {
  const err = new Error(serverMessage) as Error & {
    response?: { status: number; data: { error: string } };
  };
  err.response = { status, data: { error: serverMessage } };
  return err;
}
