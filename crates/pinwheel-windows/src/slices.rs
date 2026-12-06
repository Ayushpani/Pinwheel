//! What the wheel offers for what you are dragging. Each kind of file gets a
//! short ring of the things people most often need, in plain words; a slice
//! that cannot run on this PC says why instead of failing later.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use pinwheel_core::filetype::Family;
use pinwheel_core::resize::{Options, Target};
use pinwheel_core::units::SizeRange;
use pinwheel_engine::batch::Action;
use pinwheel_engine::docs;
use pinwheel_engine::image_ops::Format;
use pinwheel_engine::office::{self, Target as OfficeTarget};

/// Most slices a ring ever has.
pub const MAX: usize = 8;

/// How many files inside a dropped folder are looked at to pick its ring.
const SCAN_LIMIT: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct Slice {
    /// Shown on the slice.
    pub label: &'static str,
    /// Shown in the hub while the slice is hovered: what it does.
    pub hint: &'static str,
    /// Title of the result notification.
    pub done: &'static str,
    pub action: Action,
    /// For "under this size" slices.
    pub max_size: Option<&'static str>,
    /// Why this slice cannot run on this PC, if it cannot.
    pub missing: Option<String>,
}

impl Slice {
    fn new(label: &'static str, hint: &'static str, done: &'static str, action: Action) -> Slice {
        Slice {
            label,
            hint,
            done,
            action,
            max_size: None,
            missing: None,
        }
    }

    /// The engine action, and the size to aim for if any.
    pub fn job(&self) -> (Action, Option<SizeRange>) {
        let size = self
            .max_size
            .map(|s| format!("under {s}").parse().expect("valid built-in size"));
        (self.action.clone(), size)
    }

    /// Whether results should be described by their change in size.
    pub fn about_size(&self) -> bool {
        matches!(
            self.action,
            Action::Convert { .. } | Action::Resize { .. } | Action::Smaller
        )
    }

    fn needs(mut self, missing: Option<String>) -> Slice {
        self.missing = missing;
        self
    }
}

/// The groups that get their own ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Images,
    Words,
    Pdfs,
    Slides,
    Sheets,
    Tables,
    Other,
}

fn group(path: &Path) -> (Group, String) {
    let kind = docs::kind(path);
    let g = match (docs::family(path), kind.as_str()) {
        (Some(Family::Image), _) => Group::Images,
        (Some(Family::Document), "docx" | "doc" | "docm" | "odt" | "rtf") => Group::Words,
        (Some(Family::Pdf), _) => Group::Pdfs,
        (Some(Family::Presentation), _) => Group::Slides,
        (Some(Family::Spreadsheet), _) => Group::Sheets,
        (_, "csv" | "tsv") => Group::Tables,
        _ => Group::Other,
    };
    (g, kind)
}

/// Groups and file kinds found in the dragged paths, looking inside folders.
fn survey(paths: &[PathBuf]) -> (BTreeSet<Group>, BTreeSet<String>) {
    let mut groups = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    let mut seen = 0;
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = stack.pop() {
        if seen >= SCAN_LIMIT {
            break;
        }
        if p.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&p) {
                for e in entries.flatten() {
                    if !e.file_name().to_string_lossy().starts_with('.') {
                        stack.push(e.path());
                    }
                }
            }
            continue;
        }
        seen += 1;
        let (g, k) = group(&p);
        groups.insert(g);
        kinds.insert(k);
    }
    // A stray readme or shortcut never turns a folder of photos into a mix.
    if groups.len() > 1 {
        groups.remove(&Group::Other);
    }
    (groups, kinds)
}

/// Why Office-based slices cannot run here, if they cannot.
fn office_missing(kinds: &BTreeSet<String>, to: OfficeTarget) -> Option<String> {
    let tools = office::tools();
    let blocked = kinds
        .iter()
        .filter(|k| office::App::for_ext(k).is_some() && *k != "pdf" || to == OfficeTarget::Word)
        .find(|k| !tools.can(k, to))?;
    Some(match office::App::for_ext(blocked) {
        _ if to == OfficeTarget::Word => "Needs Word or the free LibreOffice".to_string(),
        Some(office::App::PowerPoint) => "Needs PowerPoint or the free LibreOffice".into(),
        Some(office::App::Excel) => "Needs Excel or the free LibreOffice".into(),
        _ => "Needs Word or the free LibreOffice".into(),
    })
}

fn join() -> Slice {
    Slice::new(
        "Join",
        "Join all into one PDF",
        "Joined into one PDF",
        Action::Combine,
    )
}

fn zip() -> Slice {
    Slice::new(
        "ZIP",
        "Put everything in one ZIP",
        "Made a ZIP",
        Action::Zip,
    )
}

