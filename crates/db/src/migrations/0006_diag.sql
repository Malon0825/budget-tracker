-- Diagnostics log (PLAN §9C): one row per event from Rust, Kotlin and the frontend.
-- Secrets are redacted before a row is written. `text` holds user text (messages, receipt
-- text, prompts, model output), which an export can leave out. Kept 30 days / ~50 MB.
CREATE TABLE diag_events (
  id          INTEGER PRIMARY KEY,
  at_ms       INTEGER NOT NULL,
  session     TEXT NOT NULL,
  app_version TEXT NOT NULL,
  git_commit  TEXT NOT NULL,
  build       TEXT NOT NULL,
  feature     TEXT NOT NULL,
  stage       TEXT NOT NULL,
  status      TEXT NOT NULL,
  model       TEXT,
  duration_ms INTEGER,
  error_kind  TEXT,
  message     TEXT,
  backtrace   TEXT,
  data        TEXT,
  text        TEXT,
  bytes       INTEGER NOT NULL
);
CREATE INDEX diag_events_at ON diag_events (at_ms);
CREATE INDEX diag_events_feature ON diag_events (feature, at_ms);
