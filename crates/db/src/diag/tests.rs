use serde_json::json;

use super::*;
use crate::{Db, DbKey};

fn db() -> Db {
    Db::open_in_memory(&DbKey::from_bytes([7; 32])).unwrap()
}

fn meta() -> Meta {
    Meta { session: "s1".into(), app_version: "0.1.0".into(), git_commit: "abc1234".into(), build: "debug".into() }
}

const DAY: i64 = 24 * 3600 * 1000;
const T0: i64 = 1_766_100_000_000;

/// A fixture set with known numbers for the summary.
fn fixture() -> Vec<Event> {
    let m = meta();
    let mut v = vec![
        Event::new("app", "device_info", "ok").data(json!({"model": "Pixel 7", "android": "16", "ram_mb": 4096})),
        Event::new("model", "load", "ok")
            .model("lfm3-1.7b-q4km")
            .ms(900)
            .data(json!({"file": "LFM3-1.7B-Q4_K_M.gguf", "quant": "Q4_K_M", "sha256": "3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4", "runtime": "llama.cpp cpu, 4 threads, ctx 2048"})),
    ];
    // Five chat generations: 100..500 ms, decode 10..50 tok/s; one guard trip.
    for i in 1..=5 {
        let status = if i == 3 { "guard_trip" } else { "ok" };
        v.push(
            Event::new("chat", "generate", status)
                .model("lfm3-1.7b-q4km")
                .ms(i * 100)
                .data(json!({"decode_tps": i as f64 * 10.0, "ttft_ms": 50}))
                .text(json!({"prompt": "magkano sa sine?", "output": "₱480 sa sine."})),
        );
    }
    v.push(Event::new("chat", "answer", "fallback").data(json!({"reason": "no_model"})));
    v.push(Event::new("quick_add", "save", "ok").ms(20));
    v.push(Event::new("receipt", "read", "error").error("timeout", "vision model took too long").model("lfm3-vl-2b"));
    v.push(Event::new("receipt", "read", "error").error("timeout", "vision model took too long").model("lfm3-vl-2b"));
    v.push(Event::new("ui", "invoke:ask", "error").error("js", "TypeError: x is undefined"));
    v.into_iter().enumerate().map(|(i, e)| e.stamp(&m, T0 + i as i64 * 1000)).collect()
}

#[test]
fn record_list_and_facets() {
    let db = db();
    let c = db.conn();
    for e in fixture() {
        record(c, &e).unwrap();
    }
    let all = list(c, &Filter::default()).unwrap();
    assert_eq!(all.len(), 12);
    assert_eq!(all[0].event.stage, "invoke:ask", "newest first");
    let chat = list(c, &Filter { feature: Some("chat".into()), ..Default::default() }).unwrap();
    assert_eq!(chat.len(), 6);
    let trips = list(c, &Filter { status: Some("guard_trip".into()), ..Default::default() }).unwrap();
    assert_eq!(trips.len(), 1);
    let vl = list(c, &Filter { model: Some("lfm3-vl-2b".into()), ..Default::default() }).unwrap();
    assert_eq!(vl.len(), 2);
    let f = facets(c).unwrap();
    assert_eq!(f.count, 12);
    assert_eq!(f.errors, 3);
    assert_eq!(f.models, vec!["lfm3-1.7b-q4km".to_string(), "lfm3-vl-2b".to_string()]);
    assert!(f.features.contains(&"receipt".to_string()));
}

#[test]
fn unknown_words_are_tidied() {
    let db = db();
    let c = db.conn();
    record(c, &Event::new("CHAT", "x", "weird").stamp(&meta(), T0)).unwrap();
    let r = &list(c, &Filter::default()).unwrap()[0].event;
    assert_eq!(r.feature, "chat");
    assert_eq!(r.status, "error", "an unknown status counts as an error");
}

