//! Settings model: categories and rows built from live system state.
//!
//! **Truthful-status rule:** a row may only show a value the system actually
//! reported. Features without a backend use [`RowKind::Soon`] and say
//! "Coming soon", never a made-up value. When you wire a new backend,
//! change the row kind here.
//!
//! **Copy rule:** labels, not sentences.
//! A subtitle is only shown when it carries state the user needs.

use crate::android::{AndroidStatus, SetupResult, SetupState};
use crate::apps::{AppEntry, AppSource};
use crate::audio::{ProfileSwitch, Sink, VolumeState};
use crate::bluetooth::{BluetoothStatus, Device};
use crate::display::{DisplayPrefs, Output};
use crate::flatpak::InstalledApp;
use crate::kdeconnect::KdeDevice;
use crate::net::NetStatus;
use crate::prefs::{self, UiPrefs};

/// Phone remote details published by `catostv-remoted`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteInfo {
    /// `http://192.168.1.20:8099`
    pub url: String,
    pub pin: String,
}

/// Live system facts, refreshed by the GUI off the UI thread.
/// `None` / empty means "not known yet / could not be read".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemSnapshot {
    /// `None`: no Wi-Fi adapter (or it could not be read).
    pub wifi_on: Option<bool>,
    pub net: Option<NetStatus>,
    /// VPN connections NetworkManager knows (Settings → Network, Quick
    /// settings).
    pub vpns: Vec<crate::vpn::Vpn>,
    pub bluetooth: BluetoothStatus,
    pub bt_devices: Vec<Device>,
    /// `bluetoothctl info` of the paired devices: connected?, kind (icon).
    pub bt_details: Vec<crate::bluetooth::DeviceInfo>,
    pub volume: Option<VolumeState>,
    /// Running inside the installed appliance session.
    pub appliance: bool,
    /// Connected displays (`wlr-randr`). Empty outside a wlroots session.
    pub outputs: Vec<Output>,
    /// Audio outputs (`wpctl status`).
    pub sinks: Vec<Sink>,
    /// An HDMI card profile that would make an HDMI output appear.
    pub hdmi_hint: Option<ProfileSwitch>,
    pub hdmi_profiles: Vec<ProfileSwitch>,
    pub keyboard_layout: String,
    pub android: AndroidStatus,
    /// Progress of the Android setup service, when it ran this boot.
    pub android_setup: Option<SetupState>,
    /// Settings → Android → Reset Android is running.
    pub android_repairing: bool,
    /// A requested Android restart is stopping and starting its container.
    pub android_restarting: bool,
    /// Google Play certification id (GApps image), once GMS created it.
    pub gsf_id: Option<String>,
    /// Which Android image the setup installed ("atv16-gapps", …).
    pub android_image: Option<String>,
    /// The setup's download so far: (megabytes done, megabytes total),
    /// read from its log while step 2 runs.
    pub android_download: Option<(u32, u32)>,
    /// Installed Flatpak apps (user + system).
    pub flatpaks: Vec<InstalledApp>,
    pub hidden_apps: Vec<AppView>,
    pub flatpak_available: bool,
    pub remote: Option<RemoteInfo>,
    /// KDE Connect devices (empty when kdeconnectd is not running).
    pub kde: Vec<KdeDevice>,
    pub cast_running: bool,
    /// This TV's IPv4 address on the LAN (System → About; SSH/remote).
    pub ip_address: Option<String>,
    /// Root filesystem `(available, total)` bytes.
    pub storage: Option<(u64, u64)>,
    /// The wired connection, if the TV has a port.
    pub ethernet: Option<crate::net::Ethernet>,
    /// Settings → Debug.
    pub debug: crate::debug::DebugStatus,
    /// Settings → Updates.
    pub updates: UpdatesView,
    /// Names of connected game controllers.
    pub controllers: Vec<String>,
}

/// An app plus its live state, as the shell sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppView {
    pub entry: AppEntry,
    pub installed: bool,
    pub running: bool,
}

/// System and Store update results, kept by the GUI across snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdatesView {
    pub checking: bool,
    pub check: Option<Result<crate::updates::Check, String>>,
    pub install: Option<crate::updates::InstallState>,
    pub apps_checking: bool,
    pub apps_check: Option<Result<Vec<crate::flatpak::AppUpdate>, String>>,
    pub apps_installing: bool,
    pub apps_result: Option<String>,
}

impl UpdatesView {
    pub fn app_updates(&self) -> &[crate::flatpak::AppUpdate] {
        self.apps_check
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(&[], Vec::as_slice)
    }

    pub fn app_status(&self) -> String {
        if self.apps_installing {
            return "Updating…".into();
        }
        if self.apps_checking {
            return "Checking…".into();
        }
        match &self.apps_check {
            Some(Err(error)) => error.clone(),
            Some(Ok(apps)) if !apps.is_empty() => format!(
                "{} update{} available",
                apps.len(),
                if apps.len() == 1 { "" } else { "s" }
            ),
            _ if self.apps_result.is_some() => self.apps_result.clone().unwrap_or_default(),
            Some(Ok(_)) => "Up to date".into(),
            None => String::new(),
        }
    }
}

/// Everything the shell state machine needs to read.
#[derive(Debug, Clone, Copy)]
pub struct ShellContext<'a> {
    pub apps: &'a [AppView],
    pub sys: &'a SystemSnapshot,
    pub prefs: &'a UiPrefs,
    pub display: &'a DisplayPrefs,
    /// Catfyn accounts and the Home "Continue watching" row.
    pub media: &'a crate::fin::Media,
}

