//! What the hub says about a drop, and running a drop on a slice.

use std::fs;
use std::path::PathBuf;

use pinwheel_core::filetype::{family_of, Family};
use pinwheel_core::units::{describe_change, format_bytes};
use pinwheel_engine::image_ops::file_name;
use pinwheel_engine::{batch, docs};

use crate::prefs::Prefs;
use crate::slices::Slice;

/// The two hub lines for dragged files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    pub detail: String,
}

pub fn summarise(paths: &[PathBuf]) -> Summary {
    let folders = paths.iter().filter(|p| p.is_dir()).count();
    match paths {
        [] => Summary {
            title: "Nothing to drop".into(),
            detail: String::new(),
        },
        [one] if folders == 1 => Summary {
            title: file_name(one),
            detail: "Folder".into(),
        },
        [one] => {
            let bytes = fs::metadata(one).map(|m| m.len()).unwrap_or(0);
            let mut detail = format_bytes(bytes);
            if family_of(&docs::kind(one)) == Some(Family::Image) {
                if let Ok(size) = imagesize::size(one) {
                    detail.push_str(&format!(" · {} × {}", size.width, size.height));
                }
            }
            Summary {
                title: file_name(one),
                detail,
            }
        }
        many => {
            let files = many.len() - folders;
            let count = |n: usize, word: &str| {
                if n == 1 {
                    format!("1 {word}")
                } else {
                    format!("{n} {word}s")
                }
            };
            let title = match (files, folders) {
                (f, 0) => count(f, "file"),
                (0, d) => count(d, "folder"),
                (f, d) => format!("{}, {}", count(f, "file"), count(d, "folder")),
            };
            Summary {
                title,
                detail: "Drop on a slice".into(),
            }
        }
    }
}

/// The result notification, and the file to show when it is clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub title: String,
    pub message: String,
    pub reveal: Option<PathBuf>,
    pub ok: bool,
}

/// Runs `slice` on the dropped paths. Blocking: call it off the UI thread.
pub fn run(paths: &[PathBuf], slice: &Slice, prefs: &Prefs) -> Outcome {
    let (action, max_size) = slice.job();
    let several = paths.len() > 1 || paths.iter().any(|p| p.is_dir());
    let settings = prefs.settings(several, max_size);
    let report = match batch::run(paths, &action, &settings) {
        Ok(r) => r,
        Err(message) => {
            return Outcome {
                title: "Nothing to do".into(),
                message,
                reveal: None,
                ok: false,
            };
        }
    };

    let done = report.done.len();
    let failed = report.failed.len();
    let mut lines = Vec::new();
    let size = slice.about_size();
    match report.done.as_slice() {
        [] => {}
        [one] if size => lines.push(format!(
            "{} → {} · {}",
            file_name(&one.input),
            file_name(&one.output),
            describe_change(one.before, one.after)
        )),
        [one] => lines.push(format!(
            "{} → {} · {}",
            file_name(&one.input),
            file_name(&one.output),
            format_bytes(one.after)
        )),
        _ if size => lines.push(format!(
            "{done} files · {}",
            describe_change(report.total_before(), report.total_after())
        )),
        _ => lines.push(format!("{done} files done")),
    }
    if let Some(note) = report.done.iter().find_map(|d| d.note.as_ref()) {
        lines.push(note.clone());
    }
    if let Some(zip) = &report.zip {
        lines.push(format!("ZIP: {}", file_name(zip)));
    }
    match report.skipped.len() {
        0 => {}
        1 => lines.push("1 file left alone: this does not work on it".into()),
        n => lines.push(format!("{n} files left alone: this does not work on them")),
    }
    if let Some(f) = report.failed.first() {
        lines.push(f.message.clone());
        if failed > 1 {
            lines.push(format!("and {} more could not be done", failed - 1));
        }
    }

    let title = match (done, failed) {
        (_, 0) => slice.done.to_string(),
        (0, _) => "Nothing was done".to_string(),
        (d, f) => format!("{d} of {} done", d + f),
    };
    let reveal = report
        .zip
        .clone()
        .or_else(|| report.done.first().map(|d| d.output.clone()));
    Outcome {
        title,
        message: lines.join("\n"),
        reveal,
        ok: failed == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slices::ring_for;
    use pinwheel_engine::image_ops::{encode, Format};
    use std::path::Path;

    fn png(path: &Path, w: u32, h: u32) {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([x as u8, y as u8, 99])
        }));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, encode(&img, Format::Png, 90).unwrap()).unwrap();
    }

    #[test]
    fn hub_lines() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("beach.png");
        png(&a, 40, 30);
        let s = summarise(std::slice::from_ref(&a));
        assert_eq!(s.title, "beach.png");
        assert!(s.detail.ends_with("· 40 × 30"), "{}", s.detail);

        let notes = dir.path().join("notes.txt");
        fs::write(&notes, "x").unwrap();
        assert_eq!(summarise(std::slice::from_ref(&notes)).detail, "1 B");

        let s = summarise(&[a.clone(), notes.clone(), dir.path().to_path_buf()]);
        assert_eq!(s.title, "2 files, 1 folder");
        assert_eq!(s.detail, "Drop on a slice");
    }

    #[test]
    fn runs_a_drop() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("Holiday/beach.png");
        let b = dir.path().join("Holiday/sunset.png");
        png(&a, 64, 48);
        png(&b, 64, 48);
        let webp = &ring_for(std::slice::from_ref(&a))[2];

        let one = run(std::slice::from_ref(&a), webp, &Prefs::default());
        assert!(one.ok);
        assert_eq!(one.title, "Converted to WebP");
        assert!(
            one.message.starts_with("beach.png → beach.webp · "),
            "{}",
            one.message
        );
        assert_eq!(one.reveal, Some(dir.path().join("Holiday/beach.webp")));

        let prefs = Prefs {
            zip_several: true,
            ..Prefs::default()
        };
        let jpg = ring_for(std::slice::from_ref(&a))[0].clone();
        let folder = run(&[dir.path().join("Holiday")], &jpg, &prefs);
        assert!(
            folder.message.contains("ZIP: Holiday-jpg.zip"),
            "{}",
            folder.message
        );
        assert_eq!(folder.reveal, Some(dir.path().join("Holiday-jpg.zip")));
    }

    #[test]
    fn failures_are_plain() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("phone.heic");
        fs::write(&fake, b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic").unwrap();
        let jpg = ring_for(std::slice::from_ref(&fake))[0].clone();
        let out = run(&[fake], &jpg, &Prefs::default());
        assert!(!out.ok);
        assert_eq!(out.title, "Nothing was done");
        assert_eq!(
            out.message,
            "phone.heic is a HEIC image, which Pinwheel can't open yet."
        );
    }

    #[test]
    fn documents_say_what_happened_without_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let letter = dir.path().join("letter.docx");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../pinwheel-engine/tests/fixtures/letter.docx"),
            &letter,
        )
        .unwrap();
        let ring = ring_for(std::slice::from_ref(&letter));
        let text = ring.iter().find(|s| s.label == "Text").unwrap();
        let out = run(&[letter], text, &Prefs::default());
        assert!(out.ok, "{}", out.message);
        assert_eq!(out.title, "Copied the text");
        assert!(
            out.message.starts_with("letter.docx → letter.txt · "),
            "{}",
            out.message
        );
        assert_eq!(out.reveal, Some(dir.path().join("letter.txt")));
    }
}
