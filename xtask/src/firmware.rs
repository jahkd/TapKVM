//! `cargo xtask firmware`: the signed firmware of the keyboard bridge (DECISIONS.md D248).
//!
//! An image is a signature, a header and the program (`tapkvm_hid_proto::update`). The starter
//! program on the chip runs only an image with a good signature. The images are in
//! `firmware/signed/`: the server carries them for the update over the serial line, and the UF2
//! files for the USB drive have the same ones.

use std::fs;
use std::path::PathBuf;

use tapkvm_hid_proto::update::{BODY, CHIP_RP2040, CHIP_RP2350, Header, MAX_IMAGE, SIGNATURE, version_number, version_parts};

use crate::bundle::{arg, load_key, trusted_keys};
use crate::root;
use crate::uf2::segments;

/// Where the program is in the RAM of both chips (firmware/tapkvm-hid-bridge/memory-*.x).
pub const RUNS_AT: u32 = 0x2000_1000;
/// The RAM for the firmware's own data, after the image.
const RAM: u32 = 0x2002_1000;

/// The boards with a release file, their chip, and the end of its RAM.
const BOARDS: [(&str, u8, u32); 2] = [("pico", CHIP_RP2040, 0x2004_2000), ("pico2", CHIP_RP2350, 0x2008_2000)];

fn board(name: &str) -> Result<(u8, u32), String> {
    BOARDS.iter().find(|b| b.0 == name).map(|b| (b.1, b.2)).ok_or_else(|| format!("unknown board {name}: pico or pico2"))
}

/// The committed image of a board.
pub fn signed_path(name: &str) -> PathBuf {
    root().join("firmware/signed").join(format!("{name}.bin"))
}

/// The image for the program in an ELF file, with an empty signature.
fn image(name: &str, elf: &[u8], version: &str) -> Result<Vec<u8>, String> {
    let (chip, ram_end) = board(name)?;
    let version = version_number(version).ok_or_else(|| format!("{version} is not a version with three numbers"))?;
    let program = segments(elf, RUNS_AT..RUNS_AT + (MAX_IMAGE - BODY) as u32, "place of the firmware in the RAM")?;
    let len = BODY + program.len();
    let mut out = Header { chip, version, len }.write().to_vec();
    out.extend(program);
    starts(&out, ram_end)?;
    if Header::read(&out).is_none() {
        return Err(format!("the program has a wrong size ({len} bytes)"));
    }
    Ok(out)
}

/// The starter takes the first two words of the program: its stack and its start.
fn starts(image: &[u8], ram_end: u32) -> Result<(), String> {
    let word = |at: usize| image.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (Some(stack), Some(reset)) = (word(BODY), word(BODY + 4)) else { return Err("too short for a vector table".into()) };
    if stack <= RAM || stack > ram_end || stack % 8 != 0 {
        return Err(format!("the vector table has a wrong stack address ({stack:#010x})"));
    }
    let code = RUNS_AT..RUNS_AT + (image.len() - BODY) as u32;
    if reset % 2 == 0 || !code.contains(&reset) {
        return Err(format!("the vector table has a wrong start address ({reset:#010x})"));
    }
    Ok(())
}

/// Is this a whole image for the board, signed with a key that devices trust? Returns its header.
pub fn check(name: &str, image: &[u8], keys: &[Vec<u8>]) -> Result<Header, String> {
    let (chip, ram_end) = board(name)?;
    let h = Header::read(image).ok_or("not a firmware image")?;
    if h.chip != chip {
        return Err(format!("the image is not for the {name}"));
    }
    if h.len != image.len() {
        return Err(format!("the image has {} bytes, and its header says {}", image.len(), h.len));
    }
    tapkvm_pkg::verify_detached(&image[SIGNATURE..], &image[..SIGNATURE], keys).ok_or("no good signature")?;
    starts(image, ram_end)?;
    Ok(h)
}

pub fn text(version: u32) -> String {
    let (a, b, c) = version_parts(version);
    format!("{a}.{b}.{c}")
}

pub fn keys(args: &[String]) -> Result<Vec<Vec<u8>>, String> {
    trusted_keys(&arg(args, "--keys").map(PathBuf::from).unwrap_or_else(|| root().join("deploy/update-keys")))
}

