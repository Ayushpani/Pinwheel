//! Word, PowerPoint and Excel files: turned into PDF or a modern format by
//! the Office programs already on the computer. Microsoft Office gives the
//! most faithful result, so it is used first; the free LibreOffice is the
//! fallback. Pinwheel never sends a document anywhere.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use pinwheel_core::filetype::{canonical_ext, family_of, Family};

use crate::image_ops::file_name;

/// The longest a single document may take before Pinwheel gives up on it.
const TIMEOUT: Duration = Duration::from_secs(300);

/// What to turn a document into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Pdf,
    /// The modern format of the same kind: .docx, .pptx or .xlsx.
    Modern,
    /// A PDF opened as an editable Word document.
    Word,
}

/// The Microsoft program that handles a kind of file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Word,
    PowerPoint,
    Excel,
}

impl App {
    pub fn for_ext(ext: &str) -> Option<App> {
        match family_of(ext)? {
            Family::Document | Family::Pdf => Some(App::Word),
            Family::Presentation => Some(App::PowerPoint),
            Family::Spreadsheet => Some(App::Excel),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            App::Word => "Word",
            App::PowerPoint => "PowerPoint",
            App::Excel => "Excel",
        }
    }

    fn modern_ext(self) -> &'static str {
        match self {
            App::Word => "docx",
            App::PowerPoint => "pptx",
            App::Excel => "xlsx",
        }
    }
}

/// The Office programs found on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    pub word: bool,
    pub powerpoint: bool,
    pub excel: bool,
    pub libreoffice: Option<PathBuf>,
}

impl Tools {
    fn microsoft(&self, app: App) -> bool {
        match app {
            App::Word => self.word,
            App::PowerPoint => self.powerpoint,
            App::Excel => self.excel,
        }
    }

    /// Whether a file of `ext` can be turned into `to` on this computer.
    pub fn can(&self, ext: &str, to: Target) -> bool {
        let Some(app) = App::for_ext(ext) else {
            return false;
        };
        let is_pdf = canonical_ext(ext) == "pdf";
        match to {
            Target::Word => is_pdf && (self.word || self.libreoffice.is_some()),
            _ if is_pdf => false,
            _ => self.microsoft(app) || self.libreoffice.is_some(),
        }
    }
}

/// What is installed, looked up once.
pub fn tools() -> &'static Tools {
    static TOOLS: OnceLock<Tools> = OnceLock::new();
    TOOLS.get_or_init(detect)
}

fn detect() -> Tools {
    Tools {
        word: registered("Word.Application"),
        powerpoint: registered("PowerPoint.Application"),
        excel: registered("Excel.Application"),
        libreoffice: find_libreoffice(),
    }
}

#[cfg(windows)]
fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW)
}

#[cfg(not(windows))]
fn hidden(cmd: &mut Command) -> &mut Command {
    cmd
}

