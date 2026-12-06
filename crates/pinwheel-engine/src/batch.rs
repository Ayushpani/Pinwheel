//! Bulk conversion and bulk resize: many files or whole folders in one go,
//! with an optional ZIP of the results.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use pinwheel_core::filetype::Family;
use pinwheel_core::naming::{self, default_template, Context};
use pinwheel_core::resize::{self, Dimensions, Target};
use pinwheel_core::target::{fit_image, ImageFit, ImageLimits};
use pinwheel_core::units::{format_bytes, SizeRange};

use crate::docs::{self, Produced};
use crate::image_ops::{self, file_name, Format};
use crate::output::{self, Location, TEMP_PREFIX};

/// Files handled in memory at once. Bounds memory on big batches.
const CHUNK: usize = 32;

/// Bytes read to tell what a file is.
const HEAD_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Images to another image format.
    Convert { to: Format },
    /// Resize images, keeping each file's format unless `to` is given.
    Resize {
        target: Target,
        options: resize::Options,
        to: Option<Format>,
    },
    /// Each image, document, slide deck or spreadsheet to its own PDF.
    ToPdf,
    /// Everything, in order, into one PDF.
    Combine,
    /// An editable file: PDF to Word, old formats to Word, PowerPoint or
    /// Excel, CSV to Excel.
    Editable,
    /// The words in a document, slide deck or PDF, as a .txt file.
    ToText,
    /// Each page or slide as a picture, in a new folder.
    ToImages,
    /// Each sheet of a spreadsheet as CSV.
    ToCsv,
    /// One PDF per page, in a new folder.
    Split,
    /// A smaller PDF, re-saving the photos inside it.
    Smaller,
    /// The dropped files and folders, as they are, in one ZIP.
    Zip,
}

impl Action {
    /// The word used in names and the ZIP: "photo-resized.jpg", "photos-webp.zip".
    fn label(&self) -> &'static str {
        match self {
            Action::Convert { to } => to.ext(),
            Action::Resize { .. } => "resized",
            Action::ToPdf | Action::Combine => "pdf",
            Action::Editable => "editable",
            Action::ToText => "text",
            Action::ToImages => "pictures",
            Action::ToCsv => "csv",
            Action::Split => "pages",
            Action::Smaller => "smaller",
            Action::Zip => "zip",
        }
    }

    /// Whether this action works on a file of `family`.
    pub fn accepts(&self, family: Option<Family>, kind: &str) -> bool {
        use Family::*;
        let modern = matches!(kind, "docx" | "pptx" | "xlsx");
        // Of the document family, only word-processor files: a stray
        // readme.txt or web page is never swept into a PDF.
        let family = match family {
            Some(Document) if !matches!(kind, "docx" | "doc" | "docm" | "odt" | "rtf") => None,
            f => f,
        };
        match self {
            Action::Convert { .. } | Action::Resize { .. } => family == Some(Image),
            Action::ToPdf => matches!(family, Some(Image | Document | Presentation | Spreadsheet)),
            Action::Combine => matches!(
                family,
                Some(Image | Pdf | Document | Presentation | Spreadsheet)
            ),
            Action::Editable => {
                !modern
                    && (matches!(family, Some(Document | Pdf | Presentation | Spreadsheet))
                        || matches!(kind, "csv" | "tsv"))
            }
            Action::ToText => {
                matches!(family, Some(Document | Presentation | Pdf)) && kind != "txt"
            }
            Action::ToImages => matches!(family, Some(Pdf | Presentation | Document)),
            Action::ToCsv => family == Some(Spreadsheet),
            Action::Split | Action::Smaller => family == Some(Pdf),
            Action::Zip => true,
        }
    }

    /// What the action works on, for "There are no … here".
    fn noun(&self) -> &'static str {
        match self {
            Action::Convert { .. } | Action::Resize { .. } => "images",
            Action::Split | Action::Smaller => "PDFs",
            Action::ToCsv => "spreadsheets",
            _ => "files Pinwheel can use",
        }
    }

    /// Many files in, one file out.
    fn gathers(&self) -> bool {
        matches!(self, Action::Combine | Action::Zip)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZipMode {
    /// Loose files only. The default.
    #[default]
    Off,
    /// Loose files and a ZIP of them.
    Also,
    /// Only the ZIP; no loose files are written.
    Only,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    /// 1–100 for JPG and WebP. `None` uses each format's default.
    pub quality: Option<u8>,
    /// Aim for this file size by lowering quality, then dimensions.
    pub max_size: Option<SizeRange>,
    pub location: Location,
    /// Name template; `None` uses the default naming.
    pub template: Option<String>,
    pub zip: ZipMode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub input: PathBuf,
    /// The saved file, or its name inside the ZIP when only a ZIP was made.
    pub output: PathBuf,
    pub before: u64,
    pub after: u64,
    /// Pixel sizes, for images.
    pub from: Option<Dimensions>,
    pub to: Option<Dimensions>,
    /// Something the user should know, such as a size target not reached.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub input: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub done: Vec<Done>,
    pub failed: Vec<Failed>,
    /// Files in dropped folders this action does not work on, left alone.
    pub skipped: Vec<PathBuf>,
    pub zip: Option<PathBuf>,
}

impl Report {
    pub fn total_before(&self) -> u64 {
        self.done.iter().map(|d| d.before).sum()
    }

    pub fn total_after(&self) -> u64 {
        self.done.iter().map(|d| d.after).sum()
    }
}

/// One file to process, and the folder it was found in, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    path: PathBuf,
    root: Option<PathBuf>,
}