impl ShellContext<'_> {
    /// Indices (into `apps`) of running apps, in registry order.
    pub fn running(&self) -> Vec<usize> {
        self.apps
            .iter()
            .enumerate()
            .filter(|(_, a)| a.running)
            .map(|(i, _)| i)
            .collect()
    }

    /// The preferred display while it is connected, with an enabled fallback.
    pub fn output(&self) -> Option<&Output> {
        self.video_outputs()
            .find(|o| o.name == self.display.primary)
            .or_else(|| self.video_outputs().next())
    }

    pub fn video_outputs(&self) -> impl Iterator<Item = &Output> {
        self.sys.outputs.iter().filter(|o| o.enabled)
    }

    /// The interface size to show and step from: the one just chosen (saved
    /// before the compositor reports it back) or what the output has now.
    /// Stepping from the reported value made quick presses repeat the same
    /// step.
    pub fn ui_scale(&self) -> Option<f32> {
        let out = self.output()?;
        Some(
            self.display
                .scale
                .filter(|_| self.display.output == out.name)
                .unwrap_or(out.scale),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Network,
    Bluetooth,
    Display,
    Sound,
    Customization,
    Apps,
    Android,
    Connect,
    Keys,
    System,
    Updates,
    Debug,
}

impl Category {
    pub const ALL: [Category; 12] = [
        Self::Network,
        Self::Bluetooth,
        Self::Display,
        Self::Sound,
        Self::Customization,
        Self::Apps,
        Self::Android,
        Self::Connect,
        Self::Keys,
        Self::System,
        Self::Updates,
        Self::Debug,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth",
            Self::Display => "Display",
            Self::Sound => "Sound",
            Self::Customization => "Customization",
            Self::Apps => "Apps",
            Self::Android => "Android",
            Self::Connect => "Cast & remote",
            Self::Keys => "Navigation & controllers",
            Self::System => "System",
            Self::Updates => "Updates",
            Self::Debug => "Debug",
        }
    }

    /// Icon keyword understood by the GUI icon painter.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Network => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Display => "display",
            Self::Sound => "speaker",
            Self::Customization => "palette",
            Self::Apps => "grid",
            Self::Android => "android",
            Self::Connect => "cast",
            Self::Keys => "keyboard",
            Self::System => "gear",
            Self::Updates => "download",
            Self::Debug => "lock",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowId {
    WifiRadio,
    NetworkStatus,
    /// Ethernet details and IP settings.
    Ethernet,
    /// The "Wi-Fi networks" heading above them.
    WifiHeading,
    /// A Wi-Fi network found nearby (index into the scan results).
    WifiNet(usize),
    /// The "VPN" heading on the Network page.
    VpnHeading,
    /// A VPN (index into `SystemSnapshot::vpns`): OK turns it on or off,
    /// holding OK opens its options.
    Vpn(usize),
    /// "Add a VPN" from a WireGuard or OpenVPN file.
    VpnAdd,
    BtRadio,
    BtDevice(usize),
    BtPair,
    Resolution,
    VideoOutput,
    Scale,
    PictureFit,
    AdaptiveSync,
    Hdr,
    Volume,
    Mute,
    AudioOutput,
    HdmiAudio,
    Accent,
    Language,
    Theme,
    ClockFormat,
    Screensaver,
    SaverPictures,
    HomeBackground,
    SaverMinutes,
    IpAddress,
    App(usize),
    /// Settings → Apps: filter the list.
    AppSearch,
    HiddenApps,
    AndroidState,
    AndroidSettings,
    AndroidSetup,
    /// After a failed setup: the same store again (Settings → Android).
    AndroidRetry,
    /// Before the setup: Google Play or Aurora Store.
    AndroidVariant,
    /// GApps: the id to register at google.com/android/uncertified.
    AndroidCertify,
    AndroidApk,
    AndroidRepair,
    AndroidRestart,
    AndroidStore,
    CastReceiver,
    PhoneRemote,
    /// Remote keys mapped to Quick Settings, Home, Back or an app.
    KeyMapper,
    KdeConnect,
    KdeDevice(usize),
    KeyGuide,
    KeyboardLayout,
    /// A wired / connected controller (index into `SystemSnapshot::controllers`).
    Controller(usize),
    /// Controller navigation: bind a button to this action.
    PadBind(crate::gamepad::PadOut),
    PadBindReset,
    PadNav,
    About,
    /// The running Linux kernel's version.
    Kernel,
    DebugSsh,
    HdmiProfiles,
    DebugLogin,
    DebugPassword,
    DebugRemoveOld,
    DebugRelay,
    DebugGpu,
    DebugBuild,
    RestartShell,
    Reboot,
    PowerOff,
    Storage,
    /// Settings → Updates.
    UpdateStatus,
    UpdateCheck,
    UpdateInstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// On/off; OK toggles. `None` = state unknown.
    Toggle(Option<bool>),
    /// 0–100; OK, then Left/Right adjust (OK or Back to finish).
    Slider(u8),
    /// A value picked with Left/Right after OK (interface size, clock...);
    /// a mouse click steps it on.
    Choice,
    /// OK does something (opens a panel, restarts, ...).
    Action,
    /// The main action of a page (e.g. "Pair a controller"): drawn as an
    /// accent button at the top; behaves like `Action`.
    Primary,
    /// Read-only information.
    Info,
    /// Not implemented yet. Shows "Coming soon".
    Soon,
    /// A heading between rows (title, and its status as the value); focus
    /// skips it.
    Heading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: RowId,
    pub title: String,
    pub subtitle: String,
    pub value: String,
    pub kind: RowKind,
    /// Greyed out: it only matters while another setting is on.
    pub disabled: bool,
    /// Something is under way (a spinner next to the toggle).
    pub busy: bool,
}

fn row(id: RowId, title: &str, subtitle: &str, value: impl Into<String>, kind: RowKind) -> Row {
    Row {
        id,
        title: title.into(),
        subtitle: subtitle.into(),
        value: value.into(),
        kind,
        disabled: false,
        busy: false,
    }
}

impl Row {
    fn disabled_if(mut self, off: bool) -> Self {
        self.disabled = off;
        self
    }
}

fn on_off(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "On",
        Some(false) => "Off",
        None => "-",
    }
}

