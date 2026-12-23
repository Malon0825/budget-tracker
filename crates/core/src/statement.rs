//! CSV in and out (PLAN §10 Phase 3): a bank or e-wallet statement saved as CSV becomes
//! signed rows to check before anything is saved, and exports are written so that a
//! spreadsheet never runs a cell as a formula.

use chrono::NaiveDate;

use crate::money::{Centavos, parse_amount};

/// One line of a statement. `amount` is negative when money left the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 1-based line of the file's table, to name it in messages.
    pub line: usize,
    pub date: NaiveDate,
    pub time: Option<(u32, u32)>,
    pub description: String,
    pub amount: Centavos,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub rows: Vec<Row>,
    /// Lines with no usable date or amount (balances, notes, totals).
    pub skipped: usize,
    /// How "03/04/2026" was read, when the file has such dates.
    pub day_first: Option<bool>,
    /// The file's amounts have no sign or in/out column: taken as money out.
    pub unsigned: bool,
}

/// Splits CSV text: quotes, doubled quotes, line breaks inside quotes; the delimiter is
/// whichever of `,` `;` tab the first lines use most.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let head: String = text.lines().take(10).collect::<Vec<_>>().join("\n");
    let delim = [',', ';', '\t'].into_iter().max_by_key(|d| (head.matches(*d).count(), *d == ',')).unwrap_or(',');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if c == delim {
            row.push(std::mem::take(&mut cell).trim().to_string());
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell).trim().to_string());
            rows.push(std::mem::take(&mut row));
        } else if c != '\r' {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell.trim().to_string());
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

/// Appends one CSV line. Text that a spreadsheet would run as a formula gets a leading `'`.
pub fn write_csv_row(out: &mut String, cells: &[&str]) {
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let risky = c.starts_with(['=', '+', '-', '@', '\t', '\r']) && parse_signed(c).is_none();
        let safe = if risky { format!("'{c}") } else { (*c).to_string() };
        if safe.contains([',', '"', '\n', '\r', ';']) {
            out.push('"');
            out.push_str(&safe.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(&safe);
        }
    }
    out.push_str("\r\n");
}

/// Plain decimal for a CSV cell: "1234.50".
pub fn decimal(c: Centavos) -> String {
    let a = c.get().unsigned_abs();
    format!("{}{}.{:02}", if c.get() < 0 { "-" } else { "" }, a / 100, a % 100)
}

/// "-1,234.50", "(1,234.50)", "₱1,234.50 DR", "PHP 45.00 CR". DR and brackets are out.
fn parse_signed(cell: &str) -> Option<Centavos> {
    let mut t = cell.trim().to_uppercase();
    let mut neg = false;
    if t.ends_with("DR") || t.ends_with("CR") {
        neg = t.ends_with("DR");
        t.truncate(t.len() - 2);
    }
    let mut t = t.trim().to_string();
    if t.starts_with('(') && t.ends_with(')') {
        neg = true;
        t = t[1..t.len() - 1].to_string();
    }
    let t = t.replace("PHP", "").replace(['₱', ' ', '\u{a0}'], "").replace('\u{2212}', "-");
    let t = t.trim_start_matches('P');
    let (t, minus) = match t.strip_prefix('-').or_else(|| t.strip_suffix('-')) {
        Some(r) => (r, true),
        None => (t.strip_prefix('+').unwrap_or(t), false),
    };
    let t = t.trim_start_matches(['₱', 'P']);
    let a = parse_amount(t)?;
    Some(if neg || minus { Centavos(-a.get()) } else { a })
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

enum Cell {
    Date(NaiveDate),
    /// Two numbers whose order the file decides, and the year.
    Pair(u32, u32, i32),
}

fn year(y: i32) -> i32 {
    if y < 100 { 2000 + y } else { y }
}

fn date_cell(cell: &str) -> Option<(Cell, Option<(u32, u32)>)> {
    let t = cell.trim().trim_start_matches('\'').replace(['T', ','], " ");
    let words: Vec<&str> = t.split_whitespace().collect();
    let mut time = None;
    let mut date_words = Vec::new();
    let pm = words.iter().any(|w| w.eq_ignore_ascii_case("pm"));
    let am = words.iter().any(|w| w.eq_ignore_ascii_case("am"));
    for w in &words {
        if w.contains(':') {
            let lower = w.to_lowercase();
            let (pm, am) = (pm || lower.ends_with("pm"), am || lower.ends_with("am"));
            let mut p = lower.trim_end_matches(['a', 'p', 'm', 'z']).split(':');
            let (h, m) = (p.next()?.parse::<u32>().ok()?, p.next()?.parse::<u32>().ok()?);
            let h = if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h };
            time = (h < 24 && m < 60).then_some((h, m));
        } else if !w.eq_ignore_ascii_case("am") && !w.eq_ignore_ascii_case("pm") {
            date_words.push(*w);
        }
    }
    let joined = date_words.join("-").replace(['/', '.'], "-");
    let parts: Vec<&str> = joined.split('-').filter(|p| !p.is_empty()).collect();
    if parts.len() != 3 {
        return None;
    }
    let month = |s: &str| {
        let l = s.to_lowercase();
        l.get(..3).and_then(|k| MONTHS.iter().position(|m| *m == k)).map(|i| i as u32 + 1)
    };
    let num = |s: &str| s.parse::<i32>().ok();
    if let (Some(m), Some(d), Some(y)) = (month(parts[0]), num(parts[1]), num(parts[2])) {
        return NaiveDate::from_ymd_opt(year(y), m, d as u32).map(|d| (Cell::Date(d), time));
    }
    if let (Some(d), Some(m), Some(y)) = (num(parts[0]), month(parts[1]), num(parts[2])) {
        return NaiveDate::from_ymd_opt(year(y), m, d as u32).map(|d| (Cell::Date(d), time));
    }
    let (a, b, c) = (num(parts[0])?, num(parts[1])?, num(parts[2])?);
    if parts[0].len() == 4 {
        return NaiveDate::from_ymd_opt(a, b as u32, c as u32).map(|d| (Cell::Date(d), time));
    }
    ((1..=31).contains(&a) && (1..=31).contains(&b)).then_some((Cell::Pair(a as u32, b as u32, year(c)), time))
}

