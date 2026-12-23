//! Motorcycle maintenance and renewals (PLAN §4A.4): default service items, what's due,
//! and marking one done at today's odometer.

use budget_core::moto::service_due;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{DbError, Result};
use crate::repo::{date_str, parse_date};
use crate::views::StatusView;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRow {
    pub id: i64,
    pub name: String,
    /// Yearly renewals take a cost; then the sinking fund shows per payday.
    pub renewal: bool,
    pub fund_text: Option<String>,
    pub due_text: String,
    pub status: StatusView,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotoView {
    pub name: String,
    pub odometer_text: String,
    pub services: Vec<ServiceRow>,
}

/// Latest odometer: the highest fill-up reading, else the starting reading.
pub fn odometer(conn: &Connection, vehicle: i64) -> Result<Option<i64>> {
    let v: Option<i64> = conn.query_row(
        "SELECT MAX(COALESCE((SELECT MAX(odometer_km) FROM fuel_logs WHERE vehicle_id = v.id), 0), v.odometer_start_km) FROM vehicles v WHERE v.id = ?1",
        [vehicle],
        |r| r.get(0),
    )?;
    Ok(v.filter(|k| *k > 0))
}

/// Adds the usual items to a vehicle that has none: oil change every 2,000 km or 3 months
/// (counted from now), registration and insurance yearly (dates unknown until marked done).
pub fn ensure_services(conn: &Connection, today: NaiveDate) -> Result<()> {
    let mut st = conn.prepare("SELECT id FROM vehicles v WHERE active = 1 AND NOT EXISTS(SELECT 1 FROM service_items s WHERE s.vehicle_id = v.id)")?;
    let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
    for v in ids {
        let odo = odometer(conn, v)?;
        conn.execute(
            "INSERT INTO service_items (vehicle_id, name, interval_km, interval_months, last_done_km, last_done_date) VALUES (?1, 'Oil change', 2000, 3, ?2, ?3)",
            params![v, odo, date_str(today)],
        )?;
        for name in ["Registration", "Insurance"] {
            conn.execute("INSERT INTO service_items (vehicle_id, name, interval_months) VALUES (?1, ?2, 12)", params![v, name])?;
        }
    }
    Ok(())
}

pub fn view(conn: &Connection, today: NaiveDate) -> Result<Option<MotoView>> {
    ensure_services(conn, today)?;
    let Some((vid, name)): Option<(i64, String)> = conn
        .query_row("SELECT id, name FROM vehicles WHERE active = 1 ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
    else {
        return Ok(None);
    };
    let odo = odometer(conn, vid)?;
    let mut st = conn.prepare("SELECT id, name, interval_km, interval_months, last_done_km, last_done_date, amount FROM service_items WHERE vehicle_id = ?1 ORDER BY id")?;
    let raw = st
        .query_map([vid], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<u32>>(3)?, r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<String>>(5)?, r.get::<_, Option<i64>>(6)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut services = Vec::new();
    for (id, sname, ikm, imo, lkm, ldate, amount) in raw {
        let ld = ldate.as_deref().map(parse_date).transpose()?;
        let due = service_due(ikm, imo, lkm, ld, odo, today);
        let mut parts = Vec::new();
        if let Some(k) = due.km_left {
            parts.push(if k < 0 { format!("{} km overdue", group_thousands(-k)) } else { format!("in about {} km", group_thousands(k)) });
        }
        if let Some(d) = due.due_date {
            let days = (d - today).num_days();
            parts.push(if days < 0 { format!("overdue since {}", d.format("%b %-d")) } else { format!("by {}", d.format("%b %-d, %Y")) });
        }
        let renewal = ikm.is_none() && imo == Some(12);
        let fund_text = match (amount, due.due_date) {
            (Some(a), Some(d)) if renewal && d >= today => Some(format!(
                "{} a year · set aside {} each payday",
                crate::views::peso(budget_core::Centavos(a)),
                crate::views::peso(budget_core::moto::sinking_per_payday(budget_core::Centavos(a), today, d))
            )),
            (Some(a), _) if renewal => Some(format!("{} a year", crate::views::peso(budget_core::Centavos(a)))),
            _ => None,
        };
        services.push(ServiceRow {
            id,
            renewal,
            fund_text,
            due_text: if parts.is_empty() { "Tap Done when you next do it to start tracking".into() } else { format!("Due {}", parts.join(" or ")) },
            name: sname,
            status: due.status.into(),
        });
    }
    Ok(Some(MotoView {
        name,
        odometer_text: odo.map(|k| format!("{} km on the odometer", group_thousands(k))).unwrap_or_else(|| "Add the odometer on your next fill-up".into()),
        services,
    }))
}

fn group_thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The yearly cost of a renewal, for its sinking fund.
pub fn set_service_amount(conn: &Connection, id: i64, amount_text: &str) -> Result<()> {
    let a = budget_core::money::parse_amount(amount_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the amount".into()))?;
    conn.execute("UPDATE service_items SET amount = ?1 WHERE id = ?2", params![a.get(), id])?;
    Ok(())
}

/// Marks a service done today at the current odometer.
pub fn service_done(conn: &Connection, id: i64, today: NaiveDate) -> Result<()> {
    let vid: i64 = conn
        .query_row("SELECT vehicle_id FROM service_items WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("service item"))?;
    let odo = odometer(conn, vid)?;
    conn.execute("UPDATE service_items SET last_done_km = ?1, last_done_date = ?2 WHERE id = ?3", params![odo, date_str(today), id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};
    use budget_core::status::Status;

    #[test]
    fn defaults_due_and_done() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([13; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        let today = fixtures::design_today();
        let v = view(c, today).unwrap().unwrap();
        assert_eq!(v.odometer_text, "18,200 km on the odometer");
        assert_eq!(v.services.len(), 3);
        assert_eq!(v.services[0].due_text, "Due in about 2,000 km or by Mar 18, 2027");
        assert_eq!(v.services[1].status.key, Status::Learn);
        // Registration done today: due next year.
        service_done(c, v.services[1].id, today).unwrap();
        let v = view(c, today).unwrap().unwrap();
        assert_eq!(v.services[1].due_text, "Due by Dec 18, 2027");
        assert_eq!(v.services[1].status.key, Status::Ok);
        set_service_amount(c, v.services[1].id, "1,800").unwrap();
        let v = view(c, today).unwrap().unwrap();
        assert_eq!(v.services[1].fund_text.as_deref(), Some("₱1,800 a year · set aside ₱75 each payday"));
        // Calling view again doesn't add more items.
        assert_eq!(view(c, today).unwrap().unwrap().services.len(), 3);
    }
}