pub fn cli(args: &[String]) -> Result<(), String> {
    let read = |p: &str| fs::read(p).map_err(|e| format!("{p}: {e}"));
    let plain: Vec<&str> = args.iter().map(String::as_str).take_while(|a| !a.starts_with("--")).collect();
    match plain.as_slice() {
        ["sign", name, elf, version, out] => {
            let mut image = image(name, &read(elf)?, version).map_err(|e| format!("{elf}: {e}"))?;
            let key = load_key(args)?;
            let signature = key.sign(&image[SIGNATURE..]);
            image[..SIGNATURE].copy_from_slice(&signature);
            // The starter knows only the keys of the repository: another key makes a dead file.
            check(name, &image, &keys(args)?).map_err(|e| format!("{e} (is the public key in deploy/update-keys?)"))?;
            fs::write(out, &image).map_err(|e| format!("{out}: {e}"))?;
            println!("{out}: firmware {version} for the {name}, {} bytes, signed with key {}", image.len(), key.id());
            Ok(())
        }
        // The committed image has this program and this version.
        ["same", name, elf, version] => {
            let (path, want) = (signed_path(name), image(name, &read(elf)?, version).map_err(|e| format!("{elf}: {e}"))?);
            let have = read(path.to_str().ok_or("a strange folder name")?)?;
            let h = check(name, &have, &keys(args)?).map_err(|e| format!("{}: {e}", path.display()))?;
            if have[SIGNATURE..] != want[SIGNATURE..] {
                return Err(format!(
                    "{} (firmware {}) is not the program of these sources for {version}. The maintainer signs it again: scripts/build-firmware.sh --sign",
                    path.display(),
                    text(h.version)
                ));
            }
            println!("{}: firmware {version}, the program of these sources", path.display());
            Ok(())
        }
        _ => Err("usage: cargo xtask firmware sign pico|pico2 ELF X.Y.Z OUT.bin [--key PATH] [--keys DIR]\n       cargo xtask firmware same pico|pico2 ELF X.Y.Z [--keys DIR]".into()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::uf2::tests::{elf, put};
    use tapkvm_pkg::Key;

    /// A program that the starter could start.
    pub fn program(ram_end: u32) -> Vec<u8> {
        let mut p: Vec<u8> = (0..1000u32).map(|n| n as u8).collect();
        put(&mut p, 0, ram_end);
        put(&mut p, 4, RUNS_AT + 0x101);
        p
    }

    /// A signed image and the key that made it.
    pub fn signed(name: &str) -> (Vec<u8>, Vec<Vec<u8>>) {
        let key = Key::from_pkcs8(&Key::generate().unwrap()).unwrap();
        let mut i = image(name, &elf(&[(RUNS_AT, &program(board(name).unwrap().1))]), "1.7.1").unwrap();
        let s = key.sign(&i[SIGNATURE..]);
        i[..SIGNATURE].copy_from_slice(&s);
        (i, vec![key.public().to_vec()])
    }

    #[test]
    fn only_a_signed_image_for_the_board_is_good() {
        for (name, other) in [("pico", "pico2"), ("pico2", "pico")] {
            let (good, keys) = signed(name);
            assert_eq!(check(name, &good, &keys).map(|h| text(h.version)), Ok("1.7.1".into()));
            assert!(check(other, &good, &keys).unwrap_err().contains("not for the"));
            assert!(check(name, &good, &signed(name).1).unwrap_err().contains("signature"), "another key");
            assert!(check(name, &good, &[]).unwrap_err().contains("signature"), "no key");
            for at in [0, 63, 76, BODY + 8, good.len() - 1] {
                let mut bad = good.clone();
                bad[at] ^= 1;
                assert!(check(name, &bad, &keys).is_err(), "byte {at}");
            }
            assert!(check(name, &good[..good.len() - 1], &keys).is_err());
            assert!(check(name, &[good.clone(), vec![0]].concat(), &keys).unwrap_err().contains("header says"));
        }
    }

    #[test]
    fn a_program_that_the_starter_could_not_start_gets_no_image() {
        let p = program(0x2004_2000);
        let make = |at: u32, p: &[u8]| image("pico", &elf(&[(at, p)]), "1.7.1").unwrap_err();
        assert!(make(0x1000_0000, &p).contains("outside"), "linked for the flash, as up to 1.7.0");
        assert!(make(RUNS_AT, &p[..4]).contains("too short"));
        for (at, value, why) in
            [(0, 0x2000_8000, "stack"), (0, 0x2004_2008, "stack"), (4, RUNS_AT + 0x100, "start"), (4, 0x1000_0101, "start")]
        {
            let mut bad = p.clone();
            put(&mut bad, at, value);
            assert!(make(RUNS_AT, &bad).contains(why), "{why} {value:#x}");
        }
        assert!(image("pico", &elf(&[(RUNS_AT, &p)]), "1.7").unwrap_err().contains("three numbers"));
        assert!(image("nano", &elf(&[(RUNS_AT, &p)]), "1.7.1").unwrap_err().contains("unknown board"));
    }

    #[test]
    fn the_command_signs_with_a_trusted_key_only() {
        let dir = std::env::temp_dir().join(format!("tapkvm-fw-{}", std::process::id()));
        fs::create_dir_all(dir.join("keys")).unwrap();
        let path = |n: &str| dir.join(n).to_str().unwrap().to_string();
        let run = |args: &[&str]| cli(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        let pk8 = Key::generate().unwrap();
        fs::write(path("key"), &pk8).unwrap();
        fs::write(path("p.elf"), elf(&[(RUNS_AT, &program(0x2004_2000))])).unwrap();
        let sign = || run(&["sign", "pico", &path("p.elf"), "1.7.1", &path("out.bin"), "--key", &path("key"), "--keys", &path("keys")]);
        fs::write(path("keys/other.pub"), hex::encode(Key::from_pkcs8(&Key::generate().unwrap()).unwrap().public())).unwrap();
        assert!(sign().unwrap_err().contains("update-keys"));
        assert!(!dir.join("out.bin").exists());
        fs::write(path("keys/mine.pub"), hex::encode(Key::from_pkcs8(&pk8).unwrap().public())).unwrap();
        sign().unwrap();
        assert!(check("pico", &fs::read(path("out.bin")).unwrap(), &keys(&["--keys".into(), path("keys")]).unwrap()).is_ok());
        fs::remove_dir_all(&dir).unwrap();
    }
}
