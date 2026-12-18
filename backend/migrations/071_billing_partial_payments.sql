-- Partial and over payments for billing invoices.
--
-- An invoice can be paid by several transactions that share its memo. Each
-- verified transaction is recorded in billing_invoice_payments and the
-- invoice's paid_amount is the sum of those rows. The invoice is
-- 'partially_paid' while the sum is below amount_usdc, 'paid' when it
-- matches, and 'overpaid' when it exceeds it. The subscription is only
-- extended once the invoice is fully paid. transaction_hash stays unique
-- across all payments so one transaction cannot be counted twice.
ALTER TABLE billing_invoices ADD COLUMN paid_amount TEXT NOT NULL DEFAULT '0';

CREATE TABLE IF NOT EXISTS billing_invoice_payments (
    id TEXT PRIMARY KEY NOT NULL,
    invoice_id TEXT NOT NULL,
    transaction_hash TEXT NOT NULL UNIQUE,
    amount_usdc TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (invoice_id) REFERENCES billing_invoices(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_billing_invoice_payments_invoice
    ON billing_invoice_payments (invoice_id);
