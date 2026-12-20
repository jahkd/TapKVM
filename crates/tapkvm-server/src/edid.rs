//! EDID generator for the TC358743 HDMI receiver.
//!
//! The EDID tells the HDMI source which modes we accept; the source then picks
//! one, normally the *preferred* (first) one. We generate it in code (instead of
//! shipping an opaque hex blob) so it is correct by construction and easy to
//! change. Profiles (DECISIONS.md D3, D45), each = preferred mode + fallbacks:
//!
//! | profile   | preferred | also offered                       |
//! |-----------|-----------|------------------------------------|
//! | `1080p30` | 1080p30   | 720p60, 1080p25, 720p50, 640x480   |
//! | `1080p25` | 1080p25   | 720p50, 640x480                    |
//! | `1080p24` | 1080p24   | 720p60, 720p50, 640x480 (24 Hz also covers 23.976 Hz film rate) |
//! | `720p60`  | 720p60    | 720p50, 640x480                    |
//! | `720p50`  | 720p50    | 720p60, 640x480                    |
//!
//! The preferred and second timings use a 74.25 MHz pixel clock. 1080p50/60
//! (148.5 MHz) are deliberately never offered: 60 Hz does not fit the
//! receiver's two CSI-2 lanes, and the Zero's H.264 encoder tops out at
//! 1080p30. The CEA extension advertises 2-channel LPCM (32/44.1/48 kHz) so
//! sources send audio, and an HDMI VSDB so sources treat us as an HDMI sink.
//!
//! D130: every profile also lists the computer modes the board captures, for
//! sources that do not use the TV modes above (DVRs, older PCs, BIOS screens):
//! 800x600, 1024x768, 1280x800, 1280x960, 1280x1024, 1440x900 and 1600x900,
//! all at 60 Hz, and the TV modes 480p60, 576p50, 720p24 and 720p25. They
//! come after the preferred mode, so a source that follows it is unaffected.
//!
//! Written to the receiver with `v4l2-ctl --set-edid=file=<f>,format=hex`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdidProfile {
    P1080p30,
    P1080p25,
    P1080p24,
    P720p60,
    P720p50,
    /// The default since D58: least work for a Pi Zero (under half the pixels of 1080p30).
    P720p30,
    // D133: computer and DVR modes as the preferred one, at 60 Hz (VESA DMT /
    // CVT reduced-blanking timings), each within what the TC358743 captures.
    P1600x900p60,
    P1440x900p60,
    P1280x1024p60,
    P1280x960p60,
    P1280x800p60,
    P1024x768p60,
    P800x600p60,
}