/// Interface scale steps offered in Display → Interface size.
pub const SCALES: &[f32] = &[1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

/// Label for a scale (`1.25` → "125 %").
pub fn scale_label(scale: f32) -> String {
    format!("{} %", (scale * 100.0).round() as u32)
}

/// The scale `delta` steps away from `current` within [`SCALES`].
pub fn cycle_scale(current: f32, delta: i32) -> f32 {
    let i = SCALES
        .iter()
        .position(|s| (s - current).abs() < 0.01)
        .unwrap_or(0) as i32;
    SCALES[(i + delta).clamp(0, SCALES.len() as i32 - 1) as usize]
}

/// Apps lists longer than this get a search row.
pub const APP_SEARCH_FROM: usize = 8;

/// The Wi-Fi networks nearby, as Settings → Network rows under a
/// "Wi-Fi networks" heading that says what the search is doing. The list
/// refreshes by itself (the GUI searches again every 30 s).
pub fn wifi_rows(
    scan: &crate::installer::Scan<crate::net::WifiNetwork>,
    connecting: Option<&str>,
) -> Vec<Row> {
    use crate::installer::Scan;
    let nets = scan.items();
    let status = match scan {
        Scan::Busy if nets.is_empty() => "Looking…".to_string(),
        Scan::Failed(e) => e.clone(),
        Scan::Done(n) if n.is_empty() => "None found".to_string(),
        _ => String::new(),
    };
    let mut v = vec![row(
        RowId::WifiHeading,
        "Wi-Fi networks",
        "",
        status,
        RowKind::Heading,
    )];
    v.extend(nets.iter().enumerate().map(|(i, n)| {
        let state = if n.in_use {
            "Connected"
        } else if connecting == Some(n.ssid.as_str()) {
            "Connecting…"
        } else if n.secure {
            "Secured"
        } else {
            "Open network"
        };
        let signal = match n.signal {
            70.. => "Strong",
            40.. => "Good",
            _ => "Weak",
        };
        row(RowId::WifiNet(i), &n.ssid, state, signal, RowKind::Action)
    }));
    v
}

/// The VPN part of the Network page: a heading, each VPN with its switch
/// (`busy`: the one being turned on or off), and "Add a VPN".
pub fn vpn_rows(vpns: &[crate::vpn::Vpn], busy: Option<&str>) -> Vec<Row> {
    use crate::vpn::State;
    let on = vpns.iter().find(|v| v.on()).map(|v| v.name.clone());
    let mut v = vec![row(
        RowId::VpnHeading,
        "VPN",
        "",
        on.map_or(String::new(), |n| format!("On: {n}")),
        RowKind::Heading,
    )];
    v.extend(vpns.iter().enumerate().map(|(i, x)| {
        let turning = busy == Some(x.uuid.as_str()) || x.state == State::Connecting;
        let sub = match (turning, x.autoconnect) {
            (true, _) => "Connecting…".to_string(),
            (false, true) => format!("{} · Connects by itself", x.kind.label()),
            (false, false) => x.kind.label().to_string(),
        };
        let mut r = row(
            RowId::Vpn(i),
            &x.name,
            &sub,
            on_off(Some(x.on())),
            RowKind::Toggle(Some(x.on())),
        );
        r.busy = turning;
        r
    }));
    v.push(row(
        RowId::VpnAdd,
        "Add a VPN",
        "From a WireGuard or OpenVPN file",
        "",
        RowKind::Action,
    ));
    v
}

/// The running kernel ("7.2.9-arch1-1"), from /proc.
pub fn kernel_version() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "-".into())
}

pub fn rows(cat: Category, ctx: &ShellContext) -> Vec<Row> {
    rows_for(cat, ctx, "")
}

