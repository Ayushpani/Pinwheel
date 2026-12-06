//! PDF work that needs no other program: merge, split, text, images to PDF,
//! and making a PDF smaller by re-saving the photos inside it.

use std::collections::BTreeMap;

use image::codecs::jpeg::JpegEncoder;
use image::DynamicImage;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

/// A4 in points (1/72 inch).
const A4: (f32, f32) = (595.0, 842.0);
/// White space around an image on its page, in points.
const MARGIN: f32 = 24.0;
/// Page attributes a page can inherit from its parents.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Opens a PDF, with a plain message when it cannot be read.
pub fn open(bytes: &[u8], name: &str) -> Result<Document, String> {
    let doc = Document::load_mem(bytes)
        .map_err(|_| format!("{name} could not be opened as a PDF. It may be damaged."))?;
    if doc.is_encrypted() {
        return Err(format!(
            "{name} is locked with a password. Pinwheel can't open locked PDFs yet."
        ));
    }
    Ok(doc)
}

fn save(mut doc: Document) -> Result<Vec<u8>, String> {
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| format!("Could not write the PDF: {e}"))?;
    Ok(out)
}

pub fn page_count(doc: &Document) -> usize {
    doc.get_pages().len()
}

/// Copies inherited attributes (page size, fonts…) onto each page, so a
/// page keeps them when it moves into another document.
fn settle_pages(doc: &mut Document) {
    for page_id in doc.get_pages().into_values() {
        let mut found: Vec<(&[u8], Object)> = Vec::new();
        for key in INHERITED {
            let has = doc.get_dictionary(page_id).is_ok_and(|d| d.has(key));
            if has {
                continue;
            }
            let mut parent = doc
                .get_dictionary(page_id)
                .ok()
                .and_then(|d| d.get(b"Parent").ok()?.as_reference().ok());
            while let Some(id) = parent {
                let Ok(dict) = doc.get_dictionary(id) else {
                    break;
                };
                if let Ok(value) = dict.get(key) {
                    found.push((key, value.clone()));
                    break;
                }
                parent = dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
            }
        }
        if let Ok(page) = doc.get_dictionary_mut(page_id) {
            for (key, value) in found {
                page.set(key, value);
            }
        }
    }
}

/// Puts the pages of every document, in order, into one PDF.
pub fn merge(docs: Vec<Document>) -> Result<Vec<u8>, String> {
    let mut out = Document::with_version("1.7");
    let mut max_id = 1;
    let mut pages: Vec<(ObjectId, Object)> = Vec::new();
    let mut objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    for mut doc in docs {
        settle_pages(&mut doc);
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;
        for id in doc.get_pages().into_values() {
            if let Ok(page) = doc.get_object(id) {
                pages.push((id, page.clone()));
            }
        }
        objects.extend(doc.objects);
    }
    if pages.is_empty() {
        return Err("There are no pages to put together.".into());
    }
    // Everything except the old page trees, catalogs and outlines.
    for (id, object) in objects {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" | b"Pages" | b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                out.objects.insert(id, object);
            }
        }
    }
    out.max_id = max_id;
    let pages_id = out.new_object_id();
    let mut kids = Vec::with_capacity(pages.len());
    for (id, page) in pages {
        if let Ok(mut dict) = page.as_dict().cloned() {
            dict.set("Parent", pages_id);
            out.objects.insert(id, Object::Dictionary(dict));
            kids.push(Object::Reference(id));
        }
    }
    let count = kids.len() as i64;
    out.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = out.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    out.trailer.set("Root", catalog);
    out.renumber_objects();
    save(out)
}

/// One PDF per page.
pub fn split(doc: &Document) -> Result<Vec<Vec<u8>>, String> {
    let numbers: Vec<u32> = doc.get_pages().into_keys().collect();
    numbers
        .iter()
        .map(|&keep| {
            let mut one = doc.clone();
            let others: Vec<u32> = numbers.iter().copied().filter(|&n| n != keep).collect();
            one.delete_pages(&others);
            one.prune_objects();
            save(one)
        })
        .collect()
}

