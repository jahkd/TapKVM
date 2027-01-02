//! The firmware of a Pico from the newest release at GitHub (DECISIONS.md D275).
//!
//! The release is the one that the server's own update uses (`update_github.rs`), from the same
//! repository. GitHub is only where the file comes from. Before one byte goes to the Pico, this
//! module checks: the release key signed the list of checksums, the list has this file, the file is
//! for the chip that the Pico says it has, its version is the one of the release, and the release
//! key signed the firmware in it. The starter program on the Pico checks the firmware again.

use std::path::Path;

use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use tapkvm_hid_proto::update::{CHIP_RP2040, CHIP_RP2350, Header, SIGNATURE, version_number};

/// The boards: what the Pico calls itself, the end of the file's name, the chip, and the chip's
/// family in a UF2 file. A Pico W is a Pico here, and a Pico 2 W is a Pico 2.
const BOARDS: [(&str, &str, u8, u32); 2] = [("Pico", "pico", CHIP_RP2040, 0xe48b_ff56), ("Pico 2", "pico2", CHIP_RP2350, 0xe48b_ff59)];

/// A UF2 file (`xtask/src/uf2.rs` makes it): blocks of 512 bytes with 256 bytes for the flash.
const BLOCK: usize = 512;
const PAYLOAD: usize = 256;
const FLASH: usize = 0x1000_0000;
/// The two numbers at the start of a block and the one at its end.
const MAGIC: [u32; 3] = [0x0a32_4655, 0x9e5d_5157, 0x0ab1_6f30];
/// The only flag of a block: it names a chip family.
const HAS_FAMILY: u32 = 0x2000;
/// The first block can be one for the end of the flash, which has this family (RP2350-E10).
const FAMILY_ABSOLUTE: u32 = 0xe48b_ff57;
/// The starter's part of the flash. The firmware comes after it.
const STARTER: usize = 128 * 1024;
/// The files of a release have less than 1 MB.
const MAX_UF2: u64 = 2 << 20;

/// What is ready for the Pico.
#[derive(Debug)]
pub struct Ready {
    pub version: String,
    pub image: Vec<u8>,
}

fn asset(version: &str, board: &str) -> String {
    format!("tapkvm-hid-bridge-{version}-{board}.uf2")
}

/// The firmware files of a release (GitHub's JSON), for the admin page: one link for each board.
/// Only this release's own download address counts.
pub fn files(release: &Value, repo: &str, version: &str) -> Value {
    let tag = release["tag_name"].as_str().unwrap_or("");
    let list = release["assets"].as_array().map(Vec::as_slice).unwrap_or_default();
    let found: serde_json::Map<String, Value> = BOARDS
        .iter()
        .filter_map(|(_, board, ..)| {
            let name = asset(version, board);
            let url = list
                .iter()
                .filter_map(|a| a["browser_download_url"].as_str())
                .find(|u| tapkvm_pkg::release::release_download_name(u, repo, tag) == Some(name.as_str()))?;
            Some((board.to_string(), json!({ "name": name, "url": url })))
        })
        .collect();
    if found.is_empty() { Value::Null } else { Value::Object(found) }
}

/// What a UF2 file writes to the flash, from its start. `None`: not the file that a release has.
fn flash_of(uf2: &[u8], family: u32) -> Option<Vec<u8>> {
    let word = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let mut blocks: Vec<&[u8]> = uf2.chunks(BLOCK).collect();
    if blocks.iter().any(|b| b.len() != BLOCK || [word(b, 0), word(b, 4), word(b, 508)] != MAGIC) {
        return None;
    }
    if blocks.first().is_some_and(|b| word(b, 28) == FAMILY_ABSOLUTE) {
        blocks.remove(0);
    }
    let count = blocks.len();
    let good = |(n, b): (usize, &&[u8])| {
        let want = [HAS_FAMILY, (FLASH + n * PAYLOAD) as u32, PAYLOAD as u32, n as u32, count as u32, family];
        want.iter().enumerate().all(|(i, v)| word(b, 8 + i * 4) == *v)
    };
    blocks.iter().enumerate().all(good).then(|| blocks.iter().flat_map(|b| &b[32..32 + PAYLOAD]).copied().collect())
}

