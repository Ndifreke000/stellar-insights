-- Cursor of the last payment record seen while scanning the destination
-- account for payments carrying an invoice's memo. Confirmation scans the
-- account's payment history newest-first; the cursor records how far back
-- the scan reached so progress is visible per invoice.
ALTER TABLE billing_invoices ADD COLUMN payment_scan_cursor TEXT;
