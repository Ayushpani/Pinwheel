//! Draws the wheel into a premultiplied RGBA bitmap. Kept free of Windows
//! calls so it can be tested and previewed anywhere.

use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use tiny_skia::{
    Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

use crate::geometry::{slice_angle, Hit, HUB, OUTER, SIZE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    /// The system accent colour, used for the hovered slice.
    pub accent: [u8; 3],
    /// Reduced transparency is on: draw the wheel solid.
    pub solid: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            dark: false,
            accent: [0, 103, 192],
            solid: false,
        }
    }
}

pub struct Fonts {
    pub regular: FontVec,
    pub bold: FontVec,
}

impl Fonts {
    pub fn from_bytes(regular: Vec<u8>, bold: Vec<u8>) -> Option<Fonts> {
        Some(Fonts {
            regular: FontVec::try_from_vec(regular).ok()?,
            bold: FontVec::try_from_vec(bold).ok()?,
        })
    }
}

/// Everything the wheel shows at one moment.
pub struct View<'a> {
    pub labels: &'a [&'a str],
    /// Slices that cannot run on this PC, drawn faded.
    pub unavailable: &'a [bool],
    pub hovered: Hit,
    pub hub_title: &'a str,
    pub hub_detail: &'a str,
    /// Grey out the slices: the dragged files have nothing the ring can do.
    pub disabled: bool,
}

struct Palette {
    surface: [u8; 4],
    hub: [u8; 4],
    line: [u8; 4],
    ink: [u8; 4],
    muted: [u8; 4],
    shadow: [u8; 3],
}

fn palette(theme: &Theme) -> Palette {
    let glass = if theme.solid { 255 } else { 236 };
    if theme.dark {
        Palette {
            surface: [36, 38, 48, glass],
            hub: [26, 28, 36, 255],
            line: [255, 255, 255, 26],
            ink: [242, 243, 247, 255],
            muted: [166, 170, 186, 255],
            shadow: [0, 0, 0],
        }
    } else {
        Palette {
            surface: [250, 250, 252, glass],
            hub: [238, 240, 245, 255],
            line: [20, 24, 40, 24],
            ink: [24, 26, 38, 255],
            muted: [92, 97, 116, 255],
            shadow: [16, 20, 40],
        }
    }
}

fn paint(rgba: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    p.anti_alias = true;
    p
}

/// Black or white, whichever reads better on `bg`.
fn on(bg: [u8; 3]) -> [u8; 4] {
    let l = 0.2126 * bg[0] as f32 + 0.7152 * bg[1] as f32 + 0.0722 * bg[2] as f32;
    if l > 150.0 {
        [0, 0, 0, 255]
    } else {
        [255, 255, 255, 255]
    }
}

fn sector(c: f32, r_in: f32, r_out: f32, a0: f32, a1: f32) -> Option<tiny_skia::Path> {
    // About one point every 2 degrees keeps the curve smooth at any size.
    let steps = ((a1 - a0).abs().to_degrees() / 2.0).ceil().max(8.0) as usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        let (x, y) = (c + r_out * a.cos(), c + r_out * a.sin());
        if i == 0 {
            pb.move_to(x, y)
        } else {
            pb.line_to(x, y)
        }
    }
    for i in (0..=steps).rev() {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        pb.line_to(c + r_in * a.cos(), c + r_in * a.sin());
    }
    pb.close();
    pb.finish()
}

fn circle(c: f32, r: f32) -> Option<tiny_skia::Path> {
    PathBuilder::from_circle(c, c, r)
}

/// Width of `text` at `size` pixels.
fn measure(font: &FontVec, size: f32, text: &str) -> f32 {
    let f = font.as_scaled(PxScale::from(size));
    let mut w = 0.0;
    let mut prev = None;
    for ch in text.chars() {
        let id = f.glyph_id(ch);
        if let Some(p) = prev {
            w += f.kern(p, id);
        }
        w += f.h_advance(id);
        prev = Some(id);
    }
    w
}

