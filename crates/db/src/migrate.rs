//! Forward-only migrations tracked by `PRAGMA user_version`. Each runs in a transaction.

use rusqlite::Connection;

use crate::error::{DbError, Result};

const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_schema.sql"),
    include_str!("migrations/0002_seed.sql"),
    include_str!("migrations/0003_onboarding.sql"),
    include_str!("migrations/0004_orders.sql"),
    include_str!("migrations/0005_service_amount.sql"),
    include_str!("migrations/0006_diag.sql"),
];

pub const LATEST_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > LATEST_VERSION {
        return Err(DbError::TooNew { found: current, supported: LATEST_VERSION });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}
