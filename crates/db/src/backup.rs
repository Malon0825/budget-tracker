//! Encrypted backup and restore (PLAN §9): the whole database in one SQLCipher file locked
//! with a password the user picks, because the device key never leaves the phone. A restore is
//! prepared and checked beside the live database and only then takes its place.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::error::{DbError, Result};
use crate::{Db, DbKey, LATEST_VERSION};

pub const MIN_PASSWORD: usize = 8;

fn check_password(p: &str) -> Result<()> {
    if p.chars().count() < MIN_PASSWORD {
        return Err(DbError::Invalid(format!("use a password of at least {MIN_PASSWORD} characters")));
    }
    Ok(())
}

fn io(e: std::io::Error) -> DbError {
    DbError::Invalid(format!("the file couldn't be written: {e}"))
}

/// Rows and a checksum of every table except the diagnostics log (which keeps growing), so
/// two databases can be compared without showing what's in them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fingerprint {
    pub rows: i64,
    pub tables: Vec<(String, i64, String)>,
    pub crc: String,
}

pub fn fingerprint(conn: &Connection) -> Result<Fingerprint> {
    use rusqlite::types::ValueRef;
    let mut st = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'diag_events' ORDER BY name")?;
    let names = st.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
    let mut all = crc32fast::Hasher::new();
    let mut tables = Vec::new();
    let mut total = 0;
    for name in names {
        let mut st = conn.prepare(&format!("SELECT * FROM \"{name}\" ORDER BY rowid"))?;
        let cols = st.column_count();
        let mut h = crc32fast::Hasher::new();
        let mut n = 0;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            n += 1;
            for i in 0..cols {
                let (tag, bytes): (u8, Vec<u8>) = match r.get_ref(i)? {
                    ValueRef::Null => (0, Vec::new()),
                    ValueRef::Integer(v) => (1, v.to_le_bytes().to_vec()),
                    ValueRef::Real(v) => (2, v.to_le_bytes().to_vec()),
                    ValueRef::Text(t) => (3, t.to_vec()),
                    ValueRef::Blob(b) => (4, b.to_vec()),
                };
                h.update(&[tag]);
                h.update(&(bytes.len() as u64).to_le_bytes());
                h.update(&bytes);
            }
        }
        let crc = format!("{:08x}", h.finalize());
        all.update(name.as_bytes());
        all.update(crc.as_bytes());
        total += n;
        tables.push((name, n, crc));
    }
    Ok(Fingerprint { rows: total, tables, crc: format!("{:08x}", all.finalize()) })
}

/// Copies `conn` into a new encrypted file at `out`, keyed with `key`.
fn copy_to(conn: &Connection, out: &Path, key: &str) -> Result<()> {
    if out.exists() {
        std::fs::remove_file(out).map_err(io)?;
    }
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    conn.execute("ATTACH DATABASE ?1 AS copy KEY ?2", params![out.to_string_lossy(), key])?;
    let done = conn
        .query_row("SELECT sqlcipher_export('copy')", [], |_| Ok(()))
        .and_then(|_| conn.execute_batch(&format!("PRAGMA copy.user_version = {version}")));
    let detached = conn.execute_batch("DETACH DATABASE copy");
    if let Err(e) = done.and(detached) {
        let _ = std::fs::remove_file(out);
        return Err(e.into());
    }
    Ok(())
}

/// Opens a backup file. A wrong password and a file that isn't a backup look the same.
fn open_backup(path: &Path, password: &str) -> Result<Connection> {
    open_with(path, password, OpenFlags::SQLITE_OPEN_READ_ONLY)
}

fn open_with(path: &Path, password: &str, access: OpenFlags) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.pragma_update(None, "key", password)?;
    let bad = || DbError::Invalid("wrong password, or this file isn't a Budget Tracker backup".into());
    let ours: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('transactions','settings','accounts')", [], |r| r.get(0))
        .map_err(|_| bad())?;
    if ours != 3 {
        return Err(bad());
    }
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > LATEST_VERSION {
        return Err(DbError::TooNew { found, supported: LATEST_VERSION });
    }
    Ok(conn)
}