/// Whether a Microsoft Office program is installed, by its COM name.
fn registered(prog_id: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    hidden(Command::new("reg.exe").args(["query", &format!("HKCR\\{prog_id}\\CLSID")]))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn find_libreoffice() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                places.push(PathBuf::from(dir).join("LibreOffice\\program\\soffice.exe"));
            }
        }
    } else {
        places.push(PathBuf::from(
            "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        ));
    }
    let exe = if cfg!(windows) {
        "soffice.exe"
    } else {
        "soffice"
    };
    if let Some(path) = std::env::var_os("PATH") {
        places.extend(std::env::split_paths(&path).map(|d| d.join(exe)));
    }
    places.into_iter().find(|p| p.is_file())
}

/// The message when nothing on this computer can do the job.
fn missing(app: App, to: Target) -> String {
    match to {
        Target::Word => "Turning a PDF into Word needs Microsoft Word or the free LibreOffice. Install either one, then try again.".into(),
        _ => format!(
            "{} files need Microsoft {} or the free LibreOffice to convert. Install either one, then try again.",
            app.name(),
            app.name()
        ),
    }
}

/// Converts `input`, returning the new file's bytes and extension.
pub fn convert(input: &Path, to: Target) -> Result<(Vec<u8>, &'static str), String> {
    let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("");
    let name = file_name(input);
    let app = App::for_ext(ext).ok_or_else(|| format!("{name} is not an Office file."))?;
    let out_ext = match to {
        Target::Pdf => "pdf",
        Target::Modern => app.modern_ext(),
        Target::Word => "docx",
    };
    let tools = tools();
    if !tools.can(ext, to) {
        return Err(missing(app, to));
    }
    // Office programs do not like several jobs at once: one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());

    let input = std::path::absolute(input).map_err(|e| crate::open_error(input, &e))?;
    let work = tempfile::tempdir()
        .map_err(|e| format!("Pinwheel could not make a working folder: {e}"))?;
    let mut errors = Vec::new();
    if tools.microsoft(app) || (to == Target::Word && tools.word) {
        let out = work.path().join(format!("result.{out_ext}"));
        match microsoft(app, &input, &out, to) {
            Ok(()) if out.is_file() => return read(&out).map(|b| (b, out_ext)),
            Ok(()) => errors.push(format!("Microsoft {} made no file", app.name())),
            Err(e) => errors.push(e),
        }
    }
    if let Some(soffice) = &tools.libreoffice {
        match libreoffice(soffice, &input, work.path(), app, to, out_ext) {
            Ok(out) => return read(&out).map(|b| (b, out_ext)),
            Err(e) => errors.push(e),
        }
    }
    Err(format!(
        "{name} could not be converted. If it opens in {}, save a copy and try again. ({})",
        app.name(),
        errors.join("; ")
    ))
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| crate::open_error(path, &e))
}

/// Runs a program and waits for it, up to the time limit.
fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let mut child = hidden(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{what} could not start: {e}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => {
                let mut err = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut s, &mut err);
                }
                let err = err
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                return Err(format!(
                    "{what} stopped with an error{}",
                    if err.is_empty() {
                        String::new()
                    } else {
                        format!(": {err}")
                    }
                ));
            }
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                return Err(format!(
                    "{what} took longer than {} minutes",
                    TIMEOUT.as_secs() / 60
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("{what}: {e}")),
        }
    }
}

/// A `file:///` URL, as LibreOffice wants for its settings folder.
fn file_url(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if s.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn libreoffice(
    soffice: &Path,
    input: &Path,
    work: &Path,
    app: App,
    to: Target,
    out_ext: &str,
) -> Result<PathBuf, String> {
    let filter = match (to, app) {
        (Target::Pdf, _) => "pdf".to_string(),
        (Target::Word, _) | (Target::Modern, App::Word) => "docx:MS Word 2007 XML".into(),
        (Target::Modern, App::PowerPoint) => "pptx:Impress MS PowerPoint 2007 XML".into(),
        (Target::Modern, App::Excel) => "xlsx:Calc MS Excel 2007 XML".into(),
    };
    // Its own settings folder, so a LibreOffice window already open does
    // not swallow the job.
    let profile = work.join("profile");
    let out_dir = work.join("out");
    let mut cmd = Command::new(soffice);
    cmd.arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .args([
            "--headless",
            "--norestore",
            "--nolockcheck",
            "--nodefault",
            "--nologo",
        ]);
    if to == Target::Word {
        cmd.arg("--infilter=writer_pdf_import");
    }
    cmd.args(["--convert-to", &filter, "--outdir"])
        .arg(&out_dir)
        .arg(input);
    run(&mut cmd, "LibreOffice")?;
    fs::read_dir(&out_dir)
        .ok()
        .and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().and_then(|e| e.to_str()) == Some(out_ext))
        })
        .ok_or_else(|| "LibreOffice made no file".to_string())
}