impl EdidProfile {
    pub const ALL: [Self; 13] = [
        Self::P720p30,
        Self::P1080p30,
        Self::P1080p25,
        Self::P1080p24,
        Self::P720p60,
        Self::P720p50,
        Self::P1600x900p60,
        Self::P1440x900p60,
        Self::P1280x1024p60,
        Self::P1280x960p60,
        Self::P1280x800p60,
        Self::P1024x768p60,
        Self::P800x600p60,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::P1080p30 => "1080p30",
            Self::P1080p25 => "1080p25",
            Self::P1080p24 => "1080p24",
            Self::P720p60 => "720p60",
            Self::P720p50 => "720p50",
            Self::P720p30 => "720p30",
            Self::P1600x900p60 => "1600x900p60",
            Self::P1440x900p60 => "1440x900p60",
            Self::P1280x1024p60 => "1280x1024p60",
            Self::P1280x960p60 => "1280x960p60",
            Self::P1280x800p60 => "1280x800p60",
            Self::P1024x768p60 => "1024x768p60",
            Self::P800x600p60 => "800x600p60",
        }
    }
    /// The preferred mode's shape, for the list in the admin page.
    pub fn aspect(&self) -> &'static str {
        match self {
            Self::P1280x1024p60 => "5:4",
            Self::P1280x960p60 | Self::P1024x768p60 | Self::P800x600p60 => "4:3",
            Self::P1440x900p60 | Self::P1280x800p60 => "16:10",
            _ => "16:9",
        }
    }
    /// Plain-language label for the admin GUI.
    pub fn label(&self) -> &'static str {
        match self {
            Self::P1080p30 => "1080p 30 Hz · 16:9 (best detail, falls back to 720p60)",
            Self::P1080p25 => "1080p 25 Hz · 16:9 (PAL regions, falls back to 720p50)",
            Self::P1080p24 => "1080p 24 Hz / 23.976 Hz · 16:9 (films, falls back to 720p60)",
            Self::P720p60 => "720p 60 Hz · 16:9 (smoothest motion, menus, mouse)",
            Self::P720p50 => "720p 50 Hz · 16:9 (smooth, PAL regions)",
            Self::P720p30 => "720p 30 Hz · 16:9 (default: lightest load, falls back to 720p60)",
            Self::P1600x900p60 => "1600×900 60 Hz · 16:9 (computers, streamed at 30 fps)",
            Self::P1440x900p60 => "1440×900 60 Hz · 16:10 (laptops and monitors, streamed at 30 fps)",
            Self::P1280x1024p60 => "1280×1024 60 Hz · 5:4 (DVRs and older monitors, streamed at 30 fps)",
            Self::P1280x960p60 => "1280×960 60 Hz · 4:3 (computers, streamed at 30 fps)",
            Self::P1280x800p60 => "1280×800 60 Hz · 16:10 (laptops, monitors)",
            Self::P1024x768p60 => "1024×768 60 Hz · 4:3 (servers, BIOS, older PCs)",
            Self::P800x600p60 => "800×600 60 Hz · 4:3 (BIOS, very old PCs)",
        }
    }
    /// Highest 1080p frame rate allowed by this profile.
    pub fn fps_cap_1080(&self) -> u32 {
        match self {
            Self::P1080p25 => 25,
            Self::P1080p24 => 24,
            _ => 30,
        }
    }
    /// (preferred timing, second timing, CEA VICs, preferred first). The native
    /// mode is marked once, as the first DTD (CEA header), not again on a VIC.
    fn modes(&self) -> (&'static Timing, &'static Timing, &'static [u8]) {
        // VIC 34 = 1080p30, 33 = 1080p25, 32 = 1080p24, 4 = 720p60, 19 = 720p50, 62 = 720p30, 1 = 640x480p60
        match self {
            Self::P1080p30 => (&T1080P30, &T720P60, &[34, 4, 33, 19, 1]),
            Self::P1080p25 => (&T1080P25, &T720P50, &[33, 19, 1]),
            Self::P1080p24 => (&T1080P24, &T720P60, &[32, 4, 19, 1]),
            Self::P720p60 => (&T720P60, &T720P50, &[4, 19, 1]),
            Self::P720p50 => (&T720P50, &T720P60, &[19, 4, 1]),
            // 720p30 first; 720p60 as the second timing for sources that can't do 30 Hz at 720p.
            Self::P720p30 => (&T720P30, &T720P60, &[62, 4, 19, 1]),
            // Computer modes: 720p60 as the second timing, the usual TV modes after.
            Self::P1600x900p60 => (&T1600X900, &T720P60, &[4, 19, 1]),
            Self::P1440x900p60 => (&T1440X900, &T720P60, &[4, 19, 1]),
            Self::P1280x1024p60 => (&T1280X1024, &T720P60, &[4, 19, 1]),
            Self::P1280x960p60 => (&T1280X960, &T720P60, &[4, 19, 1]),
            Self::P1280x800p60 => (&T1280X800, &T720P60, &[4, 19, 1]),
            Self::P1024x768p60 => (&T1024X768, &T720P60, &[4, 19, 1]),
            Self::P800x600p60 => (&T800X600, &T720P60, &[4, 19, 1]),
        }
    }
}

