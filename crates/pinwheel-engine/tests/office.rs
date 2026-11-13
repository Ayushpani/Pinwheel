//! Real conversions through the Office program on this computer. Skipped
//! where neither Microsoft Office nor LibreOffice is installed.

use std::path::{Path, PathBuf};

use pinwheel_engine::office::{self, Target};
use pinwheel_engine::pdf;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn have_office() -> bool {
    let t = office::tools();
    let any = t.word || t.libreoffice.is_some();
    if !any {
        eprintln!("skipped: no Office program installed");
    }
    any
}

fn pages(bytes: &[u8]) -> usize {
    pdf::page_count(&pdf::open(bytes, "out.pdf").unwrap())
}

#[test]
fn word_to_pdf_keeps_the_words() {
    if !have_office() {
        return;
    }
    let (bytes, ext) = office::convert(&fixture("letter.docx"), Target::Pdf).unwrap();
    assert_eq!(ext, "pdf");
    let doc = pdf::open(&bytes, "letter.pdf").unwrap();
    assert!(
        pdf::text(&doc).contains("Dear reader"),
        "{}",
        pdf::text(&doc)
    );
}

#[test]
fn slides_to_pdf_one_page_each() {
    if !have_office() || (office::tools().libreoffice.is_none() && !office::tools().powerpoint) {
        return;
    }
    let (bytes, _) = office::convert(&fixture("talk.pptx"), Target::Pdf).unwrap();
    assert_eq!(pages(&bytes), 2);
}

#[test]
fn spreadsheet_to_pdf() {
    if !have_office() || (office::tools().libreoffice.is_none() && !office::tools().excel) {
        return;
    }
    let (bytes, _) = office::convert(&fixture("budget.xlsx"), Target::Pdf).unwrap();
    assert!(pages(&bytes) >= 1);
}

#[test]
fn opendocument_to_modern_formats() {
    if !have_office() {
        return;
    }
    let (docx, ext) = office::convert(&fixture("letter.odt"), Target::Modern).unwrap();
    assert_eq!(ext, "docx");
    assert_eq!(&docx[..2], b"PK");
    let dir = tempfile::tempdir().unwrap();
    let back = dir.path().join("letter.docx");
    std::fs::write(&back, docx).unwrap();
    assert!(pinwheel_engine::text::read(&back)
        .unwrap()
        .contains("Dear reader"));

    if office::tools().libreoffice.is_some() || office::tools().excel {
        let (xlsx, ext) = office::convert(&fixture("budget.ods"), Target::Modern).unwrap();
        assert_eq!(ext, "xlsx");
        let x = dir.path().join("budget.xlsx");
        std::fs::write(&x, xlsx).unwrap();
        assert_eq!(pinwheel_engine::sheets::to_csv(&x).unwrap()[0].0, "Budget");
    }
}

#[test]
fn pdf_to_word() {
    if !have_office() {
        return;
    }
    let (pdf_bytes, _) = office::convert(&fixture("letter.docx"), Target::Pdf).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("letter.pdf");
    std::fs::write(&p, pdf_bytes).unwrap();
    let (docx, ext) = office::convert(&p, Target::Word).unwrap();
    assert_eq!(ext, "docx");
    let w = dir.path().join("back.docx");
    std::fs::write(&w, docx).unwrap();
    assert!(pinwheel_engine::text::read(&w)
        .unwrap()
        .contains("Dear reader"));
}
