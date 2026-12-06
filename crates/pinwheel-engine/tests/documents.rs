//! End-to-end tests of the document, PDF and spreadsheet actions on real
//! files in real folders. Steps that need an Office program or a PDF
//! renderer are skipped where the computer has none.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbImage};
use pinwheel_engine::batch::{run, Action, Settings};
use pinwheel_engine::image_ops::{encode, Format};
use pinwheel_engine::{office, pdf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn have_office() -> bool {
    office::tools().word || office::tools().libreoffice.is_some()
}

fn have_renderer() -> bool {
    cfg!(windows)
        || std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_ok()
}

fn photo(path: &Path, w: u32, h: u32) {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x * y) % 239) as u8])
    }));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, encode(&img, Format::Jpg, 92).unwrap()).unwrap();
}

/// A PDF made from `n` photos.
fn photo_pdf(path: &Path, n: usize) {
    let imgs: Vec<_> = (0..n)
        .map(|i| {
            DynamicImage::ImageRgb8(RgbImage::from_fn(1600, 1200, move |x, y| {
                image::Rgb([
                    ((x + i as u32) % 251) as u8,
                    (y % 241) as u8,
                    ((x ^ y) % 239) as u8,
                ])
            }))
        })
        .collect();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, pdf::from_images(&imgs).unwrap()).unwrap();
}

fn page_count(path: &Path) -> usize {
    pdf::page_count(&pdf::open(&fs::read(path).unwrap(), "t.pdf").unwrap())
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn photos_and_pdfs_combine_into_one_pdf_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let scans = tmp.path().join("Application");
    photo(&scans.join("1 photo.jpg"), 300, 400);
    photo_pdf(&scans.join("2 certificate.pdf"), 2);
    photo(&scans.join("10 signature.jpg"), 400, 150);
    fs::write(scans.join("readme.txt"), "x").unwrap();

    let report = run(
        std::slice::from_ref(&scans),
        &Action::Combine,
        &Settings::default(),
    )
    .unwrap();

    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let out = &report.done[0].output;
    assert_eq!(
        out,
        &tmp.path().join("Application.pdf"),
        "named after the folder, saved beside it"
    );
    assert_eq!(page_count(out), 4);
    assert_eq!(report.done[0].note.as_deref(), Some("3 files in one PDF"));
    assert_eq!(report.skipped, vec![scans.join("readme.txt")]);
}

#[test]
fn several_files_combine_named_after_the_first() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("front.jpg");
    let b = tmp.path().join("back.jpg");
    photo(&a, 200, 300);
    photo(&b, 200, 300);
    let report = run(&[a, b], &Action::Combine, &Settings::default()).unwrap();
    assert_eq!(
        report.done[0].output,
        tmp.path().join("front and 1 more.pdf")
    );
    assert_eq!(page_count(&report.done[0].output), 2);
}

#[test]
fn office_files_join_the_combined_pdf() {
    if !have_office() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("letter.docx");
    let b = tmp.path().join("talk.pptx");
    fs::copy(fixture("letter.docx"), &a).unwrap();
    fs::copy(fixture("talk.pptx"), &b).unwrap();
    let report = run(&[a, b], &Action::Combine, &Settings::default()).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(page_count(&report.done[0].output), 3);
}

#[test]
fn each_file_to_pdf() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("receipt.jpg");
    photo(&a, 300, 500);
    let mut inputs = vec![a];
    if have_office() {
        let d = tmp.path().join("letter.docx");
        fs::copy(fixture("letter.docx"), &d).unwrap();
        inputs.push(d);
    }
    let report = run(&inputs, &Action::ToPdf, &Settings::default()).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.done[0].output, tmp.path().join("receipt.pdf"));
    for d in &report.done {
        assert_eq!(page_count(&d.output), 1);
    }
}

#[test]
fn split_makes_a_folder_of_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("scan.pdf");
    photo_pdf(&p, 3);
    let report = run(
        std::slice::from_ref(&p),
        &Action::Split,
        &Settings::default(),
    )
    .unwrap();
    let folder = &report.done[0].output;
    assert_eq!(folder, &tmp.path().join("scan pages"));
    assert_eq!(
        names(folder),
        [
            "scan - page 01.pdf",
            "scan - page 02.pdf",
            "scan - page 03.pdf"
        ]
    );
    assert_eq!(
        report.done[0].note.as_deref(),
        Some("3 files in a new folder")
    );
    // A second split never mixes into the first folder.
    let again = run(&[p], &Action::Split, &Settings::default()).unwrap();
    assert_eq!(again.done[0].output, tmp.path().join("scan pages (2)"));
}

#[test]
fn pages_and_slides_become_pictures() {
    if !have_renderer() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("scan.pdf");
    photo_pdf(&p, 2);
    let report = run(&[p], &Action::ToImages, &Settings::default()).unwrap();
    assert_eq!(
        names(&report.done[0].output),
        ["scan - page 01.png", "scan - page 02.png"]
    );

    if have_office() {
        let s = tmp.path().join("talk.pptx");
        fs::copy(fixture("talk.pptx"), &s).unwrap();
        let report = run(&[s], &Action::ToImages, &Settings::default()).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.done[0].output, tmp.path().join("talk slides"));
        assert_eq!(names(&report.done[0].output).len(), 2);
    }
}