struct Timing {
    pclk_10khz: u16,
    hact: u16,
    hblank: u16,
    hfp: u16,
    hsw: u16,
    vact: u16,
    vblank: u16,
    vfp: u16,
    vsw: u16,
}

const T1080P30: Timing = Timing { pclk_10khz: 7425, hact: 1920, hblank: 280, hfp: 88, hsw: 44, vact: 1080, vblank: 45, vfp: 4, vsw: 5 };
const T1080P25: Timing = Timing { pclk_10khz: 7425, hact: 1920, hblank: 720, hfp: 528, hsw: 44, vact: 1080, vblank: 45, vfp: 4, vsw: 5 };
const T1080P24: Timing = Timing { pclk_10khz: 7425, hact: 1920, hblank: 830, hfp: 638, hsw: 44, vact: 1080, vblank: 45, vfp: 4, vsw: 5 };
const T720P60: Timing = Timing { pclk_10khz: 7425, hact: 1280, hblank: 370, hfp: 110, hsw: 40, vact: 720, vblank: 30, vfp: 5, vsw: 5 };
// CEA-861 VIC 62: 1280x720p30, 74.25 MHz, 3300 x 750 total. The standard front
// porch (1760) doesn't fit the EDID's 10-bit field (max 1023), so the descriptor
// moves the porch to the back: same totals, same 30 Hz. Sources that pick VIC 62
// send the standard timing; the TC358743 only measures active and total sizes.
const T720P30: Timing = Timing { pclk_10khz: 7425, hact: 1280, hblank: 2020, hfp: 110, hsw: 40, vact: 720, vblank: 30, vfp: 5, vsw: 5 };
const T720P50: Timing = Timing { pclk_10khz: 7425, hact: 1280, hblank: 700, hfp: 440, hsw: 40, vact: 720, vblank: 30, vfp: 5, vsw: 5 };

// D133: VESA DMT timings (1280x1024, 1280x960, 1024x768, 800x600) and CVT
// reduced blanking (1600x900, 1440x900, 1280x800), all 60 Hz. Pixel clocks
// stay within the 110 MHz the range limits announce.
const T1600X900: Timing = Timing { pclk_10khz: 10800, hact: 1600, hblank: 200, hfp: 24, hsw: 80, vact: 900, vblank: 100, vfp: 1, vsw: 3 };
const T1440X900: Timing = Timing { pclk_10khz: 8875, hact: 1440, hblank: 160, hfp: 48, hsw: 32, vact: 900, vblank: 26, vfp: 3, vsw: 6 };
const T1280X1024: Timing = Timing { pclk_10khz: 10800, hact: 1280, hblank: 408, hfp: 48, hsw: 112, vact: 1024, vblank: 42, vfp: 1, vsw: 3 };
const T1280X960: Timing = Timing { pclk_10khz: 10800, hact: 1280, hblank: 520, hfp: 96, hsw: 112, vact: 960, vblank: 40, vfp: 1, vsw: 3 };
const T1280X800: Timing = Timing { pclk_10khz: 7100, hact: 1280, hblank: 160, hfp: 48, hsw: 32, vact: 800, vblank: 23, vfp: 3, vsw: 6 };
const T1024X768: Timing = Timing { pclk_10khz: 6500, hact: 1024, hblank: 320, hfp: 24, hsw: 136, vact: 768, vblank: 38, vfp: 3, vsw: 6 };
const T800X600: Timing = Timing { pclk_10khz: 4000, hact: 800, hblank: 256, hfp: 40, hsw: 128, vact: 600, vblank: 28, vfp: 1, vsw: 4 };

/// D130: computer modes at 60 Hz offered in every profile as "standard
/// timings" (800x600 and 1024x768 are "established timings"). Each is within
/// what the board is known to capture, or close to it (`diagnose`).
pub const COMPUTER_MODES: [(u16, u16); 5] = [(1280, 1024), (1280, 960), (1280, 800), (1440, 900), (1600, 900)];
/// TV modes offered in every profile after the profile's own (CEA VICs):
/// 720p25, 720p24, 576p50 (4:3 and 16:9), 480p60 (4:3 and 16:9).
const EXTRA_VICS: [u8; 6] = [61, 60, 17, 18, 2, 3];

