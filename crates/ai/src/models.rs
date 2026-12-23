//! Model downloads (PLAN §9A.2): downloaded on first use, never bundled; resumable (a
//! `.part` file continued with an HTTP Range request) and SHA-256 checked before use. The
//! only network traffic besides Deepgram: nothing about the user is sent.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    pub key: &'static str,
    pub name: &'static str,
    /// `ai_models.role`.
    pub role: &'static str,
    pub url: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
}

/// The two text models (§9A.2). The first is the default: Qwen3.5-2B, picked in the M6
/// bake-off (`reports/bakeoff-m6.md`) for accuracy, Taglish replies and because its weights are
/// also the receipt fallback; LFM3-1.7B stays as the faster, smaller choice in Settings.
/// Then the receipt reader (§9A.3: LFM3-VL-2B, its weights plus the mmproj vision encoder,
/// both loaded only for a scan) and Qwen3.5-2B's own mmproj for the receipt fallback. Sizes and hashes are the files' published
/// Hugging Face LFS metadata.
pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        key: "qwen3.5-2b-q4km",
        name: "Qwen3.5 2B (Q4_K_M)",
        role: "text",
        url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf",
        file: "Qwen3.5-2B-Q4_K_M.gguf",
        sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
        size_bytes: 1_280_835_840,
    },
    CatalogEntry {
        key: "lfm3-1.7b-q4km",
        name: "LFM3 1.7B (Q4_K_M)",
        role: "text",
        url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/main/LFM3-1.7B-Q4_K_M.gguf",
        file: "LFM3-1.7B-Q4_K_M.gguf",
        sha256: "3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4",
        size_bytes: 1_099_627_808,
    },
    CatalogEntry {
        key: "lfm3-vl-2b-qad-q4_0",
        name: "LFM3-VL 2B receipt reader (QAD Q4_0)",
        role: "vision",
        url: "https://huggingface.co/LiquidAI/LFM3-VL-2B-GGUF/resolve/main/LFM3-VL-2B-QAD-Q4_0.gguf",
        file: "LFM3-VL-2B-QAD-Q4_0.gguf",
        sha256: "621c455376cb96a20891697deb9975c6fb47dd5ea98ed3ad1f3b7e8f24f0b1e6",
        size_bytes: 1_049_615_648,
    },
    CatalogEntry {
        key: "lfm3-vl-2b-mmproj-q8_0",
        name: "LFM3-VL 2B image encoder (Q8_0)",
        role: "vision",
        url: "https://huggingface.co/LiquidAI/LFM3-VL-2B-GGUF/resolve/main/mmproj-LFM3-VL-2B-Q8_0.gguf",
        file: "mmproj-LFM3-VL-2B-Q8_0.gguf",
        sha256: "c5c5b58d544a18da919172d2d0368090ea1a4a351b6feb7f8a326a264a5918ab",
        size_bytes: 203_031_872,
    },
    // Qwen3.5-2B's own vision encoder: the receipt fallback when Rust's checks fail on
    // LFM3-VL-2B's reading (§9A.3). Saved under a name of its own (the repo calls it mmproj-F16).
    CatalogEntry {
        key: "qwen3.5-2b-mmproj-f16",
        name: "Qwen3.5 2B image encoder (F16)",
        role: "vision",
        url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/mmproj-F16.gguf",
        file: "mmproj-Qwen3.5-2B-F16.gguf",
        sha256: "7035e9cb8d7c6a9681d07eef9a364783e86ea4cd73faab2eabb4f43a101830c7",
        size_bytes: 668_227_264,
    },
];

/// The receipt reader's two files (weights, mmproj), in that order.
pub const RECEIPT_READER: [&str; 2] = ["lfm3-vl-2b-qad-q4_0", "lfm3-vl-2b-mmproj-q8_0"];

/// The receipt fallback's two files: the Qwen3.5-2B text weights plus its mmproj.
pub const RECEIPT_FALLBACK: [&str; 2] = ["qwen3.5-2b-q4km", "qwen3.5-2b-mmproj-f16"];