/// The PowerShell script that drives Word, PowerPoint or Excel. Paths come
/// in through environment variables, so no file name can break the script.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$in = $env:PINWHEEL_IN; $out = $env:PINWHEEL_OUT; $to = $env:PINWHEEL_TO
function Release($o) { if ($o) { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($o) } }
switch ($env:PINWHEEL_APP) {
  'Word' {
    $app = New-Object -ComObject Word.Application
    try {
      $app.Visible = $false; $app.DisplayAlerts = 0
      $doc = $app.Documents.Open($in, $false, $true, $false)
      try {
        if ($to -eq 'pdf') { $doc.ExportAsFixedFormat($out, 17) } else { $doc.SaveAs2($out, 16) }
      } finally { $doc.Close(0); Release $doc }
    } finally { $app.Quit(0); Release $app }
  }
  'PowerPoint' {
    $app = New-Object -ComObject PowerPoint.Application
    try {
      $p = $app.Presentations.Open($in, -1, 0, 0)
      try {
        if ($to -eq 'pdf') { $p.SaveAs($out, 32) } else { $p.SaveAs($out, 24) }
      } finally { $p.Close(); Release $p }
    } finally { $app.Quit(); Release $app }
  }
  'Excel' {
    $app = New-Object -ComObject Excel.Application
    try {
      $app.Visible = $false; $app.DisplayAlerts = $false
      $wb = $app.Workbooks.Open($in, 0, $true)
      try {
        if ($to -eq 'pdf') { $wb.ExportAsFixedFormat(0, $out) } else { $wb.SaveAs($out, 51) }
      } finally { $wb.Close($false); Release $wb }
    } finally { $app.Quit(); Release $app }
  }
}
"#;

/// Base64 of the script as UTF-16, the form PowerShell's -EncodedCommand takes.
fn encoded_script() -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = SCRIPT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn microsoft(app: App, input: &Path, out: &Path, to: Target) -> Result<(), String> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded_script(),
    ])
    .env("PINWHEEL_APP", app.name())
    .env("PINWHEEL_IN", input)
    .env("PINWHEEL_OUT", out)
    .env(
        "PINWHEEL_TO",
        if to == Target::Pdf { "pdf" } else { "modern" },
    );
    run(&mut cmd, &format!("Microsoft {}", app.name()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_encodes_as_utf16_base64() {
        let enc = encoded_script();
        // "\n$E" in UTF-16LE is 0A 00 24 00 45 00 → "CgAkAEUA".
        assert!(enc.starts_with("CgAkAEUA"), "{}", &enc[..12]);
        assert_eq!(enc.len() % 4, 0);
    }

    #[test]
    fn urls_escape_spaces_and_drives() {
        assert_eq!(
            file_url(Path::new("/tmp/my folder/p")),
            "file:///tmp/my%20folder/p"
        );
        assert_eq!(
            file_url(Path::new("C:\\Users\\Ana\\p")),
            "file:///C:/Users/Ana/p"
        );
    }

    #[test]
    fn knows_what_it_can_do() {
        let none = Tools::default();
        assert!(!none.can("docx", Target::Pdf));
        let lo = Tools {
            libreoffice: Some("soffice".into()),
            ..Tools::default()
        };
        assert!(lo.can("docx", Target::Pdf));
        assert!(lo.can("pptx", Target::Pdf));
        assert!(lo.can("pdf", Target::Word));
        assert!(!lo.can("pdf", Target::Pdf));
        assert!(!lo.can("png", Target::Pdf));
        let word = Tools {
            word: true,
            ..Tools::default()
        };
        assert!(word.can("doc", Target::Modern));
        assert!(!word.can("xlsx", Target::Pdf), "Excel files need Excel");
        assert_eq!(
            missing(App::PowerPoint, Target::Pdf),
            "PowerPoint files need Microsoft PowerPoint or the free LibreOffice to convert. Install either one, then try again."
        );
    }
}
