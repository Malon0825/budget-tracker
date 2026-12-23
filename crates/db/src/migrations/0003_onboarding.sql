-- Loans entered while already running (onboarding): payments made before the app.
-- The balance stays derived: total_payable − prior_paid − Σ payment transactions.
ALTER TABLE loans ADD COLUMN prior_payments INTEGER NOT NULL DEFAULT 0;
ALTER TABLE loans ADD COLUMN prior_paid INTEGER NOT NULL DEFAULT 0;