/// Shortens `text` with an ellipsis in the middle until it fits, keeping the
/// extension visible: "a-very-long-na…me.jpg".
fn fit(font: &FontVec, size: f32, text: &str, max: f32) -> String {
    if measure(font, size, text) <= max {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let keep_end = text
        .rfind('.')
        .map_or(4, |i| text[i..].chars().count() + 2)
        .min(chars.len());
    for start in (1..chars.len().saturating_sub(keep_end)).rev() {
        let candidate: String = chars[..start]
            .iter()
            .chain(['…'].iter())
            .chain(chars[chars.len() - keep_end..].iter())
            .collect();
        if measure(font, size, &candidate) <= max {
            return candidate;
        }
    }
    "…".to_string()
}

/// Breaks `text` into at most `lines` lines no wider than `max`, ending
/// with "…" only if it still does not fit.
fn wrap(font: &FontVec, size: f32, text: &str, max: f32, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        let candidate = if line.is_empty() {
            words[i].to_string()
        } else {
            format!("{line} {}", words[i])
        };
        if measure(font, size, &candidate) <= max || line.is_empty() {
            line = candidate;
            i += 1;
        } else {
            out.push(std::mem::take(&mut line));
            if out.len() == lines {
                break;
            }
        }
    }
    if !line.is_empty() && out.len() < lines {
        out.push(line);
        i = words.len();
    }
    if i < words.len() || out.last().is_some_and(|l| measure(font, size, l) > max) {
        if let Some(last) = out.last_mut() {
            while !last.is_empty() && measure(font, size, &format!("{last}…")) > max {
                last.pop();
            }
            *last = format!("{}…", last.trim_end());
        }
    }
    out
}

/// Draws `text` centred on `cx`, with its baseline at `baseline`.
fn text(
    pixmap: &mut Pixmap,
    font: &FontVec,
    size: f32,
    s: &str,
    cx: f32,
    baseline: f32,
    rgba: [u8; 4],
) {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut x = (cx - measure(font, size, s) / 2.0).round();
    let mut prev = None;
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    for ch in s.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            x += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(size), point(x, baseline));
        x += scaled.h_advance(id);
        prev = Some(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let b = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let px = b.min.x as i32 + gx as i32;
            let py = b.min.y as i32 + gy as i32;
            if px < 0 || py < 0 || px >= w || py >= h {
                return;
            }
            let a = coverage.clamp(0.0, 1.0) * rgba[3] as f32 / 255.0;
            let i = ((py * w + px) * 4) as usize;
            for k in 0..3 {
                let src = rgba[k] as f32 * a;
                data[i + k] = (src + data[i + k] as f32 * (1.0 - a)).round() as u8;
            }
            data[i + 3] = (a * 255.0 + data[i + 3] as f32 * (1.0 - a)).round() as u8;
        });
    }
}

