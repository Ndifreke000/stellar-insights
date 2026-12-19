"use client";
import { logger } from "@/lib/logger";
import React, { useState } from "react";
import { TransactionBuilder } from "@/components/transactions/TransactionBuilder";
import {
  SignatureCollector,
  Signature,
} from "@/components/transactions/SignatureCollector";
import { Hexagon, ArrowLeft } from "lucide-react";
import { Link } from "@/i18n/navigation";
import { useWallet } from "@/components/lib/wallet-context";
import { config } from "@/config";

/** Backend API root, e.g. http://localhost:8080 (without a trailing /api). */
const API_ROOT = config.apiUrl.replace(/\/api\/?$/, "").replace(/\/$/, "");

/** Read the server's error message, falling back to the status text. */
async function errorMessage(res: Response): Promise<string> {
  const text = await res.text();
  return text || res.statusText;
}

/**
 * Decode a base64 XDR envelope into a human-readable preview.
 *
 * The backend exposes a decode endpoint; if it is unavailable we fall back to
 * showing the raw XDR so the user can still inspect what they are about to
 * sign. The preview is always derived from the exact XDR that will be signed.
 */
async function decodeXdrPreview(
  xdr: string,
  authHeaders: Record<string, string>,
): Promise<{ operations: string[]; network: string; fee: string; destination: string } | null> {
  try {
    const res = await fetch(`${API_ROOT}/api/transactions/decode`, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...authHeaders },
      body: JSON.stringify({ xdr }),
    });
    if (!res.ok) return null;
    const data = await res.json();
    return {
      operations: Array.isArray(data.operations) ? data.operations : [],
      network: data.network ?? config.network ?? "unknown",
      fee: data.fee ?? "unknown",
      destination: data.destination ?? "unknown",
    };
  } catch {
    return null;
  }
}