/// Writes the backup, then opens it again with the password and compares every table.
pub fn create(conn: &Connection, out: &Path, password: &str) -> Result<Fingerprint> {
    check_password(password)?;
    let before = fingerprint(conn)?;
    copy_to(conn, out, password)?;
    let after = open_backup(out, password).and_then(|c| fingerprint(&c));
    match after {
        Ok(f) if f == before => Ok(f),
        other => {
            let _ = std::fs::remove_file(out);
            Err(other.err().unwrap_or_else(|| DbError::Invalid("the backup didn't match your data, so it wasn't kept".into())))
        }
    }
}

/// What a backup holds, to show before it replaces anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    pub transactions: i64,
    pub accounts: i64,
    pub loans: i64,
    pub range_text: String,
}

pub fn contents(conn: &Connection) -> Result<Contents> {
    let n = |t: &str| conn.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0));
    let (a, b): (Option<i64>, Option<i64>) = conn.query_row("SELECT MIN(occurred_at), MAX(occurred_at) FROM transactions", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let day = |s: Option<i64>| s.and_then(budget_core::time::local_date_unix).map(|d| d.format("%b %-d, %Y").to_string());
    Ok(Contents {
        transactions: n("transactions")?,
        accounts: n("accounts")?,
        loans: n("loans")?,
        range_text: match (day(a), day(b)) {
            (Some(a), Some(b)) if a == b => a,
            (Some(a), Some(b)) => format!("{a} to {b}"),
            _ => "nothing logged yet".into(),
        },
    })
}

pub fn inspect(path: &Path, password: &str) -> Result<Contents> {
    contents(&open_backup(path, password)?)
}

/// Turns a backup into a database for this phone at `staged`, checked and migrated, without
/// touching the live one.
pub fn stage(backup: &Path, password: &str, staged: &Path, key: &DbKey) -> Result<Fingerprint> {
    remove_db(staged)?;
    if !backup.is_file() {
        return Err(DbError::NotFound("backup file"));
    }
    // An attached file gets the main connection's rights, so SQLite needs CREATE here to
    // make the copy. The backup itself isn't changed.
    let src = open_with(backup, password, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)?;
    let want = fingerprint(&src)?;
    let raw: Zeroizing<String> = key.pragma_value();
    copy_to(&src, staged, &raw)?;
    let check = || -> Result<()> {
        // Compared before migrating: an older backup gains tables and rows after this.
        let c = Connection::open(staged)?;
        c.pragma_update(None, "key", &*raw)?;
        if fingerprint(&c)? != want {
            return Err(DbError::Invalid("the restored copy didn't match the backup".into()));
        }
        let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        let broken = c.prepare("PRAGMA foreign_key_check")?.exists([])?;
        if ok != "ok" || broken {
            return Err(DbError::Invalid("this backup is damaged".into()));
        }
        drop(c);
        drop(Db::open(staged, key)?);
        Ok(())
    };
    match check() {
        Ok(()) => Ok(want),
        Err(e) => {
            let _ = remove_db(staged);
            Err(e)
        }
    }
}

fn side_files(db: &Path) -> [PathBuf; 2] {
    ["-wal", "-shm"].map(|s| PathBuf::from(format!("{}{s}", db.to_string_lossy())))
}

fn remove_db(path: &Path) -> Result<()> {
    for p in side_files(path).iter().map(PathBuf::as_path).chain([path]) {
        if p.exists() {
            std::fs::remove_file(p).map_err(io)?;
        }
    }
    Ok(())
}

