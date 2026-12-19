// ─── Config ──────────────────────────────────────────────────────────────────

export interface PayRaiderConfig {
  /** API key for Bearer token auth */
  apiKey?: string;
  /** OAuth2 access token */
  accessToken?: string;
  /** Override base URL (default: https://api.payraider.io) */
  baseUrl?: string;
  /** Max retries on network errors and 429/502/503/504, idempotent methods only (default: 3) */
  maxRetries?: number;
  /** Base delay in ms for full-jitter backoff (default: 500) */
  retryDelay?: number;
  /** Cap on any single retry delay in ms; a longer Retry-After is not waited out (default: 30000) */
  maxRetryDelay?: number;
  /** Request timeout in ms (default: 30000) */
  timeout?: number;
}

// ─── SDK Initialization ────────────────────────────────────────────────────────

export interface SDKInitConfig extends PayRaiderConfig {
  /** Enable debug logging */
  debug?: boolean;
  /** Target network: mainnet or testnet */
  network?: "mainnet" | "testnet";
  /** Enable automatic retry */
  autoRetry?: boolean;
  /** Cache timeout in seconds (0 = no cache) */
  cacheTimeout?: number;
  /** Enable request/response logging */
  logRequests?: boolean;
}

export interface SDKInitContext {
  config: SDKInitConfig;
  isInitialized: boolean;
  isReactNative: boolean;
  environment: "browser" | "node" | "react-native";
  version: string;
}

export interface PlatformInfo {
  platform: string;
  environment: "browser" | "node" | "react-native";
  isReactNative: boolean;
  isBrowser: boolean;
  isNode: boolean;
}

// ─── Pagination ───────────────────────────────────────────────────────────────

export interface PaginationParams {
  /** Deprecated page number; prefer `cursor`. */
  page?: number;
  limit?: number;
  sort?: string;
  order?: "asc" | "desc";
  /** Opaque cursor from a previous response's `pagination.next_cursor`. */
  cursor?: string;
  /** Deprecated offset paging; prefer `cursor`. */
  offset?: number;
}

/** Mirrors the backend `PageMeta` envelope included in every list response. */
export interface PageMeta {
  limit: number;
  total: number | null;
  has_next: boolean;
  has_prev: boolean;
  next_cursor: string | null;
  prev_cursor: string | null;
  /** Deprecated; null for cursor-paged endpoints such as contract events. */
  offset: number | null;
  next_offset: number | null;
  prev_offset: number | null;
}

export interface PageLinks {
  self: string;
  next: string | null;
  prev: string | null;
}

export interface PaginatedResponse<T> {
  data: T[];
  pagination: PageMeta;
  links?: PageLinks;
}

// ─── Error ────────────────────────────────────────────────────────────────────

export interface ApiError {
  error: string;
  message: string;
  status: number;
  request_id?: string;
}

// ─── Anchors ──────────────────────────────────────────────────────────────────

export interface AnchorMetrics {
  total_transactions: number;
  success_rate: number;
  avg_transaction_time_ms: number;
  total_volume_usd: number;
}

export interface Anchor {
  id: string;
  name: string;
  account: string;
  domain?: string;
  status: string;
  metrics: AnchorMetrics;
}

// ─── Corridors ────────────────────────────────────────────────────────────────

export interface Corridor {
  source: string;
  destination: string;
  volume_usd: number;
  success_rate: number;
  avg_latency_ms: number;
}

export interface CorridorDetail extends Corridor {
  success_rate_history: Array<{ timestamp: string; value: number }>;
  latency_history: Array<{ timestamp: string; value: number }>;
  liquidity_history: Array<{ timestamp: string; value: number }>;
}

// ─── Prices ───────────────────────────────────────────────────────────────────

export interface Price {
  asset: string;
  price_usd: number;
  change_24h: number;
  updated_at: string;
}

export interface ConvertResult {
  from_asset: string;
  to_asset: string;
  amount: number;
  converted_amount: number;
  rate: number;
}

// ─── Cost Calculator ─────────────────────────────────────────────────────────