/// An EDID "standard timing" for a 60 Hz mode: width, and the aspect ratio in two bits.
fn standard_timing(w: u16, h: u16) -> [u8; 2] {
    let aspect = match (w as u32 * 1000 / h as u32) as u16 {
        1600 => 0b00,        // 16:10
        1333 => 0b01,        // 4:3
        1250 => 0b10,        // 5:4
        1777 | 1778 => 0b11, // 16:9
        _ => panic!("{w}x{h}: not an aspect ratio a standard timing can carry"),
    };
    [(w / 8 - 31) as u8, aspect << 6]
}

fn dtd(t: &Timing) -> [u8; 18] {
    // The descriptor's bit fields: refuse a timing that would be silently cut.
    assert!(t.hfp < 1024 && t.hsw < 1024 && t.vfp < 64 && t.vsw < 64, "timing does not fit an EDID descriptor");
    assert!(t.hblank < 4096 && t.vblank < 4096 && t.hfp + t.hsw < t.hblank && t.vfp + t.vsw < t.vblank);
    let (hmm, vmm) = (527u16, 296u16);
    let mut d = [0u8; 18];
    d[0..2].copy_from_slice(&t.pclk_10khz.to_le_bytes());
    d[2] = t.hact as u8;
    d[3] = t.hblank as u8;
    d[4] = (((t.hact >> 8) as u8) << 4) | (t.hblank >> 8) as u8;
    d[5] = t.vact as u8;
    d[6] = t.vblank as u8;
    d[7] = (((t.vact >> 8) as u8) << 4) | (t.vblank >> 8) as u8;
    d[8] = t.hfp as u8;
    d[9] = t.hsw as u8;
    d[10] = (((t.vfp & 0xf) as u8) << 4) | (t.vsw & 0xf) as u8;
    d[11] = ((((t.hfp >> 8) & 3) as u8) << 6)
        | ((((t.hsw >> 8) & 3) as u8) << 4)
        | ((((t.vfp >> 4) & 3) as u8) << 2)
        | (((t.vsw >> 4) & 3) as u8);
    d[12] = hmm as u8;
    d[13] = vmm as u8;
    d[14] = (((hmm >> 8) as u8) << 4) | (vmm >> 8) as u8;
    d[17] = 0x1E; // digital separate sync, +vsync, +hsync
    d
}

fn text_descriptor(tag: u8, text: &str) -> [u8; 18] {
    let mut d = [0u8; 18];
    d[3] = tag;
    let mut body = [0x20u8; 13];
    let bytes = text.as_bytes();
    let n = bytes.len().min(13);
    body[..n].copy_from_slice(&bytes[..n]);
    if n < 13 {
        body[n] = 0x0A;
    }
    d[5..18].copy_from_slice(&body);
    d
}

fn range_limits() -> [u8; 18] {
    // min V 23 Hz, max V 61 Hz, min H 15 kHz, max H 68 kHz, max pixel clock 110 MHz, no extended timing info
    // (1280x1024 at 60 Hz: 64 kHz, 108 MHz).
    [0, 0, 0, 0xFD, 0, 23, 61, 15, 68, 11, 0x00, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]
}

fn checksum(block: &mut [u8]) {
    let sum: u32 = block[..127].iter().map(|&b| b as u32).sum();
    block[127] = ((256 - (sum % 256)) % 256) as u8;
}

/// Build the 256-byte EDID (base block + CEA-861 extension).
pub fn generate(profile: EdidProfile) -> [u8; 256] {
    generate_with(profile, false)
}

/// D95: `rgb_only` leaves YCbCr out of the CEA header, so a source that
/// follows the EDID sends RGB (some capture chains handle it more reliably).
pub fn generate_with(profile: EdidProfile, rgb_only: bool) -> [u8; 256] {
    generate_full(profile, rgb_only, false)
}