/// Check the downloaded files and give the firmware for the board.
fn checked(version: &str, board: &str, sums: &[u8], sig: &str, uf2: &[u8], keys: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let name = asset(version, board);
    tapkvm_pkg::release::verify_listed(sums, sig, keys, &name, uf2)?;
    let (.., chip, family) = BOARDS.iter().find(|b| b.1 == board).ok_or("there is no such board")?;
    let strange = || format!("{name} is not a firmware file that TapKVM can read");
    let flash = flash_of(uf2, *family).ok_or_else(strange)?;
    let after = flash.get(STARTER..).ok_or_else(strange)?;
    let h = Header::read(after).ok_or_else(strange)?;
    let image = after.get(..h.len).ok_or_else(strange)?;
    if h.chip != *chip {
        return Err(format!("the firmware in {name} is for the other board"));
    }
    if version_number(version) != Some(h.version) {
        return Err(format!("the firmware in {name} has another version than the release"));
    }
    tapkvm_pkg::verify_detached(&image[SIGNATURE..], &image[..SIGNATURE], keys)
        .ok_or_else(|| format!("the firmware in {name} has no good signature"))?;
    Ok(image.to_vec())
}

/// Download the newest release's firmware for `board` ("Pico" or "Pico 2") into `work`, and check it.
pub async fn fetch(repo: &str, board: &str, work: &Path) -> Result<Ready> {
    ensure!(!repo.is_empty(), "No GitHub repository is set (System → Maintenance → Update TapKVM).");
    let (_, file, ..) = BOARDS.iter().find(|b| b.0 == board).ok_or_else(|| anyhow!("TapKVM has no firmware for this board"))?;
    let release = crate::update_github::newest(repo, tapkvm_pkg::release::Part::Server, env!("CARGO_PKG_VERSION"), work).await?;
    let version = crate::update_github::server_version(release["tag_name"].as_str().unwrap_or("")).to_string();
    let found = files(&release, repo, &version);
    let Some(url) = found[*file]["url"].as_str() else { bail!("the newest release ({version}) has no firmware for the {board}") };
    let base = url.rsplit_once('/').map(|(b, _)| b).unwrap_or_default();
    let name = asset(&version, file);
    let get = |name: &str, max: u64| {
        let (url, out) = (format!("{base}/{name}"), work.join(name));
        async move {
            crate::update_github::curl(&url, &out, max, 300).await?;
            Ok::<_, anyhow::Error>(std::fs::read(&out)?)
        }
    };
    let (sums, sig, uf2) = (get("SHA256SUMS", 1 << 20).await?, get("SHA256SUMS.sig", 4096).await?, get(&name, MAX_UF2).await?);
    let keys = crate::update::trusted_keys();
    ensure!(!keys.is_empty(), "this device has no release keys to check the download with");
    let image = checked(&version, file, &sums, &String::from_utf8_lossy(&sig), &uf2, &keys).map_err(|e| anyhow!(e))?;
    Ok(Ready { version, image })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use tapkvm_pkg::Key;

    const PICO: &[u8] = include_bytes!("../../../../firmware/signed/pico.bin");
    const PICO2: &[u8] = include_bytes!("../../../../firmware/signed/pico2.bin");

    /// A UF2 file as in a release: the starter, the firmware, and erased flash after it.
    fn uf2(image: &[u8], family: u32, extra: bool) -> Vec<u8> {
        let mut flash = vec![0x11; STARTER];
        flash.extend(image);
        flash.resize(STARTER + 256 * 1024 + 4096, 0xFF);
        let count = flash.len().div_ceil(PAYLOAD) as u32;
        let block = |addr: u32, n: u32, count: u32, family: u32, data: &[u8]| {
            let mut b = vec![0; BLOCK];
            for (i, v) in [0x0a32_4655u32, 0x9e5d_5157, 0x2000, addr, 256, n, count, family].into_iter().enumerate() {
                b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            b[32..32 + data.len()].copy_from_slice(data);
            b[508..].copy_from_slice(&0x0ab1_6f30u32.to_le_bytes());
            b
        };
        let mut out = if extra { block(0x103f_ff00, 0, 2, FAMILY_ABSOLUTE, &[0xEF; 256]) } else { vec![] };
        for (n, part) in flash.chunks(PAYLOAD).enumerate() {
            out.extend(block((FLASH + n * PAYLOAD) as u32, n as u32, count, family, part));
        }
        out
    }
    fn version() -> String {
        crate::kvm::firmware::packaged()
    }
    fn project_key() -> Vec<u8> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/update-keys");
        let file = std::fs::read_dir(dir).unwrap().flatten().find(|f| f.path().extension().is_some_and(|x| x == "pub")).unwrap();
        hex::decode(std::fs::read_to_string(file.path()).unwrap().trim()).unwrap()
    }
    fn listed(key: &Key, name: &str, file: &[u8]) -> (Vec<u8>, String) {
        let sums = format!("{}  {name}\n", hex::encode(Sha256::digest(file))).into_bytes();
        let sig = hex::encode(key.sign(&sums));
        (sums, sig)
    }
    fn key() -> Key {
        Key::from_pkcs8(&Key::generate().unwrap()).unwrap()
    }

    #[test]
    fn the_firmware_of_a_good_release_comes_out_for_each_board() {
        let k = key();
        let keys = [project_key(), k.public().to_vec()];
        for (board, image, family, extra) in [("pico", PICO, 0xe48b_ff56, false), ("pico2", PICO2, 0xe48b_ff59, true)] {
            let file = uf2(image, family, extra);
            let (sums, sig) = listed(&k, &asset(&version(), board), &file);
            assert!(checked(&version(), board, &sums, &sig, &file, &keys).unwrap() == image, "{board}");
        }
    }

    /// Each fault alone stops it, with the list of checksums correctly signed where it can be.
    #[test]
    fn a_wrong_file_never_goes_to_the_pico() {
        let (k, other) = (key(), key());
        let keys = [project_key(), k.public().to_vec()];
        let name = asset(&version(), "pico");
        let good = uf2(PICO, 0xe48b_ff56, false);
        let try_it = |file: &[u8], board: &str, v: &str, keys: &[Vec<u8>]| {
            let (sums, sig) = listed(&k, &asset(v, board), file);
            checked(v, board, &sums, &sig, file, keys).unwrap_err()
        };
        // The list: another key, another file, a changed file, no file.
        let (sums, sig) = listed(&other, &name, &good);
        assert!(checked(&version(), "pico", &sums, &sig, &good, &keys).unwrap_err().contains("not signed"));
        let (sums, sig) = listed(&k, &name, &good);
        let mut changed = good.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(checked(&version(), "pico", &sums, &sig, &changed, &keys).unwrap_err().contains("checksum"));
        assert!(checked(&version(), "pico2", &sums, &sig, &good, &keys).unwrap_err().contains("not in the release"));
        // The firmware: for the other chip, of another version, with a signature of no trusted key.
        assert!(try_it(&uf2(PICO2, 0xe48b_ff56, false), "pico", &version(), &keys).contains("other board"));
        assert!(try_it(&good, "pico2", &version(), &keys).contains("not a firmware file"));
        assert!(try_it(&good, "pico", "99.0.0", &keys).contains("version"));
        assert!(try_it(&good, "pico", &version(), &[k.public().to_vec()]).contains("signature"));
        let mut image = PICO.to_vec();
        image[1000] ^= 1;
        assert!(try_it(&uf2(&image, 0xe48b_ff56, false), "pico", &version(), &keys).contains("signature"));
        // The shape of the file.
        for at in [0, 8, 12, 16, 20, 28, 508] {
            let mut bad = good.clone();
            bad[BLOCK * 3 + at] ^= 1;
            assert!(try_it(&bad, "pico", &version(), &keys).contains("not a firmware file"), "byte {at}");
        }
        for bad in [&good[..0], &good[..BLOCK], &good[..good.len() - 1], &good[..BLOCK * 600], b"<html>"] {
            assert!(try_it(bad, "pico", &version(), &keys).contains("not a firmware file"), "{} bytes", bad.len());
        }
    }

    #[test]
    fn only_files_of_this_very_release_are_offered() {
        let a = |host: &str, n: &str| json!({ "name": n, "browser_download_url": format!("https://{host}/server-v1.8.0/{n}") });
        let here = "github.com/o/tapkvm/releases/download";
        let release = |assets: Vec<Value>| json!({ "tag_name": "server-v1.8.0", "assets": assets });
        let (p, p2) = ("tapkvm-hid-bridge-1.8.0-pico.uf2", "tapkvm-hid-bridge-1.8.0-pico2.uf2");
        let f = files(&release(vec![a(here, p), a(here, p2), a(here, "tapkvm-hid-bridge-1.8.0-arduino.ino")]), "o/tapkvm", "1.8.0");
        assert_eq!((f["pico"]["name"].as_str(), f["pico2"]["name"].as_str(), f.as_object().unwrap().len()), (Some(p), Some(p2), 2));
        assert_eq!(f["pico"]["url"], format!("https://{here}/server-v1.8.0/{p}"));
        for none in [
            vec![],
            vec![a("evil.example/o/tapkvm/releases/download", p)],
            vec![a("github.com/x/tapkvm/releases/download", p)],
            vec![a(here, "tapkvm-hid-bridge-1.7.0-pico.uf2")],
        ] {
            assert!(files(&release(none), "o/tapkvm", "1.8.0").is_null());
        }
    }
}