fn image_ring(several: bool) -> Vec<Slice> {
    let convert = |label, hint, done, f| Slice::new(label, hint, done, Action::Convert { to: f });
    let resize = |label, hint, done, t| {
        Slice::new(
            label,
            hint,
            done,
            Action::Resize {
                target: t,
                options: Options::default(),
                to: None,
            },
        )
    };
    vec![
        convert("JPG", "Convert to JPG", "Converted to JPG", Format::Jpg),
        convert("PNG", "Convert to PNG", "Converted to PNG", Format::Png),
        convert("WebP", "Convert to WebP", "Converted to WebP", Format::Webp),
        if several {
            Slice::new(
                "PDF",
                "Put all into one PDF",
                "Made one PDF",
                Action::Combine,
            )
        } else {
            Slice::new("PDF", "Save as a PDF page", "Saved as PDF", Action::ToPdf)
        },
        Slice {
            max_size: Some("500 KB"),
            ..Slice::new(
                "500 KB",
                "JPG under 500 KB",
                "Made smaller",
                Action::Convert { to: Format::Jpg },
            )
        },
        resize(
            "50%",
            "Resize to half",
            "Resized to half",
            Target::Percent(50.0),
        ),
        resize(
            "1920 px",
            "Resize, long edge 1920 px",
            "Resized to 1920 px",
            Target::LongEdge(1920),
        ),
        convert(
            "ICO",
            "Make an icon, up to 256 px",
            "Made an icon",
            Format::Ico,
        ),
    ]
}

/// The ring for what is being dragged. Never empty: anything can be zipped.
pub fn ring_for(paths: &[PathBuf]) -> Vec<Slice> {
    let (groups, kinds) = survey(paths);
    let several = paths.len() > 1 || paths.iter().any(|p| p.is_dir());
    let to_pdf = office_missing(&kinds, OfficeTarget::Pdf);
    let pictures_need = to_pdf.clone();
    let mut ring = match groups.iter().copied().collect::<Vec<_>>().as_slice() {
        [Group::Images] => image_ring(several),
        [Group::Words] => {
            let mut r = vec![
                Slice::new("PDF", "Save as PDF", "Saved as PDF", Action::ToPdf)
                    .needs(to_pdf.clone()),
                Slice::new(
                    "Text",
                    "Copy the words into a text file",
                    "Copied the text",
                    Action::ToText,
                ),
                Slice::new(
                    "Images",
                    "Each page as a picture",
                    "Saved each page as a picture",
                    Action::ToImages,
                )
                .needs(pictures_need),
            ];
            if kinds.iter().any(|k| k != "docx") {
                r.push(
                    Slice::new(
                        "Word",
                        "Update to a .docx file",
                        "Updated to .docx",
                        Action::Editable,
                    )
                    .needs(office_missing(&kinds, OfficeTarget::Modern)),
                );
            }
            r
        }
        [Group::Pdfs] => vec![
            Slice::new(
                "Word",
                "Edit in Word (.docx)",
                "Made a Word file",
                Action::Editable,
            )
            .needs(office_missing(&kinds, OfficeTarget::Word)),
            Slice::new(
                "Images",
                "Each page as a picture",
                "Saved each page as a picture",
                Action::ToImages,
            ),
            Slice::new(
                "Text",
                "Copy the words into a text file",
                "Copied the text",
                Action::ToText,
            ),
            Slice::new(
                "Smaller",
                "Make smaller for email and forms",
                "Made smaller",
                Action::Smaller,
            ),
            Slice::new(
                "Split",
                "One PDF per page",
                "Split into pages",
                Action::Split,
            ),
        ],
        [Group::Slides] => {
            let mut r = vec![
                Slice::new("PDF", "Save as PDF", "Saved as PDF", Action::ToPdf)
                    .needs(to_pdf.clone()),
                Slice::new(
                    "Images",
                    "Each slide as a picture",
                    "Saved each slide as a picture",
                    Action::ToImages,
                )
                .needs(pictures_need),
                Slice::new(
                    "Text",
                    "Copy the words into a text file",
                    "Copied the text",
                    Action::ToText,
                )
                .needs(
                    if kinds
                        .iter()
                        .all(|k| matches!(k.as_str(), "pptx" | "pptm" | "ppsx" | "odp"))
                    {
                        None
                    } else {
                        office_missing(&kinds, OfficeTarget::Modern)
                    },
                ),
            ];
            if kinds.iter().any(|k| k != "pptx") {
                r.push(
                    Slice::new(
                        "PowerPoint",
                        "Update to a .pptx file",
                        "Updated to .pptx",
                        Action::Editable,
                    )
                    .needs(office_missing(&kinds, OfficeTarget::Modern)),
                );
            }
            r
        }
        [Group::Sheets] => {
            let mut r = vec![
                Slice::new("PDF", "Save as PDF", "Saved as PDF", Action::ToPdf)
                    .needs(to_pdf.clone()),
                Slice::new(
                    "CSV",
                    "Each sheet as a CSV file",
                    "Saved as CSV",
                    Action::ToCsv,
                ),
            ];
            if kinds.iter().any(|k| k != "xlsx") {
                r.push(
                    Slice::new(
                        "Excel",
                        "Update to a .xlsx file",
                        "Updated to .xlsx",
                        Action::Editable,
                    )
                    .needs(office_missing(&kinds, OfficeTarget::Modern)),
                );
            }
            return finish(r, several, false);
        }
        [Group::Tables] => vec![Slice::new(
            "Excel",
            "Open as an Excel file",
            "Made an Excel file",
            Action::Editable,
        )],
        [Group::Other] | [] => {
            return vec![Slice::new("ZIP", "Put in a ZIP", "Made a ZIP", Action::Zip)]
        }
        mixed => {
            let joinable = mixed.iter().any(|g| {
                matches!(
                    g,
                    Group::Images | Group::Words | Group::Pdfs | Group::Slides | Group::Sheets
                )
            });
            let mut r = Vec::new();
            if joinable {
                r.push(join().needs(to_pdf));
            }
            r.push(zip());
            return r;
        }
    };
    let joins = !matches!(groups.first(), Some(Group::Images | Group::Tables));
    ring = finish(ring, several, joins);
    ring
}