/// The text layer of every page, pages separated by a blank line. Empty if
/// the PDF is only scanned pictures.
pub fn text(doc: &Document) -> String {
    let mut out = String::new();
    for n in doc.get_pages().into_keys() {
        if let Ok(t) = doc.extract_text(&[n]) {
            let t = t.trim_end();
            if !t.is_empty() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t);
            }
        }
    }
    out.push('\n');
    out
}

fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgb = crate::image_ops::flatten(img);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&rgb)
        .map_err(|e| format!("Could not write a page: {e}"))?;
    Ok(out)
}

/// One A4 page per image (portrait or landscape to suit it), the image
/// centred and as large as fits.
pub fn from_images(images: &[DynamicImage]) -> Result<Vec<u8>, String> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for img in images {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let (pw, ph) = if w > h { (A4.1, A4.0) } else { A4 };
        let scale = ((pw - 2.0 * MARGIN) / w).min((ph - 2.0 * MARGIN) / h);
        let (dw, dh) = (w * scale, h * scale);
        let (x, y) = ((pw - dw) / 2.0, (ph - dh) / 2.0);
        let image = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => img.width() as i64,
                "Height" => img.height() as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            jpeg(img, 90)?,
        )
        .with_compression(false);
        let image_id = doc.add_object(image);
        let content = format!("q {dw:.2} 0 0 {dh:.2} {x:.2} {y:.2} cm /Im0 Do Q");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(pw), Object::Real(ph)],
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
            "Contents" => content_id,
        });
        kids.push(Object::Reference(page));
    }
    if kids.is_empty() {
        return Err("There are no images to put in a PDF.".into());
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    save(doc)
}

/// How hard to squeeze the photos inside a PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Squeeze {
    /// Photos are shrunk so their longest side is at most this.
    pub long_edge: u32,
    pub quality: u8,
}

/// Steps tried in turn when aiming for a file size: about 300, 200, 150 and
/// 100 DPI for a full page.
pub const SQUEEZE_STEPS: [Squeeze; 4] = [
    Squeeze {
        long_edge: 3300,
        quality: 75,
    },
    Squeeze {
        long_edge: 2200,
        quality: 65,
    },
    Squeeze {
        long_edge: 1650,
        quality: 55,
    },
    Squeeze {
        long_edge: 1100,
        quality: 45,
    },
];

fn is_name(obj: Option<&Object>, name: &[u8]) -> bool {
    match obj {
        Some(Object::Name(n)) => n == name,
        Some(Object::Array(a)) => a.len() == 1 && matches!(&a[0], Object::Name(n) if n == name),
        _ => false,
    }
}

fn squeeze_image(dict: &Dictionary, content: &[u8], s: Squeeze) -> Option<(Vec<u8>, u32, u32)> {
    if !is_name(dict.get(b"Filter").ok(), b"DCTDecode") {
        return None;
    }
    // CMYK photos would change colour if re-saved as RGB: leave them.
    if is_name(dict.get(b"ColorSpace").ok(), b"DeviceCMYK") || dict.has(b"Decode") {
        return None;
    }
    let img = image::load_from_memory_with_format(content, image::ImageFormat::Jpeg).ok()?;
    let img = crate::image_ops::fit_within(&img, s.long_edge);
    let gray = is_name(dict.get(b"ColorSpace").ok(), b"DeviceGray");
    let mut out = Vec::new();
    let encoded = if gray {
        JpegEncoder::new_with_quality(&mut out, s.quality).encode_image(&img.to_luma8())
    } else {
        JpegEncoder::new_with_quality(&mut out, s.quality)
            .encode_image(&crate::image_ops::flatten(&img))
    };
    encoded.ok()?;
    (out.len() < content.len()).then_some((out, img.width(), img.height()))
}