/// Renders the wheel at `scale` (1.0 at 96 DPI). The bitmap is square,
/// `SIZE × scale` pixels, premultiplied RGBA.
pub fn render(view: &View, theme: &Theme, fonts: &Fonts, scale: f32) -> Pixmap {
    let px = (SIZE * scale).round() as u32;
    let mut pixmap = Pixmap::new(px, px).expect("non-zero size");
    let c = px as f32 / 2.0;
    let (outer, hub) = (OUTER * scale, HUB * scale);
    let pal = palette(theme);
    let id = Transform::identity();

    // A soft shadow: rings fading outward, a little below the wheel.
    for i in (1..=12).rev() {
        let alpha = (if theme.dark { 7 } else { 4 }) as f32 * (13 - i) as f32 / 12.0;
        if let Some(p) = PathBuilder::from_circle(c, c + 3.0 * scale, outer + i as f32 * scale) {
            let s = pal.shadow;
            pixmap.fill_path(
                &p,
                &paint([s[0], s[1], s[2], alpha as u8]),
                FillRule::Winding,
                id,
                None,
            );
        }
    }

    if let Some(p) = circle(c, outer) {
        pixmap.fill_path(&p, &paint(pal.surface), FillRule::Winding, id, None);
        let stroke = Stroke {
            width: scale,
            ..Stroke::default()
        };
        pixmap.stroke_path(&p, &paint(pal.line), &stroke, id, None);
    }

    let n = view.labels.len();
    let off = |i: usize| view.unavailable.get(i).copied().unwrap_or(false);
    let half = std::f32::consts::PI / n.max(1) as f32;
    let lit = match view.hovered {
        // Faded slices never light up.
        Hit::Slice(i) if !view.disabled && !off(i) => Some(i),
        _ => None,
    };
    if let Some(i) = lit {
        let [r, g, b] = theme.accent;
        let (r_in, r_out) = (hub + 4.0 * scale, outer - 4.0 * scale);
        if n == 1 {
            // The whole ring: a band with no seam.
            let mut pb = PathBuilder::new();
            pb.push_circle(c, c, r_out);
            pb.push_circle(c, c, r_in);
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &paint([r, g, b, 255]), FillRule::EvenOdd, id, None);
            }
        } else {
            let a = slice_angle(i, n);
            let gap = 0.012;
            if let Some(p) = sector(c, r_in, r_out, a - half + gap, a + half - gap) {
                pixmap.fill_path(&p, &paint([r, g, b, 255]), FillRule::Winding, id, None);
            }
        }
    }

    let stroke = Stroke {
        width: scale,
        ..Stroke::default()
    };
    // One slice needs no dividers.
    for i in (0..n).filter(|_| n > 1) {
        let a = slice_angle(i, n) - half;
        let mut pb = PathBuilder::new();
        pb.move_to(
            c + (hub + 10.0 * scale) * a.cos(),
            c + (hub + 10.0 * scale) * a.sin(),
        );
        pb.line_to(
            c + (outer - 10.0 * scale) * a.cos(),
            c + (outer - 10.0 * scale) * a.sin(),
        );
        if let Some(p) = pb.finish() {
            pixmap.stroke_path(&p, &paint(pal.line), &stroke, id, None);
        }
    }

    // Fewer slices leave room for bigger, easier labels.
    let label_size = if n <= 5 { 15.0 } else { 14.0 } * scale;
    for (i, label) in view.labels.iter().enumerate() {
        let a = slice_angle(i, n);
        let r = (hub + outer) / 2.0 + 2.0 * scale;
        let (x, y) = (c + r * a.cos(), c + r * a.sin());
        let hot = view.hovered == Hit::Slice(i) && !view.disabled && !off(i);
        let color = if hot {
            on(theme.accent)
        } else if view.disabled || off(i) {
            pal.muted
        } else {
            pal.ink
        };
        text(
            &mut pixmap,
            &fonts.bold,
            label_size,
            label,
            x,
            y + label_size * 0.36,
            color,
        );
    }

    if let Some(p) = circle(c, hub) {
        pixmap.fill_path(&p, &paint(pal.hub), FillRule::Winding, id, None);
        pixmap.stroke_path(&p, &paint(pal.line), &stroke, id, None);
    }
    let max = (hub * 2.0) - 18.0 * scale;
    let size = 11.0 * scale;
    let lines = wrap(&fonts.regular, size, view.hub_detail, max, 2);
    // Centre the block of title and hint lines in the hub.
    let lift = (lines.len().max(1) - 1) as f32 * 7.0 * scale;
    let title = fit(&fonts.bold, 12.5 * scale, view.hub_title, max);
    text(
        &mut pixmap,
        &fonts.bold,
        12.5 * scale,
        &title,
        c,
        c - 3.0 * scale - lift,
        pal.ink,
    );
    for (k, line) in lines.iter().enumerate() {
        let baseline = c + 13.0 * scale - lift + k as f32 * 14.0 * scale;
        text(
            &mut pixmap,
            &fonts.regular,
            size,
            line,
            c,
            baseline,
            pal.muted,
        );
    }

    pixmap
}

/// How long the wheel takes to appear.
pub const APPEAR_MS: u32 = 120;

