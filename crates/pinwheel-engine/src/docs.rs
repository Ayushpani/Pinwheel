//! Turning one document, PDF, slide deck or spreadsheet into what a slice
//! asks for. Called by the batch runner for each file.

use std::fs;
use std::path::Path;

use pinwheel_core::filetype::{canonical_ext, family_of, sniff, Family};
use pinwheel_core::units::SizeRange;

use crate::image_ops::{self, file_name};
use crate::office::{self, Target};
use crate::{pages, pdf, sheets, text};

/// What a file turned into: one new file, or several in a new folder.
pub enum Produced {
    One {
        name: String,
        bytes: Vec<u8>,
        note: Option<String>,
    },
    Many {
        folder: String,
        files: Vec<(String, Vec<u8>)>,
    },
}

impl Produced {
    pub fn size(&self) -> u64 {
        match self {
            Produced::One { bytes, .. } => bytes.len() as u64,
            Produced::Many { files, .. } => files.iter().map(|(_, b)| b.len() as u64).sum(),
        }
    }
}

/// The real kind of a file: its contents first, its name second.
pub fn kind(path: &Path) -> String {
    let named = canonical_ext(path.extension().and_then(|e| e.to_str()).unwrap_or(""));
    let head = fs::File::open(path).ok().and_then(|f| {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(f, 64 * 1024), &mut buf).ok()?;
        Some(buf)
    });
    match head.as_deref().and_then(sniff) {
        // Office files are ZIPs or old containers inside; trust the name for those.
        Some("zip") | None => named,
        Some(real) if family_of(&named) == family_of(real) => named,
        Some(real) => real.to_string(),
    }
}

pub fn family(path: &Path) -> Option<Family> {
    family_of(&kind(path))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "file".into(), |s| s.to_string_lossy().into_owned())
}

/// Characters no system allows in a file name.
fn safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_string()
}

/// `"report - page 01.png"`, numbered to sort right.
fn numbered(stem: &str, count: usize, files: Vec<Vec<u8>>, ext: &str) -> Vec<(String, Vec<u8>)> {
    let width = count.to_string().len().max(2);
    files
        .into_iter()
        .enumerate()
        .map(|(i, b)| (format!("{stem} - page {:0width$}.{ext}", i + 1), b))
        .collect()
}

/// The file as a PDF, for turning into pictures or combining. Writes a
/// temporary copy when it has to convert first.
pub fn as_pdf(path: &Path) -> Result<Vec<u8>, String> {
    match family(path) {
        Some(Family::Pdf) => fs::read(path).map_err(|e| crate::open_error(path, &e)),
        Some(Family::Image) => {
            image_ops::readable_format(path, &[])?;
            pdf::from_images(&[image_ops::load(path)?])
        }
        Some(Family::Document | Family::Presentation | Family::Spreadsheet) => {
            office::convert(path, Target::Pdf).map(|(b, _)| b)
        }
        _ => Err(format!("{} can't be turned into a PDF.", file_name(path))),
    }
}

pub fn to_pdf(path: &Path) -> Result<Produced, String> {
    Ok(Produced::One {
        name: format!("{}.pdf", stem(path)),
        bytes: as_pdf(path)?,
        note: None,
    })
}

/// An editable file: PDF to Word, old or OpenDocument formats to Word,
/// PowerPoint or Excel, CSV to Excel.
pub fn to_editable(path: &Path) -> Result<Produced, String> {
    let k = kind(path);
    let (bytes, ext, note) = match (family_of(&k), k.as_str()) {
        (_, "csv" | "tsv") => {
            let text = fs::read_to_string(path).map_err(|e| crate::open_error(path, &e))?;
            let delimiter = if k == "tsv" { '\t' } else { ',' };
            (
                sheets::to_xlsx(&text, delimiter, &stem(path))?,
                "xlsx",
                None,
            )
        }
        (Some(Family::Pdf), _) => {
            let (b, e) = office::convert(path, Target::Word)?;
            (
                b,
                e,
                Some("Text and pictures are kept; complex layouts may shift.".to_string()),
            )
        }
        _ => {
            let (b, e) = office::convert(path, Target::Modern)?;
            (b, e, None)
        }
    };
    Ok(Produced::One {
        name: format!("{}.{ext}", stem(path)),
        bytes,
        note,
    })
}

