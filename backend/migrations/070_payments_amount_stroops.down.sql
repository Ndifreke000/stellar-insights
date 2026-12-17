-- Revert issue #3002. `amount` (REAL) was kept in sync, so no data is lost.
DROP INDEX IF EXISTS idx_payments_amount_stroops;
DROP TRIGGER IF EXISTS payments_amount_stroops_fill;
ALTER TABLE payments DROP COLUMN amount_stroops;