#[test]
fn text_from_word_slides_and_pdf() {
    let tmp = tempfile::tempdir().unwrap();
    let w = tmp.path().join("letter.docx");
    let s = tmp.path().join("talk.pptx");
    fs::copy(fixture("letter.docx"), &w).unwrap();
    fs::copy(fixture("talk.pptx"), &s).unwrap();
    let report = run(&[w, s], &Action::ToText, &Settings::default()).unwrap();
    let letter = fs::read_to_string(tmp.path().join("letter.txt")).unwrap();
    assert!(
        letter.starts_with("Pinwheel test letter\r\nDear reader,\r\n"),
        "{letter:?}"
    );
    assert!(fs::read_to_string(tmp.path().join("talk.txt"))
        .unwrap()
        .contains("Second slide"));
    assert!(report.failed.is_empty());
}

#[test]
fn scanned_pdfs_say_they_have_no_text() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("scan.pdf");
    photo_pdf(&p, 1);
    let report = run(&[p], &Action::ToText, &Settings::default()).unwrap();
    assert_eq!(
        report.failed[0].message,
        "scan.pdf has no text to copy: its pages are pictures, such as a scan."
    );
}

#[test]
fn sheets_to_csv_and_csv_to_excel() {
    let tmp = tempfile::tempdir().unwrap();
    let x = tmp.path().join("budget.xlsx");
    fs::copy(fixture("budget.xlsx"), &x).unwrap();
    let report = run(&[x], &Action::ToCsv, &Settings::default()).unwrap();
    let folder = &report.done[0].output;
    assert_eq!(names(folder), ["Budget.csv", "Notes.csv"]);

    let c = tmp.path().join("people.csv");
    fs::write(&c, "Name,Phone\nAna,0712345678\n").unwrap();
    let report = run(&[c], &Action::Editable, &Settings::default()).unwrap();
    assert_eq!(report.done[0].output, tmp.path().join("people.xlsx"));
    let back = pinwheel_engine::sheets::to_csv(&report.done[0].output).unwrap();
    assert_eq!(
        back[0].1, "\u{feff}Name,Phone\r\nAna,0712345678\r\n",
        "the leading zero survives"
    );
}

#[test]
fn smaller_pdfs() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("photos.pdf");
    photo_pdf(&p, 2);
    let before = fs::metadata(&p).unwrap().len();
    let report = run(
        std::slice::from_ref(&p),
        &Action::Smaller,
        &Settings::default(),
    )
    .unwrap();
    let d = &report.done[0];
    assert_eq!(d.output, tmp.path().join("photos-smaller.pdf"));
    assert!(d.after < before, "{before} → {}", d.after);
    assert_eq!(page_count(&d.output), 2);

    let target = Settings {
        max_size: Some("under 250 KB".parse().unwrap()),
        ..Settings::default()
    };
    let report = run(std::slice::from_ref(&p), &Action::Smaller, &target).unwrap();
    assert!(report.done[0].after <= 250_000, "{}", report.done[0].after);
    assert_eq!(report.done[0].note, None);

    let impossible = Settings {
        max_size: Some("under 5 KB".parse().unwrap()),
        ..Settings::default()
    };
    let report = run(&[p], &Action::Smaller, &impossible).unwrap();
    assert_eq!(
        report.done[0].note.as_deref(),
        Some("Could not get under 5 KB; this is the smallest without losing pages.")
    );

    let words = tmp.path().join("words.pdf");
    fs::write(&words, text_only_pdf()).unwrap();
    let report = run(&[words], &Action::Smaller, &Settings::default()).unwrap();
    assert_eq!(
        report.done[0].note.as_deref(),
        Some("This PDF has no photos to shrink, so it is already about as small as it gets.")
    );
}

/// A small PDF with text and no pictures.
fn text_only_pdf() -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.jpg");
    photo(&a, 1, 1);
    // A 1-pixel picture is as good as none: nothing to shrink.
    pdf::from_images(&[image::open(&a).unwrap()]).unwrap()
}

#[test]
fn zip_keeps_files_as_they_are() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Holiday");
    photo(&root.join("beach.jpg"), 50, 50);
    fs::create_dir_all(root.join("day2")).unwrap();
    fs::write(root.join("day2/notes.txt"), "sun").unwrap();
    let report = run(&[root], &Action::Zip, &Settings::default()).unwrap();
    let zip_path = &report.done[0].output;
    assert_eq!(zip_path, &tmp.path().join("Holiday.zip"));
    let mut z = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
    let mut entries: Vec<String> = (0..z.len())
        .map(|i| z.by_index(i).unwrap().name().to_string())
        .collect();
    entries.sort();
    assert_eq!(entries, ["Holiday/beach.jpg", "Holiday/day2/notes.txt"]);
    let mut s = String::new();
    z.by_name("Holiday/day2/notes.txt")
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    assert_eq!(s, "sun");
}

#[test]
fn nothing_to_do_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("notes.txt");
    fs::write(&t, "x").unwrap();
    assert_eq!(
        run(&[t], &Action::Split, &Settings::default()).unwrap_err(),
        "There are no PDFs to work on here."
    );
}
