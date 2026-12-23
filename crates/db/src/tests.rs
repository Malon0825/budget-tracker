use std::io::Read;

use budget_core::Centavos;
use budget_core::share::ShareMode;
use budget_core::time::manila_to_unix;
use chrono::NaiveDate;

use crate::fixtures::{design_today, load_design_state};
use crate::repo::{self, NewTransaction};
use crate::{Db, DbError, DbKey, LATEST_VERSION};

fn key(b: u8) -> DbKey {
    DbKey::from_bytes([b; 32])
}

#[test]
fn key_parsing() {
    assert!(DbKey::from_hex(&"ab".repeat(32)).is_ok());
    assert!(matches!(DbKey::from_hex("abc"), Err(DbError::BadKey)));
    assert!(matches!(DbKey::from_hex(&"zz".repeat(32)), Err(DbError::BadKey)));
    assert_eq!(format!("{:?}", key(1)), "DbKey(<redacted>)");
}

#[test]
fn sqlcipher_is_linked() {
    let db = Db::open_in_memory(&key(1)).unwrap();
    let v = db.cipher_version().unwrap();
    assert!(!v.is_empty(), "SQLCipher not linked");
}

#[test]
fn file_cannot_be_opened_without_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    {
        let mut db = Db::open(&path, &key(7)).unwrap();
        load_design_state(&mut db).unwrap();
        // Move everything out of the WAL into the main file before checking its bytes.
        db.conn().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }
    // The file is not a plain SQLite file and holds no readable text.
    let mut bytes = Vec::new();
    std::fs::File::open(&path).unwrap().read_to_end(&mut bytes).unwrap();
    assert!(bytes.len() > 4096);
    assert!(!bytes.starts_with(b"SQLite format 3"));
    let hay = String::from_utf8_lossy(&bytes);
    assert!(!hay.contains("Home Credit") && !hay.contains("Puregold") && !hay.contains("CREATE TABLE"));

    // Wrong key, and no key at all, both fail.
    assert!(matches!(Db::open(&path, &key(8)), Err(DbError::WrongKey)));
    let plain = rusqlite::Connection::open(&path).unwrap();
    assert!(plain.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err());

    // The right key works and the data is there.
    let db = Db::open(&path, &key(7)).unwrap();
    let n: i64 = db.conn().query_row("SELECT count(*) FROM loans", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 4);
}

#[test]
fn migrations_and_seeds() {
    let db = Db::open_in_memory(&key(1)).unwrap();
    let c = db.conn();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, LATEST_VERSION);
    let groups: i64 = c.query_row("SELECT count(*) FROM category_groups", [], |r| r.get(0)).unwrap();
    assert_eq!(groups, 10);
    let quick: Vec<String> = c
        .prepare("SELECT key FROM categories WHERE quick = 1 ORDER BY group_id, sort").unwrap()
        .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(quick, ["groceries", "meal", "fuel", "parking", "restaurant", "cinema", "snacks"]);
    let levels: i64 = c.query_row("SELECT count(*) FROM goal_levels", [], |r| r.get(0)).unwrap();
    assert_eq!(levels, 8);
    // Card interest lives in the Cash loans group (PLAN §4B.1); motorcycle gear is a want (§3).
    let g: String = c.query_row(
        "SELECT g.key FROM categories c JOIN category_groups g ON g.id = c.group_id WHERE c.key = 'card_interest'", [], |r| r.get(0)).unwrap();
    assert_eq!(g, "cash_loans");
    let k: String = c.query_row("SELECT kind FROM categories WHERE key = 'moto_gear'", [], |r| r.get(0)).unwrap();
    assert_eq!(k, "want");
}

#[test]
fn migrating_twice_is_a_no_op() {
    let mut db = Db::open_in_memory(&key(1)).unwrap();
    crate::migrate(db.conn_mut()).unwrap();
    let groups: i64 = db.conn().query_row("SELECT count(*) FROM category_groups", [], |r| r.get(0)).unwrap();
    assert_eq!(groups, 10);
}