pub fn entry(key: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|e| e.key == key)
}

#[derive(Debug)]
pub enum DlError {
    Network(String),
    Io(std::io::Error),
    /// The finished file's hash didn't match; the partial file was removed.
    Checksum,
    Cancelled,
}

impl std::fmt::Display for DlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DlError::Network(e) => write!(f, "download failed: {e}"),
            DlError::Io(e) => write!(f, "couldn't write the file: {e}"),
            DlError::Checksum => write!(f, "the file didn't match its checksum, so it was removed"),
            DlError::Cancelled => write!(f, "download paused"),
        }
    }
}

impl From<std::io::Error> for DlError {
    fn from(e: std::io::Error) -> Self {
        DlError::Io(e)
    }
}

/// One HTTP GET from byte `from`: (status, body). 206 = the range was honoured.
pub trait Fetch {
    fn get(&self, url: &str, from: u64) -> Result<(u16, Box<dyn Read + '_>), DlError>;
}

pub fn part_path(dir: &Path, e: &CatalogEntry) -> PathBuf {
    dir.join(format!("{}.part", e.file))
}

pub fn final_path(dir: &Path, e: &CatalogEntry) -> PathBuf {
    dir.join(e.file)
}

/// Bytes already on disk for this entry (complete or partial), for the progress bar.
pub fn on_disk(dir: &Path, e: &CatalogEntry) -> u64 {
    let f = final_path(dir, e);
    if f.exists() {
        return e.size_bytes;
    }
    fs::metadata(part_path(dir, e)).map(|m| m.len()).unwrap_or(0)
}

pub fn sha256_file(path: &Path) -> Result<String, DlError> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads (or resumes) `e` into `dir`, reporting (done, total) bytes. Returns the
/// verified file's path. `cancel` pauses it, keeping the partial file for next time.
pub fn download(
    fetch: &dyn Fetch,
    dir: &Path,
    e: &CatalogEntry,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, DlError> {
    fs::create_dir_all(dir)?;
    let done_path = final_path(dir, e);
    if done_path.exists() {
        return Ok(done_path);
    }
    let part = part_path(dir, e);
    let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > e.size_bytes {
        fs::remove_file(&part)?;
        have = 0;
    }
    if have < e.size_bytes {
        let (status, mut body) = fetch.get(e.url, have)?;
        let mut out = match status {
            206 => OpenOptions::new().append(true).create(true).open(&part)?,
            200 => {
                // The server ignored the range: start over.
                have = 0;
                File::create(&part)?
            }
            s => return Err(DlError::Network(format!("HTTP {s}"))),
        };
        let mut buf = vec![0u8; 1 << 16];
        let mut since = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                out.flush()?;
                return Err(DlError::Cancelled);
            }
            let n = body.read(&mut buf).map_err(|err| DlError::Network(err.to_string()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            have += n as u64;
            since += n as u64;
            if since >= 1 << 20 {
                since = 0;
                progress(have, e.size_bytes);
            }
            if have > e.size_bytes {
                break;
            }
        }
        out.flush()?;
        progress(have, e.size_bytes);
        if have < e.size_bytes {
            return Err(DlError::Network("connection closed early; it will resume".into()));
        }
    }
    if sha256_file(&part)? != e.sha256 {
        fs::remove_file(&part)?;
        return Err(DlError::Checksum);
    }
    fs::rename(&part, &done_path)?;
    Ok(done_path)
}

/// [`download`] that resumes by itself after a dropped connection (phones on mobile data lose
/// it often; the emulator's first real download dropped at 60%). Only network errors are
/// retried, up to `tries` attempts in all; `wait(n)` sleeps before retry `n` and `on_retry`
/// reports it (diagnostics log). A pause or a bad hash stops at once.
pub fn download_retrying(
    fetch: &dyn Fetch,
    dir: &Path,
    e: &CatalogEntry,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    tries: u32,
    wait: &dyn Fn(u32),
    on_retry: &mut dyn FnMut(u32, &DlError),
) -> Result<PathBuf, DlError> {
    let mut n = 1;
    let size = || fs::metadata(part_path(dir, e)).map(|m| m.len()).unwrap_or(0);
    loop {
        let before = size();
        match download(fetch, dir, e, cancel, progress) {
            Err(err @ DlError::Network(_)) if n < tries && !cancel.load(Ordering::Relaxed) => {
                // Only tries in a row without progress count: a long download drops often.
                if size() > before + (8 << 20) {
                    n = 1;
                }
                on_retry(n, &err);
                wait(n);
                n += 1;
            }
            r => return r,
        }
    }
}

/// Deletes the model file and any partial download.
pub fn remove(dir: &Path, e: &CatalogEntry) -> std::io::Result<()> {
    for p in [final_path(dir, e), part_path(dir, e)] {
        if p.exists() {
            fs::remove_file(p)?;
        }
    }
    Ok(())
}

/// The real network fetcher (HTTPS through ureq + rustls).
#[cfg(feature = "download")]
pub struct Http;

#[cfg(feature = "download")]
impl Fetch for Http {
    fn get(&self, url: &str, from: u64) -> Result<(u16, Box<dyn Read + '_>), DlError> {
        let mut req = ureq::get(url)
            .config()
            // A connection that dies while the app is in the background never errors by itself:
            // the download on the owner's phone just stood still. The retry then resumes it.
            .timeout_connect(Some(std::time::Duration::from_secs(20)))
            .timeout_per_read(Some(std::time::Duration::from_secs(30)))
            .build()
            .header("User-Agent", "budget-tracker-model-download");
        if from > 0 {
            req = req.header("Range", &format!("bytes={from}-"));
        }
        let resp = req.call().map_err(|e| DlError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        Ok((status, Box::new(resp.into_body().into_reader())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Serves `data`; the first call stops after `cut` bytes, like a dropped connection.
    struct Fake {
        data: Vec<u8>,
        cut: Cell<Option<usize>>,
        honour_range: bool,
    }

    impl Fetch for Fake {
        fn get(&self, _: &str, from: u64) -> Result<(u16, Box<dyn Read + '_>), DlError> {
            let (status, start) = if self.honour_range && from > 0 { (206, from as usize) } else { (200, 0) };
            let end = self.cut.take().unwrap_or(self.data.len());
            Ok((status, Box::new(std::io::Cursor::new(self.data[start..end.max(start)].to_vec()))))
        }
    }

    fn entry_for(data: &[u8]) -> CatalogEntry {
        let mut h = Sha256::new();
        h.update(data);
        let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        CatalogEntry {
            key: "t",
            name: "test",
            role: "text",
            url: "x",
            file: "t.gguf",
            sha256: Box::leak(sha.into_boxed_str()),
            size_bytes: data.len() as u64,
        }
    }

    #[test]
    fn resumes_and_verifies() {
        let dir = tempfile_dir();
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let e = entry_for(&data);
        let f = Fake { data: data.clone(), cut: Cell::new(Some(1_234_567)), honour_range: true };
        let no = AtomicBool::new(false);
        let mut seen = 0;
        // First attempt drops early and keeps the partial file.
        assert!(matches!(download(&f, &dir, &e, &no, &mut |d, _| seen = d), Err(DlError::Network(_))));
        assert_eq!(on_disk(&dir, &e), 1_234_567);
        // The second resumes from there and checks the hash.
        let p = download(&f, &dir, &e, &no, &mut |d, _| seen = d).unwrap();
        assert_eq!(seen, data.len() as u64);
        assert_eq!(fs::read(&p).unwrap(), data);
        assert!(!part_path(&dir, &e).exists());
        remove(&dir, &e).unwrap();
        assert_eq!(on_disk(&dir, &e), 0);
    }

    #[test]
    fn restarts_without_range_and_rejects_a_bad_hash() {
        let dir = tempfile_dir();
        let data = vec![7u8; 100_000];
        let e = entry_for(&data);
        let f = Fake { data: data.clone(), cut: Cell::new(Some(40_000)), honour_range: false };
        let no = AtomicBool::new(false);
        let _ = download(&f, &dir, &e, &no, &mut |_, _| {});
        // 200 instead of 206: starts over and still ends with the right file.
        assert!(download(&f, &dir, &e, &no, &mut |_, _| {}).is_ok());
        // A file that doesn't match the hash is thrown away.
        let mut bad = entry_for(&data);
        bad.file = "bad.gguf";
        bad.sha256 = "00";
        let f2 = Fake { data, cut: Cell::new(None), honour_range: true };
        assert!(matches!(download(&f2, &dir, &bad, &no, &mut |_, _| {}), Err(DlError::Checksum)));
        assert!(!part_path(&dir, &bad).exists());
        // Cancel keeps nothing new but doesn't fail hard.
        let yes = AtomicBool::new(true);
        let mut c = entry_for(&[1, 2, 3]);
        c.file = "c.gguf";
        let f3 = Fake { data: vec![1, 2, 3], cut: Cell::new(None), honour_range: true };
        assert!(matches!(download(&f3, &dir, &c, &yes, &mut |_, _| {}), Err(DlError::Cancelled)));
    }

    /// Drops the connection after each `step` bytes, every call.
    struct Flaky {
        data: Vec<u8>,
        step: usize,
    }

    impl Fetch for Flaky {
        fn get(&self, _: &str, from: u64) -> Result<(u16, Box<dyn Read + '_>), DlError> {
            let start = from as usize;
            let end = (start + self.step).min(self.data.len());
            Ok((206, Box::new(std::io::Cursor::new(self.data[start..end].to_vec()))))
        }
    }

    #[test]
    fn retries_dropped_connections_up_to_a_limit() {
        let dir = tempfile_dir();
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 241) as u8).collect();
        let e = entry_for(&data);
        let no = AtomicBool::new(false);
        let mut retries = Vec::new();
        // Three drops (four pieces), five tries: finishes, with three retries reported.
        let f = Flaky { data: data.clone(), step: 250_000 };
        let p = download_retrying(&f, &dir, &e, &no, &mut |_, _| {}, 5, &|_| {}, &mut |n, _| retries.push(n)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), data);
        assert_eq!(retries, vec![1, 2, 3]);
        // Too few tries: gives up with the network error and keeps the partial file to resume.
        let mut e2 = entry_for(&data);
        e2.file = "t2.gguf";
        let f = Flaky { data: data.clone(), step: 100_000 };
        let r = download_retrying(&f, &dir, &e2, &no, &mut |_, _| {}, 3, &|_| {}, &mut |_, _| {});
        assert!(matches!(r, Err(DlError::Network(_))));
        assert_eq!(on_disk(&dir, &e2), 300_000);
        // A pause is never retried.
        let yes = AtomicBool::new(true);
        let mut e3 = entry_for(&data);
        e3.file = "t3.gguf";
        let mut called = false;
        let r = download_retrying(&f, &dir, &e3, &yes, &mut |_, _| {}, 5, &|_| {}, &mut |_, _| called = true);
        assert!(matches!(r, Err(DlError::Cancelled)) && !called);
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-models-{}-{}", std::process::id(), rand_suffix()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn rand_suffix() -> u64 {
        use std::sync::atomic::AtomicU64;
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }

    #[test]
    fn catalog_is_well_formed() {
        for e in CATALOG {
            assert_eq!(e.sha256.len(), 64);
            assert!(e.url.starts_with("https://huggingface.co/") && e.url.ends_with(".gguf") && e.file.ends_with(".gguf"));
            // Local names are unique (two repos both call their encoder mmproj-*.gguf).
            assert_eq!(CATALOG.iter().filter(|o| o.file == e.file).count(), 1);
        }
        assert!(entry("lfm3-1.7b-q4km").is_some());
        assert!(RECEIPT_READER.iter().chain(&RECEIPT_FALLBACK).all(|k| entry(k).is_some()));
    }
}
