//! Encrypted storage (PLAN §9): SQLite through rusqlite, encrypted with SQLCipher.
//! The 32-byte key comes from the Android Keystore (see the app shell); it is passed
//! as a raw key, so SQLCipher skips its password KDF.

mod error;
pub mod aimodels;
pub mod backup;
pub mod capture;
pub mod coach;
pub mod csvio;
pub mod diag;
pub mod fixtures;
pub mod goals;
pub mod ladder_run;
pub mod loanbook;
pub mod moto;
mod migrate;
pub mod onboarding;
pub mod settings;
pub mod tools;
pub mod receipts;
pub mod reminders;
pub mod journey;
pub mod pushes;
pub mod reports;
pub mod repo;
pub mod views;
pub mod voice;

use std::path::Path;

use zeroize::Zeroizing;

pub use error::{DbError, Result};
pub use migrate::{LATEST_VERSION, migrate};
/// Re-exported so callers can name the connection type without their own rusqlite.
pub use rusqlite::Connection;

/// A 256-bit database key. Zeroed when dropped; never logged.
pub struct DbKey(Zeroizing<[u8; 32]>);

impl DbKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        DbKey(Zeroizing::new(bytes))
    }

    /// Parses 64 hex characters (how the Android shell hands the key over).
    pub fn from_hex(hex: &str) -> Result<Self> {
        let hex = hex.trim();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(DbError::BadKey);
        }
        let mut out = [0u8; 32];
        for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
            let s = std::str::from_utf8(chunk).map_err(|_| DbError::BadKey)?;
            out[i] = u8::from_str_radix(s, 16).map_err(|_| DbError::BadKey)?;
        }
        Ok(DbKey::from_bytes(out))
    }

    fn pragma_value(&self) -> Zeroizing<String> {
        let mut s = String::with_capacity(67);
        s.push_str("x'");
        for b in self.0.iter() {
            s.push_str(&format!("{b:02x}"));
        }
        s.push('\'');
        Zeroizing::new(s)
    }
}

impl std::fmt::Debug for DbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DbKey(<redacted>)")
    }
}

pub struct Db {
    conn: Connection,
}

impl Db {
    /// Opens (or creates) the encrypted database at `path` and runs migrations.
    /// A wrong key fails here with [`DbError::WrongKey`].
    pub fn open(path: &Path, key: &DbKey) -> Result<Db> {
        let conn = Connection::open(path)?;
        Self::init(conn, key)
    }

    /// An encrypted in-memory database, for tests.
    pub fn open_in_memory(key: &DbKey) -> Result<Db> {
        Self::init(Connection::open_in_memory()?, key)
    }

    fn init(conn: Connection, key: &DbKey) -> Result<Db> {
        conn.pragma_update(None, "key", &*key.pragma_value())?;
        // The key is only checked on first read: a wrong key reads garbage pages.
        match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)) {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::NotADatabase => {
                return Err(DbError::WrongKey);
            }
            Err(e) => return Err(e.into()),
        }
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let mut db = Db { conn };
        migrate(&mut db.conn)?;
        Ok(db)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// SQLCipher's version string; empty if the library is plain SQLite.
    pub fn cipher_version(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("PRAGMA cipher_version", [], |r| r.get::<_, String>(0))
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