/// Re-saves the photos inside a PDF smaller. Text and drawings are untouched.
pub fn squeeze(doc: &Document, s: Squeeze) -> Result<Vec<u8>, String> {
    let mut doc = doc.clone();
    for object in doc.objects.values_mut() {
        let Object::Stream(stream) = object else {
            continue;
        };
        if !is_name(stream.dict.get(b"Subtype").ok(), b"Image") {
            continue;
        }
        if let Some((bytes, w, h)) = squeeze_image(&stream.dict, &stream.content, s) {
            stream.dict.set("Width", w as i64);
            stream.dict.set("Height", h as i64);
            stream.dict.set(
                "ColorSpace",
                if is_name(stream.dict.get(b"ColorSpace").ok(), b"DeviceGray") {
                    "DeviceGray"
                } else {
                    "DeviceRGB"
                },
            );
            stream.dict.remove(b"DecodeParms");
            stream.set_content(bytes);
            stream.allows_compression = false;
        }
    }
    save(doc)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};

    /// A PDF with `pages` pages of text, each saying "Page n".
    pub(crate) fn text_pdf(pages: usize) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        // Resources and size live on the parent, so pages inherit them.
        let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
        let mut kids = Vec::new();
        for n in 1..=pages {
            let content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 24.into()]),
                    Operation::new("Td", vec![72.into(), 700.into()]),
                    Operation::new("Tj", vec![Object::string_literal(format!("Page {n}"))]),
                    Operation::new("ET", vec![]),
                ],
            };
            let c = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            kids.push(Object::Reference(doc.add_object(
                dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => c },
            )));
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => kids, "Count" => pages as i64,
                "Resources" => resources,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn photo(w: u32, h: u32) -> DynamicImage {
        let mut s = 7u32;
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            image::Rgb([
                (x * 200 / w) as u8 + (s % 40) as u8,
                (y * 200 / h) as u8,
                120,
            ])
        }))
    }

    #[test]
    fn merges_in_order_and_keeps_inherited_size() {
        let a = open(&text_pdf(2), "a.pdf").unwrap();
        let b = open(&text_pdf(3), "b.pdf").unwrap();
        let merged = open(&merge(vec![a, b]).unwrap(), "m.pdf").unwrap();
        assert_eq!(page_count(&merged), 5);
        let t = text(&merged);
        let order: Vec<usize> = ["Page 1", "Page 2", "Page 1", "Page 2", "Page 3"]
            .iter()
            .scan(0, |from, needle| {
                let at = t[*from..].find(needle).map(|i| i + *from)?;
                *from = at + 1;
                Some(at)
            })
            .collect();
        assert_eq!(order.len(), 5, "pages out of order: {t}");
        for page in merged.get_pages().into_values() {
            let d = merged.get_dictionary(page).unwrap();
            assert!(d.has(b"MediaBox") && d.has(b"Resources"));
        }
    }

    #[test]
    fn splits_into_single_pages() {
        let doc = open(&text_pdf(3), "a.pdf").unwrap();
        let parts = split(&doc).unwrap();
        assert_eq!(parts.len(), 3);
        let third = open(&parts[2], "p.pdf").unwrap();
        assert_eq!(page_count(&third), 1);
        assert!(text(&third).contains("Page 3"));
        assert!(!text(&third).contains("Page 1"));
    }

    #[test]
    fn images_become_a4_pages() {
        let bytes = from_images(&[photo(400, 300), photo(300, 400)]).unwrap();
        let doc = open(&bytes, "x.pdf").unwrap();
        assert_eq!(page_count(&doc), 2);
        let first = doc.get_dictionary(doc.get_pages()[&1]).unwrap();
        let mb = first.get(b"MediaBox").unwrap().as_array().unwrap();
        assert_eq!(
            mb[2].as_float().unwrap(),
            842.0,
            "landscape image, landscape page"
        );
    }

    #[test]
    fn squeezes_photos_and_keeps_pages() {
        let big = from_images(&[photo(2400, 1800)]).unwrap();
        let doc = open(&big, "x.pdf").unwrap();
        let small = squeeze(&doc, SQUEEZE_STEPS[3]).unwrap();
        assert!(
            small.len() * 2 < big.len(),
            "{} → {}",
            big.len(),
            small.len()
        );
        assert_eq!(page_count(&open(&small, "s.pdf").unwrap()), 1);
    }

    #[test]
    fn plain_errors() {
        assert_eq!(
            open(b"not a pdf", "notes.pdf").unwrap_err(),
            "notes.pdf could not be opened as a PDF. It may be damaged."
        );
    }
}