#[test]
fn export_round_trip() {
    let events = fixture();
    let zip = export_zip(&events, true).unwrap();
    let files = zip::read(&zip).unwrap();
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["events.jsonl", "summary.md"]);
    let back = parse_jsonl(std::str::from_utf8(&files[0].1).unwrap());
    assert_eq!(back, events, "events in → zip → the same events out");

    // Without text, the owner's messages and the model's output are left out, nothing else.
    let files = zip::read(&export_zip(&events, false).unwrap()).unwrap();
    let lines = std::str::from_utf8(&files[0].1).unwrap();
    assert!(!lines.contains("magkano") && !lines.contains("sa sine"));
    let back = parse_jsonl(lines);
    assert_eq!(back.len(), events.len());
    assert!(back.iter().all(|e| e.text.is_none()));
    assert!(back[2].data.is_some(), "numbers stay");
    let md = std::str::from_utf8(&files[1].1).unwrap();
    assert!(md.contains("left out"));
}

#[test]
fn summary_numbers() {
    let md = summary(&fixture(), true);
    assert!(md.contains("12 events in 1 sessions"), "{md}");
    assert!(md.contains("- model: Pixel 7"));
    assert!(md.contains("LFM3-1.7B-Q4_K_M.gguf"), "the model file and its hash are listed");
    assert!(md.contains("3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4"));
    // lfm3: load (900 ms) + 5 generations (100..500 ms) = 6 runs; 5 ok, 1 guard trip.
    // Latencies 100,200,300,400,500,900: median (nearest rank) 300, p90 900. tok/s median 30.
    assert!(md.contains("| lfm3-1.7b-q4km | 6 | 83% | 0% | 17% | 0% | 300 ms | 900 ms | 30.0 | 50.0 ms |"), "{md}");
    assert!(md.contains("| lfm3-vl-2b | 2 | 0% | 0% | 0% | 100% |"), "{md}");
    // chat: 5 generations + 1 fallback answer.
    assert!(md.contains("| chat | 6 | 67% | 17% | 17% | 0% | 300 ms | 500 ms | 30.0 |"), "{md}");
    assert!(md.contains("## Top errors (3 in all)"));
    assert!(md.contains("| 2 | receipt | timeout | vision model took too long |"), "{md}");
    assert!(md.contains("## Last 20 errors in full"));
}

#[test]
fn percentile_nearest_rank() {
    use super::summary::pct;
    let v: Vec<f64> = (1..=10).map(|x| x as f64).collect();
    assert_eq!(pct(&v, 0.5), Some(5.0));
    assert_eq!(pct(&v, 0.9), Some(9.0));
    assert_eq!(pct(&[], 0.5), None);
}

#[test]
fn redaction() {
    register_secret("dgkey_0123456789abcdefSECRET");
    let hex = "ab".repeat(32);
    register_secret(&hex);
    for (input, gone) in [
        ("connect failed with dgkey_0123456789abcdefSECRET in url", "dgkey_0123456789abcdefSECRET"),
        ("Authorization: Token 3f9a1c0b2d4e6f8a0b1c2d3e4f5a6b7c8d9e0f1a", "3f9a1c0b2d4e6f8a0b1c2d3e4f5a6b7c8d9e0f1a"),
        ("header Bearer abcdefghijklmnop1234", "abcdefghijklmnop1234"),
        ("api_key=sk_live_1234abcd", "sk_live_1234abcd"),
        ("{\"password\": \"hunter2hunter2\"}", "hunter2hunter2"),
        ("db key x'abababababababababababababababababababababababababababababababab'", "abababababababab"),
        ("token: shortish99", "shortish99"),
        ("a stray 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 hash", "9f86d081884c7d659a2feaa0c55ad015"),
    ] {
        let r = redact(input);
        assert!(!r.contains(gone), "{input} → {r}");
        assert!(r.contains("[redacted]"), "{input} → {r}");
    }
    // Ordinary text, amounts and the catalog's published hashes stay.
    for keep in [
        "₱480 sa sine kahapon, token limit reached",
        "sha256 3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4",
        "Jollibee 250.00 TOTAL 1,234.50 SI No. 000123456789",
        "monkey: banana",
    ] {
        assert_eq!(redact(keep), keep);
    }
    // In JSON, a secret-named field is masked whatever it holds.
    let v = redact_value(&json!({"deepgram_key": "x", "api_key": "y", "key": "lfm3-1.7b-q4km", "n": 3, "list": ["Bearer abcdefghijklmnopqrstu"]}));
    assert_eq!(v["deepgram_key"], "[redacted]");
    assert_eq!(v["api_key"], "[redacted]");
    assert_eq!(v["key"], "lfm3-1.7b-q4km");
    assert_eq!(v["n"], 3);
    assert_eq!(v["list"][0], "Bearer [redacted]");
}

