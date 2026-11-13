//! Renders wheels to PNG files, to look at them without Windows:
//! `cargo run -p pinwheel-windows --example preview -- <out-dir>`

use pinwheel_windows::geometry::Hit;
use pinwheel_windows::render::{render, Fonts, Theme, View};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let read = |p: &str| std::fs::read(p).expect("font");
    let fonts = Fonts::from_bytes(
        read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    )
    .expect("fonts");
    let images = [
        "JPG", "PNG", "WebP", "PDF", "500 KB", "50%", "1920 px", "ICO",
    ];
    let pdf = ["Word", "Images", "Text", "Smaller", "Split"];
    let word = ["PDF", "Text", "Images", "Word", "Join", "ZIP"];
    let slides = ["PDF", "Images", "Text", "PowerPoint"];
    let mixed = ["Join", "ZIP"];
    let csv = ["Excel"];
    // name, labels, unavailable, dark, hovered, hub title, hub hint
    type Case<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [bool],
        bool,
        Hit,
        &'a str,
        &'a str,
    );
    let cases: [Case; 6] = [
        (
            "images",
            &images,
            &[],
            false,
            Hit::Slice(3),
            "12 files",
            "Put all into one PDF",
        ),
        (
            "pdf",
            &pdf,
            &[],
            true,
            Hit::Slice(3),
            "Bank statement.pdf",
            "Make smaller for email and forms",
        ),
        (
            "word",
            &word,
            &[],
            false,
            Hit::Slice(0),
            "3 files",
            "Save as PDF",
        ),
        (
            "slides",
            &slides,
            &[false, false, false, true],
            false,
            Hit::Slice(3),
            "Talk.ppt",
            "Needs PowerPoint or the free LibreOffice",
        ),
        (
            "mixed",
            &mixed,
            &[],
            true,
            Hit::Slice(0),
            "Application",
            "Join all into one PDF",
        ),
        (
            "csv",
            &csv,
            &[],
            false,
            Hit::Slice(0),
            "people.csv",
            "Open as an Excel file",
        ),
    ];
    for (name, labels, unavailable, dark, hovered, title, detail) in cases {
        let theme = Theme {
            dark,
            ..Theme::default()
        };
        let view = View {
            labels,
            unavailable,
            hovered,
            hub_title: title,
            hub_detail: detail,
            disabled: false,
        };
        render(&view, &theme, &fonts, 2.0)
            .save_png(format!("{out}/wheel-{name}.png"))
            .expect("write png");
    }
}
