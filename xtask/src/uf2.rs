//! `cargo xtask uf2`: the keyboard-bridge firmware as a file to copy to the USB
//! drive of a Raspberry Pi Pico or Pico 2 (DECISIONS.md D202).
//!
//! `make` puts the starter program (an ELF file of the linker) and the signed firmware of
//! `firmware/signed/` into one file (D248). `check` reads a finished file and
//! accepts only what `make` writes: the correct chip, one image without gaps from
//! the start of the flash, and the start code that the boot ROM of the chip needs.
//!
//! Sources: the UF2 format and its family list (github.com/microsoft/uf2), the
//! RP2040 datasheet (2.8.1.3.1, the checksum of boot2; erratum RP2040-E14) and the
//! RP2350 datasheet (5.5 UF2 targeting, 5.9 metadata blocks; erratum RP2350-E10).

use std::ops::Range;

use tapkvm_hid_proto::update::Header;

use crate::firmware;

/// One chip and board, as far as a UF2 file is concerned.
#[derive(Debug, PartialEq, Eq)]
pub struct Chip {
    name: &'static str,
    family: u32,
    /// Where the program can be, from the start of the flash.
    flash: Range<u32>,
    ram: Range<u32>,
    /// The vector table, from the start of the image.
    vectors: usize,
    /// The page for the extra first block (see [`extra_block`]).
    extra: Option<u32>,
}

const PICO: Chip =
    Chip { name: "pico", family: 0xe48b_ff56, flash: 0x1000_0000..0x1020_0000, ram: 0x2000_0000..0x2004_2000, vectors: 0x100, extra: None };
/// The family "RP2350, Arm, Secure". The last sector (4 kB) of the flash is not for the program.
const PICO2: Chip = Chip {
    name: "pico2",
    family: 0xe48b_ff59,
    flash: 0x1000_0000..0x103f_f000,
    ram: 0x2000_0000..0x2008_2000,
    vectors: 0,
    extra: Some(0x103f_ff00),
};

const BLOCK: usize = 512;
const PAYLOAD: usize = 256;
const MAGIC: [u32; 2] = [0x0a32_4655, 0x9e5d_5157];
const MAGIC_END: u32 = 0x0ab1_6f30;
/// Flag: the block names a family. Every other flag is off.
const HAS_FAMILY: u32 = 0x2000;
/// Flag: extension tags come after the payload.
const HAS_EXTENSION: u32 = 0x8000;
const FAMILY_ABSOLUTE: u32 = 0xe48b_ff57;
/// Extension tag: chips without erratum RP2350-E10 ignore the block.
const IGNORE_BLOCK: u32 = 0x9957_e304;

/// The image definition block of `rp235x-hal` (`ImageDef::secure_exe`): start marker, item
/// "program, Secure, Arm, RP2350", last item, link to itself, end marker.
const IMAGE_DEF: [u32; 5] = [0xffff_ded3, 0x1021_0142, 0x0000_01ff, 0, 0xab12_3579];

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn block(flags: u32, addr: u32, number: u32, count: u32, family: u32, payload: &[u8]) -> [u8; BLOCK] {
    let mut b = [0u8; BLOCK];
    for (i, v) in [MAGIC[0], MAGIC[1], flags, addr, PAYLOAD as u32, number, count, family].into_iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[32..32 + payload.len()].copy_from_slice(payload);
    b[508..].copy_from_slice(&MAGIC_END.to_le_bytes());
    b
}

/// Erratum RP2350-E10: with a partition table in the flash, chip revision A2 takes a UF2
/// file only if one block for the end of the flash comes first. That revision then erases
/// the last sector. Later revisions ignore the block. The Pico SDK adds the same block.
fn extra_block(addr: u32) -> [u8; BLOCK] {
    let mut payload = [0xef; PAYLOAD + 4];
    payload[PAYLOAD..].copy_from_slice(&IGNORE_BLOCK.to_le_bytes());
    block(HAS_FAMILY | HAS_EXTENSION, addr, 0, 2, FAMILY_ABSOLUTE, &payload)
}