/// Like [`rows`], with Settings → Apps filtered by `apps_filter`
/// (case-insensitive, part of the name).
pub fn rows_for(cat: Category, ctx: &ShellContext, apps_filter: &str) -> Vec<Row> {
    let sys = ctx.sys;
    match cat {
        Category::Network => vec![
            match sys.wifi_on {
                Some(on) => row(
                    RowId::WifiRadio,
                    "Wi-Fi",
                    "",
                    on_off(Some(on)),
                    RowKind::Toggle(Some(on)),
                ),
                None => row(
                    RowId::WifiRadio,
                    "Wi-Fi",
                    "No Wi-Fi adapter",
                    "Unavailable",
                    RowKind::Info,
                ),
            },
            row(
                RowId::NetworkStatus,
                "Connection",
                match &sys.net {
                    Some(n) if n.online => "Online",
                    Some(_) => "Offline",
                    None => "",
                },
                sys.net
                    .as_ref()
                    .map(|n| n.summary())
                    .unwrap_or_else(|| "-".into()),
                RowKind::Info,
            ),
        ]
        .into_iter()
        .chain(sys.ethernet.as_ref().map(|e| {
            row(
                RowId::Ethernet,
                "Ethernet",
                if e.manual {
                    "Manual IP"
                } else {
                    "Automatic IP"
                },
                ethernet_summary(e),
                RowKind::Action,
            )
        }))
        .collect(),
        Category::Bluetooth => {
            let bt = sys.bluetooth;
            if !bt.available {
                return vec![row(
                    RowId::BtRadio,
                    "Bluetooth",
                    "No adapter found",
                    "Unavailable",
                    RowKind::Info,
                )];
            }
            let mut v = vec![row(
                RowId::BtRadio,
                "Bluetooth",
                "",
                on_off(Some(bt.powered)),
                RowKind::Toggle(Some(bt.powered)),
            )];
            v.push(row(
                RowId::BtPair,
                "Pair a new device",
                "",
                "",
                RowKind::Primary,
            ));
            for (i, d) in sys.bt_devices.iter().enumerate() {
                // Remotes and controllers are under Navigation & controllers.
                if crate::shell::bt_is_input(sys, &d.address) {
                    continue;
                }
                let connected = sys
                    .bt_details
                    .iter()
                    .any(|x| x.address == d.address && x.connected);
                let state = if connected {
                    crate::shell::bt_connected_label(sys, &d.address)
                } else if crate::shell::bt_unpaired(sys, &d.address) {
                    "Pair again".into()
                } else {
                    "Paired".into()
                };
                v.push(row(
                    RowId::BtDevice(i),
                    &d.name,
                    "",
                    &state,
                    RowKind::Action,
                ));
            }
            v
        }
        Category::Display => display_rows(ctx),
        Category::Sound => {
            let vol = sys.volume;
            let mut v = vec![
                match vol {
                    Some(v) => row(
                        RowId::Volume,
                        "Volume",
                        "",
                        format!("{}%", v.percent),
                        RowKind::Slider(v.percent),
                    ),
                    None => row(
                        RowId::Volume,
                        "Volume",
                        "Audio service not available",
                        "-",
                        RowKind::Info,
                    ),
                },
                row(
                    RowId::Mute,
                    "Mute",
                    "",
                    on_off(vol.map(|v| v.muted)),
                    RowKind::Toggle(vol.map(|v| v.muted)),
                ),
            ];
            let current = sys
                .sinks
                .iter()
                .find(|s| s.is_default)
                .map(|s| s.name.clone());
            if sys.sinks.is_empty() {
                v.push(row(RowId::AudioOutput, "Output", "", "-", RowKind::Info));
            } else {
                v.push(row(
                    RowId::AudioOutput,
                    "Output",
                    "",
                    current.unwrap_or_else(|| "Choose".into()),
                    RowKind::Action,
                ));
            }
            if let Some(h) = &sys.hdmi_hint {
                v.push(row(
                    RowId::HdmiAudio,
                    "Use TV speakers (HDMI)",
                    &h.profile_description,
                    "",
                    RowKind::Action,
                ));
            }
            if !sys.hdmi_profiles.is_empty() {
                v.push(row(
                    RowId::HdmiProfiles,
                    "HDMI audio format",
                    "",
                    sys.hdmi_profiles
                        .iter()
                        .find(|profile| profile.active)
                        .map_or("", |profile| &profile.profile_description),
                    RowKind::Action,
                ));
            }
            v
        }
        Category::Customization => vec![
            row(
                RowId::Theme,
                "Theme",
                "",
                ctx.prefs.theme.label(),
                RowKind::Choice,
            ),
            row(
                RowId::Accent,
                "Accent colour",
                "",
                prefs::accent_label(&ctx.prefs.accent),
                RowKind::Choice,
            ),
            row(
                RowId::Language,
                "Language",
                "",
                prefs::language_label(&ctx.prefs.lang),
                RowKind::Choice,
            ),
            row(
                RowId::ClockFormat,
                "Clock",
                "",
                if ctx.prefs.clock_24h {
                    "24-hour"
                } else {
                    "12-hour"
                },
                RowKind::Choice,
            ),
            row(
                RowId::HomeBackground,
                "Home background",
                "Behind Home and the other pages",
                crate::prefs::home_background_label(&ctx.prefs.home_background),
                RowKind::Choice,
            )
            .disabled_if(ctx.prefs.theme == prefs::Theme::Flat),
            row(
                RowId::Screensaver,
                "Screensaver",
                "Pictures, the time and the weather when the TV is idle. Off, the screen goes dark",
                on_off(Some(ctx.prefs.screensaver)),
                RowKind::Toggle(Some(ctx.prefs.screensaver)),
            ),
            row(
                RowId::SaverPictures,
                "Screensaver image type",
                "",
                crate::screensaver::Pictures::from_key(&ctx.prefs.saver_pictures).label(),
                RowKind::Choice,
            )
            .disabled_if(!ctx.prefs.screensaver),
            row(
                RowId::SaverMinutes,
                "Start after",
                "When the TV is idle this long",
                format!("{} min", ctx.prefs.saver_minutes),
                RowKind::Choice,
            )
            .disabled_if(!ctx.prefs.screensaver),
        ],
        Category::Apps => {
            let needle = apps_filter.trim().to_lowercase();
            let mut v: Vec<Row> = Vec::new();
            if ctx.apps.len() > APP_SEARCH_FROM || !needle.is_empty() {
                v.push(row(
                    RowId::AppSearch,
                    if needle.is_empty() {
                        "Search apps"
                    } else {
                        apps_filter.trim()
                    },
                    "",
                    "",
                    RowKind::Primary,
                ));
            }
            v.extend(
                ctx.apps
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| {
                        needle.is_empty() || a.entry.name.to_lowercase().contains(&needle)
                    })
                    .map(|(i, a)| {
                        // Open apps get a green dot on their tiles, not a label.
                        let state = if !a.installed {
                            "Not installed"
                        } else {
                            match a.entry.source {
                                AppSource::Flatpak { .. } => "Flatpak",
                                AppSource::Android { .. } => "Android",
                                AppSource::Configured => "",
                            }
                        };
                        row(RowId::App(i), &a.entry.name, "", state, RowKind::Action)
                    }),
            );
            if needle.is_empty() {
                v.push(row(
                    RowId::HiddenApps,
                    "Hidden apps",
                    "",
                    ctx.prefs.hidden_apps.len().to_string(),
                    RowKind::Action,
                ));
            }
            v
        }
        Category::Android => android_rows(ctx),
        Category::Connect => {
            let mut v = vec![
                row(
                    RowId::CastReceiver,
                    "Cast to this TV",
                    "DLNA and YouTube",
                    "",
                    RowKind::Toggle(Some(ctx.prefs.cast_enabled)),
                ),
                match &sys.remote {
                    Some(r) => row(
                        RowId::PhoneRemote,
                        "Phone remote",
                        &r.url,
                        format!("PIN {}", r.pin),
                        RowKind::Info,
                    ),
                    None => row(
                        RowId::PhoneRemote,
                        "Phone remote",
                        "",
                        "Not running",
                        RowKind::Info,
                    ),
                },
            ];
            if sys.kde.is_empty() {
                v.push(row(
                    RowId::KdeConnect,
                    "KDE Connect",
                    "Open KDE Connect on a phone on the same network",
                    "No devices",
                    RowKind::Info,
                ));
            }
            for (i, d) in sys.kde.iter().enumerate() {
                let state = if d.pair_requested_by_peer {
                    "Wants to pair"
                } else if d.paired && d.reachable {
                    "Connected"
                } else if d.paired {
                    "Not in range"
                } else {
                    "Not paired"
                };
                v.push(row(
                    RowId::KdeDevice(i),
                    &d.name,
                    "KDE Connect",
                    state,
                    RowKind::Action,
                ));
            }
            v
        }
        Category::Keys => {
            let mut v = vec![
                row(
                    RowId::BtPair,
                    "Pair a controller or remote",
                    "",
                    "",
                    RowKind::Primary,
                ),
                row(
                    RowId::KeyMapper,
                    "Key Mapper",
                    "",
                    match ctx.prefs.key_map.len() {
                        0 => String::new(),
                        n => n.to_string(),
                    },
                    RowKind::Action,
                ),
            ];
            let same = |a: &str, b: &str| a.contains(b) || b.contains(a);
            for (i, name) in sys.controllers.iter().enumerate() {
                v.push(row(
                    RowId::Controller(i),
                    name,
                    "",
                    if ctx.prefs.nintendo_for(name) {
                        "Nintendo"
                    } else {
                        "Xbox / PlayStation"
                    },
                    RowKind::Choice,
                ));
            }
            for (i, d) in sys.bt_devices.iter().enumerate() {
                let info = sys.bt_details.iter().find(|x| x.address == d.address);
                let input = info.is_some_and(|x| x.is_input());
                if !input || sys.controllers.iter().any(|c| same(c, &d.name)) {
                    continue;
                }
                let connected = info.is_some_and(|x| x.connected);
                v.push(row(
                    RowId::BtDevice(i),
                    &d.name,
                    "",
                    if connected {
                        "Connected"
                    } else if info.is_some_and(|x| !x.paired) {
                        "Pair again"
                    } else {
                        "Not connected"
                    },
                    RowKind::Action,
                ));
            }
            if !sys.controllers.is_empty() {
                v.push(row(
                    RowId::PadNav,
                    "Use controllers in CatosTV",
                    "",
                    on_off(Some(ctx.prefs.pad_nav)),
                    RowKind::Toggle(Some(ctx.prefs.pad_nav)),
                ));
                // Controller navigation: which button does what in
                // CatosTV's own screens; OK on a row, then press the button.
                // Directions come from the d-pad and sticks.
                for action in crate::gamepad::BINDABLE {
                    let value = match ctx.prefs.pad_binding(action.key()) {
                        Some(code) => crate::gamepad::button_name(code),
                        None => "Default".to_string(),
                    };
                    v.push(row(
                        RowId::PadBind(action),
                        &format!("Controller: {}", action.label()),
                        "",
                        value,
                        RowKind::Action,
                    ));
                }
                if !ctx.prefs.pad_bindings.is_empty() {
                    v.push(row(
                        RowId::PadBindReset,
                        "Reset controller buttons",
                        "",
                        "",
                        RowKind::Action,
                    ));
                }
            }
            v.push(row(RowId::KeyGuide, "Key guide", "", "", RowKind::Action));
            v.push(row(
                RowId::KeyboardLayout,
                "Keyboard layout",
                "",
                crate::keyboard::label(&sys.keyboard_layout),
                RowKind::Action,
            ));
            v
        }
        Category::System => vec![
            row(
                RowId::About,
                "CatosTV",
                "",
                format!("Version {}", crate::env::version()),
                RowKind::Info,
            ),
            row(
                RowId::Kernel,
                "Linux kernel",
                "",
                kernel_version(),
                RowKind::Info,
            ),
            row(
                RowId::IpAddress,
                "IP address",
                "",
                sys.ip_address
                    .clone()
                    .unwrap_or_else(|| "Not connected".into()),
                RowKind::Info,
            ),
            row(
                RowId::Storage,
                "Storage",
                "",
                match sys.storage {
                    Some((avail, total)) => {
                        format!("{} free of {}", human_bytes(avail), human_bytes(total))
                    }
                    None => "-".into(),
                },
                RowKind::Info,
            ),
            row(RowId::Reboot, "Restart", "", "", RowKind::Action),
            row(RowId::PowerOff, "Power off", "", "", RowKind::Action),
        ],
        Category::Updates => update_rows(sys),
        Category::Debug => debug_rows(sys),
    }
}

