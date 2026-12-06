//! Spreadsheets and tables: each sheet to CSV, and CSV or TSV to Excel.

use std::path::Path;

use calamine::{open_workbook_auto, Data, Reader};
use rust_xlsxwriter::Workbook;

use crate::image_ops::file_name;

/// Excel opens CSV as UTF-8 only when it starts with this mark.
const BOM: &str = "\u{feff}";

fn cell(data: &Data) -> String {
    match data {
        Data::Empty => String::new(),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        Data::Float(f) => f.to_string(),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Data::DateTime(d) => excel_date(d.as_f64()),
        Data::Error(e) => format!("#{e:?}"),
    }
}

/// An Excel date number as "2026-03-14" or "2026-03-14 09:30".
fn excel_date(serial: f64) -> String {
    // Day 0 is 1899-12-30, which absorbs Excel's phantom 29 February 1900.
    let days = serial.floor() as i64;
    let minutes = ((serial - serial.floor()) * 1440.0).round() as i64;
    // Days from 1970-01-01, then the civil calendar (Howard Hinnant's method).
    let z = days - 25569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    if minutes == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02} {:02}:{:02}",
            minutes / 60,
            minutes % 60
        )
    }
}

fn quote(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) || field.starts_with(' ') || field.ends_with(' ') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Every sheet that has anything in it, as (sheet name, CSV text).
pub fn to_csv(path: &Path) -> Result<Vec<(String, String)>, String> {
    let name = file_name(path);
    let mut book = open_workbook_auto(path).map_err(|_| {
        format!("{name} could not be read as a spreadsheet. It may be damaged or locked.")
    })?;
    let mut out = Vec::new();
    for sheet in book.sheet_names().to_vec() {
        let Ok(range) = book.worksheet_range(&sheet) else {
            continue;
        };
        if range.is_empty() {
            continue;
        }
        let mut csv = String::from(BOM);
        for row in range.rows() {
            let line: Vec<String> = row.iter().map(|c| quote(&cell(c))).collect();
            csv.push_str(line.join(",").trim_end_matches(','));
            csv.push_str("\r\n");
        }
        out.push((sheet, csv));
    }
    if out.is_empty() {
        return Err(format!("{name} has no filled-in sheets."));
    }
    Ok(out)
}

/// Splits CSV (or TSV) text into rows, following the usual quoting rules.
pub fn parse(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let text = text.strip_prefix(BOM).unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => quoted = true,
            (false, c) if c == delimiter => row.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// A number Excel should treat as a number. Leading zeros, long digit runs
/// (phone and account numbers) and the like stay text, so nothing changes.
fn as_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t != s || t.len() > 15 {
        return None;
    }
    let digits = t.trim_start_matches('-');
    if digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") {
        return None;
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// An .xlsx file from CSV or TSV text, one sheet named `sheet`.
pub fn to_xlsx(text: &str, delimiter: char, sheet: &str) -> Result<Vec<u8>, String> {
    let mut book = Workbook::new();
    let ws = book.add_worksheet();
    let safe: String = sheet
        .chars()
        .filter(|c| !"[]:*?/\\".contains(*c))
        .take(31)
        .collect();
    let _ = ws.set_name(if safe.is_empty() { "Sheet1" } else { &safe });
    for (r, row) in parse(text, delimiter).iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            let (r, c) = (r as u32, c as u16);
            let written = match as_number(value) {
                Some(n) => ws.write_number(r, c, n).map(|_| ()),
                None => ws.write_string(r, c, value).map(|_| ()),
            };
            written.map_err(|e| format!("Could not write the Excel file: {e}"))?;
        }
    }
    book.save_to_buffer()
        .map_err(|e| format!("Could not write the Excel file: {e}"))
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
    fn every_sheet_to_csv() {
        for f in ["budget.xlsx", "budget.ods"] {
            let sheets = to_csv(&fixture(f)).unwrap();
            assert_eq!(sheets.len(), 2, "{f}");
            assert_eq!(sheets[0].0, "Budget");
            assert_eq!(
                sheets[0].1, "\u{feff}Item,Cost\r\n\"Paper, A4\",12.5\r\nInk,40\r\n",
                "{f}"
            );
            assert_eq!(sheets[1].1, "\u{feff}\"Say \"\"hi\"\"\"\r\n", "{f}");
        }
    }

    #[test]
    fn excel_dates() {
        assert_eq!(excel_date(46095.0), "2026-03-14");
        assert_eq!(excel_date(46095.395833), "2026-03-14 09:30");
        assert_eq!(excel_date(61.0), "1900-03-01");
    }

    #[test]
    fn parses_quotes_and_tabs() {
        assert_eq!(
            parse("a,\"b, c\",\"say \"\"hi\"\"\"\r\n1,2,3\n", ','),
            vec![vec!["a", "b, c", "say \"hi\""], vec!["1", "2", "3"]]
        );
        assert_eq!(parse("x\ty\n", '\t'), vec![vec!["x", "y"]]);
        assert_eq!(
            parse("\"two\nlines\",z", ','),
            vec![vec!["two\nlines", "z"]]
        );
    }

    #[test]
    fn keeps_codes_as_text() {
        assert_eq!(as_number("12.5"), Some(12.5));
        assert_eq!(as_number("-3"), Some(-3.0));
        assert_eq!(as_number("0.5"), Some(0.5));
        assert_eq!(as_number("007"), None);
        assert_eq!(as_number("9876543210123456"), None);
        assert_eq!(as_number(" 4"), None);
        assert_eq!(as_number("inf"), None);
    }

    #[test]
    fn csv_round_trips_through_excel() {
        let dir = tempfile::tempdir().unwrap();
        let x = dir.path().join("t.xlsx");
        std::fs::write(
            &x,
            to_xlsx("Name,Code,Amount\nAna,007,12.5\n", ',', "People").unwrap(),
        )
        .unwrap();
        let back = to_csv(&x).unwrap();
        assert_eq!(back[0].0, "People");
        assert_eq!(back[0].1, "\u{feff}Name,Code,Amount\r\nAna,007,12.5\r\n");
    }
}
