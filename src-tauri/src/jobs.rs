//! Runs one of Windows' own command-line tools (DISM, sfc, netsh, ipconfig, pnputil, and
//! winget) without a window, reporting its progress and keeping what it says.
//!
//! Only `features.rs`, `repair.rs`, `drivers.rs` and `winget.rs` start tools. Commands come
//! from fixed lists; the one thing the UI chooses is an app's winget id, which `winget.rs`
//! accepts only from its own catalogue or from the updates winget itself listed. What a tool
//! says is in the language Windows uses, so Sift shows it as is rather than reading meaning
//! into it; only percentages are picked out.

use serde::Serialize;

/// How a tool writes when its output isn't a console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// The console's code page (DISM, netsh, ipconfig).
    Oem,
    /// UTF-16 (sfc).
    Utf16,
    /// UTF-8 (winget).
    Utf8,
}

#[derive(Debug, Clone, Copy)]
pub struct Tool {
    /// The program's file name in System32.
    pub program: &'static str,
    pub encoding: Encoding,
}

pub const DISM: Tool = Tool { program: "Dism.exe", encoding: Encoding::Oem };
pub const SFC: Tool = Tool { program: "sfc.exe", encoding: Encoding::Utf16 };
pub const NETSH: Tool = Tool { program: "netsh.exe", encoding: Encoding::Oem };
pub const PNPUTIL: Tool = Tool { program: "pnputil.exe", encoding: Encoding::Oem };
pub const IPCONFIG: Tool = Tool { program: "ipconfig.exe", encoding: Encoding::Oem };

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    /// 0 to 100.
    pub percent: f32,
}

#[derive(Debug, Clone)]
pub struct Finished {
    pub code: i32,
    /// What it said after its progress ended, or everything if it showed none.
    pub summary: Vec<String>,
}