/// Settings → Updates (`crate::updates`).
fn update_rows(sys: &SystemSnapshot) -> Vec<Row> {
    use crate::updates::{Check, InstallState};
    let u = &sys.updates;
    let running = matches!(u.install, Some(InstallState::Running(_)));
    let status = match (&u.install, u.checking, &u.check) {
        (Some(InstallState::Running(d)), _, _) => format!("{d}…"),
        (Some(InstallState::Failed(r)), _, _) => format!("Update failed: {r}"),
        (_, true, _) => "Checking…".into(),
        (_, _, Some(Ok(Check::NotSetUp))) => "Updates aren't set up yet".into(),
        (_, _, Some(Ok(Check::UpToDate(_)))) => "Up to date".into(),
        (_, _, Some(Ok(Check::Available(m)))) => format!("Version {} is available", m.version),
        (_, _, Some(Err(e))) => e.clone(),
        _ => String::new(),
    };
    let mut v = vec![row(
        RowId::UpdateStatus,
        &format!("CatosTV {}", crate::env::version()),
        "",
        status,
        RowKind::Info,
    )];
    if let Some(Ok(Check::Available(m))) = &u.check
        && !running
    {
        v.push(row(
            RowId::UpdateInstall,
            &format!("Install version {}", m.version),
            "Waits until nothing is playing; the TV restarts its interface",
            "",
            RowKind::Primary,
        ));
    }
    if !running {
        v.push(row(
            RowId::UpdateCheck,
            "Check for updates",
            "",
            "",
            RowKind::Action,
        ));
    }

    v
}