/// Expands dropped files and folders into the images to process. Folders are
/// walked in name order; hidden files, in-progress files and Pinwheel's own
/// output subfolder are left out.
fn collect(
    inputs: &[PathBuf],
    action: &Action,
    location: &Location,
    report: &mut Report,
) -> Result<Vec<Item>, String> {
    let skip_dir = match location {
        Location::Subfolder(name) => Some(name.as_str()),
        _ => None,
    };
    let mut items = Vec::new();
    for input in inputs {
        let meta = fs::metadata(input).map_err(|e| crate::open_error(input, &e))?;
        if meta.is_dir() {
            walk(input, input, action, skip_dir, &mut items, report)?;
        } else if action.accepts(docs::family(input), &docs::kind(input)) {
            items.push(Item {
                path: input.clone(),
                root: None,
            });
        } else {
            report.skipped.push(input.clone());
        }
    }
    Ok(items)
}

fn walk(
    root: &Path,
    dir: &Path,
    action: &Action,
    skip_dir: Option<&str>,
    items: &mut Vec<Item>,
    report: &mut Report,
) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| crate::open_error(dir, &e))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by(|a, b| {
        natural(
            &a.file_name().to_string_lossy(),
            &b.file_name().to_string_lossy(),
        )
    });
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with(TEMP_PREFIX) {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if skip_dir != Some(name.as_str()) {
                walk(root, &path, action, skip_dir, items, report)?;
            }
        } else if action.accepts(docs::family(&path), &docs::kind(&path)) {
            items.push(Item {
                path,
                root: Some(root.to_path_buf()),
            });
        } else {
            report.skipped.push(path);
        }
    }
    Ok(())
}

fn head(path: &Path) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)?.take(HEAD_BYTES).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Orders names the way people expect: "page 2" before "page 10".
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then(ta.cmp(tb));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// A finished result, still in memory.
struct Encoded {
    item: Item,
    produced: Produced,
    before: u64,
    from: Option<Dimensions>,
    to: Option<Dimensions>,
}

fn process(item: Item, action: &Action, settings: &Settings) -> Result<Encoded, String> {
    let path = &item.path;
    let before = fs::metadata(path)
        .map_err(|e| crate::open_error(path, &e))?
        .len();
    let produced = match action {
        Action::Convert { .. } | Action::Resize { .. } => {
            return process_image(item, action, settings)
        }
        Action::ToPdf => docs::to_pdf(path)?,
        Action::Editable => docs::to_editable(path)?,
        Action::ToText => docs::to_text(path)?,
        Action::ToImages => docs::to_images(path)?,
        Action::ToCsv => docs::to_csv(path)?,
        Action::Split => docs::split(path)?,
        Action::Smaller => docs::smaller(path, settings.max_size)?,
        Action::Combine | Action::Zip => unreachable!("gathered, not per file"),
    };
    Ok(Encoded {
        item,
        produced,
        before,
        from: None,
        to: None,
    })
}

