-- contract-phase: drop the session device binding added in 073.
ALTER TABLE sessions DROP COLUMN device_key;