export interface CostEstimateRequest {
  /** Currency or asset code the sender pays in, e.g. "USDC". */
  source_currency: string;
  /** Currency or asset code the recipient receives, e.g. "NGN". */
  destination_currency: string;
  /** Amount in the source currency. */
  source_amount: number;
  /** Amount the recipient must receive, to report any shortfall. */
  destination_amount?: number;
}

export interface RouteFees {
  network_fee: number;
  bridge_fee: number;
  liquidity_fee: number;
}

export interface PaymentRoute {
  path: string[];
  total_cost: number;
  exchange_rate: number;
  fees: RouteFees;
  estimated_time_ms: number;
}

export interface CostEstimateResponse {
  routes: PaymentRoute[];
}

// ─── Preflight (pre-payment check) ───────────────────────────────────────────

export interface PreflightRequest {
  /** Asset the payment is sent in: a code ("USDC") or "CODE:ISSUER". */
  source_asset: string;
  /** Asset the recipient receives: a code ("NGN") or "CODE:ISSUER". */
  destination_asset: string;
  /** Payment size in USD. Omit to skip the liquidity check. */
  amount_usd?: number;
  /** Minimum acceptable success rate in percent (default 95). */
  min_success_rate?: number;
}

export type PreflightDecision = "proceed" | "caution" | "hold" | "unknown";
export type PreflightCheckStatus = "pass" | "warn" | "fail";

/** Machine-readable reason a preflight check did not pass. */
export type PreflightReasonCode =
  | "LOW_SUCCESS_RATE"
  | "THIN_LIQUIDITY"
  | "SMALL_SAMPLE"
  | "UNKNOWN_CORRIDOR";

export interface PreflightCheck {
  name: "success_rate" | "liquidity" | "sample_size" | "health_score";
  status: PreflightCheckStatus;
  detail: string;
  /** Present when the server reports a machine-readable reason. */
  code?: PreflightReasonCode;
}

export interface PreflightCorridor {
  id: string;
  source_asset: string;
  destination_asset: string;
  success_rate: number;
  total_attempts: number;
  successful_payments: number;
  failed_payments: number;
  average_latency_ms: number;
  median_latency_ms: number;
  p95_latency_ms: number;
  p99_latency_ms: number;
  liquidity_depth_usd: number;
  liquidity_volume_24h_usd: number;
  liquidity_trend: string;
  health_score: number;
  last_updated: string;
}

export interface PreflightResponse {
  decision: PreflightDecision;
  /** One-line summary suitable for showing to an operator. */
  summary: string;
  /** Corridor health score (0-100), or null when the corridor is unknown. */
  score: number | null;
  corridor: PreflightCorridor | null;
  checks: PreflightCheck[];
  /** Healthier corridors to the same destination asset, best first. */
  alternatives: PreflightCorridor[];
  evaluated_at: string;
}

export interface PreflightItemError {
  /** "INVALID_ASSET" | "INVALID_AMOUNT" | "INVALID_THRESHOLD" */
  code: string;
  message: string;
}

/** Outcome for one batch item. Exactly one of `result` and `error` is set. */
export interface PreflightBatchItem {
  /** Position of the item in the request. */
  index: number;
  result: PreflightResponse | null;
  error: PreflightItemError | null;
}

export interface PreflightBatchResponse {
  /** One entry per requested payment, in request order. */
  results: PreflightBatchItem[];
  /** Every item is scored against the same corridor snapshot. */
  evaluated_at: string;
}

// ─── Alerts ───────────────────────────────────────────────────────────────────

export interface AlertRule {
  id: string;
  name: string;
  condition: string;
  threshold: number;
  enabled: boolean;
  created_at: string;
}

export interface CreateAlertRuleRequest {
  name: string;
  condition: string;
  threshold: number;
}

// ─── Webhooks ─────────────────────────────────────────────────────────────────

export interface Webhook {
  id: string;
  url: string;
  events: string[];
  active: boolean;
  created_at: string;
}

export interface CreateWebhookRequest {
  url: string;
  events: string[];
}

// ─── API Keys ─────────────────────────────────────────────────────────────────

