//! A small zip writer (deflate) and reader for the diagnostics export: two text files, so a
//! zip library isn't worth the dependency. The reader is for tests and for the agent's side.

use std::io::{self, Read, Write};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
/// 1 Jan 2026 00:00 in DOS date/time (the files' dates don't matter).
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;

fn u16le(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn u32le(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

pub fn write(files: &[(&str, &[u8])]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data)?;
        let packed = enc.finish()?;
        let crc = crc32fast::hash(data);
        let offset = out.len() as u32;
        let too_big = |n: usize| if n > u32::MAX as usize { Err(io::Error::other("file too large for zip32")) } else { Ok(n as u32) };
        let (csize, usize_) = (too_big(packed.len())?, too_big(data.len())?);
        // Local header.
        u32le(&mut out, LOCAL);
        u16le(&mut out, 20); // version needed
        u16le(&mut out, 0x0800); // UTF-8 names
        u16le(&mut out, 8); // deflate
        u16le(&mut out, DOS_TIME);
        u16le(&mut out, DOS_DATE);
        u32le(&mut out, crc);
        u32le(&mut out, csize);
        u32le(&mut out, usize_);
        u16le(&mut out, name.len() as u16);
        u16le(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        // Central directory entry.
        u32le(&mut central, CENTRAL);
        u16le(&mut central, 20); // made by
        u16le(&mut central, 20);
        u16le(&mut central, 0x0800);
        u16le(&mut central, 8);
        u16le(&mut central, DOS_TIME);
        u16le(&mut central, DOS_DATE);
        u32le(&mut central, crc);
        u32le(&mut central, csize);
        u32le(&mut central, usize_);
        u16le(&mut central, name.len() as u16);
        u16le(&mut central, 0); // extra
        u16le(&mut central, 0); // comment
        u16le(&mut central, 0); // disk
        u16le(&mut central, 0); // internal attrs
        u32le(&mut central, 0); // external attrs
        u32le(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    u32le(&mut out, END);
    u16le(&mut out, 0);
    u16le(&mut out, 0);
    u16le(&mut out, files.len() as u16);
    u16le(&mut out, files.len() as u16);
    u32le(&mut out, cd_size);
    u32le(&mut out, cd_offset);
    u16le(&mut out, 0);
    Ok(out)
}

/// Reads a zip this module wrote (local headers in order, stored or deflated), checking CRCs.
pub fn read(zip: &[u8]) -> io::Result<Vec<(String, Vec<u8>)>> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let le16 = |at: usize| -> io::Result<u16> { zip.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| bad("short")) };
    let le32 = |at: usize| -> io::Result<u32> {
        zip.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| bad("short"))
    };
    let mut files = Vec::new();
    let mut at = 0;
    while le32(at)? == LOCAL {
        let method = le16(at + 8)?;
        let crc = le32(at + 14)?;
        let csize = le32(at + 18)? as usize;
        let name_len = le16(at + 26)? as usize;
        let extra = le16(at + 28)? as usize;
        let name_at = at + 30;
        let name = String::from_utf8(zip.get(name_at..name_at + name_len).ok_or_else(|| bad("name"))?.to_vec()).map_err(|_| bad("name"))?;
        let data_at = name_at + name_len + extra;
        let packed = zip.get(data_at..data_at + csize).ok_or_else(|| bad("data"))?;
        let data = match method {
            0 => packed.to_vec(),
            8 => {
                let mut v = Vec::new();
                DeflateDecoder::new(packed).read_to_end(&mut v)?;
                v
            }
            _ => return Err(bad("method")),
        };
        if crc32fast::hash(&data) != crc {
            return Err(bad("crc"));
        }
        files.push((name, data));
        at = data_at + csize;
    }
    Ok(files)
}
