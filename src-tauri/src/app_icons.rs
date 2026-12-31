//! Icons for installed apps that don't register one in the Uninstall key: from Windows
//! Installer, or from the app's Start menu shortcut.

#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::path::{Path, PathBuf};

#[cfg(windows)]
use crate::apps::InstalledApp;
#[cfg(windows)]
use crate::winreg::{Hive, Key, View};

/// Fill in `found_icon` for the apps without an icon of their own.
#[cfg(windows)]
pub fn find(apps: &mut [InstalledApp]) {
    let mut shortcuts: Option<HashMap<String, PathBuf>> = None;
    for a in apps.iter_mut().filter(|a| a.display_icon.is_none() && a.hidden_reason.is_none()) {
        let key = a.id.rsplit('|').next().unwrap_or_default();
        a.found_icon = installer_icon(key).or_else(|| {
            let all = shortcuts.get_or_insert_with(start_menu);
            let lnk = std::fs::read(all.get(&plain(&a.name))?).ok()?;
            let (target, _) = crate::startup::parse_lnk(&lnk)?;
            on_this_pc(&target).then_some(target)
        });
    }
}

/// The icon Windows Installer keeps for a product (`{GUID}` as in the Uninstall key).
#[cfg(windows)]
fn installer_icon(product: &str) -> Option<String> {
    let packed = packed_guid(product)?;
    let places = [(Hive::LocalMachine, r"SOFTWARE\Classes\Installer\Products"), (Hive::CurrentUser, r"SOFTWARE\Microsoft\Installer\Products")];
    places
        .iter()
        .find_map(|(hive, path)| Key::open(*hive, &format!(r"{path}\{packed}"), View::Native)?.string("ProductIcon"))
        .filter(|p| on_this_pc(p))
}

/// Shortcuts in the Start menu, by plain name. The user's own win over everyone's.
#[cfg(windows)]
fn start_menu() -> HashMap<String, PathBuf> {
    let mut found = HashMap::new();
    for base in ["ProgramData", "APPDATA"] {
        if let Some(dir) = std::env::var_os(base) {
            collect(&Path::new(&dir).join(r"Microsoft\Windows\Start Menu\Programs"), 3, &mut found);
        }
    }
    found
}

#[cfg(windows)]
fn collect(dir: &Path, depth: u32, found: &mut HashMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        // file_type doesn't follow links, so a link to a folder isn't entered.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            collect(&path, depth - 1, found);
        } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            if let Some(stem) = path.file_stem() {
                found.insert(plain(&stem.to_string_lossy()), path);
            }
        }
    }
}

/// A file on a drive letter: showing a list must never reach out to a network address.
fn on_this_pc(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// A name without what differs between an app and its shortcut: "Blender 5.3" is "blender",
/// "Tool (64-bit)" is "tool".
fn plain(name: &str) -> String {
    let name = name.split(" (").next().unwrap_or(name).to_lowercase();
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit() || c == '.')) {
        words.pop();
    }
    words.join(" ")
}

/// A product code the way Windows Installer writes it in the registry: the first three
/// parts reversed, the rest with each pair of digits swapped.
fn packed_guid(guid: &str) -> Option<String> {
    let inner = guid.strip_prefix('{')?.strip_suffix('}')?;
    let parts: Vec<&str> = inner.split('-').collect();
    if parts.iter().map(|p| p.len()).ne([8, 4, 4, 4, 12]) || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit())) {
        return None;
    }
    let mut out: String = parts[..3].iter().flat_map(|p| p.chars().rev()).collect();
    for p in &parts[3..] {
        for pair in p.as_bytes().chunks(2) {
            out.push(pair[1] as char);
            out.push(pair[0] as char);
        }
    }
    Some(out.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_codes_pack() {
        assert_eq!(packed_guid("{34499F1F-2970-4D10-9161-55FB08B9FE2D}").as_deref(), Some("F1F99443079201D4191655BF809BEFD2"));
        assert_eq!(packed_guid("Steam App 220"), None);
        assert_eq!(packed_guid(r"{34499F1F-2970-4D10-9161-55FB08B9\..}"), None);
    }

    #[test]
    fn names_match_their_shortcuts() {
        assert_eq!(plain("Blender 5.3"), plain("Blender"));
        assert_eq!(plain("Tool (64-bit)"), "tool");
        assert_ne!(plain("Git"), plain("GitHub Desktop"));
        assert_eq!(plain("2048"), "2048");
    }

    #[test]
    fn network_paths_are_refused() {
        assert!(on_this_pc(r"C:\Program Files\App\app.exe"));
        assert!(!on_this_pc(r"\\server\share\app.exe"));
        assert!(!on_this_pc("app.exe"));
    }

    /// Reads this PC and changes nothing: `cargo test app_icons::tests::this_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn this_pc() {
        let start = std::time::Instant::now();
        let apps = crate::apps::desktop_apps();
        println!("read in {:?}", start.elapsed());
        for a in apps.iter().filter(|a| a.display_icon.is_none() && a.hidden_reason.is_none()) {
            println!("{:<60} {}", a.name, a.found_icon.as_deref().unwrap_or("-"));
        }
    }
}