/// Adds the slices that only make sense for several files.
fn finish(mut ring: Vec<Slice>, several: bool, joins: bool) -> Vec<Slice> {
    if several && joins && ring.len() < MAX {
        let missing = ring
            .iter()
            .find(|s| s.action == Action::ToPdf)
            .and_then(|s| s.missing.clone());
        ring.push(join().needs(missing));
    }
    if several && ring.len() < MAX && ring.iter().all(|s| s.action != Action::Zip) && ring.len() < 6
    {
        ring.push(zip());
    }
    ring.truncate(MAX);
    ring
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn labels(ring: &[Slice]) -> Vec<&str> {
        ring.iter().map(|s| s.label).collect()
    }

    fn touch(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }

    const JPG: &[u8] = b"\xFF\xD8\xFF\xE0\x00\x10JFIF";
    const PDF: &[u8] = b"%PDF-1.7\n";

    #[test]
    fn rings_fit_the_wheel() {
        for ring in [image_ring(false), image_ring(true)] {
            assert_eq!(ring.len(), MAX);
            for s in &ring {
                assert!(
                    s.label.chars().count() <= 7,
                    "{} is too long for an 8-slice ring",
                    s.label
                );
            }
        }
        assert_eq!(image_ring(false)[4].job().1.unwrap().max, Some(500_000));
    }

    #[test]
    fn each_kind_gets_its_ring() {
        let dir = tempfile::tempdir().unwrap();
        let photo = touch(dir.path(), "a.jpg", JPG);
        let scan = touch(dir.path(), "scan.pdf", PDF);
        let letter = touch(dir.path(), "letter.docx", b"PK\x03\x04");
        let old = touch(dir.path(), "old.doc", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1");
        let csv = touch(dir.path(), "people.csv", b"a,b\n");
        let exe = touch(dir.path(), "setup.exe", b"MZ");

        assert_eq!(labels(&ring_for(std::slice::from_ref(&photo)))[3], "PDF");
        assert_eq!(
            ring_for(std::slice::from_ref(&photo))[3].action,
            Action::ToPdf
        );
        assert_eq!(
            labels(&ring_for(std::slice::from_ref(&scan))),
            ["Word", "Images", "Text", "Smaller", "Split"]
        );
        assert_eq!(
            labels(&ring_for(&[scan.clone(), scan.clone()])),
            ["Word", "Images", "Text", "Smaller", "Split", "Join"]
        );
        assert_eq!(
            labels(&ring_for(std::slice::from_ref(&letter))),
            ["PDF", "Text", "Images"]
        );
        assert_eq!(
            labels(&ring_for(&[letter.clone(), old])),
            ["PDF", "Text", "Images", "Word", "Join", "ZIP"]
        );
        assert_eq!(labels(&ring_for(&[csv])), ["Excel"]);
        assert_eq!(labels(&ring_for(std::slice::from_ref(&exe))), ["ZIP"]);
        assert_eq!(
            labels(&ring_for(&[photo.clone(), scan.clone()])),
            ["Join", "ZIP"]
        );
        // Several photos: the PDF slice puts them all into one.
        assert_eq!(ring_for(&[photo.clone(), photo])[3].action, Action::Combine);
    }

    #[test]
    fn folders_are_looked_inside() {
        let dir = tempfile::tempdir().unwrap();
        let trip = dir.path().join("Trip");
        touch(&trip, "a.jpg", JPG);
        touch(&trip, "day2/b.jpg", JPG);
        touch(&trip, "readme.txt", b"hi");
        assert_eq!(
            labels(&ring_for(std::slice::from_ref(&trip))),
            labels(&image_ring(true))
        );
        touch(&trip, "ticket.pdf", PDF);
        assert_eq!(labels(&ring_for(&[trip])), ["Join", "ZIP"]);
    }

    #[test]
    fn says_what_is_missing() {
        let mut kinds = BTreeSet::new();
        kinds.insert("pptx".to_string());
        let msg = office_missing(&kinds, OfficeTarget::Pdf);
        let t = office::tools();
        if t.powerpoint || t.libreoffice.is_some() {
            assert_eq!(msg, None);
        } else {
            assert_eq!(
                msg.as_deref(),
                Some("Needs PowerPoint or the free LibreOffice")
            );
        }
    }
}
