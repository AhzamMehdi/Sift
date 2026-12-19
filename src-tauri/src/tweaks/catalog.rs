//! The tweaks Sift offers. Each is one or more registry settings that Windows itself reads:
//! the value that turns the tweak on, and Windows' default, which turning it off puts back
//! (`None`: no value, so Windows uses its built-in default).
//!
//! Only settings Windows documents or that its own Settings pages write are listed. Tweaks
//! that would change Windows' own services or scheduled tasks are left out: Sift treats
//! those as Protected.

use super::{Applies, Def, Group, Hive, Setting, Val};
use crate::safety::SafetyLevel::{Review, Safe};

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const CONTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// Windows 11's first build, and later feature updates' builds.
pub(super) const WIN11: u32 = 22_000;
const WIN11_22H2: u32 = 22_621;
const WIN11_23H2: u32 = 22_631;
const WIN11_24H2: u32 = 26_100;

const fn user(key: &'static str, name: &'static str, on: Val, off: Option<Val>) -> Setting {
    Setting::Value { hive: Hive::User, key, name, on, off }
}

const fn machine(key: &'static str, name: &'static str, on: Val, off: Option<Val>) -> Setting {
    Setting::Value { hive: Hive::Machine, key, name, on, off }
}

const fn d(n: u32) -> Val {
    Val::Dword(n)
}

const fn t(s: &'static str) -> Val {
    Val::Text(s)
}

/// Review reason shared by policies that apply to every account.
const POLICY: &str = "A policy for every account on this PC. Settings will say that some settings are managed by your organization.";