/// The starter's part of the flash, the size of each of the two places for firmware after it, and
/// the smallest part that the chip erases (firmware/tapkvm-hid-starter).
const STARTER: usize = 128 * 1024;
const SLOT: usize = 256 * 1024;
const SECTOR: usize = 4096;

/// What the flash holds after the first installation: the starter, the firmware in the first
/// place, and the erased start of the second place. An older installation can have firmware
/// there, and the starter would run the newer one of the two.
fn join(chip: &Chip, starter: &[u8], firmware: &[u8]) -> Result<Vec<u8>, String> {
    if starter.len() > STARTER {
        return Err(format!("the starter has {} bytes, and its place has {STARTER}", starter.len()));
    }
    let mut all = starter.to_vec();
    starts(chip, &all)?;
    all.resize(STARTER, 0xFF);
    all.extend_from_slice(firmware);
    all.resize(STARTER + SLOT + SECTOR, 0xFF);
    Ok(all)
}

/// The firmware in a UF2 file with a starter.
fn firmware_in(flash: &[u8]) -> Option<&[u8]> {
    let slot = flash.get(STARTER..STARTER + SLOT)?;
    let image = slot.get(..Header::read(slot)?.len)?;
    let rest = &flash[STARTER + image.len()..];
    rest.iter().all(|b| *b == 0xFF).then_some(image).filter(|_| rest.len() == SLOT - image.len() + SECTOR)
}

/// The program in the flash, from its first byte.
fn image(chip: &Chip, elf: &[u8]) -> Result<Vec<u8>, String> {
    segments(elf, chip.flash.clone(), &format!("flash of the {}", chip.name))
}

/// The loaded segments of an ELF file, which start at the start of `place`. Gaps are 0.
pub fn segments(elf: &[u8], place: Range<u32>, what: &str) -> Result<Vec<u8>, String> {
    let half = |at: usize| u16::from_le_bytes([elf[at], elf[at + 1]]) as usize;
    // 32-bit, little-endian, for Arm (40).
    if elf.len() < 52 || elf[..6] != *b"\x7fELF\x01\x01" || half(18) != 40 {
        return Err("not an ELF file for a 32-bit Arm chip".into());
    }
    let (table, entry, count) = (word(elf, 28) as usize, half(42), half(44));
    let mut segments = Vec::new();
    for n in 0..count {
        let at = table + n * entry;
        let h = elf.get(at..at + 32).ok_or("the file is cut short")?;
        let (kind, offset, addr, len) = (word(h, 0), word(h, 4) as usize, word(h, 12), word(h, 16));
        if kind != 1 || len == 0 {
            continue; // nothing to load, for example RAM that starts as 0
        }
        if addr < place.start || addr as u64 + len as u64 > place.end as u64 {
            return Err(format!("{len} bytes at {addr:#010x} are outside the {what}"));
        }
        segments.push(((addr - place.start) as usize, elf.get(offset..offset + len as usize).ok_or("the file is cut short")?));
    }
    segments.sort_by_key(|(at, _)| *at);
    if segments.first().ok_or("nothing to load")?.0 != 0 {
        return Err(format!("nothing at the start of the {what}"));
    }
    let mut image = Vec::new();
    for (at, data) in segments {
        if at < image.len() {
            return Err(format!("two segments overlap at {:#010x}", place.start as usize + at));
        }
        image.resize(at, 0);
        image.extend_from_slice(data);
    }
    Ok(image)
}

/// The UF2 file for an image. RP2040-E14: no gaps, so that each sector is written whole.
fn pack(chip: &Chip, image: &[u8]) -> Vec<u8> {
    let count = image.len().div_ceil(PAYLOAD) as u32;
    let pages = image.chunks(PAYLOAD).zip(0u32..);
    let blocks = pages.map(|(page, n)| block(HAS_FAMILY, chip.flash.start + n * PAYLOAD as u32, n, count, chip.family, page));
    chip.extra.map(extra_block).into_iter().chain(blocks).flatten().collect()
}