/// One frame of the wheel appearing, `t` from 0 (start) to 1 (fully there).
/// With motion it grows from 90% at the pointer while fading in; without
/// (reduced motion), it only fades.
pub fn appear(full: &Pixmap, t: f32, motion: bool) -> Pixmap {
    let t = t.clamp(0.0, 1.0);
    // Ease out: quick at first, settling gently.
    let e = 1.0 - (1.0 - t).powi(3);
    let mut frame = Pixmap::new(full.width(), full.height()).expect("same size");
    let scale = if motion { 0.9 + 0.1 * e } else { 1.0 };
    let c = full.width() as f32 / 2.0;
    let transform = Transform::from_translate(c, c)
        .pre_scale(scale, scale)
        .pre_translate(-c, -c);
    let paint = PixmapPaint {
        opacity: e,
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    frame.draw_pixmap(0, 0, full.as_ref(), &paint, transform, None);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn test_fonts() -> Option<Fonts> {
        let read = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());
        Fonts::from_bytes(
            read(&[
                "C:/Windows/Fonts/segoeui.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ])?,
            read(&[
                "C:/Windows/Fonts/seguisb.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ])?,
        )
    }

    fn pixel(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    #[test]
    fn draws_hover_in_the_accent_colour() {
        let Some(fonts) = test_fonts() else { return };
        let labels = [
            "JPG", "PNG", "WebP", "ICO", "500 KB", "50%", "1920 px", "TIFF",
        ];
        let theme = Theme {
            accent: [200, 30, 30],
            ..Theme::default()
        };
        let view = View {
            labels: &labels,
            unavailable: &[],
            hovered: Hit::Slice(2),
            hub_title: "beach.png",
            hub_detail: "5.6 MB",
            disabled: false,
        };
        let p = render(&view, &theme, &fonts, 1.0);
        assert_eq!((p.width(), p.height()), (312, 312));
        let c = 156;
        // Inside slice 2 (right), away from its label.
        assert_eq!(pixel(&p, c + 120, c - 12), [200, 30, 30, 255]);
        // Slice 6 (left) is plain glass.
        let left = pixel(&p, c - 120, c - 12);
        assert!(
            (236..255).contains(&left[3]),
            "glass should be see-through: {left:?}"
        );
        // The corners are see-through.
        assert_eq!(pixel(&p, 0, 0)[3], 0);
    }

    #[test]
    fn scales_with_dpi() {
        let Some(fonts) = test_fonts() else { return };
        let view = View {
            labels: &[],
            unavailable: &[],
            hovered: Hit::Outside,
            hub_title: "",
            hub_detail: "",
            disabled: false,
        };
        assert_eq!(render(&view, &Theme::default(), &fonts, 1.5).width(), 468);
    }

    #[test]
    fn appears_by_growing_and_fading() {
        let Some(fonts) = test_fonts() else { return };
        let view = View {
            labels: &["PDF", "Text"],
            unavailable: &[],
            hovered: Hit::Outside,
            hub_title: "a",
            hub_detail: "b",
            disabled: false,
        };
        let full = render(&view, &Theme::default(), &fonts, 1.0);
        let alpha = |p: &Pixmap| p.pixels().iter().map(|c| c.alpha() as u64).sum::<u64>();
        let (start, mid, end) = (
            appear(&full, 0.0, true),
            appear(&full, 0.3, true),
            appear(&full, 1.0, true),
        );
        assert_eq!(alpha(&start), 0, "invisible at the start");
        assert!(alpha(&mid) > 0 && alpha(&mid) < alpha(&full));
        assert_eq!(end.data(), full.data(), "exactly the wheel at the end");
        // At the edge of the ring, the growing wheel has not arrived yet.
        let edge = (156 + 138) as u32;
        assert!(
            appear(&full, 0.05, true).pixel(edge, 156).unwrap().alpha()
                < full.pixel(edge, 156).unwrap().alpha()
        );
        // Reduced motion: no growing, only fading.
        let fade = appear(&full, 0.5, false);
        assert!(fade.pixel(edge, 156).unwrap().alpha() > 0);
    }

    #[test]
    fn hints_wrap_instead_of_cutting() {
        let Some(fonts) = test_fonts() else { return };
        let lines = wrap(
            &fonts.regular,
            11.0,
            "Make smaller for email and forms",
            100.0,
            2,
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines.join(" "), "Make smaller for email and forms");
        let long = wrap(
            &fonts.regular,
            11.0,
            "This is a very long sentence that cannot possibly fit in two short lines",
            100.0,
            2,
        );
        assert_eq!(long.len(), 2);
        assert!(long[1].ends_with('…'));
    }

    #[test]
    fn long_names_keep_their_extension() {
        let Some(fonts) = test_fonts() else { return };
        let s = fit(
            &fonts.bold,
            12.5,
            "IMG_20260412_183355_holiday_beach.jpg",
            90.0,
        );
        assert!(s.contains('…') && s.ends_with(".jpg"), "{s}");
        assert!(measure(&fonts.bold, 12.5, &s) <= 90.0);
        assert_eq!(fit(&fonts.bold, 12.5, "a.jpg", 90.0), "a.jpg");
    }
}