pub static CATALOG: &[Def] = &[
    // ------------------------------------------------------------ File Explorer
    Def {
        id: "show-extensions",
        group: Group::Explorer,
        name: "Show file name extensions",
        description: "File Explorer shows the end of every file name, such as .exe or .pdf, so you can tell what a file really is.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(ADVANCED, "HideFileExt", d(0), Some(d(1)))],
    },
    Def {
        id: "show-hidden",
        group: Group::Explorer,
        name: "Show hidden files and folders",
        description: "File Explorer shows files and folders marked as hidden. Windows' protected system files stay hidden.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(ADVANCED, "Hidden", d(1), Some(d(2)))],
    },
    Def {
        id: "open-this-pc",
        group: Group::Explorer,
        name: "Open File Explorer to This PC",
        description: "File Explorer opens on This PC, with your drives, instead of Home.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(ADVANCED, "LaunchTo", d(1), None)],
    },
    Def {
        id: "compact-view",
        group: Group::Explorer,
        name: "Compact view",
        description: "File Explorer puts less space between files and folders, as Windows 10 does.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: WIN11,
        settings: &[user(ADVANCED, "UseCompactMode", d(1), None)],
    },
    Def {
        id: "full-context-menu",
        group: Group::Explorer,
        name: "Full right-click menu",
        description: "Right-clicking a file or folder shows the full menu straight away, without Show more options.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: WIN11,
        settings: &[Setting::Key {
            hive: Hive::User,
            key: r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}",
            sub: "InprocServer32",
            on: Val::Text(""),
        }],
    },
    // ------------------------------------------------------------ Taskbar and Start
    Def {
        id: "taskbar-left",
        group: Group::Taskbar,
        name: "Taskbar icons on the left",
        description: "The Start button and taskbar icons sit on the left, as in Windows 10, instead of in the middle.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: WIN11,
        settings: &[user(ADVANCED, "TaskbarAl", d(0), None)],
    },
    Def {
        id: "hide-search",
        group: Group::Taskbar,
        name: "Hide search on the taskbar",
        description: "Removes the search box or button from the taskbar. To search, press the Windows key and start typing.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(r"Software\Microsoft\Windows\CurrentVersion\Search", "SearchboxTaskbarMode", d(0), None)],
    },
    Def {
        id: "hide-task-view",
        group: Group::Taskbar,
        name: "Hide the Task view button",
        description: "Removes the Task view button from the taskbar. Windows+Tab still opens Task view.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(ADVANCED, "ShowTaskViewButton", d(0), None)],
    },
    Def {
        id: "end-task",
        group: Group::Taskbar,
        name: "End task on the taskbar",
        description: "Right-clicking an app on the taskbar offers End task, to close an app that has stopped responding.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: WIN11_23H2,
        settings: &[user(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask", d(1), None)],
    },
    Def {
        id: "no-web-search",
        group: Group::Taskbar,
        name: "No web results in search",
        description: "Searching from Start or the taskbar looks only on this PC, without Bing results or web suggestions.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(r"Software\Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", d(1), None)],
    },
    Def {
        id: "start-no-recommendations",
        group: Group::Taskbar,
        name: "No recommendations in Start",
        description: "Start's Recommended section stops suggesting tips, shortcuts and new apps.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: WIN11_22H2,
        settings: &[user(ADVANCED, "Start_IrisRecommendations", d(0), None)],
    },
    Def {
        id: "widgets-off",
        group: Group::Taskbar,
        name: "Turn off Widgets",
        description: "Removes Widgets (news, weather and more) from the taskbar and turns off Windows+W, for every account on this PC.",
        level: Review,
        reason: Some(POLICY),
        applies: Applies::SignOut,
        min_build: WIN11,
        settings: &[machine(r"SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests", d(0), None)],
    },
    // ------------------------------------------------------------ Appearance
    Def {
        id: "dark-mode",
        group: Group::Appearance,
        name: "Dark mode",
        description: "Windows, and apps that follow its colours, use dark colours.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(PERSONALIZE, "AppsUseLightTheme", d(0), Some(d(1))), user(PERSONALIZE, "SystemUsesLightTheme", d(0), Some(d(1)))],
    },
    Def {
        id: "no-transparency",
        group: Group::Appearance,
        name: "Turn off transparency",
        description: "Start, the taskbar and windows use solid colours instead of see-through ones.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(PERSONALIZE, "EnableTransparency", d(0), Some(d(1)))],
    },
    // ------------------------------------------------------------ Keyboard and mouse
    Def {
        id: "num-lock",
        group: Group::Input,
        name: "Num Lock on when you sign in",
        description: "The number keys on the keypad work straight away after you sign in.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[user(r"Control Panel\Keyboard", "InitialKeyboardIndicators", t("2"), Some(t("0")))],
    },
    Def {
        id: "no-sticky-keys-prompt",
        group: Group::Input,
        name: "No Sticky Keys prompt",
        description: "Pressing Shift five times no longer asks whether to turn on Sticky Keys. You can still turn Sticky Keys on in Settings > Accessibility.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[user(r"Control Panel\Accessibility\StickyKeys", "Flags", t("506"), Some(t("510")))],
    },
    Def {
        id: "no-mouse-acceleration",
        group: Group::Input,
        name: "Turn off mouse acceleration",
        description: "The pointer moves the same distance for the same hand movement, however fast you move the mouse (Enhance pointer precision off). Many players prefer it.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[
            user(r"Control Panel\Mouse", "MouseSpeed", t("0"), Some(t("1"))),
            user(r"Control Panel\Mouse", "MouseThreshold1", t("0"), Some(t("6"))),
            user(r"Control Panel\Mouse", "MouseThreshold2", t("0"), Some(t("10"))),
        ],
    },
    // ------------------------------------------------------------ Privacy
    Def {
        id: "no-recent-files",
        group: Group::Privacy,
        name: "Don't show recently used files",
        description: "Start, Jump Lists and File Explorer's Home stop listing files you opened recently.",
        level: Safe,
        reason: None,
        applies: Applies::Explorer,
        min_build: 0,
        settings: &[user(ADVANCED, "Start_TrackDocs", d(0), None), user(r"Software\Microsoft\Windows\CurrentVersion\Explorer", "ShowRecent", d(0), None)],
    },
    Def {
        id: "advertising-id-off",
        group: Group::Privacy,
        name: "Turn off the advertising ID",
        description: "Apps can't use your advertising ID to show you personalised ads.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", d(0), Some(d(1)))],
    },
    Def {
        id: "tailored-experiences-off",
        group: Group::Privacy,
        name: "Turn off tailored experiences",
        description: "Microsoft doesn't use your diagnostic data to personalise tips, ads and recommendations.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", d(0), Some(d(1)))],
    },
    Def {
        id: "tips-off",
        group: Group::Privacy,
        name: "Turn off tips and suggestions",
        description: "Windows stops showing suggested content in Settings, suggestions in Start, and tips while you use Windows.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[
            user(CONTENT, "SubscribedContent-338388Enabled", d(0), Some(d(1))),
            user(CONTENT, "SubscribedContent-338389Enabled", d(0), Some(d(1))),
            user(CONTENT, "SubscribedContent-353694Enabled", d(0), Some(d(1))),
            user(CONTENT, "SubscribedContent-353696Enabled", d(0), Some(d(1))),
            user(CONTENT, "SystemPaneSuggestionsEnabled", d(0), Some(d(1))),
        ],
    },
    Def {
        id: "no-suggested-apps",
        group: Group::Privacy,
        name: "Don't install suggested apps",
        description: "Windows stops installing apps it promotes, such as games pinned to Start, for your account. Apps already installed stay.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(CONTENT, "SilentInstalledAppsEnabled", d(0), Some(d(1)))],
    },
    Def {
        id: "lock-screen-tips-off",
        group: Group::Privacy,
        name: "No tips on the lock screen",
        description: "The lock screen stops showing fun facts, tips and promotions.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[
            user(CONTENT, "RotatingLockScreenOverlayEnabled", d(0), Some(d(1))),
            user(CONTENT, "SubscribedContent-338387Enabled", d(0), Some(d(1))),
        ],
    },
    Def {
        id: "no-feedback-requests",
        group: Group::Privacy,
        name: "Never ask for feedback",
        description: "Windows stops asking how it's doing.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[user(r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", d(0), None)],
    },
    Def {
        id: "required-diagnostics",
        group: Group::Privacy,
        name: "Send only required diagnostic data",
        description: "Windows sends Microsoft only the diagnostic data it needs to keep Windows secure and up to date, for every account on this PC.",
        level: Review,
        reason: Some("A policy for every account on this PC. Settings will say that some settings are managed by your organization, and Windows Insider builds need optional diagnostic data."),
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", d(1), None)],
    },
    Def {
        id: "activity-history-off",
        group: Group::Privacy,
        name: "Turn off activity history",
        description: "Windows stops keeping a history of the apps and files you use, for every account on this PC.",
        level: Review,
        reason: Some(POLICY),
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[
            machine(r"SOFTWARE\Policies\Microsoft\Windows\System", "EnableActivityFeed", d(0), None),
            machine(r"SOFTWARE\Policies\Microsoft\Windows\System", "PublishUserActivities", d(0), None),
            machine(r"SOFTWARE\Policies\Microsoft\Windows\System", "UploadUserActivities", d(0), None),
        ],
    },
    Def {
        id: "location-off",
        group: Group::Privacy,
        name: "Turn off location",
        description: "Windows and apps can't find out where this PC is, for every account on this PC.",
        level: Review,
        reason: Some("Automatic time zone, Find my device, weather and maps stop knowing where you are."),
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
            "Value",
            t("Deny"),
            Some(t("Allow")),
        )],
    },
    Def {
        id: "recall-snapshots-off",
        group: Group::Privacy,
        name: "Turn off Recall snapshots",
        description: "On Copilot+ PCs, Windows stops saving snapshots of your screen for Recall. Other PCs don't have Recall.",
        level: Review,
        reason: Some(POLICY),
        applies: Applies::Restart,
        min_build: WIN11_24H2,
        settings: &[machine(r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", d(1), None)],
    },
    Def {
        id: "dev-tools-telemetry-off",
        group: Group::Privacy,
        name: "Opt out of PowerShell 7 and .NET telemetry",
        description: "PowerShell 7 and the .NET command-line tools stop sending usage data to Microsoft. Programs started from now on see the change.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings: &[
            machine(ENVIRONMENT, "POWERSHELL_TELEMETRY_OPTOUT", t("1"), None),
            machine(ENVIRONMENT, "DOTNET_CLI_TELEMETRY_OPTOUT", t("1"), None),
        ],
    },
    // ------------------------------------------------------------ Performance
    Def {
        id: "game-capture-off",
        group: Group::Performance,
        name: "Turn off game capture",
        description: "Game Bar stops capturing gameplay in the background, which can cost a little performance. Turn this off again to record clips.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[
            user(r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", d(0), None),
            user(r"System\GameConfigStore", "GameDVR_Enabled", d(0), Some(d(1))),
        ],
    },
    Def {
        id: "faster-menus",
        group: Group::Performance,
        name: "Open menus faster",
        description: "Menus that open when you point at them, such as Send to, open after a shorter wait.",
        level: Safe,
        reason: None,
        applies: Applies::SignOut,
        min_build: 0,
        settings: &[user(r"Control Panel\Desktop", "MenuShowDelay", t("100"), Some(t("400")))],
    },
    // ------------------------------------------------------------ System
    Def {
        id: "verbose-status",
        group: Group::System,
        name: "Detailed startup and shutdown messages",
        description: "The startup, sign-in and shutdown screens say what Windows is doing, such as which services are starting, instead of only Please wait.",
        level: Safe,
        reason: None,
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System", "VerboseStatus", d(1), None)],
    },
    Def {
        id: "crash-details",
        group: Group::System,
        name: "Details on the blue error screen",
        description: "If Windows stops with an error, the blue screen shows the technical details as well as the stop code.",
        level: Safe,
        reason: None,
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(r"SYSTEM\CurrentControlSet\Control\CrashControl", "DisplayParameters", d(1), None)],
    },
    Def {
        id: "long-paths",
        group: Group::System,
        name: "Allow long file paths",
        description: "Programs that support it can use file paths longer than 260 characters. Programs that don't are unaffected.",
        level: Safe,
        reason: None,
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(r"SYSTEM\CurrentControlSet\Control\FileSystem", "LongPathsEnabled", d(1), Some(d(0)))],
    },
    Def {
        id: "fast-startup-off",
        group: Group::System,
        name: "Turn off fast startup",
        description: "Shut down turns the PC fully off instead of saving part of Windows to disk. Starting from off takes a little longer, but it can fix problems with drivers, updates and dual-booting.",
        level: Review,
        reason: Some("For every account on this PC. Starting the PC from off takes a little longer."),
        applies: Applies::Restart,
        min_build: 0,
        settings: &[machine(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled", d(0), Some(d(1)))],
    },
];