/// Check a UF2 file for this chip. Returns what it writes to the flash.
pub fn check(chip: &Chip, uf2: &[u8]) -> Result<Vec<u8>, String> {
    if uf2.is_empty() {
        return Err("the file is empty".into());
    }
    if !uf2.len().is_multiple_of(BLOCK) {
        return Err(format!("the size is not a multiple of {BLOCK} bytes"));
    }
    let mut blocks: Vec<&[u8]> = uf2.chunks(BLOCK).collect();
    let has_extra = chip.extra.is_some_and(|addr| blocks[0] == extra_block(addr));
    if has_extra {
        blocks.remove(0);
    } else if chip.extra.is_some() && word(blocks[0], 28) == FAMILY_ABSOLUTE {
        return Err("the first block is not the correct one for erratum RP2350-E10".into());
    }
    let mut image = Vec::new();
    for (n, b) in blocks.iter().enumerate() {
        let bad = |what: &str, got: u32| Err(format!("block {n}: wrong {what} ({got:#x})"));
        if [word(b, 0), word(b, 4)] != MAGIC || word(b, 508) != MAGIC_END {
            return Err(format!("block {n}: wrong magic numbers"));
        }
        let (flags, addr, len, number, count, family) = (word(b, 8), word(b, 12), word(b, 16), word(b, 20), word(b, 24), word(b, 28));
        if family != chip.family {
            return bad("family for this chip", family);
        }
        if flags != HAS_FAMILY {
            return bad("flags", flags);
        }
        if len as usize != PAYLOAD {
            return bad("payload size", len);
        }
        if count as usize != blocks.len() {
            return bad("block count", count);
        }
        if number as usize != n {
            return bad("block number", number);
        }
        if addr as usize != chip.flash.start as usize + n * PAYLOAD {
            return bad("address", addr);
        }
        if addr as usize + PAYLOAD > chip.flash.end as usize {
            return Err(format!("block {n}: {addr:#010x} is outside the flash"));
        }
        image.extend_from_slice(&b[32..32 + PAYLOAD]);
    }
    starts(chip, &image)?;
    if chip.extra.is_some() && !has_extra {
        return Err("the block for erratum RP2350-E10 is missing".into());
    }
    Ok(image)
}

/// The boot ROM of the chip finds what it needs to start this image.
fn starts(chip: &Chip, image: &[u8]) -> Result<(), String> {
    if chip.extra.is_none() {
        // RP2040: boot2, the first 256 bytes, with its checksum at the end.
        if image.len() < 256 || boot2_crc(&image[..252]) != word(image, 252) {
            return Err("no valid boot2 at the start (wrong checksum)".into());
        }
    } else {
        // RP2350: the block is in the first 4 kB, at a multiple of 4.
        let start = &image[..image.len().min(4096)];
        let def: Vec<u8> = IMAGE_DEF.iter().flat_map(|w| w.to_le_bytes()).collect();
        if !(0..start.len()).step_by(4).any(|at| start[at..].starts_with(&def)) {
            return Err("no valid image definition block in the first 4 kB".into());
        }
    }
    if image.len() < chip.vectors + 8 {
        return Err("too short for a vector table".into());
    }
    let (stack, reset) = (word(image, chip.vectors), word(image, chip.vectors + 4));
    if stack <= chip.ram.start || stack > chip.ram.end || stack % 8 != 0 {
        return Err(format!("the vector table has a wrong stack address ({stack:#010x})"));
    }
    // An odd address: Thumb code.
    let code = chip.flash.start + chip.vectors as u32..chip.flash.start + image.len() as u32;
    if reset % 2 == 0 || !code.contains(&reset) {
        return Err(format!("the vector table has a wrong reset address ({reset:#010x})"));
    }
    Ok(())
}

/// The checksum of boot2: CRC-32 with the first bit first, no final inversion.
fn boot2_crc(data: &[u8]) -> u32 {
    data.iter().fold(!0, |crc, b| {
        (0..8).fold(crc ^ (*b as u32) << 24, |c, _| match c >> 31 {
            1 => c << 1 ^ 0x04c1_1db7,
            _ => c << 1,
        })
    })
}

/// The chip that the name of a release file tells: `…-pico.uf2`, `…-pico2.uf2`.
fn chip_of(name: &str) -> Option<&'static Chip> {
    [&PICO, &PICO2].into_iter().find(|c| name.ends_with(&format!("-{}.uf2", c.name)))
}