#[test]
fn secrets_never_stored_or_exported() {
    let db = db();
    let c = db.conn();
    register_secret("DGSECRET-9z8y7x6w5v4u");
    let e = Event::new("voice", "connect", "error")
        .error("ws", "401 for DGSECRET-9z8y7x6w5v4u")
        .data(json!({"url": "wss://api.deepgram.com/v1/listen?token=DGSECRET-9z8y7x6w5v4u"}))
        .stamp(&meta(), T0);
    record(c, &e).unwrap();
    let raw: String = c.query_row("SELECT message || data FROM diag_events", [], |r| r.get(0)).unwrap();
    assert!(!raw.contains("DGSECRET"), "{raw}");
    // And again at export, for an event that reached the list some other way.
    let zip = export_zip(&[e], true).unwrap();
    for (_, data) in zip::read(&zip).unwrap() {
        assert!(!String::from_utf8(data).unwrap().contains("DGSECRET"));
    }
}

#[test]
fn retention_by_age_and_size() {
    let db = db();
    let c = db.conn();
    let m = meta();
    let now = T0 + 40 * DAY;
    // 10 old events (40..31 days ago) and 10 recent (9..0 days ago).
    for d in 0..10 {
        record(c, &Event::new("app", "old", "ok").stamp(&m, now - (40 - d) * DAY)).unwrap();
        record(c, &Event::new("app", "new", "ok").message("x".repeat(1000)).stamp(&m, now - (9 - d) * DAY)).unwrap();
    }
    assert_eq!(prune(c, now).unwrap(), 10);
    assert_eq!(facets(c).unwrap().count, 10);
    // Each recent event is 200 + 1000 bytes: a 5,000-byte cap keeps the newest 4.
    let gone = prune_to(c, now, MAX_AGE_MS, 5_000).unwrap();
    assert_eq!(gone, 6);
    let left = list(c, &Filter::default()).unwrap();
    assert_eq!(left.len(), 4);
    assert_eq!(left[0].event.at_ms, now, "the newest is kept");
    assert!(facets(c).unwrap().bytes <= 5_000);
    assert_eq!(clear(c).unwrap(), 4);
}

#[test]
fn import_from_kotlin_and_crash_files() {
    let db = db();
    let c = db.conn();
    let lines = format!(
        "{}\nnot json\n\n{}\n",
        json!({"at_ms": T0, "feature": "app", "stage": "crash", "status": "error", "error_kind": "java.lang.IllegalStateException", "message": "boom", "backtrace": "at dev.budgettracker.app.MainActivity.onCreate"}),
        json!({"feature": "capture", "stage": "queued", "status": "ok", "data": {"package": "com.globe.gcash.android"}})
    );
    assert_eq!(import_lines(c, &meta(), T0 + 5000, &lines).unwrap(), 3);
    let rows = list(c, &Filter::default()).unwrap();
    assert!(rows.iter().any(|r| r.event.stage == "crash" && r.event.at_ms == T0 && r.event.session == "s1"));
    assert!(rows.iter().any(|r| r.event.stage == "import" && r.event.error_kind.as_deref() == Some("bad_line")));
    assert!(rows.iter().any(|r| r.event.feature == "capture" && r.event.at_ms == T0 + 5000));
}