fn process_image(item: Item, action: &Action, settings: &Settings) -> Result<Encoded, String> {
    let path = &item.path;
    let before = fs::metadata(path)
        .map_err(|e| crate::open_error(path, &e))?
        .len();
    let source =
        image_ops::readable_format(path, &head(path).map_err(|e| crate::open_error(path, &e))?)?;
    let img = image_ops::load(path)?;
    let from = image_ops::dimensions(&img);

    let (img, to_format) = match action {
        Action::Resize {
            target,
            options,
            to,
        } => {
            let plan = resize::plan(from, target, options).map_err(|e| e.to_string())?;
            (image_ops::apply(&img, &plan), to.unwrap_or(source))
        }
        Action::Convert { to } => (img, *to),
        _ => unreachable!("only image actions come here"),
    };

    let mut note = None;
    let (bytes, to) = match settings.max_size {
        None => {
            let q = settings.quality.unwrap_or(to_format.default_quality());
            (
                image_ops::encode(&img, to_format, q)?,
                image_ops::dimensions(&img),
            )
        }
        Some(range) => {
            if !to_format.has_quality() {
                return Err(format!(
                    "{} files can't aim for a size. Choose JPG or WebP.",
                    to_format.ext().to_ascii_uppercase()
                ));
            }
            let limits = ImageLimits {
                max_quality: settings
                    .quality
                    .unwrap_or(ImageLimits::default().max_quality),
                ..ImageLimits::default()
            };
            let mut last: Option<(Dimensions, u8, Vec<u8>)> = None;
            let mut scaled: Option<(Dimensions, image::DynamicImage)> = None;
            let fit = fit_image(image_ops::dimensions(&img), range, limits, |d, q| {
                if scaled.as_ref().is_none_or(|(sd, _)| *sd != d) {
                    scaled = Some((d, image_ops::scale(&img, d)));
                }
                let bytes = image_ops::encode(&scaled.as_ref().expect("set above").1, to_format, q)
                    .unwrap_or_default();
                let len = bytes.len() as u64;
                last = Some((d, q, bytes));
                len
            })
            .map_err(|e| format!("{}: {e}", file_name(path)))?;
            let chosen = match fit {
                ImageFit::Fits(e) => e,
                ImageFit::TooSmall(e) => {
                    note = Some(format!(
                        "Only {} at best quality, below the minimum. Enlarge it to reach the minimum.",
                        format_bytes(e.bytes)
                    ));
                    e
                }
            };
            let bytes = match last {
                Some((d, q, b)) if d == chosen.dimensions && q == chosen.quality => b,
                _ => image_ops::encode(
                    &image_ops::scale(&img, chosen.dimensions),
                    to_format,
                    chosen.quality,
                )?,
            };
            (bytes, chosen.dimensions)
        }
    };

    let stem = path
        .file_stem()
        .map_or_else(|| "image".into(), |s| s.to_string_lossy().into_owned());
    let same_format = to_format == source;
    let ctx = Context {
        name: stem,
        ext: to_format.ext().to_string(),
        action: Some(match action {
            Action::Resize { .. } => "resized".to_string(),
            _ => "converted".to_string(),
        }),
        width: Some(to.width),
        height: Some(to.height),
        ..Context::default()
    };
    let template = settings
        .template
        .as_deref()
        .unwrap_or(default_template(same_format));
    let file_name = naming::render(template, &ctx).map_err(|e| e.to_string())?;

    Ok(Encoded {
        item,
        produced: Produced::One {
            name: file_name,
            bytes,
            note,
        },
        before,
        from: Some(from),
        to: Some(to),
    })
}

