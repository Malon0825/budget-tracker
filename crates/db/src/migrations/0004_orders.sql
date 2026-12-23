-- COD orders are paid on delivery (§4A.5): keep the account and share until then.
ALTER TABLE online_orders ADD COLUMN account_id INTEGER REFERENCES accounts(id);
ALTER TABLE online_orders ADD COLUMN share_mode TEXT NOT NULL DEFAULT 'mine' CHECK (share_mode IN ('mine','partner','split'));
ALTER TABLE online_orders ADD COLUMN share_bp INTEGER;
