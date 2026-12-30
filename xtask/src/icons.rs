//! `cargo xtask icons`: render every TapKVM icon from
//! `portal/public/logo.svg` (the single source), so no image editor,
//! ImageMagick or iconutil is needed. Output (committed):
//!
//! * admin page: `portal/public/favicon-32.png`, `apple-touch-icon.png` (180),
//!   `icon-192.png` (also the desktop app's window icon), `icon-512.png`;
//! * desktop app packages: `packaging/icons/tapkvm.icns` (macOS: 16–1024 px)
//!   and `packaging/icons/tapkvm.ico` (Windows: 16–256 px), both holding PNGs;
//! * the server's own icon (D133): `packaging/icons/tapkvm-server.ico`, from
//!   `packaging/icons/tapkvm-server.svg`, built into `tapkvm-server.exe`;
//! * the Android app's launcher icon: `android/app/src/main/res/mipmap-*/ic_launcher.png`
//!   (48–192 px, one per screen density).

use std::path::Path;

const WEB: &[(&str, u32)] = &[("favicon-32.png", 32), ("apple-touch-icon.png", 180), ("icon-192.png", 192), ("icon-512.png", 512)];
/// macOS icon types that hold PNG data, and their sizes.
const ICNS: &[(&[u8; 4], u32)] =
    &[(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)];
const ICO: &[u32] = &[16, 24, 32, 48, 64, 128, 256];
/// The Android app's launcher icon, one per screen density (48 dp).
const ANDROID: &[(&str, u32)] =
    &[("mipmap-mdpi", 48), ("mipmap-hdpi", 72), ("mipmap-xhdpi", 96), ("mipmap-xxhdpi", 144), ("mipmap-xxxhdpi", 192)];
const ANDROID_RES: &str = "android/app/src/main/res";

/// The icon of the iPhone and iPad app. iOS cuts the corners itself.
const IOS_ICON: &str = "ios/app/TapKVM/Assets.xcassets/AppIcon.appiconset/icon.png";
const IOS_PX: u32 = 1024;

/// The logo on its own blue to the edges, without transparency: the App Store refuses an icon with it.
fn full(tree: &resvg::usvg::Tree, px: u32) -> Result<Vec<u8>, String> {
    let mut map = resvg::tiny_skia::Pixmap::new(px, px).ok_or("pixmap")?;
    map.fill(resvg::tiny_skia::Color::from_rgba8(0x0b, 0x8b, 0xc4, 255));
    let s = px as f32 / tree.size().width();
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut map.as_mut());
    let rgb: Vec<u8> = map.data().as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, px, px);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| e.to_string())?;
    Ok(out)
}

fn render(tree: &resvg::usvg::Tree, px: u32) -> Result<Vec<u8>, String> {
    let mut map = resvg::tiny_skia::Pixmap::new(px, px).ok_or("pixmap")?;
    let s = px as f32 / tree.size().width();
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut map.as_mut());
    map.encode_png().map_err(|e| e.to_string())
}

/// An `.icns` file: "icns", total length, then (type, length, PNG) per size.
pub fn icns(images: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let body: usize = images.iter().map(|(_, p)| 8 + p.len()).sum();
    let mut out = Vec::with_capacity(8 + body);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&((8 + body) as u32).to_be_bytes());
    for (ty, png) in images {
        out.extend_from_slice(*ty);
        out.extend_from_slice(&((8 + png.len()) as u32).to_be_bytes());
        out.extend_from_slice(png);
    }
    out
}

/// An `.ico` file with PNG images (Windows Vista and later): header,
/// directory, then the PNGs. A size of 256 is written as 0.
pub fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (px, png) in images {
        let b = if *px >= 256 { 0 } else { *px as u8 };
        out.extend_from_slice(&[b, b, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}

pub fn cli(_args: &[String]) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let web = root.join("portal/public");
    let pkg = root.join("packaging/icons");
    let svg = std::fs::read(web.join("logo.svg")).map_err(|e| format!("logo.svg: {e}"))?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default(), &resvg::usvg::Resolvers::default())
        .map_err(|e| format!("logo.svg: {e}"))?;
    for (name, px) in WEB {
        let png = render(&tree, *px)?;
        std::fs::write(web.join(name), &png).map_err(|e| format!("{name}: {e}"))?;
        println!("wrote portal/public/{name} ({px}×{px}, {} bytes)", png.len());
    }
    std::fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    let mac: Vec<_> = ICNS.iter().map(|(t, px)| render(&tree, *px).map(|p| (*t, p))).collect::<Result<_, _>>()?;
    let f = icns(&mac);
    std::fs::write(pkg.join("tapkvm.icns"), &f).map_err(|e| e.to_string())?;
    println!("wrote packaging/icons/tapkvm.icns ({} sizes, {} bytes)", mac.len(), f.len());
    let win: Vec<_> = ICO.iter().map(|px| render(&tree, *px).map(|p| (*px, p))).collect::<Result<_, _>>()?;
    let f = ico(&win);
    std::fs::write(pkg.join("tapkvm.ico"), &f).map_err(|e| e.to_string())?;
    println!("wrote packaging/icons/tapkvm.ico ({} sizes, {} bytes)", win.len(), f.len());
    for (dir, px) in ANDROID {
        let d = root.join(ANDROID_RES).join(dir);
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        let png = render(&tree, *px)?;
        std::fs::write(d.join("ic_launcher.png"), &png).map_err(|e| format!("{dir}: {e}"))?;
        println!("wrote {ANDROID_RES}/{dir}/ic_launcher.png ({px}×{px}, {} bytes)", png.len());
    }
    let png = full(&tree, IOS_PX)?;
    std::fs::write(root.join(IOS_ICON), &png).map_err(|e| format!("{IOS_ICON}: {e}"))?;
    println!("wrote {IOS_ICON} ({IOS_PX}×{IOS_PX}, {} bytes)", png.len());
    let f = server_ico(&root)?;
    std::fs::write(pkg.join("tapkvm-server.ico"), &f).map_err(|e| e.to_string())?;
    println!("wrote packaging/icons/tapkvm-server.ico ({} bytes)", f.len());
    Ok(())
}