/// "Connected · 192.168.1.88" / "No cable".
pub fn ethernet_summary(e: &crate::net::Ethernet) -> String {
    match (&e.address, e.connected) {
        (Some(a), true) => format!("Connected · {}", a.split('/').next().unwrap_or(a)),
        (_, true) => "Connected".into(),
        _ => "No cable".into(),
    }
}

/// Settings → Debug (see `crate::debug`).
fn debug_rows(sys: &SystemSnapshot) -> Vec<Row> {
    use crate::debug::{DEFAULT_PASSWORD, LOGIN, OLD_LOGIN};
    let d = &sys.debug;
    let mut v = vec![
        row(
            RowId::DebugSsh,
            "Debug SSH",
            "",
            d.ssh_mode.label(),
            RowKind::Action,
        ),
        row(
            RowId::DebugLogin,
            "Login",
            "",
            if d.password_changed {
                format!("{LOGIN} · your password")
            } else {
                format!("{LOGIN} · password {DEFAULT_PASSWORD} (change it)")
            },
            RowKind::Info,
        ),
        row(
            RowId::DebugPassword,
            "Change password",
            "",
            "",
            RowKind::Action,
        ),
    ];
    if d.old_login_present && d.ssh_login_seen {
        v.push(row(
            RowId::DebugRemoveOld,
            &format!("Remove the old {OLD_LOGIN} login"),
            &format!("{LOGIN} login over SSH works"),
            "",
            RowKind::Action,
        ));
    }
    v.push(row(
        RowId::RestartShell,
        "Restart the interface",
        "",
        "",
        RowKind::Action,
    ));
    v.push(row(
        RowId::DebugRelay,
        "Android display relay",
        "",
        if d.relay_running {
            "Running"
        } else {
            "Not running"
        },
        RowKind::Info,
    ));
    v.push(row(
        RowId::DebugGpu,
        "Graphics",
        "",
        if d.gpus.is_empty() {
            "-".to_string()
        } else {
            d.gpus.join(", ")
        },
        RowKind::Info,
    ));
    v.push(row(
        RowId::DebugBuild,
        "Build",
        "",
        match crate::env::commit() {
            Some(c) => format!("{} · {c}", crate::env::version()),
            None => crate::env::version().to_string(),
        },
        RowKind::Info,
    ));
    v
}

fn display_rows(ctx: &ShellContext) -> Vec<Row> {
    let fit = ctx.display.safe_area_pct;
    let fit_row = row(
        RowId::PictureFit,
        "Picture fit",
        "Shrink if the edges are cut off",
        if fit == 0 {
            "Full".to_string()
        } else {
            format!("−{fit} %")
        },
        RowKind::Slider(
            (fit as u32 * 100 / crate::display::MAX_SAFE_AREA_PCT.max(1) as u32).min(100) as u8,
        ),
    );
    let Some(out) = ctx.output() else {
        return vec![
            row(
                RowId::Resolution,
                "Resolution",
                "No display information",
                "-",
                RowKind::Info,
            ),
            fit_row,
        ];
    };
    let mode = out
        .current_mode()
        .map(|m| m.label())
        .unwrap_or_else(|| "-".into());
    let mut v = vec![
        row(
            RowId::Resolution,
            "Resolution",
            &out.display_name(),
            mode,
            RowKind::Action,
        ),
        row(
            RowId::Scale,
            "Interface size",
            "Size of apps on the TV",
            scale_label(ctx.ui_scale().unwrap_or(out.scale)),
            RowKind::Choice,
        ),
        fit_row,
    ];
    if ctx.video_outputs().count() > 1 || !ctx.display.primary.is_empty() {
        let value = if ctx.display.primary.is_empty() {
            "Automatic".into()
        } else {
            ctx.video_outputs()
                .find(|o| o.name == ctx.display.primary)
                .map_or_else(
                    || format!("{} · Disconnected", ctx.display.primary),
                    Output::display_name,
                )
        };
        v.insert(
            0,
            row(RowId::VideoOutput, "TV output", "", value, RowKind::Action),
        );
    }
    if let Some(on) = out.adaptive_sync {
        v.push(row(
            RowId::AdaptiveSync,
            "Variable refresh rate",
            "",
            on_off(Some(on)),
            RowKind::Toggle(Some(on)),
        ));
    }
    v.push(row(
        RowId::Hdr,
        "HDR",
        "Experimental · restarts the TV session · off again after a reboot",
        on_off(Some(ctx.prefs.hdr)),
        RowKind::Toggle(Some(ctx.prefs.hdr)),
    ));
    v
}

/// "512 GB" / "38.4 GB" / "900 MB" (decimal units, as disks are sold).
pub fn human_bytes(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", b as f64 / 1e6)
    }
}

/// Overall setup progress, 0–100: finished steps plus the fraction of the
/// current one (`frac`, 0–1).
pub fn setup_percent(step: u32, total: u32, frac: f32) -> u8 {
    if total == 0 {
        return 0;
    }
    let done = (step.saturating_sub(1) as f32 + frac.clamp(0.0, 1.0)) / total as f32;
    (done * 100.0).round().clamp(0.0, 100.0) as u8
}

