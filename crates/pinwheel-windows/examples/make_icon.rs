//! Renders the logo, `assets/logo/pinwheel.svg`, at every size Windows asks
//! for and writes `assets/pinwheel.ico` (and a 256 px PNG to look at):
//! `cargo run -p pinwheel-windows --example make_icon`

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::ExtendedColorType;
use resvg::{tiny_skia, usvg};

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let svg = std::fs::read(root.join("../../assets/logo/pinwheel.svg")).expect("logo");
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default()).expect("valid SVG");
    let draw = |px: u32| {
        let mut pixmap = tiny_skia::Pixmap::new(px, px).expect("size");
        let s = px as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(s, s),
            &mut pixmap.as_mut(),
        );
        pixmap
    };
    let frames: Vec<IcoFrame> = [16u32, 20, 24, 32, 40, 48, 64, 256]
        .iter()
        .map(|&px| {
            // ICO wants straight (not premultiplied) alpha.
            let rgba: Vec<u8> = draw(px)
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                })
                .collect();
            IcoFrame::as_png(&rgba, px, px, ExtendedColorType::Rgba8).expect("frame")
        })
        .collect();
    let out = root.join("assets/pinwheel.ico");
    IcoEncoder::new(std::fs::File::create(&out).expect("create icon"))
        .encode_images(&frames)
        .expect("write icon");
    draw(256)
        .save_png(out.with_extension("png"))
        .expect("preview");
    println!("wrote {}", out.display());
}