/// The server's icon (D133), from its own SVG.
fn server_ico(root: &Path) -> Result<Vec<u8>, String> {
    let svg = std::fs::read(root.join("packaging/icons/tapkvm-server.svg")).map_err(|e| format!("tapkvm-server.svg: {e}"))?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default(), &resvg::usvg::Resolvers::default())
        .map_err(|e| format!("tapkvm-server.svg: {e}"))?;
    let win: Vec<_> = ICO.iter().map(|px| render(&tree, *px).map(|p| (*px, p))).collect::<Result<_, _>>()?;
    Ok(ico(&win))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ios_icon_has_no_transparency() {
        let svg = include_bytes!("../../portal/public/logo.svg");
        let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default(), &resvg::usvg::Resolvers::default()).unwrap();
        let icon = full(&tree, 64).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(icon)).read_info().unwrap();
        let mut px = vec![0; r.output_buffer_size().unwrap()];
        let i = r.next_frame(&mut px).unwrap();
        assert_eq!((i.color_type, i.width, i.height), (png::ColorType::Rgb, 64, 64));
        assert_eq!(px[..3], [0x0b, 0x8b, 0xc4], "blue to the corner");
    }

    #[test]
    fn icns_layout() {
        let f = icns(&[(b"ic07", vec![1, 2, 3]), (b"ic08", vec![4])]);
        assert_eq!(&f[..4], b"icns");
        assert_eq!(u32::from_be_bytes(f[4..8].try_into().unwrap()) as usize, f.len());
        assert_eq!(&f[8..12], b"ic07");
        assert_eq!(u32::from_be_bytes(f[12..16].try_into().unwrap()), 11, "entry length includes its 8-byte header");
        assert_eq!(&f[16..19], &[1, 2, 3]);
        assert_eq!(&f[19..23], b"ic08");
    }

    #[test]
    fn ico_layout() {
        let f = ico(&[(16, vec![9; 5]), (256, vec![7; 3])]);
        assert_eq!(&f[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(f[6], 16);
        assert_eq!(f[22], 0, "256 px is written as 0");
        let off1 = u32::from_le_bytes(f[18..22].try_into().unwrap()) as usize;
        let off2 = u32::from_le_bytes(f[34..38].try_into().unwrap()) as usize;
        assert_eq!(off1, 6 + 32);
        assert_eq!(&f[off1..off1 + 5], &[9; 5]);
        assert_eq!(&f[off2..off2 + 3], &[7; 3]);
    }

    /// The committed icons are what the logo renders to now (run `cargo xtask icons` after changing it).
    #[test]
    fn committed_icons_match_the_logo() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let svg = std::fs::read(root.join("portal/public/logo.svg")).unwrap();
        let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default(), &resvg::usvg::Resolvers::default()).unwrap();
        for (name, px) in WEB {
            let on_disk = std::fs::read(root.join("portal/public").join(name)).unwrap();
            assert!(on_disk == render(&tree, *px).unwrap(), "portal/public/{name} is out of date: run cargo xtask icons");
        }
        let mac: Vec<_> = ICNS.iter().map(|(t, px)| (*t, render(&tree, *px).unwrap())).collect();
        assert!(std::fs::read(root.join("packaging/icons/tapkvm.icns")).unwrap() == icns(&mac), "tapkvm.icns is out of date");
        let win: Vec<_> = ICO.iter().map(|px| (*px, render(&tree, *px).unwrap())).collect();
        assert!(std::fs::read(root.join("packaging/icons/tapkvm.ico")).unwrap() == ico(&win), "tapkvm.ico is out of date");
        assert!(
            std::fs::read(root.join("packaging/icons/tapkvm-server.ico")).unwrap() == server_ico(&root).unwrap(),
            "tapkvm-server.ico is out of date"
        );
        for (dir, px) in ANDROID {
            let on_disk = std::fs::read(root.join(ANDROID_RES).join(dir).join("ic_launcher.png")).unwrap_or_default();
            assert!(on_disk == render(&tree, *px).unwrap(), "{ANDROID_RES}/{dir}/ic_launcher.png is out of date: run cargo xtask icons");
        }
    }
}
