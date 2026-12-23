//! CSV import and export, and the year's summary (PLAN §10 Phase 3). An import is a preview
//! first: categories suggested from the user's own habits, likely duplicates switched off,
//! and nothing saved until the user confirms.

use std::collections::BTreeMap;

use budget_core::Centavos;
use budget_core::capture::merchant_key;
use budget_core::statement::{Statement, decimal, read_statement, write_csv_row};
use budget_core::time::{local_date_unix, manila, manila_to_unix};
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{DbError, Result};
use crate::repo::{NewTransaction, TxKind, date_str, insert_transaction};
use crate::views::{Choice, peso};

/// Excel reads a CSV as UTF-8 only with this mark.
const BOM: &str = "\u{feff}";

/// Every transaction, oldest first.
pub fn export_transactions(conn: &Connection) -> Result<(String, usize)> {
    let mut out = String::from(BOM);
    write_csv_row(&mut out, &["Date", "Time", "Type", "Amount", "My share", "Account", "To account", "Group", "Category", "Merchant", "Note", "Loan", "Outing", "Platform", "Source"]);
    let mut st = conn.prepare(
        "SELECT t.occurred_at, t.type, t.amount, t.my_share_amount, a.name, b.name, g.name, c.name, t.merchant, t.note,
                COALESCE(l.purpose, l.lender), (SELECT group_concat(x.name, ' + ') FROM transaction_tags tt JOIN tags x ON x.id = tt.tag_id WHERE tt.transaction_id = t.id),
                p.name, t.source
         FROM transactions t JOIN accounts a ON a.id = t.account_id LEFT JOIN accounts b ON b.id = t.to_account_id
         LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id LEFT JOIN loans l ON l.id = t.loan_id
         LEFT JOIN online_orders o ON o.id = t.online_order_id LEFT JOIN platforms p ON p.id = o.platform_id
         ORDER BY t.occurred_at, t.id",
    )?;
    let mut rows = st.query([])?;
    let mut n = 0;
    while let Some(r) = rows.next()? {
        let when = DateTime::<Utc>::from_timestamp(r.get(0)?, 0).unwrap_or_default().with_timezone(&manila());
        let t = |i: usize| r.get::<_, Option<String>>(i).map(|v| v.unwrap_or_default());
        let (amount, mine) = (decimal(Centavos(r.get(2)?)), decimal(Centavos(r.get(3)?)));
        write_csv_row(&mut out, &[
            &when.format("%Y-%m-%d").to_string(), &when.format("%H:%M").to_string(), &t(1)?, &amount, &mine, &t(4)?, &t(5)?, &t(6)?, &t(7)?, &t(8)?, &t(9)?, &t(10)?, &t(11)?, &t(12)?, &t(13)?,
        ]);
        n += 1;
    }
    Ok((out, n))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub name: String,
    pub amount: String,
}

/// The year in totals (handy for freelance tax filing: received amounts by kind and month).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Annual {
    pub year: i32,
    pub years: Vec<i32>,
    pub income: Vec<Line>,
    pub income_total: String,
    pub spending: Vec<Line>,
    pub spending_total: String,
    pub saved: String,
    pub note: String,
}

struct Year {
    income: BTreeMap<&'static str, [i64; 12]>,
    spending: Vec<(String, String, [i64; 12])>,
    saved: [i64; 12],
}

pub(crate) fn income_word(kind: &str) -> &'static str {
    match kind {
        "payroll" => "Payroll",
        "incentive" => "Incentives",
        "commission" => "Commissions",
        "freelance" => "Freelance",
        _ => "Other",
    }
}

