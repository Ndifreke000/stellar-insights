-- Per-user UI preferences (dashboard layout, default time window, favourite
-- corridors), stored as one validated JSON document per user.
CREATE TABLE IF NOT EXISTS user_preferences (
    user_id TEXT PRIMARY KEY NOT NULL,
    preferences TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