export interface ApiKey {
  id: string;
  name: string;
  prefix: string;
  created_at: string;
  last_used_at?: string;
}

export interface CreateApiKeyRequest {
  name: string;
}

export interface CreateApiKeyResponse extends ApiKey {
  key: string; // only returned on creation
}

// ─── Auth ─────────────────────────────────────────────────────────────────────

export interface LoginRequest {
  email: string;
  password: string;
}

export interface AuthTokens {
  access_token: string;
  refresh_token: string;
  expires_in: number;
}

// ─── Liquidity Pools ─────────────────────────────────────────────────────────

export interface LiquidityPool {
  id: string;
  assets: string[];
  total_value_usd: number;
  volume_24h_usd: number;
  fee_rate: number;
}

// ─── Transactions ─────────────────────────────────────────────────────────────

export interface Transaction {
  id: string;
  hash?: string;
  status: string;
  created_at: string;
}

export interface CreateTransactionRequest {
  envelope_xdr: string;
}

// ─── Network ──────────────────────────────────────────────────────────────────

export interface NetworkInfo {
  network: string;
  passphrase: string;
  horizon_url: string;
  rpc_url: string;
}

// ─── ML ───────────────────────────────────────────────────────────────────────

export interface PaymentPrediction {
  success_probability: number;
  risk_score: number;
  factors: Record<string, number>;
}

// ─── Governance ───────────────────────────────────────────────────────────────

export interface Proposal {
  id: string;
  title: string;
  description: string;
  status: string;
  votes_for: number;
  votes_against: number;
  created_at: string;
}

export interface CreateProposalRequest {
  title: string;
  description: string;
}

// ─── Asset Verification ───────────────────────────────────────────────────────

export interface VerifiedAsset {
  asset_code: string;
  asset_issuer: string;
  verified: boolean;
  verification_date?: string;
}

// ─── Contract Events ─────────────────────────────────────────────────────────

/** Indexed smart-contract event as returned by `/api/analytics/contract-events`. */
export interface ContractEvent {
  id: string;
  contract_id: string;
  event_type: string;
  epoch?: number | null;
  hash?: string | null;
  timestamp?: number | null;
  ledger: number;
  transaction_hash: string;
  created_at: string;
  verification_status?: string | null;
  op_index: number;
  event_index: number;
}

/** Query parameters accepted by the contract-events list endpoint. */
export interface ContractEventListParams {
  /** Page size; the backend clamps this to 1..=1000. */
  limit?: number;
  /** Opaque cursor from a previous response's `pagination.next_cursor`. */
  cursor?: string;
  event_type?: string;
  verification_status?: string;
  contract_ids?: string[];
}

// ─── Soroban Contract Types ───────────────────────────────────────────────

export interface ProposalStatus {
  tag: "Active" | "Passed" | "Failed" | "Executed";
}

export interface VoteChoice {
  tag: "For" | "Against" | "Abstain";
}

export interface GovernanceProposal {
  id: bigint;
  proposer: string; // Address
  title: string;
  target_contract: string; // Address
  new_wasm_hash: string; // BytesN<32> as hex string
  status: ProposalStatus;
  created_at: bigint;
  voting_ends_at: bigint;
}

export interface VoteTally {
  votes_for: bigint;
  votes_against: bigint;
  votes_abstain: bigint;
  total_voters: bigint;
}

export interface ParameterAction {
  tag: "SetAdmin" | "SetPaused";
  values: [string] | [boolean]; // Address or boolean
}

export interface PublicMetadata {
  name: string;
  version: string;
  author: string;
  description: string;
  repository: string;
  license: string;
}

export interface ContractInfo {
  metadata: PublicMetadata;
  initialized: boolean;
  admin: string | null; // Address or null
  total_proposals: bigint;
}

export interface Snapshot {
  hash: string; // BytesN<32> as hex string
  epoch: bigint;
  timestamp: bigint;
}

export interface SnapshotMetadata {
  epoch: bigint;
  timestamp: bigint;
  hash: string; // BytesN<32> as hex string
  submitter: string; // Address
  ledger_sequence: number;
  expires_at: bigint | null;
}