fn android_rows(ctx: &ShellContext) -> Vec<Row> {
    let a = &ctx.sys.android;
    if !a.installed {
        return vec![row(
            RowId::AndroidState,
            "Android",
            "Android apps aren't available on this TV",
            "Unavailable",
            RowKind::Info,
        )];
    }
    let mut v = Vec::new();
    match &ctx.sys.android_setup {
        Some(st) if st.running() => {
            // Real progress: the download's megabytes inside step
            // 2, the step count otherwise, as one bar over the whole setup.
            let (subtitle, percent) = match ctx.sys.android_download {
                Some((done, total)) if st.step == 2 && total > 0 => (
                    format!("{} · {done} MB of {total} MB", st.message),
                    setup_percent(st.step, st.total, done as f32 / total as f32),
                ),
                _ => (st.message.clone(), setup_percent(st.step, st.total, 0.0)),
            };
            v.push(row(
                RowId::AndroidState,
                "Setting up Android TV",
                &subtitle,
                format!("step {} of {}", st.step, st.total),
                RowKind::Slider(percent),
            ));
        }
        Some(SetupState {
            result: Some(SetupResult::Failed(reason)),
            ..
        }) if !a.initialized => {
            v.push(row(
                RowId::AndroidState,
                "Android setup didn't finish",
                reason,
                "",
                RowKind::Info,
            ));
            v.push(row(
                RowId::AndroidRetry,
                "Try again",
                "With the same app store",
                "",
                RowKind::Action,
            ));
        }
        _ if !a.initialized || ctx.sys.android_image.is_none() => {
            // One row; the store is chosen on the card sheet it opens.
            v.push(row(
                RowId::AndroidSetup,
                "Set up Android TV",
                "Google Play or Aurora Store · downloads about 1 GB",
                "",
                RowKind::Primary,
            ));
        }
        _ => {
            v.push(row(
                RowId::AndroidState,
                "Android",
                &ctx.sys
                    .android_image
                    .as_deref()
                    .map(crate::android::image_label)
                    .unwrap_or_default(),
                if ctx.sys.android_restarting {
                    "Restarting…"
                } else if ctx.sys.android_repairing {
                    "Resetting…"
                } else if a.keystore_broken {
                    "Needs a reset"
                } else if a.session {
                    "Running"
                } else {
                    "Ready"
                },
                RowKind::Info,
            ));
            if ctx
                .sys
                .android_image
                .as_deref()
                .is_some_and(|i| i.ends_with("-gapps"))
            {
                v.push(row(
                    RowId::AndroidCertify,
                    "Google Play certification",
                    "Register this TV so Google Play works",
                    ctx.sys
                        .gsf_id
                        .clone()
                        .unwrap_or_else(|| "Waiting for Android…".into()),
                    RowKind::Action,
                ));
            }
            v.push(row(
                RowId::AndroidSettings,
                "Android Settings",
                "",
                "",
                if ctx.sys.android_restarting || ctx.sys.android_repairing || a.keystore_broken {
                    RowKind::Info
                } else {
                    RowKind::Action
                },
            ));
            v.push(row(
                RowId::AndroidApk,
                "Install an APK",
                "From a USB drive",
                "",
                RowKind::Action,
            ));
            v.push(row(
                RowId::AndroidRestart,
                "Restart Android",
                "Keep apps and sign-ins",
                "",
                if ctx.sys.android_restarting || ctx.sys.android_repairing {
                    RowKind::Info
                } else {
                    RowKind::Action
                },
            ));
            v.push(row(
                RowId::AndroidRepair,
                RESET_LABEL,
                RESET_SUBTITLE,
                "",
                if ctx.sys.android_restarting || ctx.sys.android_repairing {
                    RowKind::Info
                } else {
                    RowKind::Action
                },
            ));
        }
    }
    v
}

/// Settings → Android → Reset Android (worded plainly).
pub const RESET_LABEL: &str = "Reset Android";
pub const RESET_SUBTITLE: &str = "Remove Android apps, sign-ins and settings";