fn year_of(conn: &Connection, year: i32) -> Result<Year> {
    let start = |y: i32| NaiveDate::from_ymd_opt(y, 1, 1).and_then(|d| manila_to_unix(d, 0, 0)).ok_or_else(|| DbError::Invalid("unknown year".into()));
    let (from, to) = (start(year)?, start(year + 1)?);
    let month = |ts: i64| local_date_unix(ts).map(|d| chrono::Datelike::month0(&d) as usize).unwrap_or(0);
    let mut y = Year { income: BTreeMap::new(), spending: Vec::new(), saved: [0; 12] };
    // Refunds on orders already shrink the purchase, so they aren't income.
    let mut st = conn.prepare("SELECT t.occurred_at, t.amount, COALESCE(e.type, 'other') FROM transactions t LEFT JOIN income_events e ON e.id = t.income_event_id WHERE t.type = 'income' AND t.online_order_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2")?;
    let mut rows = st.query(params![from, to])?;
    while let Some(r) = rows.next()? {
        y.income.entry(income_word(&r.get::<_, String>(2)?)).or_insert([0; 12])[month(r.get(0)?)] += r.get::<_, i64>(1)?;
    }
    let mut st = conn.prepare(
        "SELECT t.occurred_at, t.my_share_amount, COALESCE(g.name, 'Uncategorised'), COALESCE(c.name, 'Uncategorised')
         FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND t.occurred_at >= ?1 AND t.occurred_at < ?2 ORDER BY COALESCE(g.sort, 99), COALESCE(c.sort, 99), 4",
    )?;
    let mut rows = st.query(params![from, to])?;
    while let Some(r) = rows.next()? {
        let (g, c): (String, String) = (r.get(2)?, r.get(3)?);
        let at = match y.spending.iter().position(|(a, b, _)| *a == g && *b == c) {
            Some(i) => i,
            None => {
                y.spending.push((g, c, [0; 12]));
                y.spending.len() - 1
            }
        };
        y.spending[at].2[month(r.get(0)?)] += r.get::<_, i64>(1)?;
    }
    let mut st = conn.prepare("SELECT t.occurred_at, t.amount FROM transactions t JOIN accounts a ON a.id = t.to_account_id WHERE t.type = 'transfer' AND a.type <> 'credit' AND a.purpose IN ('emergency','sinking','goal') AND t.occurred_at >= ?1 AND t.occurred_at < ?2")?;
    let mut rows = st.query(params![from, to])?;
    while let Some(r) = rows.next()? {
        y.saved[month(r.get(0)?)] += r.get::<_, i64>(1)?;
    }
    Ok(y)
}

const ANNUAL_NOTE: &str = "A list of what you logged, not a tax computation: check it against your own records before filing.";

pub fn annual(conn: &Connection, now: DateTime<Utc>, year: Option<i32>) -> Result<Annual> {
    let this = chrono::Datelike::year(&now.with_timezone(&manila()));
    let first: Option<i64> = conn.query_row("SELECT MIN(occurred_at) FROM transactions", [], |r| r.get(0))?;
    let first = first.and_then(local_date_unix).map(|d| chrono::Datelike::year(&d)).unwrap_or(this).min(this);
    let year = year.unwrap_or(this).clamp(first, this);
    let y = year_of(conn, year)?;
    let sum = |a: &[i64; 12]| a.iter().sum::<i64>();
    let mut groups: Vec<(String, i64)> = Vec::new();
    for (g, _, m) in &y.spending {
        match groups.iter_mut().find(|(n, _)| n == g) {
            Some(x) => x.1 += sum(m),
            None => groups.push((g.clone(), sum(m))),
        }
    }
    let line = |n: &str, a: i64| Line { name: n.into(), amount: peso(Centavos(a)) };
    Ok(Annual {
        year,
        years: (first..=this).rev().collect(),
        income_total: peso(Centavos(y.income.values().map(sum).sum())),
        income: y.income.iter().map(|(k, m)| line(k, sum(m))).collect(),
        spending_total: peso(Centavos(groups.iter().map(|g| g.1).sum())),
        spending: groups.iter().filter(|g| g.1 > 0).map(|(n, a)| line(n, *a)).collect(),
        saved: peso(Centavos(sum(&y.saved))),
        note: ANNUAL_NOTE.into(),
    })
}