fn named(file: &str) -> Result<&'static Chip, String> {
    chip_of(file).ok_or_else(|| format!("{file}: the name must end in -pico.uf2 or -pico2.uf2"))
}

/// Check a UF2 file with a starter and firmware. Returns the version of the firmware.
fn whole(chip: &Chip, uf2: &[u8], keys: &[Vec<u8>]) -> Result<String, String> {
    let flash = check(chip, uf2)?;
    let image = firmware_in(&flash).ok_or("no firmware after the starter")?;
    firmware::check(chip.name, image, keys).map(|h| firmware::text(h.version))
}

pub fn cli(args: &[String]) -> Result<(), String> {
    let read = |p: &str| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["make", name, elf, out] => {
            let chip =
                [&PICO, &PICO2].into_iter().find(|c| c.name == *name).ok_or_else(|| format!("unknown board {name}: pico or pico2"))?;
            let starter = image(chip, &read(elf)?).and_then(|s| starts(chip, &s).map(|()| s)).map_err(|e| format!("{elf}: {e}"))?;
            let signed = firmware::signed_path(name);
            let firmware = std::fs::read(&signed).map_err(|e| format!("{}: {e}", signed.display()))?;
            let flash = join(chip, &starter, &firmware).map_err(|e| format!("{elf}: {e}"))?;
            let uf2 = pack(chip, &flash);
            let good = whole(chip, &uf2, &firmware::keys(&[])?).map_err(|e| format!("{out}: {e}"))?;
            std::fs::write(out, &uf2).map_err(|e| format!("{out}: {e}"))?;
            println!("{out}: starter and firmware {good}, {} bytes of flash, family {:#010x}", flash.len(), chip.family);
            Ok(())
        }
        // Release files from 1.7.1 on: a starter and signed firmware too.
        ["check", "--signed", files @ ..] if !files.is_empty() => {
            for f in files {
                let good = whole(named(f)?, &read(f)?, &firmware::keys(&[])?).map_err(|e| format!("{f}: {e}"))?;
                println!("{f}: good, starter and signed firmware {good}");
            }
            Ok(())
        }
        ["check", files @ ..] if !files.is_empty() => {
            for f in files {
                let chip = named(f)?;
                let size = check(chip, &read(f)?).map_err(|e| format!("{f}: {e}"))?.len();
                println!("{f}: good, {size} bytes of flash, family {:#010x}", chip.family);
            }
            Ok(())
        }
        _ => Err("usage: cargo xtask uf2 make pico|pico2 STARTER.elf OUT.uf2, or cargo xtask uf2 check [--signed] FILE...".into()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn put(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A small image that the boot ROM of the chip would start.
    fn good_image(chip: &Chip) -> Vec<u8> {
        let mut i: Vec<u8> = (0..1000u32).map(|n| n as u8).collect();
        put(&mut i, chip.vectors, chip.ram.end);
        put(&mut i, chip.vectors + 4, chip.flash.start + 0x201);
        if chip == &PICO {
            let crc = boot2_crc(&i[..252]);
            put(&mut i, 252, crc);
        } else {
            for (n, w) in IMAGE_DEF.into_iter().enumerate() {
                put(&mut i, 0x110 + n * 4, w);
            }
        }
        i
    }

    /// An ELF file for a 32-bit Arm chip with these segments: (physical address, bytes).
    pub fn elf(segments: &[(u32, &[u8])]) -> Vec<u8> {
        let mut e = vec![0u8; 52 + 32 * segments.len()];
        e[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        e[16] = 2;
        e[18] = 40;
        put(&mut e, 28, 52);
        e[42] = 32;
        e[44] = segments.len() as u8;
        for (n, (addr, data)) in segments.iter().enumerate() {
            let at = 52 + n * 32;
            let offset = e.len() as u32;
            // Type LOAD, offset, virtual address (another one: only the physical one counts), physical, sizes.
            for (k, v) in [1, offset, 0x2000_0000, *addr, data.len() as u32, data.len() as u32 + 8].into_iter().enumerate() {
                put(&mut e, at + k * 4, v);
            }
            e.extend_from_slice(data);
        }
        e
    }

    #[track_caller]
    fn refused(chip: &Chip, uf2: &[u8], why: &str) {
        match check(chip, uf2) {
            Ok(_) => panic!("accepted, expected: {why}"),
            Err(e) => assert!(e.contains(why), "expected '{why}', got '{e}'"),
        }
    }

    /// The block with this number of the program, after the extra block if there is one.
    fn at(chip: &Chip, n: usize) -> usize {
        (n + chip.extra.is_some() as usize) * BLOCK
    }

    #[test]
    fn an_elf_file_becomes_a_good_uf2_file_for_each_chip() {
        for chip in [&PICO, &PICO2] {
            let i = good_image(chip);
            let base = chip.flash.start;
            // Two segments in the wrong order with a gap of 24 bytes, and one with nothing to load.
            let e = elf(&[(base + 600, &i[600..]), (base, &i[..576]), (0x2000_0000, &[])]);
            let mut want = i.clone();
            want[576..600].fill(0);
            assert_eq!(image(chip, &e).unwrap(), want);
            let uf2 = pack(chip, &want);
            assert_eq!(check(chip, &uf2).map(|i| i.len()), Ok(1024), "{}", chip.name);
            assert_eq!(uf2.len(), at(chip, 4));
            let last = &uf2[at(chip, 3)..];
            assert_eq!(
                [word(last, 8), word(last, 12), word(last, 16), word(last, 20), word(last, 24), word(last, 28)],
                [0x2000, base + 768, 256, 3, 4, chip.family]
            );
            assert_eq!(last[32..32 + 232], want[768..]);
            assert!(last[32 + 232..508].iter().all(|b| *b == 0));
        }
    }

    #[test]
    fn a_gap_of_whole_pages_is_filled_so_that_no_block_is_missing() {
        for chip in [&PICO, &PICO2] {
            let i = good_image(chip);
            let base = chip.flash.start;
            // The second segment starts in the middle of a page, 9 pages later.
            let img = image(chip, &elf(&[(base, &i), (base + 3333, &[7; 5])])).unwrap();
            assert_eq!((img.len(), &img[3333..]), (3338, &[7u8; 5][..]));
            assert!(img[1000..3333].iter().all(|b| *b == 0));
            let uf2 = pack(chip, &img);
            assert_eq!(uf2.len(), at(chip, 14));
            assert_eq!(check(chip, &uf2).map(|i| i.len()), Ok(14 * 256));
        }
    }

    #[test]
    fn a_program_can_fill_the_flash_but_not_one_byte_more() {
        for chip in [&PICO, &PICO2] {
            let mut i = good_image(chip);
            i.resize(chip.flash.len(), 1);
            assert_eq!(image(chip, &elf(&[(chip.flash.start, &i)])).unwrap().len(), i.len());
            i.push(1);
            assert!(image(chip, &elf(&[(chip.flash.start, &i)])).unwrap_err().contains("outside the flash"));
        }
    }

    #[test]
    fn the_command_refuses_swapped_files_and_writes_no_bad_file() {
        let dir = std::env::temp_dir().join(format!("tapkvm-uf2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_str().unwrap().to_string();
        let run = |args: &[&str]| cli(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        let (a, b, e) = (path("x-1.0.0-pico.uf2"), path("x-1.0.0-pico2.uf2"), path("bridge.elf"));
        for (chip, out) in [(&PICO, &a), (&PICO2, &b)] {
            std::fs::write(&e, elf(&[(chip.flash.start, &good_image(chip))])).unwrap();
            std::fs::write(out, pack(chip, &good_image(chip))).unwrap();
        }
        run(&["check", &a, &b]).unwrap();
        // The program that is in the ELF file now is for the Pico 2.
        let wrong = path("y-pico.uf2");
        assert!(run(&["make", "pico", &e, &wrong]).unwrap_err().contains("boot2"));
        assert!(!std::path::Path::new(&wrong).exists(), "a bad file was written");
        let swap = path("swap");
        for (from, to) in [(&a, &swap), (&b, &a), (&swap, &b)] {
            std::fs::rename(from, to).unwrap();
        }
        for f in [&a, &b] {
            assert!(run(&["check", f]).unwrap_err().contains("family"), "{f}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The first installation: starter, firmware in the first place, and nothing in the second.
    #[test]
    fn a_release_file_has_a_starter_and_signed_firmware() {
        for chip in [&PICO, &PICO2] {
            let (firmware, keys) = crate::firmware::tests::signed(chip.name);
            let flash = join(chip, &good_image(chip), &firmware).unwrap();
            assert_eq!(flash.len(), 388 * 1024);
            assert_eq!(flash[0x20000..][..firmware.len()], firmware);
            assert!(flash[0x20000 + firmware.len()..].iter().all(|b| *b == 0xFF), "the second place is empty");
            assert_eq!(whole(chip, &pack(chip, &flash), &keys), Ok("1.7.1".into()));
            let bad = |flash: &[u8], why: &str| {
                let e = whole(chip, &pack(chip, flash), &keys).unwrap_err();
                assert!(e.contains(why), "expected '{why}', got '{e}'");
            };
            bad(&good_image(chip), "no firmware");
            bad(&flash[..flash.len() - SECTOR], "no firmware");
            let mut other = flash.clone();
            other[0x60000] = 0;
            bad(&other, "no firmware");
            let mut other = flash.clone();
            other[0x20000 + 300] ^= 1;
            bad(&other, "signature");
            assert!(join(chip, &vec![0; STARTER + 1], &firmware).unwrap_err().contains("its place"));
            assert!(join(chip, &[0; 1000], &firmware).is_err(), "a starter that the chip would not start");
        }
    }

    #[test]
    fn the_families_are_those_of_the_official_list() {
        // uf2families.json: RP2040, and RP2350_ARM_S.
        assert_eq!((PICO.family, PICO2.family), (0xe48bff56, 0xe48bff59));
        assert_eq!(chip_of("dist/tapkvm-hid-bridge-1.4.0-pico.uf2"), Some(&PICO));
        assert_eq!(chip_of("tapkvm-hid-bridge-1.4.0-pico2.uf2"), Some(&PICO2));
        assert_eq!(chip_of("tapkvm-hid-bridge-1.4.0.uf2"), None);
    }

    #[test]
    fn an_elf_file_that_is_not_for_this_flash_is_refused() {
        for chip in [&PICO, &PICO2] {
            let i = good_image(chip);
            for (segments, why) in [
                (vec![(chip.flash.end - 4, &i[..8])], "outside the flash"),
                (vec![(0x2000_0000, &i[..8])], "outside the flash"),
                (vec![(chip.flash.start + 256, &i[..8])], "start of the flash"),
                (vec![(chip.flash.start, &i[..64]), (chip.flash.start + 32, &i[..64])], "overlap"),
                (vec![], "nothing to load"),
            ] {
                let e = image(chip, &elf(&segments)).unwrap_err();
                assert!(e.contains(why), "expected '{why}', got '{e}'");
            }
            let good = elf(&[(chip.flash.start, &i)]);
            assert!(image(chip, &good[..good.len() - 1]).unwrap_err().contains("cut short"));
            assert!(image(chip, &good[..40]).unwrap_err().contains("ELF"));
            let mut x86 = good.clone();
            x86[18] = 62;
            assert!(image(chip, &x86).unwrap_err().contains("ELF"));
        }
    }

    #[test]
    fn a_file_for_the_other_chip_is_refused() {
        let (a, b) = (pack(&PICO, &good_image(&PICO)), pack(&PICO2, &good_image(&PICO2)));
        refused(&PICO2, &a, "family");
        refused(&PICO, &b, "family");
        // The right family on the wrong program.
        refused(&PICO, &pack(&PICO, &good_image(&PICO2)), "boot2");
        refused(&PICO2, &pack(&PICO2, &good_image(&PICO)), "image definition");
    }

    #[test]
    fn a_file_with_a_damaged_block_is_refused() {
        for chip in [&PICO, &PICO2] {
            let good = pack(chip, &good_image(chip));
            let base = chip.flash.start;
            refused(chip, &[], "empty");
            refused(chip, &good[..good.len() - 1], "512");
            let bad = |offset: usize, v: u32, why: &str| {
                let mut f = good.clone();
                put(&mut f, at(chip, 1) + offset, v);
                refused(chip, &f, why);
            };
            bad(0, 0, "magic");
            bad(4, 0, "magic");
            bad(508, 0, "magic");
            bad(8, 0, "flags");
            bad(8, 0x2001, "flags");
            bad(12, base, "address");
            bad(12, base + 512, "address");
            bad(16, 476, "payload");
            bad(20, 2, "number");
            bad(24, 5, "count");
            bad(28, 0xe48b_ff5a, "family");
            // A block that is missing, at the end and in the middle.
            refused(chip, &good[..good.len() - BLOCK], "count");
            let mut f = good.clone();
            f.drain(at(chip, 1)..at(chip, 2));
            refused(chip, &f, "count");
            // The same with a count that fits: the number of the next block tells it.
            for n in 0..3 {
                put(&mut f, at(chip, n) + 24, 3);
            }
            refused(chip, &f, "number");
        }
    }

    #[test]
    fn an_image_larger_than_the_flash_is_refused() {
        for chip in [&PICO, &PICO2] {
            let mut i = good_image(chip);
            i.resize(chip.flash.len(), 0);
            assert_eq!(check(chip, &pack(chip, &i)).map(|f| f.len()), Ok(i.len()));
            i.push(0);
            refused(chip, &pack(chip, &i), "outside the flash");
        }
    }

    #[test]
    fn a_program_that_the_boot_rom_would_not_start_is_refused() {
        let bad = |chip: &Chip, offset: usize, v: u32, why: &str| {
            let mut i = good_image(chip);
            put(&mut i, offset, v);
            refused(chip, &pack(chip, &i), why);
        };
        bad(&PICO, 0, 1, "boot2");
        bad(&PICO, 252, 0, "boot2");
        for (offset, v) in [
            (0x110, 0),           // no start marker
            (0x114, 0x1101_0142), // for the RISC-V cores
            (0x114, 0x1011_0142), // Non-secure
            (0x114, 0x0021_0142), // for the RP2040
            (0x118, 0x0000_02ff), // a wrong length
            (0x11c, 0x1000),      // the link goes to another block
            (0x120, 0),           // no end marker
        ] {
            bad(&PICO2, offset, v, "image definition");
        }
        // The definition is there, but after the first 4 kB.
        let mut i = good_image(&PICO2);
        i.resize(8192, 0);
        i.copy_within(0x110..0x124, 4096);
        i[0x110..0x124].fill(0);
        refused(&PICO2, &pack(&PICO2, &i), "image definition");
        for chip in [&PICO, &PICO2] {
            bad(chip, chip.vectors, 0x1000_0000, "stack");
            bad(chip, chip.vectors + 4, chip.flash.start + 0x200, "reset");
            bad(chip, chip.vectors + 4, chip.flash.start + 0x8001, "reset");
        }
        refused(&PICO, &pack(&PICO, &good_image(&PICO)[..256]), "too short");
    }

    #[test]
    fn only_a_pico_2_file_starts_with_the_block_for_erratum_e10() {
        let good = pack(&PICO2, &good_image(&PICO2));
        assert_eq!(good[..BLOCK], extra_block(0x103f_ff00));
        assert_eq!(
            [word(&good, 8), word(&good, 20), word(&good, 24), word(&good, 28), word(&good, 288)],
            [0xa000, 0, 2, 0xe48b_ff57, 0x9957_e304]
        );
        refused(&PICO2, &good[BLOCK..], "E10");
        let mut f = good.clone();
        put(&mut f, 12, 0x1000_0000); // would erase the program
        refused(&PICO2, &f, "E10");
        let mut f = extra_block(0x103f_ff00).to_vec();
        f.extend(pack(&PICO, &good_image(&PICO)));
        refused(&PICO, &f, "family");
    }

    #[test]
    fn the_checksum_is_the_one_of_the_rp2040() {
        // The published check value of this CRC (CRC-32/MPEG-2).
        assert_eq!(boot2_crc(b"123456789"), 0x0376_e6e7);
    }
}
