-- Issue #3002: store payment amounts as exact integer stroops (1e-7 units)
-- instead of REAL. `amount` (REAL) stays for existing aggregate queries during
-- the transition; `amount_stroops` is the source of truth.

ALTER TABLE payments ADD COLUMN amount_stroops INTEGER;

-- Backfill: every stored amount came from a 7-decimal Horizon string, so
-- rounding the REAL to the nearest stroop recovers the original value for
-- anything below 2^53 stroops (~900 million units).
UPDATE payments
SET amount_stroops = CAST(ROUND(amount * 10000000) AS INTEGER)
WHERE amount_stroops IS NULL;

-- Writers that only set the legacy column still get an exact value.
CREATE TRIGGER IF NOT EXISTS payments_amount_stroops_fill
AFTER INSERT ON payments
FOR EACH ROW
WHEN NEW.amount_stroops IS NULL
BEGIN
    UPDATE payments
    SET amount_stroops = CAST(ROUND(NEW.amount * 10000000) AS INTEGER)
    WHERE id = NEW.id;
END;

CREATE INDEX IF NOT EXISTS idx_payments_amount_stroops ON payments(amount_stroops);