/// The percentage in a progress line, such as "[====  20.0%  ]" or "Verification 5% complete."
pub fn percent(line: &str) -> Option<f32> {
    let before = line[..line.rfind('%')?].trim_end();
    let start = before.rfind(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
    let n: f32 = before[start..].replace(',', ".").parse().ok()?;
    (0.0..=100.0).contains(&n).then_some(n)
}

const MAX_LINES: usize = 200;

/// Splits output into lines as it arrives. Progress is redrawn with a bare carriage return,
/// so that ends a line too.
struct Lines {
    encoding: Encoding,
    pending: Vec<u8>,
    kept: Vec<String>,
}

impl Lines {
    fn new(encoding: Encoding) -> Self {
        Lines { encoding, pending: Vec::new(), kept: Vec::new() }
    }

    fn decode(&self, bytes: &[u8]) -> String {
        match self.encoding {
            Encoding::Oem => oem(bytes),
            Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Encoding::Utf16 => String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        }
    }

    /// Take a line. Returns its percentage; other text is kept.
    fn line(&mut self, bytes: &[u8]) -> Option<f32> {
        let text = self.decode(bytes);
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{feff}');
        if let Some(p) = percent(text) {
            // What came before the progress was a heading: only the outcome is kept.
            self.kept.clear();
            return Some(p);
        }
        if !text.is_empty() && self.kept.len() < MAX_LINES {
            self.kept.push(text.to_string());
        }
        None
    }

    /// Add output; returns the latest percentage in it.
    fn feed(&mut self, bytes: &[u8]) -> Option<f32> {
        self.pending.extend_from_slice(bytes);
        let width = if self.encoding == Encoding::Utf16 { 2 } else { 1 };
        let mut latest = None;
        let data = std::mem::take(&mut self.pending);
        let mut start = 0;
        for (i, unit) in data.chunks_exact(width).enumerate() {
            let ends = matches!(unit[0], b'\r' | b'\n') && unit.get(1).is_none_or(|&hi| hi == 0);
            if ends {
                latest = self.line(&data[start..i * width]).or(latest);
                start = (i + 1) * width;
            }
        }
        self.pending = data[start..].to_vec();
        // A progress line is only ended by the next one.
        percent(&self.decode(&self.pending)).or(latest)
    }

    fn finish(mut self) -> Vec<String> {
        let rest = std::mem::take(&mut self.pending);
        self.line(&rest);
        self.kept
    }
}

#[cfg(windows)]
fn oem(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    if bytes.is_empty() {
        return String::new();
    }
    // Never more UTF-16 units than bytes.
    let mut out = vec![0u16; bytes.len()];
    // SAFETY: both buffers are valid for the lengths passed.
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, out.as_mut_ptr(), out.len() as i32) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

#[cfg(not(windows))]
fn oem(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Run a tool from System32 to its end.
#[cfg(windows)]
pub fn run(tool: Tool, args: &[&str], on_progress: &mut dyn FnMut(JobProgress)) -> crate::error::AppResult<Finished> {
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
    run_program(&system.join(tool.program), tool.encoding, args, on_progress)
}

/// Run a program by its full path to its end.
#[cfg(windows)]
pub fn run_program(program: &std::path::Path, encoding: Encoding, args: &[&str], on_progress: &mut dyn FnMut(JobProgress)) -> crate::error::AppResult<Finished> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let name = program.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
    tracing::info!(program = %name, ?args, "running a Windows tool");
    // All of these tools write their errors to standard output.
    let mut child = Command::new(program)
        .args(args)
        .current_dir(&system)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut lines = Lines::new(encoding);
    let mut last = -1.0f32;
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 4096];
        loop {
            match out.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Some(p) = lines.feed(&buf[..n])
                        && p != last
                    {
                        last = p;
                        on_progress(JobProgress { percent: p });
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }
    let code = child.wait()?.code().unwrap_or(-1);
    let summary = lines.finish();
    tracing::info!(program = %name, code, summary = summary.join(" / "), "Windows tool finished");
    Ok(Finished { code, summary })
}

#[cfg(not(windows))]
pub fn run(_: Tool, _: &[&str], _: &mut dyn FnMut(JobProgress)) -> crate::error::AppResult<Finished> {
    Err(crate::error::AppError::InvalidInput("These tools exist only on Windows.".into()))
}

#[cfg(not(windows))]
pub fn run_program(_: &std::path::Path, _: Encoding, _: &[&str], _: &mut dyn FnMut(JobProgress)) -> crate::error::AppResult<Finished> {
    Err(crate::error::AppError::InvalidInput("These tools exist only on Windows.".into()))
}

/// Refuse before starting a tool that Windows would refuse anyway.
pub fn ensure_admin(what: &str) -> crate::error::AppResult<()> {
    if crate::platform::is_elevated() {
        return Ok(());
    }
    Err(crate::error::AppError::NeedsAdmin(format!("Windows only lets an administrator {what}. Sift isn't running as administrator.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn percentages() {
        assert_eq!(percent("[===========20.0%                          ]"), Some(20.0));
        assert_eq!(percent("Verification 5% complete."), Some(5.0));
        assert_eq!(percent("Überprüfung: 62,3 % abgeschlossen"), Some(62.3));
        assert_eq!(percent("é7%"), Some(7.0));
        for none in ["", "%", "100", "a%", "250%", "The operation completed successfully."] {
            assert_eq!(percent(none), None, "{none}");
        }
    }

    #[test]
    fn dism_output_in_pieces() {
        let text = "\r\nDeployment Image Servicing and Management tool\r\nVersion: 10.0\r\n\r\nEnabling feature(s)\r\n\r[=  10.0%  ] \r[== 100.0% ==] \r\nThe operation completed successfully.\r\n";
        for size in [1, 3, 7, 4096] {
            let mut l = Lines::new(Encoding::Oem);
            let seen: Vec<f32> = text.as_bytes().chunks(size).filter_map(|c| l.feed(c)).collect();
            assert_eq!(seen.last(), Some(&100.0));
            assert_eq!(l.finish(), ["The operation completed successfully."], "in pieces of {size}");
        }
    }

    #[test]
    fn sfc_output_in_pieces() {
        let data = utf16("\r\r\nBeginning system scan.\r\r\n\rVerification 5% complete.\rVerification 100% complete.\r\r\n\r\r\nNo violations — fine.\r\r\n");
        for size in [1, 3, 4096] {
            let mut l = Lines::new(Encoding::Utf16);
            for c in data.chunks(size) {
                l.feed(c);
            }
            assert_eq!(l.finish(), ["No violations — fine."], "in pieces of {size}");
        }
    }

    #[test]
    fn keeps_everything_without_progress() {
        let mut l = Lines::new(Encoding::Oem);
        l.feed(b"Error: 740\r\n\r\nElevated permissions are required.");
        assert_eq!(l.finish(), ["Error: 740", "Elevated permissions are required."]);
    }

    /// sfc and DISM only explain themselves here, but it shows they start, how they write
    /// and that exit codes arrive.
    #[cfg(windows)]
    #[test]
    fn runs_real_tools() {
        let sfc = run(SFC, &["/?"], &mut |_| {}).unwrap();
        assert!(!sfc.summary.is_empty() && sfc.summary.iter().all(|l| !l.contains('\0')), "{sfc:?}");
        // Without administrator rights DISM refuses even to show its help.
        let dism = run(DISM, &["/English", "/?"], &mut |_| {}).unwrap();
        if crate::platform::is_elevated() {
            assert!(dism.summary.iter().any(|l| l.contains("Deployment Image")), "{dism:?}");
        } else {
            assert_eq!((dism.code, dism.summary[0].as_str()), (740, "Error: 740"));
        }
    }
}
