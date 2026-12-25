-- Device binding for sessions (#2926). session.rs stores a hash of the
-- per-device key here, but the column was never added, so every session
-- insert failed.
ALTER TABLE sessions ADD COLUMN device_key TEXT;
