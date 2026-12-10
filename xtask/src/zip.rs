//! Minimal, reproducible .zip writer for the Windows package
//! (`cargo xtask zip OUT.zip DIR`): Deflate, entries sorted, timestamps from
//! `SOURCE_DATE_EPOCH` (else the files' own), no extra fields. Opens with
//! Windows Explorer, PowerShell `Expand-Archive` and `unzip`.

use flate2::Compression;
use flate2::write::DeflateEncoder;
use std::io::Write;
use std::path::{Path, PathBuf};

/// DOS date/time (local-time-less, 2-second resolution, 1980..2107).
pub fn dos_time(unix: i64) -> (u16, u16) {
    let ts = crate::sbom::rfc3339(unix.max(315_532_800)); // 1980-01-01
    let n = |a: usize, b: usize| ts[a..b].parse::<u16>().unwrap_or(0);
    let (y, mo, d, h, mi, s) = (n(0, 4).min(2107), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    (((y - 1980) << 9) | (mo << 5) | d, (h << 11) | (mi << 5) | (s / 2))
}

struct Entry {
    name: String,
    data: Option<Vec<u8>>, // None = directory
    mtime: i64,
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<Entry>, fixed: Option<i64>) -> std::io::Result<()> {
    let mut items: Vec<PathBuf> = std::fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?;
    items.sort();
    for p in items {
        let md = std::fs::metadata(&p)?;
        let mtime = fixed.unwrap_or_else(|| {
            md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
        });
        let rel =
            p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        if md.is_dir() {
            out.push(Entry { name: format!("{rel}/"), data: None, mtime });
            collect(base, &p, out, fixed)?;
        } else {
            out.push(Entry { name: rel, data: Some(std::fs::read(&p)?), mtime });
        }
    }
    Ok(())
}

/// Zip `dir`; the folder itself is the top-level entry.
pub fn write_zip(out: &Path, dir: &Path, fixed_time: Option<i64>) -> std::io::Result<usize> {
    let base = dir.parent().unwrap_or(Path::new("."));
    let top = fixed_time.unwrap_or(0);
    let mut entries = vec![Entry { name: format!("{}/", dir.file_name().unwrap_or_default().to_string_lossy()), data: None, mtime: top }];
    collect(base, dir, &mut entries, fixed_time)?;

    let mut buf: Vec<u8> = vec![];
    let mut central: Vec<u8> = vec![];
    for e in &entries {
        let (date, time) = dos_time(e.mtime);
        let (method, crc, raw_len, body) = match &e.data {
            None => (0u16, 0u32, 0u32, vec![]),
            Some(d) => {
                let mut z = DeflateEncoder::new(Vec::new(), Compression::best());
                z.write_all(d)?;
                (8, crc32fast::hash(d), d.len() as u32, z.finish()?)
            }
        };
        let offset = buf.len() as u32;
        let name = e.name.as_bytes();
        let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        // Local file header. Bit 11 = names are UTF-8.
        le32(&mut buf, 0x0403_4b50);
        for x in [20u16, 0x0800, method, time, date] {
            le16(&mut buf, x);
        }
        for x in [crc, body.len() as u32, raw_len] {
            le32(&mut buf, x);
        }
        le16(&mut buf, name.len() as u16);
        le16(&mut buf, 0);
        buf.extend_from_slice(name);
        buf.extend_from_slice(&body);
        // Central directory record. "Made by" 3 (Unix) keeps the permissions.
        let mode: u32 = if e.data.is_some() { 0o100644 } else { 0o040755 };
        let ext_attr = (mode << 16) | (u32::from(e.data.is_none()) * 0x10);
        le32(&mut central, 0x0201_4b50);
        for x in [0x031e_u16, 20, 0x0800, method, time, date] {
            le16(&mut central, x);
        }
        for x in [crc, body.len() as u32, raw_len] {
            le32(&mut central, x);
        }
        for x in [name.len() as u16, 0, 0, 0, 0] {
            le16(&mut central, x);
        }
        le32(&mut central, ext_attr);
        le32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let cd_offset = buf.len() as u32;
    buf.extend_from_slice(&central);
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for x in [0u16, 0, entries.len() as u16, entries.len() as u16] {
        buf.extend_from_slice(&x.to_le_bytes());
    }
    buf.extend_from_slice(&(central.len() as u32).to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(out, buf)?;
    Ok(entries.len())
}

pub fn cli(args: &[String]) -> Result<(), String> {
    let [out, dir] = args else { return Err("usage: cargo xtask zip OUT.zip DIR".into()) };
    let (out, dir) = (Path::new(out), Path::new(dir));
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let fixed = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|v| v.trim().parse().ok());
    let n = write_zip(out, dir, fixed).map_err(|e| format!("{}: {e}", out.display()))?;
    eprintln!("zip: {}: {n} entries", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// Read every entry back through the central directory and inflate it.
    fn read_back(z: &[u8]) -> Vec<(String, Vec<u8>)> {
        let u16_ = |o: usize| u16::from_le_bytes([z[o], z[o + 1]]) as usize;
        let u32_ = |o: usize| u32::from_le_bytes(z[o..o + 4].try_into().unwrap()) as usize;
        let eocd = z.len() - 22;
        assert_eq!(u32_(eocd), 0x0605_4b50);
        let (n, mut p) = (u16_(eocd + 10), u32_(eocd + 16));
        let mut out = vec![];
        for _ in 0..n {
            assert_eq!(u32_(p), 0x0201_4b50);
            let (method, crc, clen, len, nlen, off) = (u16_(p + 10), u32_(p + 16), u32_(p + 20), u32_(p + 24), u16_(p + 28), u32_(p + 42));
            let name = String::from_utf8(z[p + 46..p + 46 + nlen].to_vec()).unwrap();
            assert_eq!(u32_(off), 0x0403_4b50);
            let start = off + 30 + u16_(off + 26) + u16_(off + 28);
            let body = &z[start..start + clen];
            let data = if method == 8 {
                let mut v = vec![];
                flate2::read::DeflateDecoder::new(body).read_to_end(&mut v).unwrap();
                v
            } else {
                body.to_vec()
            };
            assert_eq!((data.len(), crc32fast::hash(&data) as usize), (len, crc), "{name}");
            out.push((name, data));
            p += 46 + nlen;
        }
        out
    }

    #[test]
    fn round_trips_and_is_reproducible() {
        let t = std::env::temp_dir().join(format!("xtask-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let d = t.join("tapkvm-client-1.0-windows-x64");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("README.txt"), "hello\r\n".repeat(100)).unwrap();
        std::fs::write(d.join("sub/x.bin"), (0..5000u32).map(|i| (i * 7) as u8).collect::<Vec<_>>()).unwrap();
        std::fs::write(d.join("empty"), b"").unwrap();
        let (a, b) = (t.join("a.zip"), t.join("b.zip"));
        assert_eq!(write_zip(&a, &d, Some(1_796_860_799)).unwrap(), 5);
        write_zip(&b, &d, Some(1_796_860_799)).unwrap();
        let za = std::fs::read(&a).unwrap();
        assert_eq!(za, std::fs::read(&b).unwrap(), "same inputs, same bytes");
        let e = read_back(&za);
        let names: Vec<&str> = e.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "tapkvm-client-1.0-windows-x64/",
                "tapkvm-client-1.0-windows-x64/README.txt",
                "tapkvm-client-1.0-windows-x64/empty",
                "tapkvm-client-1.0-windows-x64/sub/",
                "tapkvm-client-1.0-windows-x64/sub/x.bin"
            ]
        );
        assert_eq!(e[1].1, "hello\r\n".repeat(100).into_bytes());
        assert_eq!(e[4].1.len(), 5000);
        // `unzip -t` agrees when it is installed.
        if let Ok(o) = std::process::Command::new("unzip").arg("-tq").arg(&a).output() {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
        }
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn dos_times() {
        assert_eq!(dos_time(0), (0x21, 0), "clamped to 1980-01-01");
        // 2026-12-09 23:59:59 → date (46<<9)|(12<<5)|9, time (23<<11)|(59<<5)|29
        assert_eq!(dos_time(1_796_860_799), ((46 << 9) | (12 << 5) | 9, (23 << 11) | (59 << 5) | 29));
    }
}
