//! `cargo xtask icons`: render the admin page's PNG icons from
//! `crates/tapkvm-server/web/logo.svg` (the single source), so no image editor or
//! ImageMagick is needed. Output (committed, embedded in the server):
//! `favicon-32.png`, `apple-touch-icon.png` (180), `icon-192.png`, `icon-512.png`.

use std::path::Path;

const SIZES: &[(&str, u32)] = &[("favicon-32.png", 32), ("apple-touch-icon.png", 180), ("icon-192.png", 192), ("icon-512.png", 512)];

pub fn cli(_args: &[String]) -> Result<(), String> {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/tapkvm-server/web");
    let svg = std::fs::read(web.join("logo.svg")).map_err(|e| format!("logo.svg: {e}"))?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default(), &resvg::usvg::Resolvers::default())
        .map_err(|e| format!("logo.svg: {e}"))?;
    for (name, px) in SIZES {
        let mut map = resvg::tiny_skia::Pixmap::new(*px, *px).ok_or("pixmap")?;
        let s = *px as f32 / tree.size().width();
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut map.as_mut());
        let png = map.encode_png().map_err(|e| e.to_string())?;
        std::fs::write(web.join(name), &png).map_err(|e| format!("{name}: {e}"))?;
        println!("wrote web/{name} ({px}×{px}, {} bytes)", png.len());
    }
    Ok(())
}