/// Puts the staged database in the live one's place. Both must be closed. If the new one
/// doesn't open, the old one comes back.
pub fn swap_in(staged: &Path, live: &Path, key: &DbKey) -> Result<Db> {
    let aside = PathBuf::from(format!("{}.before-restore", live.to_string_lossy()));
    remove_db(&aside)?;
    let had = live.exists();
    if had {
        // The WAL belongs to the live file: fold it in before moving the file.
        drop(Db::open(live, key)?);
        std::fs::rename(live, &aside).map_err(io)?;
    }
    for p in side_files(live) {
        let _ = std::fs::remove_file(p);
    }
    let opened = std::fs::rename(staged, live).map_err(io).and_then(|_| Db::open(live, key));
    match opened {
        Ok(db) => {
            remove_db(&aside)?;
            Ok(db)
        }
        Err(e) => {
            let _ = remove_db(live);
            if had {
                std::fs::rename(&aside, live).map_err(io)?;
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::load_design_state;

    const PW: &str = "tatlong itlog";

    #[test]
    fn back_up_wipe_restore_is_identical() {
        let dir = tempfile::tempdir().unwrap();
        let (live, file, staged) = (dir.path().join("budget.db"), dir.path().join("b.budget"), dir.path().join("staged.db"));
        let old_key = DbKey::from_bytes([1; 32]);
        let mut db = Db::open(&live, &old_key).unwrap();
        load_design_state(&mut db).unwrap();
        let before = fingerprint(db.conn()).unwrap();
        assert!(before.rows > 100);
        assert_eq!(create(db.conn(), &file, PW).unwrap(), before);
        assert_eq!(inspect(&file, PW).unwrap(), contents(db.conn()).unwrap());
        drop(db);
        // Wiped phone: no database and a new device key.
        remove_db(&live).unwrap();
        let new_key = DbKey::from_bytes([2; 32]);
        assert_eq!(stage(&file, PW, &staged, &new_key).unwrap(), before);
        let db = swap_in(&staged, &live, &new_key).unwrap();
        assert_eq!(fingerprint(db.conn()).unwrap(), before);
        assert!(!staged.exists());
        // The restored database works like any other.
        db.conn().execute("UPDATE settings SET value = value", []).unwrap();
    }

    #[test]
    fn the_file_is_unreadable_without_the_password() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.budget");
        let mut db = Db::open_in_memory(&DbKey::from_bytes([1; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        assert!(create(db.conn(), &file, "short").is_err());
        assert!(!file.exists());
        create(db.conn(), &file, PW).unwrap();
        let raw = std::fs::read(&file).unwrap();
        for s in ["SQLite format 3", "Mang Inasal", "RCBC"] {
            assert!(!raw.windows(s.len()).any(|w| w == s.as_bytes()), "{s} is readable");
        }
        assert!(inspect(&file, "tatlong itlogs").unwrap_err().to_string().contains("wrong password"));
        std::fs::write(&file, b"hello, not a backup").unwrap();
        assert!(inspect(&file, PW).is_err());
    }

    #[test]
    fn a_failed_restore_leaves_the_live_data() {
        let dir = tempfile::tempdir().unwrap();
        let (live, file, staged) = (dir.path().join("budget.db"), dir.path().join("b.budget"), dir.path().join("staged.db"));
        let key = DbKey::from_bytes([1; 32]);
        let mut db = Db::open(&live, &key).unwrap();
        load_design_state(&mut db).unwrap();
        let before = fingerprint(db.conn()).unwrap();
        create(db.conn(), &file, PW).unwrap();
        // One byte wrong in the middle of the file.
        let mut raw = std::fs::read(&file).unwrap();
        let mid = raw.len() / 2;
        raw[mid] ^= 0xff;
        std::fs::write(&file, &raw).unwrap();
        assert!(stage(&file, PW, &staged, &key).is_err());
        assert!(!staged.exists());
        drop(db);
        std::fs::write(&staged, b"garbage").unwrap();
        assert!(swap_in(&staged, &live, &key).is_err());
        assert_eq!(fingerprint(Db::open(&live, &key).unwrap().conn()).unwrap(), before);
    }

    #[test]
    fn a_backup_from_a_newer_app_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.budget");
        let db = Db::open_in_memory(&DbKey::from_bytes([1; 32])).unwrap();
        db.conn().pragma_update(None, "user_version", LATEST_VERSION + 1).unwrap();
        copy_to(db.conn(), &file, PW).unwrap();
        assert!(matches!(inspect(&file, PW), Err(DbError::TooNew { .. })));
    }
}