#[derive(Default)]
struct Columns {
    date: Option<usize>,
    time: Option<usize>,
    text: Vec<usize>,
    amount: Option<usize>,
    out: Option<usize>,
    into: Option<usize>,
    kind: Option<usize>,
}

fn columns(header: &[String]) -> Option<Columns> {
    let mut c = Columns::default();
    for (i, h) in header.iter().enumerate() {
        let h = h.to_lowercase();
        let has = |ws: &[&str]| ws.iter().any(|w| h.contains(w));
        if h.is_empty() || has(&["balance", "currency"]) {
            continue;
        }
        if c.date.is_none() && has(&["date"]) {
            c.date = Some(i);
        } else if h == "time" {
            c.time = Some(i);
        } else if c.out.is_none() && (has(&["debit", "withdraw", "money out", "paid out"]) && !has(&["credit"])) {
            c.out = Some(i);
        } else if c.into.is_none() && (has(&["credit", "deposit", "money in", "paid in"]) && !has(&["debit", "card"])) {
            c.into = Some(i);
        } else if c.amount.is_none() && has(&["amount"]) {
            c.amount = Some(i);
        } else if c.kind.is_none() && (h == "type" || has(&["transaction type", "dr/cr", "debit/credit"])) {
            c.kind = Some(i);
        } else if has(&["description", "details", "particular", "merchant", "narration", "remarks", "payee", "note"]) {
            c.text.push(i);
        }
    }
    (c.date.is_some() && (c.amount.is_some() || c.out.is_some() || c.into.is_some())).then_some(c)
}