pub fn to_text(path: &Path) -> Result<Produced, String> {
    let name = file_name(path);
    let k = kind(path);
    let text = if family_of(&k) == Some(Family::Pdf) {
        let bytes = fs::read(path).map_err(|e| crate::open_error(path, &e))?;
        let t = pdf::text(&pdf::open(&bytes, &name)?);
        if t.trim().is_empty() {
            return Err(format!(
                "{name} has no text to copy: its pages are pictures, such as a scan."
            ));
        }
        t
    } else if text::can_read(&k) {
        text::read(path)?
    } else {
        // Old formats: make a modern copy first, then read that.
        let (bytes, ext) = office::convert(path, Target::Modern)?;
        let dir = tempfile::tempdir()
            .map_err(|e| format!("Pinwheel could not make a working folder: {e}"))?;
        let copy = dir.path().join(format!("copy.{ext}"));
        fs::write(&copy, bytes).map_err(|e| crate::open_error(&copy, &e))?;
        text::read(&copy)?
    };
    // Windows line endings, so Notepad on any version shows it right.
    let text = text.replace('\n', "\r\n");
    Ok(Produced::One {
        name: format!("{}.txt", stem(path)),
        bytes: text.into_bytes(),
        note: None,
    })
}

pub fn to_images(path: &Path) -> Result<Produced, String> {
    let pdf_path;
    let _work;
    let source = if family(path) == Some(Family::Pdf) {
        path
    } else {
        let work = tempfile::tempdir()
            .map_err(|e| format!("Pinwheel could not make a working folder: {e}"))?;
        pdf_path = work.path().join(format!("{}.pdf", stem(path)));
        fs::write(&pdf_path, as_pdf(path)?).map_err(|e| crate::open_error(&pdf_path, &e))?;
        _work = work;
        pdf_path.as_path()
    };
    let shots = pages::render(source)?;
    let s = stem(path);
    let count = shots.len();
    let label = if family(path) == Some(Family::Presentation) {
        "slides"
    } else {
        "pictures"
    };
    Ok(Produced::Many {
        folder: format!("{s} {label}"),
        files: numbered(&s, count, shots, "png"),
    })
}

pub fn to_csv(path: &Path) -> Result<Produced, String> {
    let s = stem(path);
    let mut sheets = sheets::to_csv(path)?;
    if sheets.len() == 1 {
        let (_, csv) = sheets.remove(0);
        return Ok(Produced::One {
            name: format!("{s}.csv"),
            bytes: csv.into_bytes(),
            note: None,
        });
    }
    Ok(Produced::Many {
        folder: format!("{s} sheets"),
        files: sheets
            .into_iter()
            .map(|(n, csv)| (format!("{}.csv", safe(&n)), csv.into_bytes()))
            .collect(),
    })
}

pub fn split(path: &Path) -> Result<Produced, String> {
    let bytes = fs::read(path).map_err(|e| crate::open_error(path, &e))?;
    let doc = pdf::open(&bytes, &file_name(path))?;
    let parts = pdf::split(&doc)?;
    let s = stem(path);
    let count = parts.len();
    Ok(Produced::Many {
        folder: format!("{s} pages"),
        files: numbered(&s, count, parts, "pdf"),
    })
}

/// A smaller copy of a PDF. With a size to aim for, squeezes harder step by
/// step until it fits; otherwise a good balance for email and forms.
pub fn smaller(path: &Path, max: Option<SizeRange>) -> Result<Produced, String> {
    let name = file_name(path);
    let original = fs::read(path).map_err(|e| crate::open_error(path, &e))?;
    let doc = pdf::open(&original, &name)?;
    let limit = max.and_then(|m| m.max);
    let steps: &[pdf::Squeeze] = if limit.is_some() {
        &pdf::SQUEEZE_STEPS
    } else {
        &pdf::SQUEEZE_STEPS[1..2]
    };
    let mut best: Option<Vec<u8>> = None;
    for &step in steps {
        let bytes = pdf::squeeze(&doc, step)?;
        let fits = limit.is_some_and(|l| bytes.len() as u64 <= l);
        if best.as_ref().is_none_or(|b| bytes.len() < b.len()) {
            best = Some(bytes);
        }
        if fits {
            break;
        }
    }
    let bytes = best.unwrap_or_default();
    let mut note = None;
    if bytes.len() >= original.len() {
        note = Some(
            "This PDF has no photos to shrink, so it is already about as small as it gets."
                .to_string(),
        );
    } else if let Some(l) = limit.filter(|&l| bytes.len() as u64 > l) {
        note = Some(format!(
            "Could not get under {}; this is the smallest without losing pages.",
            pinwheel_core::units::format_bytes(l)
        ));
    }
    let bytes = if bytes.len() < original.len() {
        bytes
    } else {
        original
    };
    Ok(Produced::One {
        name: format!("{}-smaller.pdf", stem(path)),
        bytes,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_names_sort_right() {
        let files = numbered("report", 12, vec![vec![]; 12], "png");
        assert_eq!(files[0].0, "report - page 01.png");
        assert_eq!(files[11].0, "report - page 12.png");
        let files = numbered("big", 120, vec![vec![]; 2], "pdf");
        assert_eq!(files[1].0, "big - page 002.pdf");
    }

    #[test]
    fn sheet_names_are_safe() {
        assert_eq!(safe("Q1/Q2: totals?"), "Q1_Q2_ totals_");
    }
}
