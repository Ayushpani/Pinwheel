//! Plain text out of Word, PowerPoint and OpenDocument files, read directly
//! from the file with no other program needed.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use zip::ZipArchive;

use crate::image_ops::file_name;

/// How one kind of file marks its text.
struct Marks {
    /// The element whose text is kept.
    text: &'static [u8],
    /// Elements that end a line.
    lines: &'static [&'static [u8]],
    tab: &'static [u8],
    space: &'static [u8],
    breaks: &'static [&'static [u8]],
}

const WORD: Marks = Marks {
    text: b"w:t",
    lines: &[b"w:p"],
    tab: b"w:tab",
    space: b"",
    breaks: &[b"w:br", b"w:cr"],
};
const SLIDES: Marks = Marks {
    text: b"a:t",
    lines: &[b"a:p"],
    tab: b"",
    space: b"",
    breaks: &[b"a:br"],
};
const OPEN: Marks = Marks {
    text: b"",
    lines: &[b"text:p", b"text:h"],
    tab: b"text:tab",
    space: b"text:s",
    breaks: &[b"text:line-break"],
};

fn part(zip: &mut ZipArchive<BufReader<File>>, name: &str) -> Option<String> {
    let mut s = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut s).ok()?;
    Some(s)
}

/// The text of one XML part, following `m`.
fn extract(xml: &str, m: &Marks) -> String {
    let mut reader = Reader::from_str(xml);
    let mut out = String::new();
    let mut depth_in_text = 0usize;
    let mut depth_in_line = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let name = name.as_ref();
                if name == m.text {
                    depth_in_text += 1;
                }
                if m.lines.contains(&name) {
                    depth_in_line += 1;
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name();
                let name = name.as_ref();
                if !m.tab.is_empty() && name == m.tab {
                    out.push('\t');
                } else if !m.space.is_empty() && name == m.space {
                    let n = e
                        .try_get_attribute("text:c")
                        .ok()
                        .flatten()
                        .and_then(|a| String::from_utf8_lossy(&a.value).parse::<usize>().ok())
                        .unwrap_or(1);
                    out.push_str(&" ".repeat(n));
                } else if m.breaks.contains(&name) || m.lines.contains(&name) {
                    // A line break, or an empty paragraph.
                    out.push('\n');
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let name = name.as_ref();
                if name == m.text {
                    depth_in_text = depth_in_text.saturating_sub(1);
                }
                if m.lines.contains(&name) {
                    depth_in_line = depth_in_line.saturating_sub(1);
                    out.push('\n');
                }
            }
            Ok(Event::Text(t)) => {
                // OpenDocument keeps text directly inside paragraphs.
                let keep = if m.text.is_empty() {
                    depth_in_line > 0
                } else {
                    depth_in_text > 0
                };
                if keep {
                    if let Ok(t) = t.unescape() {
                        out.push_str(&t);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// Slide parts in slide order: slide1, slide2, … slide10.
fn slide_names(zip: &ZipArchive<BufReader<File>>) -> Vec<String> {
    let mut slides: Vec<(u32, String)> = zip
        .file_names()
        .filter_map(|n| {
            let num = n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
            Some((num.parse().ok()?, n.to_string()))
        })
        .collect();
    slides.sort();
    slides.into_iter().map(|(_, n)| n).collect()
}

/// Tidies extracted text: no trailing spaces, at most one blank line in a row.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Whether text can be read straight from this kind of file.
pub fn can_read(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "docx" | "docm" | "pptx" | "pptm" | "ppsx" | "odt" | "odp"
    )
}

/// The text of a .docx, .pptx, .odt or .odp file.
pub fn read(path: &Path) -> Result<String, String> {
    let name = file_name(path);
    let damaged = || format!("{name} could not be read. It may be damaged.");
    let file = File::open(path).map_err(|e| crate::open_error(path, &e))?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|_| damaged())?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = match ext.as_str() {
        "docx" | "docm" => extract(
            &part(&mut zip, "word/document.xml").ok_or_else(damaged)?,
            &WORD,
        ),
        "pptx" | "pptm" | "ppsx" => {
            let mut all = String::new();
            for slide in slide_names(&zip) {
                if let Some(xml) = part(&mut zip, &slide) {
                    all.push_str(&extract(&xml, &SLIDES));
                    all.push('\n');
                }
            }
            all
        }
        "odt" | "odp" => extract(&part(&mut zip, "content.xml").ok_or_else(damaged)?, &OPEN),
        _ => return Err(format!("Pinwheel can't read the text of {name} directly.")),
    };
    Ok(tidy(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[test]
    fn word_text() {
        let t = read(&fixture("letter.docx")).unwrap();
        assert!(
            t.starts_with("Pinwheel test letter\nDear reader,\n"),
            "{t:?}"
        );
        assert!(t.contains("with a\ttab and café accents."), "{t:?}");
        assert!(t.ends_with("Kind regards\n"), "{t:?}");
    }

    #[test]
    fn opendocument_text() {
        let t = read(&fixture("letter.odt")).unwrap();
        assert!(t.contains("Dear reader,\n"), "{t:?}");
        assert!(t.contains("with a\ttab and café"), "{t:?}");
    }

    #[test]
    fn slide_text_in_order() {
        let t = read(&fixture("talk.pptx")).unwrap();
        let first = t.find("First slide title").expect("slide 1");
        let second = t.find("Second slide").expect("slide 2");
        assert!(first < second, "{t:?}");
    }

    #[test]
    fn damaged_files_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("broken.docx");
        std::fs::write(&p, b"not a zip").unwrap();
        assert_eq!(
            read(&p).unwrap_err(),
            "broken.docx could not be read. It may be damaged."
        );
    }
}
