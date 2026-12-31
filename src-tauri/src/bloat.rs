//! Apps that come with Windows or a new PC and that many people never open (PC Setup >
//! Bloatware).
//!
//! Only packaged (Microsoft Store) apps from a fixed list, and only for the current account:
//! removing one is what Settings > Apps does, and it can be installed again from the Store.
//! Its data goes with it. `packages::classify` has the last word, so nothing it rates
//! Protected is ever listed or removed. Desktop apps a PC maker added have uninstallers of
//! their own, with windows to click through; those are in Installed Apps.

use serde::Serialize;

use crate::apps::InstalledApp;
use crate::error::{AppError, AppResult};
use crate::packages;
use crate::safety::SafetyLevel;

struct Bloat {
    /// The package's identity name; one ending in `.` is a prefix.
    name: &'static str,
    about: &'static str,
    /// Ticked to begin with. Not for apps people do use, or keep things in.
    recommended: bool,
}

const fn rarely(name: &'static str, about: &'static str) -> Bloat {
    Bloat { name, about, recommended: true }
}
const fn maybe(name: &'static str, about: &'static str) -> Bloat {
    Bloat { name, about, recommended: false }
}

// Not here on purpose: Microsoft.Windows.DevHome. It was the Dev Home app, but newer Windows
// uses the same package for Settings' advanced page.
const LIST: &[Bloat] = &[
    rarely("Microsoft.BingNews", "News headlines from MSN."),
    rarely("Microsoft.BingFinance", "Stock prices from MSN."),
    rarely("Microsoft.BingSports", "Sports news from MSN."),
    rarely("Microsoft.GetHelp", "Microsoft's support chat."),
    rarely("Microsoft.Getstarted", "Tips for using Windows."),
    rarely("Microsoft.WindowsFeedbackHub", "Sends feedback about Windows to Microsoft."),
    rarely("Microsoft.MixedReality.Portal", "For Windows Mixed Reality headsets, which Microsoft no longer supports."),
    rarely("Microsoft.3DBuilder", "Views and prints 3D models. No longer updated."),
    rarely("Microsoft.Microsoft3DViewer", "Views 3D models."),
    rarely("Microsoft.Print3D", "Prints 3D models. No longer updated."),
    rarely("Microsoft.549981C3F5F10", "Cortana, which Microsoft has retired."),
    rarely("Microsoft.SkypeApp", "Skype, which Microsoft has retired."),
    rarely("Microsoft.People", "The old contacts app."),
    rarely("Microsoft.OneConnect", "Mobile data plans."),
    rarely("king.com.", "A game that comes with some PCs, such as Candy Crush."),
    rarely("Disney.37853FC22B2CE", "The Disney+ app."),
    rarely("AmazonVideo.PrimeVideo", "The Prime Video app."),
    rarely("BytedancePte.Ltd.TikTok", "The TikTok app."),
    rarely("Facebook.Facebook", "The Facebook app."),
    rarely("Facebook.InstagramBeta", "The Instagram app."),
    rarely("7EE7776C.LinkedInforWindows", "The LinkedIn app."),
    maybe("Microsoft.BingWeather", "Weather from MSN."),
    maybe("Microsoft.BingSearch", "Web results from Bing in Windows' search."),
    maybe("Microsoft.MicrosoftOfficeHub", "Opens Microsoft 365 and Copilot on the web. Not Word or Excel themselves."),
    maybe("Microsoft.Copilot", "Microsoft's AI assistant."),
    maybe("Microsoft.MicrosoftSolitaireCollection", "Solitaire and other card games. Progress kept only on this PC is lost."),
    maybe("Microsoft.WindowsMaps", "Maps, with the offline maps you downloaded."),
    maybe("Microsoft.ZuneVideo", "Movies & TV: plays videos, and films bought from Microsoft."),
    maybe("Clipchamp.Clipchamp", "Microsoft's video editor. Projects kept only on this PC are lost."),
    maybe("Microsoft.PowerAutomateDesktop", "Automates tasks on the desktop."),
    maybe("Microsoft.Whiteboard", "A shared drawing board."),
    maybe("Microsoft.Todos", "Microsoft To Do: lists and reminders."),
    maybe("Microsoft.YourPhone", "Phone Link: your phone's messages, calls and photos on the PC."),
    maybe("Microsoft.GamingApp", "The Xbox app. PC Game Pass games need it."),
    maybe("Microsoft.OutlookForWindows", "The new Outlook, for mail and calendar."),
    maybe("microsoft.windowscommunicationsapps", "The old Mail and Calendar apps."),
    maybe("MicrosoftTeams", "The old personal Teams app."),
    maybe("MSTeams", "Microsoft Teams, for work and personal calls."),
    maybe("MicrosoftCorporationII.QuickAssist", "Lets someone you trust help you over the internet."),
    maybe("MicrosoftCorporationII.MicrosoftFamily", "Microsoft's parental controls."),
    maybe("Microsoft.MicrosoftPCManager", "Microsoft's own PC cleaner."),
    maybe("SpotifyAB.SpotifyMusic", "The Spotify app."),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BloatItem {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub description: &'static str,
    pub recommended: bool,
    /// Bytes of the app itself.
    pub size: Option<u64>,
    /// Bytes of what you keep in it.
    pub data_size: Option<u64>,
}

/// The identity name in a package app id (`MSIX|Name_1.0_x64__publisher`).
fn identity(id: &str) -> Option<&str> {
    packages::full_name(id)?.split('_').next()
}

fn known(id: &str) -> Option<&'static Bloat> {
    let name = identity(id)?;
    LIST.iter().find(|b| {
        if b.name.ends_with('.') {
            name.get(..b.name.len()).is_some_and(|start| start.eq_ignore_ascii_case(b.name))
        } else {
            name.eq_ignore_ascii_case(b.name)
        }
    })
}