/// Name of the batch ZIP: the dropped folder's name, the single file's name,
/// or "Pinwheel" for a mix, followed by the action.
fn zip_name(inputs: &[PathBuf], action: &Action) -> String {
    let base = match inputs {
        [one] => one
            .file_stem()
            .or_else(|| one.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Pinwheel".into()),
        _ => "Pinwheel".into(),
    };
    format!("{base}-{}.zip", action.label())
}

/// Name of a file made from many: the dropped folder's name, or the first
/// file's name and how many more.
fn gathered_name(inputs: &[PathBuf], items: &[Item], ext: &str) -> String {
    let stem = |p: &Path| {
        p.file_stem()
            .or_else(|| p.file_name())
            .map_or_else(|| "Pinwheel".into(), |s| s.to_string_lossy().into_owned())
    };
    match (inputs, items) {
        ([one], _) => format!("{}.{ext}", stem(one)),
        (_, [first, rest @ ..]) if !rest.is_empty() => {
            format!("{} and {} more.{ext}", stem(&first.path), rest.len())
        }
        (_, [first]) => format!("{}.{ext}", stem(&first.path)),
        _ => format!("Pinwheel.{ext}"),
    }
}

/// Combine and Zip: many files in, one file out, saved beside the dropped
/// folder or the first file.
fn gather(
    inputs: &[PathBuf],
    items: Vec<Item>,
    action: &Action,
    settings: &Settings,
    mut report: Report,
) -> Result<Report, String> {
    let before: u64 = items
        .iter()
        .filter_map(|i| fs::metadata(&i.path).ok())
        .map(|m| m.len())
        .sum();
    let first = items[0].clone();
    let dir = settings
        .location
        .zip_dir(&first.path, first.root.as_deref());
    let (name, bytes) = match action {
        Action::Combine => {
            let parts: Vec<_> = items
                .par_iter()
                .map(|i| {
                    docs::as_pdf(&i.path).and_then(|b| crate::pdf::open(&b, &file_name(&i.path)))
                })
                .collect();
            let mut docs_in = Vec::new();
            for (item, part) in items.iter().zip(parts) {
                match part {
                    Ok(d) => docs_in.push(d),
                    Err(message) => report.failed.push(Failed {
                        input: item.path.clone(),
                        message,
                    }),
                }
            }
            if docs_in.is_empty() {
                return Ok(report);
            }
            (
                gathered_name(inputs, &items, "pdf"),
                crate::pdf::merge(docs_in)?,
            )
        }
        Action::Zip => {
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut writer = ZipWriter::new(&mut buf);
                let options = SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                let mut taken = HashSet::new();
                for item in &items {
                    let mut entry = String::new();
                    if let Some(root) = &item.root {
                        let top = root
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let rel = item.path.strip_prefix(root).unwrap_or(&item.path);
                        let parts: Vec<String> = rel
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect();
                        entry = format!("{top}/{}", parts.join("/"));
                    }
                    if entry.is_empty() {
                        entry = file_name(&item.path);
                    }
                    let unique = naming::unique_path(Path::new(""), &entry, |p| {
                        taken.contains(&p.to_string_lossy().replace('\\', "/"))
                    });
                    let entry = unique.to_string_lossy().replace('\\', "/");
                    taken.insert(entry.clone());
                    let bytes = match fs::read(&item.path) {
                        Ok(b) => b,
                        Err(e) => {
                            report.failed.push(Failed {
                                input: item.path.clone(),
                                message: crate::open_error(&item.path, &e),
                            });
                            continue;
                        }
                    };
                    writer
                        .start_file(entry.as_str(), options)
                        .and_then(|_| writer.write_all(&bytes).map_err(Into::into))
                        .map_err(|e| format!("Could not add {entry} to the ZIP: {e}"))?;
                }
                writer
                    .finish()
                    .map_err(|e| format!("Could not finish the ZIP: {e}"))?;
            }
            (gathered_name(inputs, &items, "zip"), buf.into_inner())
        }
        _ => unreachable!("only gathering actions come here"),
    };
    let path = output::save(&dir, &name, &bytes).map_err(|e| crate::open_error(&dir, &e))?;
    let count = items.len() - report.failed.len();
    report.done.push(Done {
        input: inputs.first().cloned().unwrap_or_default(),
        output: path,
        before,
        after: bytes.len() as u64,
        from: None,
        to: None,
        note: (count > 1).then(|| {
            format!(
                "{count} files in one {}",
                if *action == Action::Zip { "ZIP" } else { "PDF" }
            )
        }),
    });
    Ok(report)
}

