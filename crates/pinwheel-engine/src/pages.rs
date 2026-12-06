//! PDF pages as pictures. On Windows the PDF renderer built into Windows
//! does it, so nothing extra is installed; elsewhere Poppler's `pdftoppm`.

use std::path::Path;

use crate::image_ops::file_name;

/// Resolution of page pictures: sharp on screen, readable when printed.
pub const DPI: u32 = 150;

/// Each page of `pdf` as PNG bytes, in order.
pub fn render(pdf: &Path) -> Result<Vec<Vec<u8>>, String> {
    let pages = platform::render(pdf, DPI)?;
    if pages.is_empty() {
        return Err(format!("{} has no pages.", file_name(pdf)));
    }
    Ok(pages)
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::BitmapEncoder;
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    use crate::image_ops::file_name;

    pub fn render(pdf: &Path, dpi: u32) -> Result<Vec<Vec<u8>>, String> {
        let name = file_name(pdf);
        // Each worker thread joins the Windows runtime once; repeats are harmless.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let full = std::path::absolute(pdf).map_err(|e| crate::open_error(pdf, &e))?;
        let inner = || -> windows::core::Result<Vec<Vec<u8>>> {
            let file =
                StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_os_str()))?.get()?;
            let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
            let mut pages = Vec::new();
            for i in 0..doc.PageCount()? {
                let page = doc.GetPage(i)?;
                let size = page.Size()?;
                let options = PdfPageRenderOptions::new()?;
                // Page size is in 1/96 inch.
                options
                    .SetDestinationWidth((size.Width * dpi as f32 / 96.0).round().max(1.0) as u32)?;
                options.SetBitmapEncoderId(BitmapEncoder::PngEncoderId()?)?;
                let stream = InMemoryRandomAccessStream::new()?;
                page.RenderWithOptionsToStreamAsync(&stream, &options)?
                    .get()?;
                let len = stream.Size()? as u32;
                let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
                reader.LoadAsync(len)?.get()?;
                let mut bytes = vec![0u8; len as usize];
                reader.ReadBytes(&mut bytes)?;
                pages.push(bytes);
            }
            Ok(pages)
        };
        inner().map_err(|e| {
            if e.message().to_lowercase().contains("password") {
                format!("{name} is locked with a password. Pinwheel can't open locked PDFs yet.")
            } else {
                format!("{name} could not be drawn as pictures: {}", e.message())
            }
        })
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;
    use std::process::Command;

    use crate::image_ops::file_name;

    pub fn render(pdf: &Path, dpi: u32) -> Result<Vec<Vec<u8>>, String> {
        let name = file_name(pdf);
        let work = tempfile::tempdir()
            .map_err(|e| format!("Pinwheel could not make a working folder: {e}"))?;
        let status = Command::new("pdftoppm")
            .args(["-png", "-r", &dpi.to_string()])
            .arg(pdf)
            .arg(work.path().join("page"))
            .output()
            .map_err(|_| {
                "Turning PDF pages into pictures needs Poppler (pdftoppm) on this system."
                    .to_string()
            })?;
        if !status.status.success() {
            return Err(format!(
                "{name} could not be drawn as pictures. It may be damaged or locked."
            ));
        }
        let mut files: Vec<_> = std::fs::read_dir(work.path())
            .map_err(|e| crate::open_error(work.path(), &e))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        // page-01.png, page-02.png … sort by the number, not the text.
        files.sort_by_key(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.rsplit('-').next())
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(0)
        });
        files
            .iter()
            .map(|p| std::fs::read(p).map_err(|e| crate::open_error(p, &e)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_every_page() {
        let has_renderer = cfg!(windows)
            || std::process::Command::new("pdftoppm")
                .arg("-v")
                .output()
                .is_ok();
        if !has_renderer {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("three pages.pdf");
        std::fs::write(&pdf, crate::pdf::tests::text_pdf(3)).unwrap();
        let pages = render(&pdf).unwrap();
        assert_eq!(pages.len(), 3);
        let first = image::load_from_memory(&pages[0]).unwrap();
        // US Letter at 150 DPI is 1275 pixels wide.
        assert_eq!(first.width(), 1275);
    }
}
