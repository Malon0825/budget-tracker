-- Schema v1: PLAN §8 (data model), §9A.6 (AI), §9B.4 (autopilot).
-- Money columns are INTEGER centavos. Dates are TEXT 'YYYY-MM-DD' (Asia/Manila calendar
-- dates); instants are INTEGER unix seconds (UTC). Booleans are INTEGER 0/1.

CREATE TABLE category_groups (
  id          INTEGER PRIMARY KEY,
  key         TEXT NOT NULL UNIQUE,
  name        TEXT NOT NULL,
  target_pct  INTEGER,                       -- basis points of take-home, NULL = none
  sort        INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE categories (
  id              INTEGER PRIMARY KEY,
  group_id        INTEGER NOT NULL REFERENCES category_groups(id),
  key             TEXT UNIQUE,
  name            TEXT NOT NULL,
  kind            TEXT NOT NULL DEFAULT 'n/a' CHECK (kind IN ('need','want','n/a')),
  monthly_target  INTEGER,
  quick           INTEGER NOT NULL DEFAULT 0, -- big button in Quick add
  sort            INTEGER NOT NULL DEFAULT 0,
  active          INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE accounts (
  id                INTEGER PRIMARY KEY,
  name              TEXT NOT NULL,
  type              TEXT NOT NULL CHECK (type IN ('bank','ewallet','cash','savings','credit')),
  institution       TEXT,
  insured           INTEGER NOT NULL DEFAULT 0,
  purpose           TEXT NOT NULL DEFAULT 'spending' CHECK (purpose IN ('spending','bills','emergency','sinking','goal')),
  interest_rate_bp  INTEGER,
  rate_as_of        TEXT,
  opening_balance   INTEGER NOT NULL DEFAULT 0,
  active            INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE income_schedules (
  id                  INTEGER PRIMARY KEY,
  name                TEXT NOT NULL,
  type                TEXT NOT NULL DEFAULT 'payroll' CHECK (type IN ('payroll','incentive')),
  window_start_day    INTEGER NOT NULL CHECK (window_start_day BETWEEN 1 AND 31),
  window_end_day      INTEGER NOT NULL CHECK (window_end_day BETWEEN 1 AND 31),
  expected_amount     INTEGER NOT NULL DEFAULT 0,
  amount_is_variable  INTEGER NOT NULL DEFAULT 0,
  weekend_rule        TEXT NOT NULL DEFAULT 'earlier' CHECK (weekend_rule IN ('earlier','later','none')),
  account_id          INTEGER REFERENCES accounts(id),
  active              INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE income_events (
  id               INTEGER PRIMARY KEY,
  schedule_id      INTEGER REFERENCES income_schedules(id),
  type             TEXT NOT NULL CHECK (type IN ('payroll','incentive','commission','freelance','other')),
  source           TEXT,
  expected_date    TEXT,
  expected_amount  INTEGER,
  actual_date      TEXT,
  actual_amount    INTEGER,
  status           TEXT NOT NULL DEFAULT 'expected' CHECK (status IN ('expected','received','delayed','skipped')),
  account_id       INTEGER REFERENCES accounts(id),
  UNIQUE (schedule_id, expected_date)
) STRICT;

CREATE TABLE pay_periods (
  id               INTEGER PRIMARY KEY,
  income_event_id  INTEGER REFERENCES income_events(id),
  start_date       TEXT NOT NULL,
  end_date         TEXT NOT NULL,
  UNIQUE (start_date)
) STRICT;

CREATE TABLE loans (
  id                     INTEGER PRIMARY KEY,
  type                   TEXT NOT NULL CHECK (type IN ('cash','product','bnpl')),
  lender                 TEXT NOT NULL,
  purpose                TEXT,
  principal              INTEGER NOT NULL,
  total_payable          INTEGER NOT NULL,
  card_account_id        INTEGER REFERENCES accounts(id),
  monthly_rate_bp        INTEGER,
  installment_amount     INTEGER NOT NULL,
  frequency              TEXT NOT NULL DEFAULT 'monthly' CHECK (frequency IN ('monthly','semi_monthly')),
  due_day                INTEGER NOT NULL CHECK (due_day BETWEEN 1 AND 31),
  pay_event_schedule_id  INTEGER REFERENCES income_schedules(id),
  term_count             INTEGER NOT NULL,
  start_date             TEXT NOT NULL,
  status                 TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','paid'))
) STRICT;

CREATE TABLE credit_cards (
  account_id             INTEGER PRIMARY KEY REFERENCES accounts(id),
  issuer                 TEXT NOT NULL,
  last_digits            TEXT,
  credit_limit           INTEGER NOT NULL,
  statement_day          INTEGER NOT NULL CHECK (statement_day BETWEEN 1 AND 31),
  due_day                INTEGER NOT NULL CHECK (due_day BETWEEN 1 AND 31),
  monthly_rate_bp        INTEGER NOT NULL DEFAULT 300,
  min_due_pct_bp         INTEGER,
  min_due_floor          INTEGER,
  annual_fee             INTEGER,
  pay_event_schedule_id  INTEGER REFERENCES income_schedules(id)
) STRICT;

CREATE TABLE card_statements (
  id                 INTEGER PRIMARY KEY,
  account_id         INTEGER NOT NULL REFERENCES credit_cards(account_id),
  statement_date     TEXT NOT NULL,
  due_date           TEXT NOT NULL,
  statement_balance  INTEGER NOT NULL,
  minimum_due        INTEGER NOT NULL,
  interest_charged   INTEGER NOT NULL DEFAULT 0,
  fees_charged       INTEGER NOT NULL DEFAULT 0,
  status             TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','paid_in_full','revolving','late')),
  UNIQUE (account_id, statement_date)
) STRICT;

CREATE TABLE goal_levels (
  id           INTEGER PRIMARY KEY,
  ordinal      INTEGER NOT NULL UNIQUE,
  title        TEXT NOT NULL,
  description  TEXT NOT NULL,
  rule_json    TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE TABLE goals (
  id             INTEGER PRIMARY KEY,
  level_id       INTEGER REFERENCES goal_levels(id),
  kind           TEXT NOT NULL CHECK (kind IN ('buffer','emergency','debt_payoff','savings_rate','habit','sinking')),
  name           TEXT NOT NULL,
  target_amount  INTEGER,
  target_pct_bp  INTEGER,
  account_id     INTEGER REFERENCES accounts(id),
  pocket_id      INTEGER,                    -- REFERENCES pockets(id); pockets is created below
  loan_id        INTEGER REFERENCES loans(id),
  status         TEXT NOT NULL DEFAULT 'locked' CHECK (status IN ('locked','active','done','paused')),
  started_at     TEXT,
  completed_at   TEXT
) STRICT;

CREATE TABLE pockets (
  id             INTEGER PRIMARY KEY,
  account_id     INTEGER NOT NULL REFERENCES accounts(id),
  name           TEXT NOT NULL,
  goal_id        INTEGER REFERENCES goals(id),
  target_amount  INTEGER
) STRICT;

CREATE TABLE goal_checks (
  id            INTEGER PRIMARY KEY,
  goal_id       INTEGER NOT NULL REFERENCES goals(id),
  period_start  TEXT NOT NULL,
  period_end    TEXT NOT NULL,
  met           INTEGER NOT NULL,
  skip_used     INTEGER NOT NULL DEFAULT 0,
  UNIQUE (goal_id, period_start)
) STRICT;

CREATE TABLE recurring_bills (
  id                     INTEGER PRIMARY KEY,
  name                   TEXT NOT NULL,
  category_id            INTEGER NOT NULL REFERENCES categories(id),
  amount                 INTEGER NOT NULL,
  due_day                INTEGER NOT NULL CHECK (due_day BETWEEN 1 AND 31),
  pay_event_schedule_id  INTEGER REFERENCES income_schedules(id),
  active                 INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE platforms (
  id      INTEGER PRIMARY KEY,
  name    TEXT NOT NULL UNIQUE,
  active  INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE online_orders (
  id              INTEGER PRIMARY KEY,
  platform_id     INTEGER NOT NULL REFERENCES platforms(id),
  order_ref       TEXT,
  ordered_at      INTEGER NOT NULL,
  delivered_at    INTEGER,
  items_total     INTEGER NOT NULL,
  shipping_fee    INTEGER NOT NULL DEFAULT 0,
  discount        INTEGER NOT NULL DEFAULT 0,
  amount_paid     INTEGER NOT NULL,
  payment_method  TEXT NOT NULL CHECK (payment_method IN ('upfront','cod','bnpl')),
  loan_id         INTEGER REFERENCES loans(id),
  status          TEXT NOT NULL DEFAULT 'ordered' CHECK (status IN ('ordered','shipped','delivered','cancelled','returned','refunded'))
) STRICT;

CREATE TABLE order_items (
  id           INTEGER PRIMARY KEY,
  order_id     INTEGER NOT NULL REFERENCES online_orders(id) ON DELETE CASCADE,
  description  TEXT NOT NULL,
  category_id  INTEGER NOT NULL REFERENCES categories(id),
  amount       INTEGER NOT NULL
) STRICT;

CREATE TABLE transactions (
  id               INTEGER PRIMARY KEY,
  occurred_at      INTEGER NOT NULL,           -- unix seconds
  amount           INTEGER NOT NULL CHECK (amount >= 0),
  my_share_amount  INTEGER NOT NULL CHECK (my_share_amount >= 0 AND my_share_amount <= amount),
  share_mode       TEXT NOT NULL DEFAULT 'mine' CHECK (share_mode IN ('mine','partner','split')),
  share_bp         INTEGER,                    -- my part for 'split', basis points
  type             TEXT NOT NULL CHECK (type IN ('expense','income','transfer')),
  account_id       INTEGER NOT NULL REFERENCES accounts(id),
  to_account_id    INTEGER REFERENCES accounts(id),
  category_id      INTEGER REFERENCES categories(id),
  loan_id          INTEGER REFERENCES loans(id),
  income_event_id  INTEGER REFERENCES income_events(id),
  online_order_id  INTEGER REFERENCES online_orders(id),
  pay_period_id    INTEGER REFERENCES pay_periods(id),
  merchant         TEXT,
  note             TEXT,
  source           TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual','auto','receipt','voice','import')),
  created_at       INTEGER NOT NULL,
  CHECK (type <> 'transfer' OR to_account_id IS NOT NULL)
) STRICT;
CREATE INDEX transactions_occurred ON transactions(occurred_at);
CREATE INDEX transactions_period ON transactions(pay_period_id);
CREATE INDEX transactions_loan ON transactions(loan_id) WHERE loan_id IS NOT NULL;
CREATE INDEX transactions_category ON transactions(category_id);

CREATE TABLE tags (
  id     INTEGER PRIMARY KEY,
  key    TEXT UNIQUE,
  name   TEXT NOT NULL,
  color  TEXT,
  kind   TEXT NOT NULL DEFAULT 'manual' CHECK (kind IN ('manual','recurring'))
) STRICT;

CREATE TABLE tag_schedules (
  id             INTEGER PRIMARY KEY,
  tag_id         INTEGER NOT NULL REFERENCES tags(id),
  weekdays       TEXT NOT NULL,                -- e.g. 'mon,tue,wed,thu,fri'
  time_of_day    TEXT,                         -- 'HH:MM'
  reminder_time  TEXT,                         -- 'HH:MM'
  mode           TEXT NOT NULL CHECK (mode IN ('auto_create','suggest')),
  active         INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE outings (
  id      INTEGER PRIMARY KEY,
  tag_id  INTEGER NOT NULL REFERENCES tags(id),
  date    TEXT NOT NULL,
  place   TEXT,
  status  TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','spent','no_spend','skipped'))
) STRICT;
CREATE INDEX outings_date ON outings(date);

CREATE TABLE transaction_tags (
  transaction_id  INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
  tag_id          INTEGER NOT NULL REFERENCES tags(id),
  outing_id       INTEGER REFERENCES outings(id),
  PRIMARY KEY (transaction_id, tag_id)
) STRICT;

CREATE TABLE vehicles (
  id                 INTEGER PRIMARY KEY,
  name               TEXT NOT NULL,
  plate              TEXT,
  odometer_start_km  INTEGER NOT NULL DEFAULT 0,
  loan_id            INTEGER REFERENCES loans(id),
  active             INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE fuel_logs (
  transaction_id       INTEGER PRIMARY KEY REFERENCES transactions(id) ON DELETE CASCADE,
  vehicle_id           INTEGER NOT NULL REFERENCES vehicles(id),
  milliliters          INTEGER,                -- liters × 1000, integer
  price_per_liter      INTEGER,                -- centavos
  odometer_km          INTEGER,
  full_tank            INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE service_items (
  id               INTEGER PRIMARY KEY,
  vehicle_id       INTEGER NOT NULL REFERENCES vehicles(id),
  name             TEXT NOT NULL,
  interval_km      INTEGER,
  interval_months  INTEGER,
  last_done_km     INTEGER,
  last_done_date   TEXT
) STRICT;

CREATE TABLE allocations (
  id              INTEGER PRIMARY KEY,
  pay_period_id   INTEGER NOT NULL REFERENCES pay_periods(id),
  category_id     INTEGER REFERENCES categories(id),
  loan_id         INTEGER REFERENCES loans(id),
  goal_id         INTEGER REFERENCES goals(id),
  planned_amount  INTEGER NOT NULL,
  CHECK ((category_id IS NOT NULL) + (loan_id IS NOT NULL) + (goal_id IS NOT NULL) = 1)
) STRICT;

CREATE TABLE side_income_rules (
  id                  INTEGER PRIMARY KEY,
  label               TEXT NOT NULL,
  pct_bp              INTEGER NOT NULL CHECK (pct_bp BETWEEN 0 AND 10000),
  target_category_id  INTEGER REFERENCES categories(id),
  target_loan_id      INTEGER REFERENCES loans(id),
  target_goal_id      INTEGER REFERENCES goals(id)
) STRICT;

-- §9A.6 AI
CREATE TABLE ai_models (
  id          INTEGER PRIMARY KEY,
  role        TEXT NOT NULL CHECK (role IN ('text','vision','asr','embed','vad','turn','tts')),
  name        TEXT NOT NULL,
  file_path   TEXT,
  sha256      TEXT NOT NULL,
  size_bytes  INTEGER NOT NULL,
  status      TEXT NOT NULL DEFAULT 'absent' CHECK (status IN ('absent','downloading','ready','failed'))
) STRICT;

CREATE TABLE ai_extractions (
  id                      INTEGER PRIMARY KEY,
  source                  TEXT NOT NULL CHECK (source IN ('receipt','share','voice','text','payslip','statement')),
  input_path              TEXT,
  ocr_rows_json           TEXT,
  model_name              TEXT,
  model_output_json       TEXT,
  validation_errors_json  TEXT,
  final_record_json       TEXT,
  transaction_ids         TEXT,
  created_at              INTEGER NOT NULL
) STRICT;

CREATE TABLE parse_templates (
  id                INTEGER PRIMARY KEY,
  kind              TEXT NOT NULL CHECK (kind IN ('sms','payslip','statement','order','notification')),
  sender_or_issuer  TEXT NOT NULL,
  pattern_json      TEXT NOT NULL,
  created_at        INTEGER NOT NULL
) STRICT;

CREATE TABLE merchant_aliases (
  id                   INTEGER PRIMARY KEY,
  raw_text             TEXT NOT NULL UNIQUE,
  merchant             TEXT NOT NULL,
  default_category_id  INTEGER REFERENCES categories(id)
) STRICT;

CREATE TABLE embeddings (
  entity_type  TEXT NOT NULL,
  entity_id    INTEGER NOT NULL,
  vector       BLOB NOT NULL,
  PRIMARY KEY (entity_type, entity_id)
) STRICT;

-- §9B.4 Autopilot
CREATE TABLE captures (
  id              INTEGER PRIMARY KEY,
  source          TEXT NOT NULL CHECK (source IN ('notification','sms','share','receipt')),
  sender          TEXT,
  raw_text        TEXT NOT NULL,
  received_at     INTEGER NOT NULL,
  parsed_json     TEXT,
  confidence      INTEGER,                    -- basis points
  transaction_id  INTEGER REFERENCES transactions(id),
  status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('auto','pending','ignored','duplicate'))
) STRICT;

CREATE TABLE pace_profiles (
  id                   INTEGER PRIMARY KEY,
  scope                TEXT NOT NULL CHECK (scope IN ('total','category')),
  category_id          INTEGER REFERENCES categories(id),
  weekday              INTEGER,               -- 0 = Monday
  period_day           INTEGER,
  hour                 INTEGER,
  expected_cumulative  INTEGER NOT NULL,
  p25                  INTEGER NOT NULL,
  p75                  INTEGER NOT NULL,
  updated_at           INTEGER NOT NULL
) STRICT;

CREATE TABLE budgets (
  id             INTEGER PRIMARY KEY,
  pay_period_id  INTEGER NOT NULL REFERENCES pay_periods(id),
  category_id    INTEGER NOT NULL REFERENCES categories(id),
  amount         INTEGER NOT NULL,
  source         TEXT NOT NULL CHECK (source IN ('learned','level','override')),
  UNIQUE (pay_period_id, category_id)
) STRICT;

CREATE TABLE nudges (
  id            INTEGER PRIMARY KEY,
  kind          TEXT NOT NULL,
  trigger_json  TEXT NOT NULL,
  text          TEXT NOT NULL,
  shown_at      INTEGER NOT NULL,
  channel       TEXT NOT NULL CHECK (channel IN ('card','push','voice')),
  outcome       TEXT CHECK (outcome IN ('acted','dismissed','ignored')),
  outcome_at    INTEGER
) STRICT;

-- App settings (onboarding answers, reminder times, flags). Values are JSON.
CREATE TABLE settings (
  key    TEXT PRIMARY KEY,
  value  TEXT NOT NULL
) STRICT;