/// Reads a statement: finds the header row, the date, text and amount columns, and the sign.
pub fn read_statement(text: &str) -> Result<Statement, String> {
    let table = parse_csv(text);
    let (at, cols) = table
        .iter()
        .take(30)
        .enumerate()
        .find_map(|(i, r)| columns(r).map(|c| (i, c)))
        .ok_or("This file has no row naming a date column and an amount (or debit and credit) column.")?;
    let date_col = cols.date.unwrap_or(0);
    let body = &table[at + 1..];
    let cell = |r: &[String], i: Option<usize>| i.and_then(|i| r.get(i)).cloned().unwrap_or_default();

    let (mut first_big, mut second_big, mut pairs) = (0, 0, 0);
    for r in body {
        if let Some((Cell::Pair(a, b, _), _)) = date_cell(&cell(r, Some(date_col))) {
            pairs += 1;
            first_big += usize::from(a > 12);
            second_big += usize::from(b > 12);
        }
    }
    // Month first is what most PH banks print; the file's own dates decide when they can.
    let day_first = first_big > second_big;

    let mut rows = Vec::new();
    let mut skipped = 0;
    let mut signed = cols.out.is_some() || cols.into.is_some();
    for (n, r) in body.iter().enumerate() {
        let when = date_cell(&cell(r, Some(date_col))).and_then(|(d, t)| {
            let d = match d {
                Cell::Date(d) => Some(d),
                Cell::Pair(a, b, y) if day_first => NaiveDate::from_ymd_opt(y, b, a),
                Cell::Pair(a, b, y) => NaiveDate::from_ymd_opt(y, a, b),
            }?;
            Some((d, t))
        });
        let kind = cell(r, cols.kind).to_lowercase();
        let moved = |i: Option<usize>| parse_signed(&cell(r, i)).filter(|a| a.get() != 0);
        let amount = match (moved(cols.out), moved(cols.into), moved(cols.amount)) {
            (Some(o), None, _) => Some(Centavos(-o.get().abs())),
            (None, Some(i), _) => Some(Centavos(i.get().abs())),
            (None, None, Some(a)) => {
                let out = ["debit", "dr", "expense", "withdrawal", "payment", "purchase", "cash out"].iter().any(|k| kind == *k);
                let into = ["credit", "cr", "income", "deposit", "refund", "cash in"].iter().any(|k| kind == *k);
                signed |= out || into || a.get() < 0;
                Some(if out { Centavos(-a.get().abs()) } else if into { Centavos(a.get().abs()) } else { a })
            }
            _ => None,
        };
        // A move between own accounts isn't spending or income.
        let (Some((date, time)), Some(amount), false) = (when, amount, kind == "transfer") else {
            skipped += 1;
            continue;
        };
        let time = time.or_else(|| {
            let t = cell(r, cols.time);
            let mut p = t.split(':');
            let (h, m) = (p.next()?.parse().ok()?, p.next()?.get(..2)?.parse().ok()?);
            (h < 24 && m < 60).then_some((h, m))
        });
        let description = cols.text.iter().map(|i| cell(r, Some(*i))).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let description = description.strip_prefix('\'').unwrap_or(&description).split_whitespace().collect::<Vec<_>>().join(" ");
        rows.push(Row { line: at + 2 + n, date, time, description, amount });
    }
    if rows.is_empty() {
        return Err("No line in this file has both a date and an amount.".into());
    }
    if !signed {
        for r in &mut rows {
            r.amount = Centavos(-r.amount.get());
        }
    }
    Ok(Statement { rows, skipped, day_first: (pairs > 0).then_some(day_first), unsigned: !signed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn bank_statement_with_debit_and_credit() {
        let s = read_statement(
            "Account Number:,1234\r\n\r\nTransaction Date,Description,Debit,Credit,Running Balance\r\n\
             12/03/2026,\"PAYROLL, ACME\",,\"17,500.00\",\"20,000.00\"\r\n12/18/2026,PETRON EDSA,300.00,,\"19,700.00\"\r\n,Ending balance,,,\"19,700.00\"\r\n",
        )
        .unwrap();
        assert_eq!(s.rows.len(), 2);
        assert_eq!(s.skipped, 1);
        assert_eq!(s.day_first, Some(false));
        assert_eq!(s.rows[0].description, "PAYROLL, ACME");
        assert_eq!(s.rows[0].amount, Centavos::from_pesos(17_500));
        assert_eq!((s.rows[1].date, s.rows[1].amount), (d(2026, 12, 18), Centavos::from_pesos(-300)));
    }

    #[test]
    fn wallet_statement_signed_amounts_and_times() {
        let s = read_statement("Date and Time;Details;Amount\n2026-12-18 05:40 PM;Puregold;-95.00\n2026-12-18 12:05 AM;From J.;+1,000.00\n").unwrap();
        assert_eq!(s.rows[0].time, Some((17, 40)));
        assert_eq!(s.rows[1].time, Some((0, 5)));
        assert_eq!(s.rows[0].amount, Centavos::from_pesos(-95));
        assert_eq!(s.rows[1].amount, Centavos::from_pesos(1_000));
        assert!(!s.unsigned);
    }

    #[test]
    fn day_first_is_read_from_the_file() {
        let s = read_statement("Date,Particulars,Amount\n18/12/2026,A,(10.00)\n03/12/2026,B,(5.50)\n").unwrap();
        assert_eq!(s.day_first, Some(true));
        assert_eq!(s.rows[1].date, d(2026, 12, 3));
        assert_eq!(s.rows[1].amount, Centavos(-550));
    }

    #[test]
    fn named_months_and_unsigned_amounts() {
        let s = read_statement("Posting Date\tDescription\tAmount\nDec 18, 2026\tShopee\tP1,250.75\n5-Jan-27\tLazada\t₱90\n").unwrap();
        assert!(s.unsigned);
        assert_eq!(s.rows[0].amount, Centavos(-125_075));
        assert_eq!(s.rows[1].date, d(2027, 1, 5));
    }

    #[test]
    fn type_column_gives_the_sign_and_transfers_are_left_out() {
        let s = read_statement("Date,Time,Type,Amount,Merchant\n2026-12-18,17:40,expense,95.00,Puregold\n2026-12-17,09:00,income,17500.00,Payroll\n2026-12-17,10:00,transfer,500.00,GCash\n").unwrap();
        assert_eq!(s.rows.iter().map(|r| r.amount.get()).collect::<Vec<_>>(), [-9_500, 1_750_000]);
        assert_eq!(s.skipped, 1);
        assert_eq!(s.rows[0].time, Some((17, 40)));
    }

    #[test]
    fn a_file_without_the_columns_is_refused() {
        assert!(read_statement("Name,Age\nA,3\n").is_err());
        assert!(read_statement("").is_err());
        assert!(read_statement("Date,Description,Amount\nsoon,x,much\n").is_err());
    }

    #[test]
    fn written_cells_come_back_and_formulas_are_defused() {
        let mut out = String::new();
        write_csv_row(&mut out, &["a, \"b\"", "=HYPERLINK(1)", "-95.00", "line\nbreak", "-cmd"]);
        assert_eq!(out, "\"a, \"\"b\"\"\",'=HYPERLINK(1),-95.00,\"line\nbreak\",'-cmd\r\n");
        assert_eq!(parse_csv(&out)[0], ["a, \"b\"", "'=HYPERLINK(1)", "-95.00", "line\nbreak", "'-cmd"]);
        assert_eq!(decimal(Centavos(-9_505)), "-95.05");
    }
}