/// Every row of every category, for Search.
pub fn all_rows(ctx: &ShellContext) -> Vec<(Category, Row)> {
    Category::ALL
        .iter()
        .flat_map(|&c| rows(c, ctx).into_iter().map(move |r| (c, r)))
        .filter(|(_, r)| r.id != RowId::AppSearch)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_with<'a>(
        sys: &'a SystemSnapshot,
        prefs: &'a UiPrefs,
        display: &'a DisplayPrefs,
    ) -> ShellContext<'a> {
        ShellContext {
            media: &crate::fin::NO_MEDIA,
            apps: &[],
            sys,
            prefs,
            display,
        }
    }

    #[test]
    fn settings_updates_only_list_system_updates_and_hidden_apps_open_separately() {
        let mut sys = SystemSnapshot {
            flatpak_available: true,
            ..Default::default()
        };
        let prefs = UiPrefs {
            hidden_apps: vec!["catfyn".into()],
            ..Default::default()
        };
        let display = DisplayPrefs::default();
        sys.updates.apps_check = Some(Ok(vec![crate::flatpak::AppUpdate {
            id: "tv.kodi.Kodi".into(),
            name: "Kodi".into(),
            version: "22.0".into(),
            notes: Vec::new(),
        }]));
        let ctx = ctx_with(&sys, &prefs, &display);
        let apps = rows(Category::Apps, &ctx);
        assert!(apps.iter().any(|row| row.id == RowId::HiddenApps));
        let updates = rows(Category::Updates, &ctx);
        assert!(updates.iter().any(|row| row.id == RowId::UpdateCheck));
        assert!(
            !updates
                .iter()
                .any(|row| row.title == "Kodi" || row.title == "Store apps")
        );
    }

    #[test]
    fn store_status_reports_busy_errors_and_new_updates_without_stale_success() {
        let mut u = UpdatesView {
            apps_check: Some(Ok(vec![])),
            ..Default::default()
        };
        assert_eq!(u.app_status(), "Up to date");
        u.apps_checking = true;
        assert_eq!(u.app_status(), "Checking…");
        u.apps_installing = true;
        assert_eq!(u.app_status(), "Updating…");
        u.apps_installing = false;
        u.apps_checking = false;
        u.apps_result = Some("Store apps are up to date".into());
        u.apps_check = Some(Err("Offline".into()));
        assert_eq!(u.app_status(), "Offline");
        u.apps_check = Some(Ok(vec![crate::flatpak::AppUpdate {
            id: "tv.kodi.Kodi".into(),
            name: "Kodi".into(),
            version: "22.0".into(),
            notes: vec![],
        }]));
        assert_eq!(u.app_status(), "1 update available");
    }

    #[test]
    fn key_mapper_is_in_navigation_with_its_count() {
        let sys = SystemSnapshot::default();
        let (mut p, d) = (UiPrefs::default(), DisplayPrefs::default());
        let ctx = ctx_with(&sys, &p, &d);
        assert!(
            rows(Category::Connect, &ctx)
                .iter()
                .all(|r| r.id != RowId::KeyMapper)
        );
        let navigation = rows(Category::Keys, &ctx);
        assert_eq!(navigation[0].id, RowId::BtPair);
        assert_eq!(navigation[1].id, RowId::KeyMapper);
        let code = (0..=0x2ffu16)
            .find(|&c| crate::key_mapper::key_name(c).is_some())
            .unwrap();
        p.key_map.insert(code, crate::key_mapper::Action::Home);
        let r = rows(Category::Keys, &ctx_with(&sys, &p, &d));
        let mapper = r.iter().find(|r| r.id == RowId::KeyMapper).unwrap();
        assert_eq!((mapper.kind, mapper.value.as_str()), (RowKind::Action, "1"));
    }

    #[test]
    fn scales_cycle_and_label() {
        assert_eq!(cycle_scale(1.0, 1), 1.25);
        assert_eq!(cycle_scale(2.0, 1), 2.5);
        assert_eq!(cycle_scale(3.0, 1), 3.0);
        assert_eq!(cycle_scale(1.3, -1), 1.0, "unknown scale snaps to the list");
        assert_eq!(scale_label(1.25), "125 %");
    }

    #[test]
    fn display_rows_are_truthful() {
        let sys = SystemSnapshot::default();
        let (p, d) = (UiPrefs::default(), DisplayPrefs::default());
        let rows = rows(Category::Display, &ctx_with(&sys, &p, &d));
        assert_eq!(rows[0].kind, RowKind::Info, "no outputs → no fake mode");
        assert!(rows.iter().all(|r| r.id != RowId::Hdr));

        let sys = SystemSnapshot {
            outputs: crate::display::parse_wlr_randr(
                "HDMI-A-1 \"Samsung (HDMI-A-1)\"\n  Enabled: yes\n  Modes:\n    3840x2160 px, 60.000000 Hz (preferred, current)\n  Scale: 1.000000\n",
            ),
            ..SystemSnapshot::default()
        };
        let rows = super::rows(Category::Display, &ctx_with(&sys, &p, &d));
        assert_eq!(rows[0].value, "3840 × 2160 · 60 Hz");
        assert_eq!(rows[1].value, "100 %");
        let hdr = rows.iter().find(|r| r.id == RowId::Hdr).unwrap();
        assert_eq!(hdr.kind, RowKind::Toggle(Some(false)));
        assert_eq!(human_bytes(38_400_000_000), "38.4 GB");
        assert_eq!(human_bytes(512_000_000_000), "512 GB");
        assert_eq!(human_bytes(900_000_000), "900 MB");
    }

    #[test]
    fn android_rows_follow_state() {
        let (p, d) = (UiPrefs::default(), DisplayPrefs::default());
        let mut sys = SystemSnapshot::default();
        assert_eq!(
            rows(Category::Android, &ctx_with(&sys, &p, &d))[0].value,
            "Unavailable"
        );
        sys.android.installed = true;
        // One row before the setup (the store is chosen on the
        // sheet it opens).
        let r = rows(Category::Android, &ctx_with(&sys, &p, &d));
        assert_eq!(r[0].id, RowId::AndroidSetup);
        assert_eq!(r.len(), 1);
        sys.android_setup = Some(crate::android::parse_setup_state(
            "step=2/5 Downloading Android TV (about 1 GB)\n",
        ));
        let r = rows(Category::Android, &ctx_with(&sys, &p, &d));
        assert_eq!(r[0].value, "step 2 of 5");
        assert_eq!(r[0].kind, RowKind::Slider(20));
        // With the download's numbers the bar moves inside the step.
        sys.android_download = Some((500, 1000));
        let r = rows(Category::Android, &ctx_with(&sys, &p, &d));
        assert_eq!(r[0].kind, RowKind::Slider(30));
        assert!(r[0].subtitle.ends_with("500 MB of 1000 MB"));
        sys.android_download = None;
        sys.android_setup = None;
        sys.android.initialized = true;
        sys.android_image = Some("atv16-gapps".into());
        let ids: Vec<RowId> = rows(Category::Android, &ctx_with(&sys, &p, &d))
            .iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(
            ids,
            vec![
                RowId::AndroidState,
                RowId::AndroidCertify,
                RowId::AndroidSettings,
                RowId::AndroidApk,
                RowId::AndroidRestart,
                RowId::AndroidRepair
            ]
        );
        // Plain wording.
        let rows = rows(Category::Android, &ctx_with(&sys, &p, &d));
        let reset = rows.iter().find(|r| r.id == RowId::AndroidRepair).unwrap();
        assert_eq!(reset.title, "Reset Android");
        assert_eq!(reset.subtitle, "Remove Android apps, sign-ins and settings");
    }
}
