//! EDID generator for the TC358743 HDMI receiver.
//!
//! The EDID tells the HDMI source which modes we accept. We generate it in code
//! (instead of shipping an opaque hex blob) so it is correct by construction and
//! easy to change. Two profiles (DECISIONS.md D3):
//!
//! * `1080p30` — preferred 1080p30, also 720p60, 1080p25, 720p50, 640x480.
//! * `1080p25` — fallback when the 2-lane CSI link can't sustain 1080p30:
//!   preferred 1080p25, also 720p50, 640x480.
//!
//! Every mode uses a 74.25 MHz pixel clock, well within the TC358743's 2-lane
//! CSI-2 budget. The CEA extension advertises 2-channel LPCM (32/44.1/48 kHz)
//! so sources send audio, and an HDMI VSDB so sources treat us as an HDMI sink.
//!
//! Written to the receiver with `v4l2-ctl --set-edid=file=<f>,format=hex`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdidProfile {
    P1080p30,
    P1080p25,
}

impl EdidProfile {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "1080p30" => Some(Self::P1080p30),
            "1080p25" => Some(Self::P1080p25),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::P1080p30 => "1080p30",
            Self::P1080p25 => "1080p25",
        }
    }
    /// Highest 1080p frame rate allowed by this profile.
    pub fn fps_cap_1080(&self) -> u32 {
        match self {
            Self::P1080p30 => 30,
            Self::P1080p25 => 25,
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
const T720P60: Timing = Timing { pclk_10khz: 7425, hact: 1280, hblank: 370, hfp: 110, hsw: 40, vact: 720, vblank: 30, vfp: 5, vsw: 5 };
const T720P50: Timing = Timing { pclk_10khz: 7425, hact: 1280, hblank: 700, hfp: 440, hsw: 40, vact: 720, vblank: 30, vfp: 5, vsw: 5 };

fn dtd(t: &Timing) -> [u8; 18] {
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
    // min V 23 Hz, max V 61 Hz, min H 15 kHz, max H 46 kHz, max pixel clock 80 MHz, no extended timing info.
    [0, 0, 0, 0xFD, 0, 23, 61, 15, 46, 8, 0x00, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]
}

fn checksum(block: &mut [u8]) {
    let sum: u32 = block[..127].iter().map(|&b| b as u32).sum();
    block[127] = ((256 - (sum % 256)) % 256) as u8;
}

/// Build the 256-byte EDID (base block + CEA-861 extension).
pub fn generate(profile: EdidProfile) -> [u8; 256] {
    let mut e = [0u8; 256];
    let (pref, second, vics): (&Timing, &Timing, &[u8]) = match profile {
        // VIC 34 = 1080p30 (native), 4 = 720p60, 33 = 1080p25, 19 = 720p50, 1 = 640x480p60
        EdidProfile::P1080p30 => (&T1080P30, &T720P60, &[0x80 | 34, 4, 33, 19, 1]),
        EdidProfile::P1080p25 => (&T1080P25, &T720P50, &[0x80 | 33, 19, 1]),
    };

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
    e[24] = 0x0A; // RGB 4:4:4 + YCrCb 4:4:4, preferred timing in DTD1
    e[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
    e[35] = 0x20; // established: 640x480@60
    e[36] = 0x00;
    e[37] = 0x00;
    for i in 0..8 {
        e[38 + i * 2] = 0x01;
        e[39 + i * 2] = 0x01;
    }
    e[54..72].copy_from_slice(&dtd(pref));
    e[72..90].copy_from_slice(&dtd(second));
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
    x[p] = 0x40 | vics.len() as u8;
    x[p + 1..p + 1 + vics.len()].copy_from_slice(vics);
    p += 1 + vics.len();
    // Audio data block: LPCM, 2 channels, 32/44.1/48 kHz, 16/20/24 bit
    x[p..p + 4].copy_from_slice(&[0x20 | 3, 0x09, 0x07, 0x07]);
    p += 4;
    // Speaker allocation: FL/FR
    x[p..p + 4].copy_from_slice(&[0x80 | 3, 0x01, 0x00, 0x00]);
    p += 4;
    // HDMI vendor-specific data block: OUI 00-0C-03, physical address 1.0.0.0
    x[p..p + 6].copy_from_slice(&[0x60 | 5, 0x03, 0x0C, 0x00, 0x10, 0x00]);
    p += 6;
    x[2] = p as u8; // DTDs (none) would start here
    x[3] = 0x40 | 0x30; // basic audio + YCbCr 4:4:4 + 4:2:2, 0 native DTDs listed here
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
        for (t, hz) in [(&T1080P30, 30.0), (&T1080P25, 25.0), (&T720P60, 60.0), (&T720P50, 50.0)] {
            let r = t.pclk_10khz as f64 * 10_000.0 / ((t.hact + t.hblank) as f64 * (t.vact + t.vblank) as f64);
            assert!((r - hz).abs() < 0.01, "{r} vs {hz}");
        }
    }

    #[test]
    fn hex_format() {
        let h = to_hex(&generate(EdidProfile::P1080p30));
        assert_eq!(h.lines().count(), 16);
        assert!(h.starts_with("00ffffffffffff00"));
    }
}