/// The list entry for an app Sift may remove here.
fn removable(app: &InstalledApp) -> Option<&'static Bloat> {
    if app.safety.level == SafetyLevel::Protected {
        return None;
    }
    known(&app.id)
}

pub type Sizes = std::sync::Mutex<std::collections::HashMap<String, u64>>;

pub fn list(sizes: &Sizes) -> Vec<BloatItem> {
    let mut apps: Vec<InstalledApp> = packages::list().into_iter().filter(|a| removable(a).is_some()).collect();
    packages::measure(&mut apps, sizes);
    let mut out: Vec<BloatItem> = apps
        .into_iter()
        .filter_map(|a| {
            let b = removable(&a)?;
            Some(BloatItem {
                id: a.id,
                name: a.name,
                publisher: a.publisher.unwrap_or_default(),
                description: b.about,
                recommended: b.recommended,
                size: a.measured_size,
                data_size: a.data_size,
            })
        })
        .collect();
    out.sort_by(|a, b| b.recommended.cmp(&a.recommended).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Remove one of these apps for the current account. Returns it as it was, for the removal
/// log, with what Windows said.
pub fn remove(id: &str, sizes: &Sizes) -> AppResult<(InstalledApp, Result<(), String>)> {
    if known(id).is_none() {
        return Err(AppError::InvalidInput("That app isn't one PC Setup removes. Use Installed Apps instead.".into()));
    }
    let app = packages::find(id).ok_or_else(|| AppError::InvalidInput("This app is no longer installed.".into()))?;
    if removable(&app).is_none() {
        return Err(AppError::InvalidInput(format!("{} is rated Protected, so Sift doesn't remove it. {}", app.name, app.safety.reason)));
    }
    let mut one = [app];
    packages::measure(&mut one, sizes);
    let [app] = one;
    let full_name = packages::full_name(id).unwrap_or_default();
    tracing::info!(app = %app.name, full_name, "removing package");
    let said = match packages::remove(full_name) {
        Ok(()) if packages::still_installed(id) => Err("Windows didn't remove it.".into()),
        said => said,
    };
    Ok((app, said))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_whole_names() {
        let id = |name: &str| format!("MSIX|{name}_1.0.0.0_x64__8wekyb3d8bbwe");
        assert!(known(&id("Microsoft.BingNews")).is_some());
        assert!(known(&id("microsoft.bingnews")).is_some());
        assert!(known(&id("king.com.CandyCrushSaga")).is_some());
        for no in ["Microsoft.BingNewsReader", "Microsoft.WindowsStore", "Microsoft.WindowsCalculator", "Microsoft.Windows.DevHome", "king.community", "NotMicrosoft.BingNews"] {
            assert!(known(&id(no)).is_none(), "{no}");
        }
        assert!(known("HKLM|64|Microsoft.BingNews").is_none());
        assert!(known("").is_none());
    }

    #[test]
    fn list_is_sound() {
        for (i, b) in LIST.iter().enumerate() {
            assert!(b.about.ends_with('.'), "{}", b.name);
            assert!(LIST[..i].iter().all(|x| !x.name.eq_ignore_ascii_case(b.name)), "{} is listed twice", b.name);
        }
    }

    #[cfg(windows)]
    #[test]
    fn this_pc() {
        let sizes = Sizes::default();
        let apps = list(&sizes);
        for a in &apps {
            println!("{} {:<30} {:?} {:?}", if a.recommended { "x" } else { " " }, a.name, a.size, a.data_size);
        }
        assert!(apps.iter().all(|a| known(&a.id).is_some()));
        // Refused before Windows is asked anything.
        assert!(remove("MSIX|Microsoft.WindowsStore_1.0_x64__8wekyb3d8bbwe", &sizes).is_err());
        assert!(remove("MSIX|Microsoft.BingNews_0.0.0.1_x64__sift", &sizes).is_err());
    }
}