/// Runs `action` on every image in `inputs` (files and folders). Files that
/// fail are reported and the rest carry on.
pub fn run(inputs: &[PathBuf], action: &Action, settings: &Settings) -> Result<Report, String> {
    let mut report = Report::default();
    let items = collect(inputs, action, &settings.location, &mut report)?;
    if items.is_empty() {
        return Err(format!("There are no {} to work on here.", action.noun()));
    }
    if action.gathers() {
        return gather(inputs, items, action, settings, report);
    }

    let mut zip = match settings.zip {
        ZipMode::Off => None,
        ZipMode::Also | ZipMode::Only => {
            let first = &items[0];
            let dir = settings
                .location
                .zip_dir(&first.path, first.root.as_deref());
            fs::create_dir_all(&dir).map_err(|e| crate::open_error(&dir, &e))?;
            let tmp = tempfile::Builder::new()
                .prefix(TEMP_PREFIX)
                .tempfile_in(&dir)
                .map_err(|e| crate::open_error(&dir, &e))?;
            Some((dir, ZipWriter::new(tmp), HashSet::new()))
        }
    };

    for chunk in items.chunks(CHUNK) {
        let results: Vec<_> = chunk
            .par_iter()
            .map(|item| (item.path.clone(), process(item.clone(), action, settings)))
            .collect();
        for (input, result) in results {
            let enc = match result {
                Ok(enc) => enc,
                Err(message) => {
                    report.failed.push(Failed { input, message });
                    continue;
                }
            };
            let mut output = PathBuf::new();
            let files = enc.files();
            if settings.zip != ZipMode::Only {
                let dir = settings
                    .location
                    .dir_for(&enc.item.path, enc.item.root.as_deref());
                match save_produced(&dir, &enc.produced) {
                    Ok(path) => output = path,
                    Err(e) => {
                        report.failed.push(Failed {
                            input,
                            message: crate::open_error(&dir, &e),
                        });
                        continue;
                    }
                }
            }
            if let Some((_, writer, names)) = zip.as_mut() {
                let mut first_entry = None;
                for (name, bytes) in &files {
                    let entry = zip_entry(&enc.item, name, names);
                    let options = SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated);
                    writer
                        .start_file(entry.as_str(), options)
                        .and_then(|_| writer.write_all(bytes).map_err(Into::into))
                        .map_err(|e| format!("Could not add {name} to the ZIP: {e}"))?;
                    first_entry.get_or_insert(entry);
                }
                if settings.zip == ZipMode::Only {
                    output = PathBuf::from(first_entry.unwrap_or_default());
                }
            }
            let note = match &enc.produced {
                Produced::One { note, .. } => note.clone(),
                Produced::Many { files, .. } => {
                    Some(format!("{} files in a new folder", files.len()))
                }
            };
            report.done.push(Done {
                input,
                output,
                before: enc.before,
                after: enc.produced.size(),
                from: enc.from,
                to: enc.to,
                note,
            });
        }
    }

    if let Some((dir, writer, _)) = zip {
        if report.done.is_empty() {
            return Ok(report);
        }
        let tmp = writer
            .finish()
            .map_err(|e| format!("Could not finish the ZIP: {e}"))?;
        let name = zip_name(inputs, action);
        let path =
            output::persist_file(tmp, &dir, &name).map_err(|e| crate::open_error(&dir, &e))?;
        report.zip = Some(path);
    }
    Ok(report)
}

/// The path inside the ZIP: the folder structure under the dropped folder,
/// then the file name, numbered if two results share a name.
fn zip_entry(item: &Item, file_name: &str, taken: &mut HashSet<String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let (Some(root), Some(parent)) = (&item.root, item.path.parent()) {
        if let Ok(rel) = parent.strip_prefix(root) {
            parts.extend(
                rel.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned()),
            );
        }
    }
    let folder = if parts.is_empty() {
        String::new()
    } else {
        format!("{}/", parts.join("/"))
    };
    let unique = naming::unique_path(Path::new(""), file_name, |p| {
        taken.contains(&format!("{folder}{}", p.to_string_lossy()))
    });
    let entry = format!("{folder}{}", unique.to_string_lossy());
    taken.insert(entry.clone());
    entry
}

impl Encoded {
    /// Every file this result writes, with its path relative to the
    /// destination folder ("report pages/report - page 01.png").
    fn files(&self) -> Vec<(String, &[u8])> {
        match &self.produced {
            Produced::One { name, bytes, .. } => vec![(name.clone(), bytes.as_slice())],
            Produced::Many { folder, files } => files
                .iter()
                .map(|(n, b)| (format!("{folder}/{n}"), b.as_slice()))
                .collect(),
        }
    }
}

/// Saves a result in `dir`. Several files go into a new folder of their own,
/// numbered if the name is taken. Returns the file or folder made.
fn save_produced(dir: &Path, produced: &Produced) -> io::Result<PathBuf> {
    match produced {
        Produced::One { name, bytes, .. } => output::save(dir, name, bytes),
        Produced::Many { folder, files } => {
            fs::create_dir_all(dir)?;
            let target = naming::unique_path(dir, folder, |p| p.exists());
            for (name, bytes) in files {
                output::save(&target, name, bytes)?;
            }
            Ok(target)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["page 10.png", "Page 2.png", "page 1.png", "page 02b.png"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(
            v,
            ["page 1.png", "Page 2.png", "page 02b.png", "page 10.png"]
        );
    }
}