/// D142: `force` offers the chosen mode and nothing else, like a dummy plug
/// made for one resolution: no second timing, no established or standard
/// timings, no other TV modes. A source that follows the EDID then has only
/// that mode to pick (by default it may choose any listed one, D130). A
/// source that needs a mode of its own (some insist on 640x480 or 720p) may
/// then send nothing: the setting says so.
pub fn generate_full(profile: EdidProfile, rgb_only: bool, force: bool) -> [u8; 256] {
    let mut e = [0u8; 256];
    let (pref, second, vics) = profile.modes();
    // The preferred mode's own TV code (VIC), for TV modes only.
    let tv = matches!(
        profile,
        EdidProfile::P1080p30
            | EdidProfile::P1080p25
            | EdidProfile::P1080p24
            | EdidProfile::P720p60
            | EdidProfile::P720p50
            | EdidProfile::P720p30
    );
    let own: &[u8] = if tv { &vics[..1] } else { &[] };
    let vics = if force { own } else { vics };

    // ---- base block
    e[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    // Manufacturer "TapKVM": 5-bit letters, A=1.
    let id = ((b'X' - b'@') as u16) << 10 | ((b'V' - b'@') as u16) << 5 | (b'R' - b'@') as u16;
    e[8..10].copy_from_slice(&id.to_be_bytes());
    e[10..12].copy_from_slice(&0x0790u16.to_le_bytes()); // product code
    e[12..16].copy_from_slice(&1u32.to_le_bytes()); // serial
    e[16] = 1; // week
    e[17] = 36; // year 2026
    e[18] = 1; // EDID 1.3
    e[19] = 3;
    e[20] = 0x80; // digital input
    e[21] = 53; // cm
    e[22] = 30;
    e[23] = 0x78; // gamma 2.2
    e[24] = 0x0E; // RGB 4:4:4 + YCrCb 4:4:4, sRGB default colour space, preferred timing in DTD1
    e[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
    if !force {
        e[35] = 0x20 | 0x01; // established: 640x480@60, 800x600@60
        e[36] = 0x08; // 1024x768@60
    }
    e[37] = 0x00;
    for i in 0..8 {
        e[38 + i * 2] = 0x01;
        e[39 + i * 2] = 0x01;
    }
    if !force {
        for (i, &(w, h)) in COMPUTER_MODES.iter().enumerate() {
            e[38 + i * 2..40 + i * 2].copy_from_slice(&standard_timing(w, h));
        }
    }
    e[54..72].copy_from_slice(&dtd(pref));
    if force {
        e[72..90].copy_from_slice(&text_descriptor(0xFE, "one mode only"));
    } else {
        e[72..90].copy_from_slice(&dtd(second));
    }
    e[90..108].copy_from_slice(&text_descriptor(0xFC, "TapKVM HDMI-IN"));
    e[108..126].copy_from_slice(&range_limits());
    e[126] = 1; // one extension
    checksum(&mut e[0..128]);

    // ---- CEA-861 extension
    let x = &mut e[128..256];
    x[0] = 0x02;
    x[1] = 0x03;
    let mut p = 4;
    // Video data block
    let extra: &[u8] = if force { &[] } else { &EXTRA_VICS };
    let vics: Vec<u8> = vics.iter().copied().chain(extra.iter().copied().filter(|v| !vics.contains(v))).collect();
    if !vics.is_empty() {
        x[p] = 0x40 | vics.len() as u8;
        x[p + 1..p + 1 + vics.len()].copy_from_slice(&vics);
        p += 1 + vics.len();
    }
    // Audio data block: LPCM, 2 channels, 32/44.1/48 kHz, 16/20/24 bit
    x[p..p + 4].copy_from_slice(&[0x20 | 3, 0x09, 0x07, 0x07]);
    p += 4;
    // Speaker allocation: FL/FR
    x[p..p + 4].copy_from_slice(&[0x80 | 3, 0x01, 0x00, 0x00]);
    p += 4;
    // Video capability data block (extended tag 0): QY/QS = source may pick YCbCr/RGB
    // quantization (full/limited) and signal it; IT and CE formats underscanned,
    // so computer-style output (DVR menus) is not cropped.
    x[p..p + 3].copy_from_slice(&[0xE0 | 2, 0x00, 0x80 | 0x40 | 0b10 << 2 | 0b10]);
    p += 3;
    // HDMI vendor-specific data block: OUI 00-0C-03, physical address 1.0.0.0
    x[p..p + 6].copy_from_slice(&[0x60 | 5, 0x03, 0x0C, 0x00, 0x10, 0x00]);
    p += 6;
    x[2] = p as u8; // DTDs (none) would start here
    x[3] = 0x80 | 0x40 | 0x30 | 1; // underscan, basic audio, YCbCr 4:4:4 + 4:2:2; 1 native mode = the preferred DTD
    if rgb_only {
        x[3] &= !0x30;
    }
    checksum(x);
    e
}

/// Hex text accepted by `v4l2-ctl --set-edid=...,format=hex` (16 bytes per line).
pub fn to_hex(e: &[u8]) -> String {
    let mut s = String::with_capacity(e.len() * 3);
    for line in e.chunks(16) {
        for b in line {
            s.push_str(&format!("{b:02x}"));
        }
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forced_offers_the_one_mode_and_nothing_else() {
        for p in EdidProfile::ALL {
            let e = generate_full(p, false, true);
            assert_eq!(e[0..128].iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0, "{p:?} base checksum");
            assert_eq!(e[128..256].iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0, "{p:?} extension checksum");
            assert_eq!(&e[35..38], &[0, 0, 0], "{p:?}: no established timings");
            assert!(e[38..54].iter().all(|&b| b == 0x01), "{p:?}: no standard timings");
            assert_eq!(&e[54..72], &generate(p)[54..72], "{p:?}: the same preferred mode");
            assert_eq!(&e[72..75], &[0, 0, 0], "{p:?}: the second slot is a text descriptor, not a mode");
            // The CEA block lists at most the preferred mode's own TV code.
            let x = &e[128..];
            let dtd_start = x[2] as usize;
            let mut i = 4;
            let mut vics = vec![];
            while i < dtd_start {
                let (tag, len) = (x[i] >> 5, (x[i] & 31) as usize);
                if tag == 2 {
                    vics.extend_from_slice(&x[i + 1..i + 1 + len]);
                }
                i += 1 + len;
            }
            assert!(vics.len() <= 1, "{p:?}: {vics:?}");
            if let Some(v) = vics.first() {
                assert_eq!(*v, p.modes().2[0], "{p:?}");
            }
        }
        // 1600x900 forced: no TV codes at all; not forced: 720p60 and the TV modes too.
        assert!(
            !generate_full(EdidProfile::P1600x900p60, false, true)[128..].windows(2).any(|w| w[0] >> 5 == 2 && w[0] & 31 > 0 && w[1] == 4)
        );
        assert_ne!(generate_full(EdidProfile::P1600x900p60, false, false), generate_full(EdidProfile::P1600x900p60, false, true));
        assert_eq!(generate_with(EdidProfile::P720p60, true), generate_full(EdidProfile::P720p60, true, false));
    }

    #[test]
    fn rgb_only_drops_ycbcr_and_keeps_a_valid_checksum() {
        let a = generate_with(EdidProfile::P720p60, false);
        let b = generate_with(EdidProfile::P720p60, true);
        assert_eq!((a[131] & 0x30, b[131] & 0x30), (0x30, 0));
        assert_eq!(b[128..256].iter().fold(0u8, |s, x| s.wrapping_add(*x)), 0, "extension checksum");
        assert_eq!(a[0..128], b[0..128], "base block unchanged");
    }

    fn sum_ok(b: &[u8]) -> bool {
        b.iter().map(|&x| x as u32).sum::<u32>() % 256 == 0
    }

    #[test]
    fn both_profiles_are_valid() {
        for p in [EdidProfile::P1080p30, EdidProfile::P1080p25] {
            let e = generate(p);
            assert_eq!(&e[0..8], &[0, 255, 255, 255, 255, 255, 255, 0]);
            assert!(sum_ok(&e[0..128]), "base checksum");
            assert!(sum_ok(&e[128..256]), "cea checksum");
            assert_eq!(e[128], 2);
            // preferred DTD active size 1920x1080
            let hact = e[56] as u16 | ((e[58] as u16 >> 4) << 8);
            let vact = e[59] as u16 | ((e[61] as u16 >> 4) << 8);
            assert_eq!((hact, vact), (1920, 1080));
        }
    }

    #[test]
    fn refresh_rates_match_profile() {
        // refresh = pclk / (htotal * vtotal)
        for (t, hz) in [(&T1080P30, 30.0), (&T1080P25, 25.0), (&T1080P24, 24.0), (&T720P60, 60.0), (&T720P50, 50.0)] {
            let r = t.pclk_10khz as f64 * 10_000.0 / ((t.hact + t.hblank) as f64 * (t.vact + t.vblank) as f64);
            assert!((r - hz).abs() < 0.01, "{r} vs {hz}");
        }
    }

    /// Decode a DTD back into (width, height, refresh Hz).
    fn dtd_mode(d: &[u8]) -> (u16, u16, f64) {
        let pclk = u16::from_le_bytes([d[0], d[1]]) as f64 * 10_000.0;
        let hact = d[2] as u16 | ((d[4] as u16 >> 4) << 8);
        let hbl = d[3] as u16 | ((d[4] as u16 & 0xf) << 8);
        let vact = d[5] as u16 | ((d[7] as u16 >> 4) << 8);
        let vbl = d[6] as u16 | ((d[7] as u16 & 0xf) << 8);
        (hact, vact, pclk / ((hact + hbl) as f64 * (vact + vbl) as f64))
    }

    #[test]
    fn every_profile_prefers_its_own_mode() {
        for p in EdidProfile::ALL {
            let e = generate(p);
            assert!(sum_ok(&e[0..128]) && sum_ok(&e[128..256]), "{p:?} checksums");
            assert_eq!(EdidProfile::parse(p.as_str()), Some(p));
            let (w, h, hz) = dtd_mode(&e[54..72]);
            let want: (u16, u16, f64) = match p {
                EdidProfile::P1080p30 => (1920, 1080, 30.0),
                EdidProfile::P1080p25 => (1920, 1080, 25.0),
                EdidProfile::P1080p24 => (1920, 1080, 24.0),
                EdidProfile::P720p60 => (1280, 720, 60.0),
                EdidProfile::P720p50 => (1280, 720, 50.0),
                EdidProfile::P720p30 => (1280, 720, 30.0),
                EdidProfile::P1600x900p60 => (1600, 900, 60.0),
                EdidProfile::P1440x900p60 => (1440, 900, 60.0),
                EdidProfile::P1280x1024p60 => (1280, 1024, 60.0),
                EdidProfile::P1280x960p60 => (1280, 960, 60.0),
                EdidProfile::P1280x800p60 => (1280, 800, 60.0),
                EdidProfile::P1024x768p60 => (1024, 768, 60.0),
                EdidProfile::P800x600p60 => (800, 600, 60.0),
            };
            // A computer mode stays within what the board captures (two CSI-2 lanes, D130).
            assert!(w as u64 * h as u64 * want.2 as u64 <= crate::diagnose::MAX_PIXEL_RATE, "{p:?} too fast for the capture chip");
            assert!(p.label().contains(p.aspect()), "{p:?}: the list says its shape");
            assert_eq!((w, h), (want.0, want.1), "{p:?}");
            // TV modes are exact; VESA computer timings are standard but not exactly
            // 60 Hz (1440x900 reduced blanking 59.90, 800x600 60.32).
            let tolerance = if p.as_str().contains('x') { 0.4 } else { 0.01 };
            assert!((hz - want.2).abs() < tolerance, "{p:?}: {hz}");
            // The native (preferred) VIC in the CEA block matches, and nothing above 74.25 MHz is offered.
            let vdb = &e[128 + 4..];
            assert_eq!(vdb[0] >> 5, 2, "video data block first");
            let vics: Vec<u8> = vdb[1..1 + (vdb[0] & 0x1f) as usize].to_vec();
            assert!(vics.iter().all(|v| v & 0x80 == 0), "native is marked on the DTD only");
            let native = vics[0];
            assert_eq!(e[128 + 3] & 0x0f, 1, "one native DTD");
            assert_ne!(e[24] & 0x04, 0, "sRGB signalled");
            assert_ne!(e[128 + 3] & 0x80, 0, "underscan in the CEA header");
            assert!(e[128 + 4..128 + 64].windows(3).any(|w| w == [0xE2, 0x00, 0xCA]), "video capability block (QY, QS, underscan)");
            assert_eq!(
                native,
                match p {
                    EdidProfile::P1080p30 => 34,
                    EdidProfile::P1080p25 => 33,
                    EdidProfile::P1080p24 => 32,
                    EdidProfile::P720p60 => 4,
                    EdidProfile::P720p50 => 19,
                    EdidProfile::P720p30 => 62,
                    _ => 4, // computer modes: 720p60 is the first TV mode
                }
            );
            for v in &vics {
                assert!(![16, 31, 63, 64].contains(&(v & 0x7f)), "{p:?} must never offer 1080p50/60 (VIC {v})");
            }
        }
        assert_eq!(EdidProfile::parse("1080p60"), None);
    }
    #[test]
    fn every_profile_also_offers_the_computer_and_small_tv_modes() {
        for p in EdidProfile::ALL {
            let e = generate(p);
            assert_eq!((e[35] & 0x21, e[36] & 0x08), (0x21, 0x08), "{p:?}: 640x480, 800x600, 1024x768 at 60 Hz");
            // Standard timings decode back to the list, each at 60 Hz.
            let std: Vec<(u16, u16)> = (0..8)
                .map(|i| (e[38 + i * 2], e[39 + i * 2]))
                .filter(|&b| b != (1, 1))
                .map(|(a, b)| {
                    assert_eq!(b & 0x3f, 0, "60 Hz");
                    let w = (a as u16 + 31) * 8;
                    (w, [w * 10 / 16, w * 3 / 4, w * 4 / 5, w * 9 / 16][(b >> 6) as usize])
                })
                .collect();
            assert_eq!(std, COMPUTER_MODES, "{p:?}");
            for (w, h) in COMPUTER_MODES {
                assert_eq!(crate::diagnose::unsupported_mode(w as u32, h as u32, 60), None, "{w}x{h} is offered, so it must be accepted");
            }
            let vdb = &e[128 + 4..];
            let vics = &vdb[1..1 + (vdb[0] & 0x1f) as usize];
            for v in EXTRA_VICS {
                assert_eq!(vics.iter().filter(|x| **x == v).count(), 1, "{p:?}: VIC {v} once");
            }
            // The range limits cover the fastest offered mode (1280x1024: 64 kHz, 108 MHz).
            assert!(e[108 + 8] >= 64 && e[108 + 9] as u32 * 10 >= 108, "{p:?}");
            assert!(sum_ok(&e[0..128]) && sum_ok(&e[128..256]));
        }
    }

    #[test]
    fn hex_format() {
        let h = to_hex(&generate(EdidProfile::P1080p30));
        assert_eq!(h.lines().count(), 16);
        assert!(h.starts_with("00ffffffffffff00"));
    }
}