/// The year month by month: income by kind, spending by category, money saved.
pub fn annual_csv(conn: &Connection, year: i32) -> Result<String> {
    let y = year_of(conn, year)?;
    let mut out = String::from(BOM);
    write_csv_row(&mut out, &[&format!("Budget Tracker summary {year}"), ANNUAL_NOTE]);
    write_csv_row(&mut out, &["Section", "Name", "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Total"]);
    let mut row = |section: &str, name: &str, m: &[i64; 12]| {
        let cells: Vec<String> = m.iter().copied().chain([m.iter().sum()]).map(|v| decimal(Centavos(v))).collect();
        let mut all = vec![section, name];
        all.extend(cells.iter().map(String::as_str));
        write_csv_row(&mut out, &all);
    };
    let total = |rows: &mut dyn Iterator<Item = &[i64; 12]>| {
        let mut t = [0; 12];
        for r in rows {
            for (a, b) in t.iter_mut().zip(r) {
                *a += b;
            }
        }
        t
    };
    for (k, m) in &y.income {
        row("Income", k, m);
    }
    row("Income", "Total income", &total(&mut y.income.values()));
    for (g, c, m) in &y.spending {
        row(g, c, m);
    }
    row("Spending", "Total spending", &total(&mut y.spending.iter().map(|s| &s.2)));
    row("Savings", "Moved to savings", &y.saved);
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRow {
    pub line: usize,
    pub date_text: String,
    pub description: String,
    pub amount_text: String,
    /// out | in
    pub flow: &'static str,
    pub category_id: Option<i64>,
    /// The same amount within a day is already logged.
    pub duplicate: bool,
    pub include: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportView {
    pub rows: Vec<ImportRow>,
    pub notes: Vec<String>,
    pub accounts: Vec<Choice>,
    pub categories: Vec<Choice>,
}

/// What the user left on, and the category they chose.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChoice {
    pub line: usize,
    pub category_id: Option<i64>,
}

/// The statement, with in and out swapped when the user says so.
fn statement(text: &str, flip: bool) -> Result<Statement> {
    let mut s = read_statement(text).map_err(DbError::Invalid)?;
    if flip {
        for r in &mut s.rows {
            r.amount = Centavos(-r.amount.get());
        }
    }
    Ok(s)
}

fn suggest(conn: &Connection, description: &str) -> Result<Option<i64>> {
    if description.is_empty() { Ok(None) } else { crate::capture::suggest_category(conn, Some(description)) }
}

pub fn preview(conn: &Connection, text: &str, account_id: Option<i64>, flip: bool) -> Result<ImportView> {
    let s = statement(text, flip)?;
    // Each logged transaction can explain only one line of the file.
    let mut used = std::collections::BTreeSet::new();
    let mut rows = Vec::new();
    for r in &s.rows {
        let day = manila_to_unix(r.date, 0, 0).unwrap_or(0);
        let kind = if r.amount.get() < 0 { "expense" } else { "income" };
        let mut st = conn.prepare_cached(
            "SELECT id FROM transactions WHERE amount = ?1 AND (type = ?2 OR type = 'transfer') AND occurred_at >= ?3 AND occurred_at < ?4
               AND (?5 IS NULL OR account_id = ?5 OR to_account_id = ?5) ORDER BY abs(occurred_at - ?6)",
        )?;
        let same = st
            .query_map(params![r.amount.get().abs(), kind, day - 86_400, day + 2 * 86_400, account_id, day + 43_200], |x| x.get::<_, i64>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let duplicate = same.into_iter().find(|id| used.insert(*id)).is_some();
        let out = kind == "expense";
        let category_id = if out { suggest(conn, &r.description)? } else { None };
        rows.push(ImportRow {
            line: r.line,
            date_text: r.date.format("%b %-d, %Y").to_string(),
            description: if r.description.is_empty() { "No description".into() } else { r.description.clone() },
            amount_text: Centavos(r.amount.get().abs()).format_peso(),
            flow: if out { "out" } else { "in" },
            category_id,
            duplicate,
            // Money in is usually pay or a move between own accounts, which are logged elsewhere.
            include: out && category_id.is_some() && !duplicate,
        });
    }
    let mut notes = Vec::new();
    if s.unsigned {
        notes.push("This file doesn't say which amounts are in or out, so they're all read as money out.".to_string());
    }
    if let Some(df) = s.day_first {
        let first = &s.rows[0];
        notes.push(format!("Dates are read {} first, so the first line is {}.", if df { "day" } else { "month" }, first.date.format("%B %-d, %Y")));
    }
    if s.skipped > 0 {
        notes.push(format!("{} {} left out: no date or amount, or a transfer.", s.skipped, if s.skipped == 1 { "line was" } else { "lines were" }));
    }
    let choices = |sql: &str| -> Result<Vec<Choice>> {
        let mut st = conn.prepare(sql)?;
        Ok(st.query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?.collect::<std::result::Result<Vec<_>, _>>()?)
    };
    Ok(ImportView {
        rows,
        notes,
        accounts: choices("SELECT id, name FROM accounts WHERE active = 1 ORDER BY type = 'credit', id")?,
        categories: choices("SELECT c.id, c.name FROM categories c JOIN category_groups g ON g.id = c.group_id WHERE c.active = 1 AND g.key <> 'savings' ORDER BY g.sort, c.sort")?,
    })
}

/// Saves the lines the user kept, all or none, and remembers categories they changed.
pub fn import(conn: &mut Connection, text: &str, account_id: i64, flip: bool, choices: &[ImportChoice]) -> Result<usize> {
    let s = statement(text, flip)?;
    let tx = conn.transaction()?;
    tx.query_row("SELECT 1 FROM accounts WHERE id = ?1 AND active = 1", [account_id], |_| Ok(())).optional()?.ok_or(DbError::NotFound("account"))?;
    let mut done = std::collections::BTreeSet::new();
    for c in choices {
        let r = s.rows.iter().find(|r| r.line == c.line).ok_or(DbError::NotFound("line"))?;
        if !done.insert(c.line) {
            continue;
        }
        let (h, m) = r.time.unwrap_or((12, 0));
        let at = manila_to_unix(r.date, h, m).ok_or_else(|| DbError::Invalid(format!("line {} has a bad date", r.line)))?;
        let amount = Centavos(r.amount.get().abs());
        let name = (!r.description.is_empty()).then_some(r.description.as_str());
        if r.amount.get() < 0 {
            let cat = c.category_id.ok_or_else(|| DbError::Invalid(format!("choose a category for {} on {}", name.unwrap_or("the line"), r.date.format("%b %-d"))))?;
            if let Some(n) = name {
                if suggest(&tx, n)? != Some(cat) {
                    tx.execute(
                        "INSERT INTO merchant_aliases (raw_text, merchant, default_category_id) VALUES (?1, ?2, ?3)
                         ON CONFLICT (raw_text) DO UPDATE SET default_category_id = excluded.default_category_id",
                        params![merchant_key(n), n, cat],
                    )?;
                }
            }
            insert_transaction(&tx, &NewTransaction { merchant: name, source: "import", ..NewTransaction::expense(at, amount, account_id, cat) })?;
        } else {
            tx.execute(
                "INSERT INTO income_events (type, source, actual_date, actual_amount, status, account_id) VALUES ('other', ?1, ?2, ?3, 'received', ?4)",
                params![name, date_str(r.date), amount.get(), account_id],
            )?;
            let ev = tx.last_insert_rowid();
            insert_transaction(&tx, &NewTransaction {
                kind: TxKind::Income,
                category_id: None,
                income_event_id: Some(ev),
                merchant: name.or(Some("Other income")),
                source: "import",
                ..NewTransaction::expense(at, amount, account_id, 0)
            })?;
        }
    }
    tx.commit()?;
    Ok(done.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{FixtureIds, load_design_state};
    use crate::repo::category_id;
    use crate::{Db, DbKey};

    fn db() -> (Db, FixtureIds) {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        (db, ids)
    }

    const FILE: &str = "Date,Description,Debit,Credit\n12/18/2026,PUREGOLD QC,95.00,\n12/18/2026,PUREGOLD QC,95.00,\n12/16/2026,ALING NENA STORE,80.00,\n12/15/2026,JOLLIBEE EDSA,210.50,\n12/03/2026,FROM PAYROLL,,1000.00\n";

    #[test]
    fn preview_suggests_and_spots_duplicates() {
        let (db, ids) = db();
        let v = preview(db.conn(), FILE, Some(ids.cash), false).unwrap();
        // One ₱95 Puregold is already logged, so only the first of the two is a duplicate.
        assert_eq!(v.rows.iter().map(|r| r.duplicate).collect::<Vec<_>>(), [true, false, false, false, false]);
        assert_eq!(v.rows.iter().map(|r| r.include).collect::<Vec<_>>(), [false, true, false, true, false]);
        assert_eq!(v.rows[3].category_id, Some(category_id(db.conn(), "restaurant").unwrap()));
        assert_eq!((v.rows[4].flow, v.rows[4].category_id), ("in", None));
        assert_eq!(v.rows[3].amount_text, "₱210.50");
        assert!(v.notes[0].contains("month first"), "{:?}", v.notes);
        // Another account's transactions don't make duplicates.
        assert!(!preview(db.conn(), FILE, Some(ids.maya), false).unwrap().rows[0].duplicate);
    }

    #[test]
    fn import_saves_once_and_learns_the_category() {
        let (mut db, ids) = db();
        let n = |c: &Connection| c.query_row("SELECT count(*) FROM transactions WHERE source = 'import'", [], |r| r.get::<_, i64>(0)).unwrap();
        // A line without a category stops everything.
        let bad = [ImportChoice { line: 3, category_id: Some(category_id(db.conn(), "groceries").unwrap()) }, ImportChoice { line: 4, category_id: None }];
        assert!(import(db.conn_mut(), FILE, ids.cash, false, &bad).unwrap_err().to_string().contains("ALING NENA"));
        assert_eq!(n(db.conn()), 0);
        let snacks = category_id(db.conn(), "snacks").unwrap();
        let ok = [ImportChoice { line: 4, category_id: Some(snacks) }, ImportChoice { line: 6, category_id: None }];
        assert_eq!(import(db.conn_mut(), FILE, ids.cash, false, &ok).unwrap(), 2);
        assert_eq!(n(db.conn()), 2);
        let v = preview(db.conn(), FILE, Some(ids.cash), false).unwrap();
        assert!(v.rows[2].duplicate && v.rows[4].duplicate, "a second import finds them");
        assert_eq!(v.rows[2].category_id, Some(snacks), "learned");
    }

    #[test]
    fn export_reads_back_as_a_statement() {
        let (db, _) = db();
        let (csv, n) = export_transactions(db.conn()).unwrap();
        let total: i64 = db.conn().query_row("SELECT count(*) FROM transactions", [], |r| r.get(0)).unwrap();
        assert_eq!(n as i64, total);
        let s = read_statement(&csv).unwrap();
        let sum = |t: &str| db.conn().query_row("SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE type = ?1", [t], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(s.rows.iter().filter(|r| r.amount.get() < 0).map(|r| -r.amount.get()).sum::<i64>(), sum("expense"));
        assert_eq!(s.rows.iter().filter(|r| r.amount.get() > 0).map(|r| r.amount.get()).sum::<i64>(), sum("income"));
        assert!(s.rows.iter().any(|r| r.description.contains("Puregold") && r.time == Some((17, 40))));
    }

    #[test]
    fn annual_summary_adds_up() {
        let (db, _) = db();
        let now = DateTime::<Utc>::from_timestamp(manila_to_unix(crate::fixtures::design_today(), 18, 0).unwrap(), 0).unwrap();
        let a = annual(db.conn(), now, None).unwrap();
        assert_eq!((a.year, a.years.as_slice()), (2026, [2026].as_slice()));
        let spent: i64 = db.conn().query_row("SELECT SUM(my_share_amount) FROM transactions WHERE type = 'expense'", [], |r| r.get(0)).unwrap();
        assert_eq!(a.spending_total, peso(Centavos(spent)));
        let csv = annual_csv(db.conn(), 2026).unwrap();
        assert!(csv.contains("Total spending") && csv.contains(&format!(",{}\r\n", decimal(Centavos(spent)))), "{csv}");
    }
}
