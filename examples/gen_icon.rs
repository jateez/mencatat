//! Renders `assets/icon.svg` to PNGs and a multi-size `assets/mencatat.ico`.
//!
//!     cargo run --example gen_icon

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let svg = std::fs::read(root.join("assets/icon.svg"))?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default())?;

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 20, 24, 32, 40, 48, 64, 128, 256] {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).ok_or("bad size")?;
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png()?;
        if matches!(size, 256 | 64) {
            std::fs::write(root.join(format!("assets/icon-{size}.png")), &png)?;
        }
        let image = ico::IconImage::read_png(std::io::Cursor::new(&png))?;
        dir.add_entry(ico::IconDirEntry::encode(&image)?);
    }
    dir.write(std::fs::File::create(root.join("assets/mencatat.ico"))?)?;
    println!("wrote assets/mencatat.ico and PNG previews");
    Ok(())
}