export default function TransactionsBuilderPage() {
  // Every transactions endpoint needs the wallet's SEP-10 session, and the
  // transaction's source must be that wallet.
  const { address, authToken } = useWallet();
  const authHeaders = (): Record<string, string> =>
    authToken ? { Authorization: `Bearer ${authToken}` } : {};
  const [transactionId, setTransactionId] = useState<string | null>(null);
  const [xdr, setXdr] = useState<string | null>(null);
  const [requiredSignatures, setRequiredSignatures] = useState(1);
  const [_loading, setLoading] = useState(false);
  const [preview, setPreview] = useState<{
    operations: string[];
    network: string;
    fee: string;
    destination: string;
  } | null>(null);
  const [confirmed, setConfirmed] = useState(false);

  const handleXdrGenerated = async (
    generatedXdr: string,
    requiredSigs: number,
  ) => {
    try {
      if (!address || !authToken) {
        throw new Error("Connect and sign in with your wallet first.");
      }
      setLoading(true);
      const res = await fetch(`${API_ROOT}/api/transactions`, {
        method: "POST",
        headers: { "Content-Type": "application/json", ...authHeaders() },
        body: JSON.stringify({
          source_account: address,
          xdr: generatedXdr,
          required_signatures: requiredSigs,
        }),
      });

      if (!res.ok) {
        throw new Error(await errorMessage(res));
      }

      const data = await res.json();
      const decoded = await decodeXdrPreview(generatedXdr, authHeaders());
      setTransactionId(data.id);
      setXdr(generatedXdr);
      setRequiredSignatures(requiredSigs);
      setPreview(decoded);
      setConfirmed(false);
    } catch (err) {
      logger.error(err as string);
      alert("Error creating transaction: " + err);
    } finally {
      setLoading(false);
    }
  };

  const handleSignatureAdded = async (txId: string, sig: Signature) => {
    const res = await fetch(`${API_ROOT}/api/transactions/${txId}/signatures`, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...authHeaders() },
      body: JSON.stringify({
        signer: sig.signer,
        signature: sig.signature,
      }),
    });

    if (!res.ok) {
      throw new Error(await errorMessage(res));
    }
  };

  const handleSubmitTransaction = async (txId: string) => {
    const res = await fetch(`${API_ROOT}/api/transactions/${txId}/submit`, {
      method: "POST",
      headers: authHeaders(),
    });

    if (!res.ok) {
      throw new Error(await errorMessage(res));
    }
  };

  return (
    <div className="min-h-screen bg-slate-950 p-6 md:p-12 text-slate-200 font-sans">
      <div className="max-w-4xl mx-auto space-y-8">
        {/* Header Section */}
        <div className="flex flex-col mb-10">
          <Link
            href="/transactions"
            className="inline-flex items-center gap-1.5 text-xs font-mono text-slate-400 hover:text-indigo-300 mb-4 w-fit transition-colors"
          >
            <ArrowLeft className="w-3.5 h-3.5" aria-hidden="true" />
            Back to Live Transactions
          </Link>
          <div className="flex items-center gap-3 mb-2">
            <div className="p-2.5 rounded-xl bg-gradient-to-br from-indigo-500/20 to-purple-500/20 border border-indigo-500/20">
              <Hexagon className="w-6 h-6 text-indigo-400" />
            </div>
            <h1 className="text-3xl font-extrabold tracking-tight text-white">
              Multi-Sig Workflows
            </h1>
          </div>
          <p className="text-slate-400 text-sm md:text-base max-w-2xl">
            Build and authorize operations required for institutional anchors
            securely. Generate your transactions, collect signatures
            sequentially, and submit when perfectly aligned.
          </p>
        </div>

        {/* Builder / Collector Toggle */}
        <div className="flex flex-col items-center justify-center w-full mt-10">
          {!transactionId ? (
            <TransactionBuilder onXdrGenerated={handleXdrGenerated} />
          ) : (
            <div className="w-full flex justify-center animate-in fade-in slide-in-from-bottom-4 duration-700">
              {!confirmed ? (
                <div className="w-full max-w-2xl rounded-xl border border-amber-500/30 bg-slate-900/60 p-6 space-y-4">
                  <h2 className="text-lg font-semibold text-white">
                    Review before signing
                  </h2>
                  <p className="text-sm text-slate-400">
                    Confirm the decoded transaction below matches what you
                    intend to sign. Signing is disabled until you confirm.
                  </p>
                  <dl className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-sm">
                    <div className="rounded-lg bg-slate-800/60 p-3">
                      <dt className="text-xs uppercase tracking-wide text-slate-500">Network</dt>
                      <dd className="font-mono text-amber-300 break-all">
                        {preview?.network ?? "unknown"}
                      </dd>
                    </div>
                    <div className="rounded-lg bg-slate-800/60 p-3">
                      <dt className="text-xs uppercase tracking-wide text-slate-500">Fee</dt>
                      <dd className="font-mono text-amber-300 break-all">
                        {preview?.fee ?? "unknown"}
                      </dd>
                    </div>
                    <div className="rounded-lg bg-slate-800/60 p-3">
                      <dt className="text-xs uppercase tracking-wide text-slate-500">Destination</dt>
                      <dd className="font-mono text-amber-300 break-all">
                        {preview?.destination ?? "unknown"}
                      </dd>
                    </div>
                  </dl>
                  <div>
                    <h3 className="text-xs uppercase tracking-wide text-slate-500 mb-2">
                      Operations
                    </h3>
                    {preview && preview.operations.length > 0 ? (
                      <ul className="space-y-1 text-sm font-mono text-slate-200">
                        {preview.operations.map((op, i) => (
                          <li key={i} className="rounded bg-slate-800/60 px-3 py-1.5 break-all">
                            {op}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="text-sm text-slate-400">
                        Unable to decode operations. Raw XDR:
                      </p>
                    )}
                    <pre className="mt-2 max-h-40 overflow-auto rounded bg-slate-800/60 p-3 text-xs font-mono text-slate-300 break-all whitespace-pre-wrap">
                      {xdr}
                    </pre>
                  </div>
                  <label className="flex items-start gap-2 text-sm text-slate-300">
                    <input
                      type="checkbox"
                      checked={confirmed}
                      onChange={(e) => setConfirmed(e.target.checked)}
                      className="mt-1"
                    />
                    <span>
                      I have reviewed the network, fee, destination, and
                      operations above and confirm I want to sign this
                      transaction.
                    </span>
                  </label>
                  <button
                    type="button"
                    disabled={!confirmed}
                    onClick={() => setConfirmed(true)}
                    className="w-full rounded-lg bg-indigo-600 px-4 py-2 text-sm font-semibold text-white transition-colors hover:bg-indigo-500 disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    Continue to signing
                  </button>
                </div>
              ) : (
                <SignatureCollector
                  transactionId={transactionId}
                  xdr={xdr!}
                  requiredSignatures={requiredSignatures}
                  onSignatureAdded={handleSignatureAdded}
                  onSubmitTransaction={handleSubmitTransaction}
                />
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