#[test]
fn share_amount_is_computed_by_the_core() {
    let mut db = Db::open_in_memory(&key(1)).unwrap();
    let ids = load_design_state(&mut db).unwrap();
    let c = db.conn();
    let snacks = repo::category_id(c, "snacks").unwrap();
    let ts = manila_to_unix(design_today(), 18, 0).unwrap();
    let id = repo::insert_transaction(c, &NewTransaction {
        share: ShareMode::HALF,
        ..NewTransaction::expense(ts, Centavos(10_101), ids.gcash, snacks)
    }).unwrap();
    let (amt, mine): (i64, i64) = c
        .query_row("SELECT amount, my_share_amount FROM transactions WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((amt, mine), (10_101, 5_051));
    // The DB refuses a share larger than the amount.
    assert!(c.execute("UPDATE transactions SET my_share_amount = amount + 1 WHERE id = ?1", [id]).is_err());
}

#[test]
fn design_fixture_reproduces_the_screens() {
    let mut db = Db::open_in_memory(&key(1)).unwrap();
    let ids = load_design_state(&mut db).unwrap();
    let c = db.conn();

    // Loans screen: what's left on each loan.
    assert_eq!(repo::loan_balance(c, ids.salary_loan).unwrap(), Centavos::from_pesos(59_500));
    assert_eq!(repo::loan_balance(c, ids.laptop_loan).unwrap(), Centavos::from_pesos(9_000));
    assert_eq!(repo::loan_balance(c, ids.lending_app).unwrap(), Centavos::from_pesos(4_200));
    assert_eq!(repo::loan_balance(c, ids.spaylater).unwrap(), Centavos::from_pesos(3_440));

    // Home: ₱735 spent today, ₱1,180 yesterday (Manila days).
    let d17 = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    let from = manila_to_unix(d17, 0, 0).unwrap();
    let to = manila_to_unix(design_today().succ_opt().unwrap(), 0, 0).unwrap();
    let days = repo::daily_spending(c, from, to).unwrap();
    assert_eq!(days[&design_today()], Centavos::from_pesos(735));
    assert_eq!(days[&d17], Centavos::from_pesos(1_180));

    // Cards: re-classifying as of today keeps Nov statements as they were and leaves Dec open.
    assert_eq!(repo::refresh_statement_statuses(c, design_today()).unwrap(), 0);
    // After 30 Dec with nothing paid, the RCBC December statement turns late.
    let jan2 = NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
    assert_eq!(repo::refresh_statement_statuses(c, jan2).unwrap(), 1);
    let st: String = c.query_row(
        "SELECT status FROM card_statements WHERE account_id = ?1 AND statement_date = '2026-12-10'", [ids.rcbc_visa], |r| r.get(0)).unwrap();
    assert_eq!(st, "late");
}

#[test]
fn settings_round_trip() {
    let db = Db::open_in_memory(&key(1)).unwrap();
    let c = db.conn();
    assert_eq!(repo::get_setting(c, "currency").unwrap().as_deref(), Some("\"PHP\""));
    repo::set_setting(c, "lock", "true").unwrap();
    repo::set_setting(c, "lock", "false").unwrap();
    assert_eq!(repo::get_setting(c, "lock").unwrap().as_deref(), Some("false"));
}

#[test]
fn a_typed_account_word_starts_a_word_of_the_name() {
    let mut db = Db::open_in_memory(&key(1)).unwrap();
    load_design_state(&mut db).unwrap();
    let name = |w: &str| {
        let id = repo::account_by_word(db.conn(), w).unwrap()?;
        db.conn().query_row("SELECT name FROM accounts WHERE id = ?1", [id], |r| r.get::<_, String>(0)).ok()
    };
    assert_eq!(name("cash").as_deref(), Some("Cash on hand"));
    assert_eq!(name("gcash").as_deref(), Some("GCash"));
    assert_eq!(name("maya").as_deref(), Some("Maya"));
    assert_eq!(name("shopeepay"), None);
    // A wallet that holds cash under another name is found by its type.
    db.conn().execute("UPDATE accounts SET name = 'Wallet' WHERE name = 'Cash on hand'", []).unwrap();
    assert_eq!(repo::account_by_word(db.conn(), "cash").unwrap(), Some(4));
}

#[test]
fn an_edit_form_opens_with_the_exact_amount() {
    let mut db = Db::open_in_memory(&key(1)).unwrap();
    load_design_state(&mut db).unwrap();
    let at = manila_to_unix(design_today(), 17, 45).unwrap();
    let id: i64 = db.conn().query_row("SELECT id FROM transactions WHERE type = 'expense' AND loan_id IS NULL AND occurred_at <= ?1 ORDER BY occurred_at DESC, id DESC LIMIT 1", [at], |r| r.get(0)).unwrap();
    let (cat, acct): (i64, i64) = db.conn().query_row("SELECT category_id, account_id FROM transactions WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    repo::update_expense(db.conn(), id, "1,234.50", cat, acct, None).unwrap();
    let v = crate::views::transactions(db.conn(), chrono::DateTime::from_timestamp(at, 0).unwrap(), None, 50).unwrap();
    let row = v.days.iter().flat_map(|d| &d.rows).find(|r| r.id == id).unwrap();
    assert_eq!((row.amount.as_str(), row.amount_text.as_str()), ("₱1,235", "₱1,234.50"));
    // Saving it unchanged keeps the centavos.
    repo::update_expense(db.conn(), id, &row.amount_text, cat, acct, Some("note")).unwrap();
    let cents: i64 = db.conn().query_row("SELECT amount FROM transactions WHERE id = ?1", [id], |r| r.get(0)).unwrap();
    assert_eq!(cents, 123_450);
}
