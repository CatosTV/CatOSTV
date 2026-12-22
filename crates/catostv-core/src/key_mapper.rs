//! Key codes, actions and settings for the remote Key Mapper.
//!
//! In Settings → Key Mapper, a key can run a system action or open an app.
//!
//! How a mapped key works:
//!
//! * The shell keeps the map (key code → action) in its settings and calls
//!   [`apply`], which writes one labwc key binding per key into a block of
//!   `~/.config/labwc/rc.xml` that belongs to CatosTV
//!   ([`BLOCK_START`]..[`BLOCK_END`]) and asks labwc to reload.
//! * Each binding is named by the key's XKB keysym ([`KEYS`]) and runs the
//!   fixed command `/usr/local/bin/catostv-ctl mapped-key <code>`. labwc
//!   swallows the key (the app in front never sees it) and catostv-ctl
//!   sends `ShellCommand::MappedKey(code)` to the shell, which looks the
//!   action up. Nothing from the map but the number ever reaches the XML or
//!   a command line: no app id, no keysym from the settings file.
//!
//! How a key is captured (the "press the key" prompt):
//!
//! * While the prompt is open the shell keeps a flag fresh
//!   ([`set_capture`], [`CaptureLease`]). `catostv-inputd` follows it and,
//!   without holding any device, sends every fresh press (not repeats) as
//!   `ShellCommand::KeyCaptured(code)`: the code of a key that can be
//!   mapped, or [`INELIGIBLE`] for any other key, so typing never leaves
//!   inputd. Arrows, OK and Back send nothing ([`capture_key`]): they keep
//!   working in the prompt.
//!
//! [`KEYS`] lists the distinct, unused XKB keysyms used by labwc bindings.
//! Bluetooth remotes can also bind evdev codes directly in inputd, even
//! when XKB treats two codes alike or gives a code no keysym. The mapper
//! always keeps Back, OK and arrows available to navigate Settings.
//!
//! Keys left out of labwc bindings:
//!
//! * arrows, OK (Enter, Space, keypad Enter, KEY_OK, KEY_SELECT) and every
//!   Back (Escape, Backspace, KEY_BACK, and KEY_EXIT, Back in mouse mode);
//! * typing keys, modifiers and F1..F12 (apps use them);
//! * the keys labwc already binds: Home, XF86HomePage, Control Center
//!   (XF86Tools, F10), power, volume, mute, Search;
//! * Menu / Compose (Options and the right button in mouse mode), the media
//!   transport keys that the players use.
//!
//! A key whose keysym another key shares would make one binding answer for
//! both, so those are left out too: F13 is `XF86Tools` in the standard
//! keymap, the Control Center's own keysym. F19 and F24 have no keysym
//! there, so labwc cannot bind them, and F20 is the microphone mute key.
//!
//! Keysyms come from xkeyboard-config's `inet(evdev)` symbols (evdev code
//! + 8 = XKB keycode), including Info and the four colour keys.

use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ------------------------------------------------------------- actions

/// What a mapped key does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Open the Control Center.
    Quick,
    Home,
    Back,
    BrightnessUp,
    BrightnessDown,
    VolumeUp,
    VolumeDown,
    Mute,
    PowerMenu,
    /// Open (or resume) the app with this id.
    App(String),
}

const APP_PREFIX: &str = "app:";

/// Longest app id accepted (bytes).
pub const MAX_APP_ID: usize = 512;

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Quick => "Quick Settings",
            Self::Home => "Home",
            Self::Back => "Back",
            Self::BrightnessUp => "Brightness +",
            Self::BrightnessDown => "Brightness −",
            Self::VolumeUp => "Volume +",
            Self::VolumeDown => "Volume −",
            Self::Mute => "Mute",
            Self::PowerMenu => "Power menu",
            Self::App(_) => "Open app",
        }
    }

    /// Read [`Action::encode`]'s form back. Only the exact (canonical)
    /// encoding is accepted; surrounding whitespace is ignored.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "quick" => Some(Self::Quick),
            "home" => Some(Self::Home),
            "back" => Some(Self::Back),
            "brightness-up" => Some(Self::BrightnessUp),
            "brightness-down" => Some(Self::BrightnessDown),
            "volume-up" => Some(Self::VolumeUp),
            "volume-down" => Some(Self::VolumeDown),
            "mute" => Some(Self::Mute),
            "power-menu" => Some(Self::PowerMenu),
            s => {
                let id = decode_id(s.strip_prefix(APP_PREFIX)?)?;
                valid_app_id(&id).then_some(Self::App(id))
            }
        }
    }

    /// One token for a settings file. For `app:<id>`, every byte of the id other than
    /// `A-Z a-z 0-9 . _ - : + @` written as `%XX`.
    pub fn encode(&self) -> String {
        match self {
            Self::Quick => "quick".into(),
            Self::Home => "home".into(),
            Self::Back => "back".into(),
            Self::BrightnessUp => "brightness-up".into(),
            Self::BrightnessDown => "brightness-down".into(),
            Self::VolumeUp => "volume-up".into(),
            Self::VolumeDown => "volume-down".into(),
            Self::Mute => "mute".into(),
            Self::PowerMenu => "power-menu".into(),
            Self::App(id) => format!("{APP_PREFIX}{}", encode_id(id)),
        }
    }

    /// An app id must pass [`valid_app_id`]; the others always do.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::App(id) => valid_app_id(id),
            _ => true,
        }
    }
}

/// Not empty, at most [`MAX_APP_ID`] bytes, no control characters.
pub fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_APP_ID && !id.chars().any(char::is_control)
}

fn plain_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._-:+@".contains(&b)
}

fn encode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for &b in id.as_bytes() {
        if plain_id_byte(b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn decode_id(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3)?;
                if !hex
                    .iter()
                    .all(|h| h.is_ascii_digit() || (b'A'..=b'F').contains(h))
                {
                    return None;
                }
                let b = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                // A plain byte written as %XX is not the canonical form.
                if plain_id_byte(b) {
                    return None;
                }
                out.push(b);
                i += 3;
            }
            b if plain_id_byte(b) => {
                out.push(b);
                i += 1;
            }
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------- keys

/// A key that can be mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MappableKey {
    /// evdev key code (`KEY_*`).
    pub code: u16,
    /// What the standard keymap makes of it: the name labwc binds.
    pub keysym: &'static str,
    /// Shown in Settings.
    pub name: &'static str,
}

const fn key(code: u16, keysym: &'static str, name: &'static str) -> MappableKey {
    MappableKey { code, keysym, name }
}

/// Every key that can be mapped, by code (see the module notes for what is
/// left out and why). Each keysym belongs to exactly one key code here and
/// to no key CatosTV binds itself (tested).
pub const KEYS: &[MappableKey] = &[
    key(104, "Page_Up", "Page Up"),
    key(109, "Page_Down", "Page Down"),
    key(138, "Help", "Help"),               // KEY_HELP
    key(148, "XF86Launch1", "Program 1"),   // KEY_PROG1
    key(149, "XF86Launch2", "Program 2"),   // KEY_PROG2
    key(150, "XF86WWW", "Web"),             // KEY_WWW
    key(156, "XF86Favorites", "Favorites"), // KEY_BOOKMARKS
    key(159, "XF86Forward", "Forward"),     // KEY_FORWARD
    key(167, "XF86AudioRecord", "Record"),  // KEY_RECORD
    key(184, "XF86Launch5", "F14"),         // KEY_F14
    key(185, "XF86Launch6", "F15"),
    key(186, "XF86Launch7", "F16"),
    key(187, "XF86Launch8", "F17"),
    key(188, "XF86Launch9", "F18"),
    key(191, "XF86TouchpadToggle", "F21"), // KEY_F21
    key(192, "XF86TouchpadOn", "F22"),
    key(193, "F23", "F23"),
    key(202, "XF86Launch3", "Program 3"), // KEY_PROG3
    key(203, "XF86Launch4", "Program 4"), // KEY_PROG4
    key(226, "XF86AudioMedia", "Media"),  // KEY_MEDIA
    key(358, "XF86Info", "Info"),
    key(398, "XF86Red", "Red"),
    key(399, "XF86Green", "Green"),
    key(400, "XF86Yellow", "Yellow"),
    key(401, "XF86Blue", "Blue"),
    key(402, "XF86ChannelUp", "Channel Up"),
    key(403, "XF86ChannelDown", "Channel Down"),
];

fn find(code: u16) -> Option<&'static MappableKey> {
    KEYS.iter().find(|k| k.code == code)
}

/// The name to show for a key that can be mapped; `None` for every other
/// key.
pub fn key_name(code: u16) -> Option<&'static str> {
    find(code).map(|k| k.name)
}

/// Friendly names for common buttons handled directly by inputd.
pub fn remote_key_name(code: u16) -> Option<&'static str> {
    key_name(code).or(match code {
        102 | 172 => Some("Home"),
        113 => Some("Mute"),
        114 => Some("Volume down"),
        115 => Some("Volume up"),
        116 => Some("Power"),
        127 | 139 => Some("Menu"),
        163 => Some("Next"),
        164 => Some("Play / Pause"),
        165 => Some("Previous"),
        166 | 128 => Some("Stop"),
        168 => Some("Rewind"),
        171 => Some("Quick Settings"),
        200 | 207 => Some("Play"),
        201 => Some("Pause"),
        208 => Some("Fast forward"),
        217 => Some("Search"),
        224 => Some("Brightness down"),
        225 => Some("Brightness up"),
        365 => Some("TV Guide"),
        377 => Some("TV"),
        393 => Some("Video"),
        395 => Some("List"),
        _ => None,
    })
}

pub fn remote_key_supported(code: u16) -> bool {
    matches!(code, 1..=0x2ff)
        && !PROMPT_KEYS.contains(&code)
        && !matches!(code, 0x110..=0x117 | 0x140..=0x14f | 0x220..=0x223)
}

/// The keysym labwc binds for a key that can be mapped.
pub fn keysym(code: u16) -> Option<&'static str> {
    find(code).map(|k| k.keysym)
}

// ------------------------------------------------------------- capture

/// Sent as `KeyCaptured` for a key press that cannot be mapped. Code 0 is
/// `KEY_RESERVED`, which no device sends.
pub const INELIGIBLE: u16 = 0;

/// What `catostv-inputd` does with a fresh key press while capturing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKey {
    /// Hand this code to the shell.
    Mappable(u16),
    /// Tell the shell "a key that cannot be mapped", not which one.
    Ineligible,
    /// Say nothing: the prompt's own navigation (arrows, OK, Back), and
    /// mouse or controller buttons.
    Ignored,
}

/// Keys that move around and close the capture prompt.
const PROMPT_KEYS: &[u16] = &[
    1,     // Escape
    14,    // Backspace
    28,    // Enter
    57,    // Space
    96,    // keypad Enter
    103,   // Up
    105,   // Left
    106,   // Right
    108,   // Down
    158,   // KEY_BACK
    174,   // KEY_EXIT
    0x160, // KEY_OK
    0x161, // KEY_SELECT
];

pub fn capture_key(code: u16) -> CaptureKey {
    if key_name(code).is_some() {
        CaptureKey::Mappable(code)
    } else if PROMPT_KEYS.contains(&code) || !matches!(code, 1..=0xff | 0x160..=0x1ff) {
        CaptureKey::Ignored
    } else {
        CaptureKey::Ineligible
    }
}

/// The shell rewrites the capture flag at least this often while the
/// prompt is open ([`CaptureLease`] does it).
pub const CAPTURE_REFRESH: Duration = Duration::from_secs(1);
/// A flag older than this is stale (the shell crashed or hangs) and
/// ignored; nobody needs to remove it.
pub const CAPTURE_TTL: Duration = Duration::from_secs(5);

/// `$XDG_RUNTIME_DIR/catostv-key-capture`: while it exists, is fresh and
/// belongs to this user (mode 0600), `catostv-inputd` captures keys. It
/// holds the time it was written in milliseconds since boot
/// (`/proc/uptime`, which wall clock changes do not move). Only the shell
/// writes or removes it; inputd only reads it, so a restart of either can
/// never remove a flag the other just wrote.
pub fn capture_flag() -> PathBuf {
    crate::env::runtime_dir().join("catostv-key-capture")
}

/// Start (or keep fresh) or end key capture. `true` must be repeated at
/// least every [`CAPTURE_REFRESH`] while the prompt is open; the shell
/// calls `set_capture(false)` once at start-up too, for a flag left by an
/// earlier run.
pub fn set_capture(enabled: bool) -> Result<()> {
    set_capture_at(&capture_flag(), enabled)
}

fn set_capture_at(path: &Path, enabled: bool) -> Result<()> {
    if !enabled {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::msg(format!("could not end key capture: {e}"))),
        };
    }
    let now = uptime_ms().ok_or_else(|| Error::msg("the time since boot is not readable"))?;
    write_atomic(path, &format!("{now}\n"), 0o600)
}

/// Is key capture on (for `catostv-inputd`)?
pub fn capture_active() -> bool {
    uptime_ms().is_some_and(|now| capture_active_at(&capture_flag(), now))
}

fn capture_active_at(path: &Path, now_ms: u64) -> bool {
    let Ok(link) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !link.file_type().is_file() {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file()
        || meta.uid() != crate::ipc::current_uid()
        || meta.mode() & 0o077 != 0
        || meta.len() > 32
    {
        return false;
    }
    let mut text = String::new();
    std::io::Read::read_to_string(&mut file, &mut text).is_ok() && is_fresh(&text, now_ms)
}

/// Does a flag holding `content` count at `now_ms` (milliseconds since
/// boot)? A time in the future (more than a second: rounding) is not
/// trusted.
pub fn is_fresh(content: &str, now_ms: u64) -> bool {
    let Some(stamp) = content
        .strip_suffix('\n')
        .filter(|s| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
    else {
        return false;
    };
    let ttl = u64::try_from(CAPTURE_TTL.as_millis()).unwrap_or(u64::MAX);
    stamp <= now_ms.saturating_add(1000) && now_ms.saturating_sub(stamp) <= ttl
}

fn uptime_ms() -> Option<u64> {
    parse_uptime(&std::fs::read_to_string("/proc/uptime").ok()?)
}

/// Milliseconds from `/proc/uptime` (`"12345.67 54321.00"`).
fn parse_uptime(text: &str) -> Option<u64> {
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some((secs * 1000.0) as u64)
}

/// Keeps the capture flag in step with the prompt: call [`Self::sync`] on
/// every shell tick with whether a capture prompt is open. It writes the
/// flag when the prompt opens, again every [`CAPTURE_REFRESH`], and
/// removes it when the prompt closes.
#[derive(Debug)]
pub struct CaptureLease {
    path: PathBuf,
    written: Option<Instant>,
}

impl Default for CaptureLease {
    fn default() -> Self {
        Self::at(capture_flag())
    }
}

impl CaptureLease {
    fn at(path: PathBuf) -> Self {
        Self {
            path,
            written: None,
        }
    }

    pub fn sync(&mut self, open: bool) -> Result<()> {
        match (open, self.written) {
            (true, Some(t)) if t.elapsed() < CAPTURE_REFRESH => Ok(()),
            (true, _) => {
                set_capture_at(&self.path, true)?;
                self.written = Some(Instant::now());
                Ok(())
            }
            (false, Some(_)) => {
                self.written = None;
                set_capture_at(&self.path, false)
            }
            (false, None) => Ok(()),
        }
    }

    /// When the next [`Self::sync`] has work to do (for the shell's
    /// repaint timer), while the prompt is open.
    pub fn next_refresh(&self) -> Option<Instant> {
        self.written.map(|t| t + CAPTURE_REFRESH)
    }
}

// ---------------------------------------------------------- labwc block

/// The comments around CatosTV's own key bindings in rc.xml. Only the text
/// between them is ever rewritten.
pub const BLOCK_START: &str = "<!-- CatosTV Key Mapper -->";
pub const BLOCK_END: &str = "<!-- End CatosTV Key Mapper -->";

/// The command every binding runs (plus the key code).
pub const CTL: &str = "/usr/local/bin/catostv-ctl";

/// Write the key bindings for `map` into labwc's configuration and reload
/// it. Nothing outside CatosTV's block changes; a configuration without
/// the block (installed before the Key Mapper existed) gets it just before
/// `</keyboard>`. Fails without writing if a key cannot be mapped, if
/// another binding in the file already uses the key, or if the file does
/// not have exactly one keyboard section. The file is replaced atomically,
/// and put back as it was if labwc cannot be asked to reload.
pub fn apply(r: &mut dyn Runner, config: &Path, map: &BTreeMap<u16, Action>) -> Result<()> {
    let _turn = crate::compositor::CONFIG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let meta = std::fs::symlink_metadata(config).map_err(|e| {
        Error::msg(format!(
            "labwc's configuration cannot be read ({}: {e})",
            config.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(Error::msg(format!(
            "labwc's configuration is not a plain file ({})",
            config.display()
        )));
    }
    let mode = meta.permissions().mode() & 0o7777;
    let old = std::fs::read_to_string(config)?;
    let new = with_mapped_keys(&old, map)?;
    if new == old {
        return Ok(());
    }
    write_atomic(config, &new, mode)?;
    let reload = Cmd::new("labwc").arg("--reconfigure");
    if let Err(e) = r.run_ok(&reload) {
        let restored = write_atomic(config, &old, mode);
        // In case the reload did reach labwc before failing.
        let _ = r.run(&reload);
        return Err(match restored {
            Ok(()) => Error::msg(format!(
                "labwc could not load the new keys ({e}); nothing was changed"
            )),
            Err(w) => Error::msg(format!(
                "labwc could not load the new keys ({e}), and the old configuration could not be put back ({w})"
            )),
        });
    }
    Ok(())
}

/// The bindings for `map`, between the markers (pure; see [`apply`]).
pub fn with_mapped_keys(xml: &str, map: &BTreeMap<u16, Action>) -> Result<String> {
    for (&code, action) in map {
        if !remote_key_supported(code) {
            return Err(Error::msg(format!("Key {code} cannot be mapped")));
        }
        if !action.is_valid() {
            return Err(Error::msg("The app for a mapped key is not valid"));
        }
    }
    let masked = mask_comments(xml)?;
    let (open, close) = keyboard_section(&masked)?;
    let starts: Vec<usize> = xml.match_indices(BLOCK_START).map(|(i, _)| i).collect();
    let ends: Vec<usize> = xml.match_indices(BLOCK_END).map(|(i, _)| i).collect();
    let block = match (starts.as_slice(), ends.as_slice()) {
        ([], []) => None,
        ([s], [e]) if open <= *s && *s + BLOCK_START.len() <= *e && *e < close => {
            Some((*s, *e + BLOCK_END.len()))
        }
        _ => {
            return Err(Error::msg(
                "The Key Mapper section of labwc's configuration is damaged",
            ));
        }
    };

    // Keys bound outside CatosTV's block (comments do not count).
    let outside = match block {
        Some((s, e)) => format!("{}{}", &masked[..s], &masked[e..]),
        None => masked.clone(),
    };
    let taken = keybind_keys(&outside);
    for (&code, sym) in map
        .keys()
        .filter_map(|code| keysym(*code).map(|sym| (code, sym)))
    {
        if taken.iter().any(|k| k.eq_ignore_ascii_case(sym)) {
            let name = key_name(code).unwrap_or(sym);
            return Err(Error::msg(format!(
                "{name} already has a shortcut in labwc's configuration"
            )));
        }
    }

    let body = block_body(map);
    let mut out = xml.to_string();
    match block {
        Some((s, _)) => {
            let from = s + BLOCK_START.len();
            let to = ends[0];
            out.replace_range(from..to, &body);
        }
        None if !map.keys().any(|&code| keysym(code).is_some()) => {}
        None => {
            let line = xml[..close].rfind('\n').map_or(0, |i| i + 1);
            let (at, indent, tail) = if xml[line..close].trim().is_empty() {
                (line, "    ", "\n")
            } else {
                (close, "", "")
            };
            out.insert_str(at, &format!("{indent}{BLOCK_START}{body}{BLOCK_END}{tail}"));
        }
    }
    Ok(out)
}

fn block_body(map: &BTreeMap<u16, Action>) -> String {
    let mut out = String::new();
    for &code in map.keys() {
        let Some(sym) = keysym(code) else { continue };
        // labwc repeats pressed bindings while held. Run on release.
        let _ = write!(
            out,
            "\n    <keybind key=\"{sym}\" onRelease=\"yes\">\
             \n      <action name=\"Execute\" command=\"{CTL} mapped-key {code}\" />\
             \n    </keybind>"
        );
    }
    out.push_str("\n    ");
    out
}

/// `xml` with every comment's bytes replaced by spaces (same offsets).
fn mask_comments(xml: &str) -> Result<String> {
    let mut bytes = xml.as_bytes().to_vec();
    let mut from = 0;
    while let Some(i) = xml[from..].find("<!--") {
        let start = from + i;
        let end = xml[start + 4..]
            .find("-->")
            .map(|j| start + 4 + j + 3)
            .ok_or_else(|| Error::msg("labwc's configuration has an unfinished comment"))?;
        bytes[start..end].fill(b' ');
        from = end;
    }
    String::from_utf8(bytes).map_err(|_| Error::msg("labwc's configuration is not valid text"))
}

/// Offsets just after `<keyboard>` and of `</keyboard>`: there must be
/// exactly one of each, in that order.
fn keyboard_section(masked: &str) -> Result<(usize, usize)> {
    let opens: Vec<usize> = masked.match_indices("<keyboard>").map(|(i, _)| i).collect();
    let closes: Vec<usize> = masked
        .match_indices("</keyboard>")
        .map(|(i, _)| i)
        .collect();
    match (opens.as_slice(), closes.as_slice()) {
        ([o], [c]) if o < c => Ok((o + "<keyboard>".len(), *c)),
        _ => Err(Error::msg(
            "labwc's configuration does not have one keyboard section",
        )),
    }
}

/// The `key` of every unmodified `<keybind>` (no `W-`, `A-`… prefix).
fn keybind_keys(masked: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    for (i, _) in masked.match_indices("<keybind") {
        let rest = &masked[i + "<keybind".len()..];
        if !rest.starts_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
        if let Some(k) = attr(tag, "key").filter(|k| !k.contains('-')) {
            keys.push(k);
        }
    }
    keys
}

/// The value of attribute `name` in the inside of a tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        if !tag[..at].ends_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let Some(value) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        let value = &value[1..];
        return value.find(quote).map(|end| &value[..end]);
    }
    None
}

/// Replace `path` with `text` through a new file beside it (mode `mode`),
/// so a reader sees the old or the new content, never a mix.
fn write_atomic(path: &Path, text: &str, mode: u32) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::msg(format!("{} is not a file path", path.display())))?;
    let tmp = path.with_file_name(format!(".{name}.catostv-{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        // The umask may have taken bits away.
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::msg(format!(
            "could not write {}: {e}",
            path.display()
        )));
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Output;
    use crate::process::fake::FakeRunner;

    const SHIPPED: &str = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");

    fn map(pairs: &[(u16, Action)]) -> BTreeMap<u16, Action> {
        pairs.iter().cloned().collect()
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("catostv-keymap-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn actions_round_trip() {
        for a in [
            Action::Quick,
            Action::Home,
            Action::Back,
            Action::BrightnessUp,
            Action::BrightnessDown,
            Action::VolumeUp,
            Action::VolumeDown,
            Action::Mute,
            Action::PowerMenu,
            Action::App("org.jellyfin.JellyfinDesktop".into()),
            Action::App("waydroid.com.example.tv".into()),
            Action::App("my app/with spaces%and=signs".into()),
            Action::App("Ünïcode ✓".into()),
        ] {
            let e = a.encode();
            assert!(!e.contains(char::is_whitespace), "{e}");
            assert_eq!(Action::parse(&e), Some(a.clone()), "{e}");
            assert_eq!(Action::parse(&format!(" {e}\n")), Some(a));
        }
        assert_eq!(
            Action::App("a b".into()).encode(),
            "app:a%20b",
            "spaces are written as %20"
        );
    }

    #[test]
    fn malformed_actions_are_rejected() {
        for s in [
            "",
            "Home",
            "app:",
            "app",
            "app:%",
            "app:%2",
            "app:%2g",
            "app:%2a",
            "app:%41",
            "app:a b",
            "app:a\"b",
            "app:%0A",
            "app:%FF",
            "settings",
            "quick now",
        ] {
            assert_eq!(Action::parse(s), None, "{s:?}");
        }
        assert!(!Action::App(String::new()).is_valid());
        assert!(!Action::App("a\nb".into()).is_valid());
        assert!(!Action::App("x".repeat(MAX_APP_ID + 1)).is_valid());
        assert!(Action::App("x".repeat(MAX_APP_ID)).is_valid());
    }

    #[test]
    fn mappable_keys_are_unique_and_free() {
        let mut syms: Vec<&str> = KEYS.iter().map(|k| k.keysym).collect();
        syms.sort_unstable();
        syms.dedup();
        assert_eq!(syms.len(), KEYS.len(), "one key per keysym");
        let mut codes: Vec<u16> = KEYS.iter().map(|k| k.code).collect();
        codes.dedup();
        assert_eq!(codes.len(), KEYS.len());
        let stock = keybind_keys(&mask_comments(SHIPPED).unwrap())
            .into_iter()
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>();
        assert!(stock.contains(&"xf86tools".to_string()));
        for k in KEYS {
            assert!(!stock.contains(&k.keysym.to_ascii_lowercase()), "{k:?}");
            if let Some(code) = crate::uinput::code_for_keysym(k.keysym) {
                assert_eq!(code, k.code);
            }
            // Channel and Page keep scrolling in mouse mode until mapped.
            assert_eq!(
                crate::evdev::classify(k.code),
                crate::gesture::KeyClass::Other,
                "{k:?}"
            );
            if matches!(k.code, 104 | 109 | 402 | 403) {
                assert!(matches!(
                    crate::cursor::role(k.code),
                    crate::cursor::Role::Scroll(_)
                ));
            } else {
                assert_eq!(crate::cursor::role(k.code), crate::cursor::Role::Pass);
            }
            assert_eq!(key_name(k.code), Some(k.name));
            assert_eq!(capture_key(k.code), CaptureKey::Mappable(k.code));
        }
    }

    #[test]
    fn bluetooth_codes_do_not_override_labwc_shortcuts() {
        assert_eq!(key_name(183), None);
        assert_eq!(keysym(183), None);
        assert_eq!(capture_key(183), CaptureKey::Ineligible);
        let xml = with_mapped_keys(SHIPPED, &map(&[(183, Action::Home)])).unwrap();
        assert!(!xml.contains("mapped-key 183"));
        assert!(remote_key_supported(183));
        // F19, F20, F24 neither.
        for code in [189, 190, 194] {
            assert_eq!(key_name(code), None, "{code}");
        }
    }

    #[test]
    fn reserved_keys_are_not_mappable() {
        for code in [
            1, 14, 28, 57, 96, 103, 105, 106, 108, 158, 174, 0x160, 0x161, // prompt
            30, 2, 42, 29, 56, 125, 59, 68, 87, 88, // typing, modifiers, F-keys
            102, 172, 171, 116, 113, 114, 115, 217, // labwc's own keys
            139, 127, 163, 164, 165, 166, 168, 200, 201, 208,   // menu, media
            0x16d, // KEY_EPG
        ] {
            assert_eq!(key_name(code), None, "{code}");
        }
    }

    #[test]
    fn capture_classes() {
        assert_eq!(capture_key(138), CaptureKey::Mappable(138));
        assert_eq!(capture_key(148), CaptureKey::Mappable(148));
        for code in [104, 109, 402, 403] {
            assert_eq!(capture_key(code), CaptureKey::Mappable(code));
        }
        for code in [1, 14, 28, 103, 158, 174, 0x160] {
            assert_eq!(capture_key(code), CaptureKey::Ignored, "{code}");
        }
        // Mouse and controller buttons, KEY_RESERVED.
        for code in [0, 0x110, 0x130, 0x220, 0x300] {
            assert_eq!(capture_key(code), CaptureKey::Ignored, "{code}");
        }
        for code in [30, 42, 59, 172, 0x16d] {
            assert_eq!(capture_key(code), CaptureKey::Ineligible, "{code}");
        }
    }

    #[test]
    fn shipped_config_has_an_empty_block() {
        assert_eq!(SHIPPED.matches(BLOCK_START).count(), 1);
        assert_eq!(SHIPPED.matches(BLOCK_END).count(), 1);
        assert_eq!(
            with_mapped_keys(SHIPPED, &BTreeMap::new()).unwrap(),
            SHIPPED
        );
    }

    #[test]
    fn bindings_are_written_and_cleared() {
        let m = map(&[
            (226, Action::App("x\" /><action name=\"zzinject".into())),
            (148, Action::Home),
        ]);
        let xml = with_mapped_keys(SHIPPED, &m).unwrap();
        let p1 = xml.find("key=\"XF86Launch1\"").unwrap();
        let p2 = xml.find("key=\"XF86AudioMedia\"").unwrap();
        assert!(p1 < p2, "sorted by code");
        assert!(xml.contains(
            "<keybind key=\"XF86Launch1\" onRelease=\"yes\">\n      \
             <action name=\"Execute\" command=\"/usr/local/bin/catostv-ctl mapped-key 148\" />\n    \
             </keybind>"
        ));
        assert!(xml.contains("catostv-ctl mapped-key 226\""));
        // The action never reaches the configuration.
        assert!(!xml.contains("zzinject"), "{xml}");
        // Outside the block nothing changed.
        let s = xml.find(BLOCK_START).unwrap();
        let e = xml.find(BLOCK_END).unwrap();
        let so = SHIPPED.find(BLOCK_START).unwrap();
        let eo = SHIPPED.find(BLOCK_END).unwrap();
        assert_eq!(xml[..s], SHIPPED[..so]);
        assert_eq!(xml[e..], SHIPPED[eo..]);
        // Replaced, then cleared again.
        let one = with_mapped_keys(&xml, &map(&[(150, Action::Back)])).unwrap();
        assert!(one.contains("XF86WWW") && !one.contains("XF86Launch1"));
        assert_eq!(with_mapped_keys(&one, &BTreeMap::new()).unwrap(), SHIPPED);
    }

    #[test]
    fn an_older_config_gets_the_block_before_the_end_of_keyboard() {
        let old: String = SHIPPED
            .lines()
            .filter(|l| !l.contains(BLOCK_START) && !l.contains(BLOCK_END))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(with_mapped_keys(&old, &BTreeMap::new()).unwrap(), old);
        let xml = with_mapped_keys(&old, &map(&[(148, Action::Quick)])).unwrap();
        assert!(xml.contains(&format!(
            "    {BLOCK_START}\n    <keybind key=\"XF86Launch1\""
        )));
        assert!(xml.contains(&format!("</keybind>\n    {BLOCK_END}\n  </keyboard>")));
        // Only the block was added.
        let s = xml.find(&format!("    {BLOCK_START}")).unwrap();
        let e = xml.find(BLOCK_END).unwrap() + BLOCK_END.len() + 1;
        assert_eq!(format!("{}{}", &xml[..s], &xml[e..]), old);
        // From now on it is replaced in place.
        assert_eq!(
            with_mapped_keys(&xml, &BTreeMap::new())
                .unwrap()
                .matches(BLOCK_START)
                .count(),
            1
        );
        // `</keyboard>` on a line with other content.
        let tight =
            "<labwc_config><keyboard><keybind key=\"F10\"></keybind></keyboard></labwc_config>";
        let xml = with_mapped_keys(tight, &map(&[(148, Action::Quick)])).unwrap();
        assert!(xml.contains(&format!("</keybind>{BLOCK_START}")));
        assert!(xml.contains(&format!("{BLOCK_END}</keyboard>")));
    }

    #[test]
    fn existing_bindings_are_never_replaced() {
        let user = SHIPPED.replace(
            "  </keyboard>",
            "    <keybind key=\"xf86launch1\"><action name=\"Execute\" command=\"foot\" /></keybind>\n  </keyboard>",
        );
        let err = with_mapped_keys(&user, &map(&[(148, Action::Home)])).unwrap_err();
        assert!(err.message().contains("Program 1"), "{err}");
        // Other keys are fine.
        assert!(with_mapped_keys(&user, &map(&[(149, Action::Home)])).is_ok());
        // With a modifier it is another shortcut; in a comment it is none.
        for other in [
            "<keybind key=\"W-XF86Launch1\"></keybind>",
            "<!-- <keybind key=\"XF86Launch1\"></keybind> -->",
        ] {
            let xml = SHIPPED.replace("  </keyboard>", &format!("    {other}\n  </keyboard>"));
            assert!(
                with_mapped_keys(&xml, &map(&[(148, Action::Home)])).is_ok(),
                "{other}"
            );
        }
        // Our own earlier binding is not a collision.
        let ours = with_mapped_keys(SHIPPED, &map(&[(148, Action::Home)])).unwrap();
        assert!(with_mapped_keys(&ours, &map(&[(148, Action::Back)])).is_ok());
    }

    #[test]
    fn invalid_targets_are_refused() {
        let m = map(&[(148, Action::Home)]);
        let block = format!("{BLOCK_START}\n    {BLOCK_END}");
        for bad in [
            "<labwc_config></labwc_config>".to_string(),
            "<labwc_config><keyboard>".to_string(),
            "<keyboard></keyboard><keyboard></keyboard>".to_string(),
            "</keyboard><keyboard>".to_string(),
            "<keyboard><!-- unfinished </keyboard>".to_string(),
            format!("<keyboard>{block}{block}</keyboard>"),
            format!("<keyboard>{BLOCK_END}{BLOCK_START}</keyboard>"),
            format!("<keyboard>{BLOCK_START}</keyboard>"),
            format!("{block}<keyboard></keyboard>"),
        ] {
            assert!(with_mapped_keys(&bad, &m).is_err(), "{bad}");
        }
        assert!(with_mapped_keys(SHIPPED, &map(&[(158, Action::Home)])).is_err());
        assert!(with_mapped_keys(SHIPPED, &map(&[(148, Action::App(String::new()))])).is_err());
    }

    #[test]
    fn apply_writes_reloads_and_rolls_back() {
        let dir = temp("apply");
        let rc = dir.join("rc.xml");
        std::fs::write(&rc, SHIPPED).unwrap();
        std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o640)).unwrap();
        let m = map(&[(148, Action::Home)]);

        let mut r = FakeRunner::new();
        apply(&mut r, &rc, &m).unwrap();
        assert_eq!(r.seen.len(), 1);
        assert_eq!(r.seen[0].display(), "labwc --reconfigure");
        let written = std::fs::read_to_string(&rc).unwrap();
        assert!(written.contains("mapped-key 148"));
        let mode = std::fs::metadata(&rc).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        // Unchanged: no write, no reload.
        apply(&mut r, &rc, &m).unwrap();
        assert_eq!(r.seen.len(), 1);

        // labwc cannot be reached: the old file comes back.
        let mut r = FakeRunner::new();
        r.push(Output::failed(1, "LABWC_PID not set"));
        let err = apply(&mut r, &rc, &BTreeMap::new()).unwrap_err();
        assert!(err.message().contains("nothing was changed"), "{err}");
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), written);
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(left.len(), 1);

        // A refused map writes nothing.
        let mut r = FakeRunner::new();
        assert!(apply(&mut r, &rc, &map(&[(158, Action::Home)])).is_err());
        assert!(r.seen.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_refuses_a_link_or_a_missing_file() {
        let dir = temp("link");
        let real = dir.join("real.xml");
        std::fs::write(&real, SHIPPED).unwrap();
        let link = dir.join("rc.xml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut r = FakeRunner::new();
        assert!(apply(&mut r, &link, &map(&[(148, Action::Home)])).is_err());
        assert!(apply(&mut r, &dir.join("missing.xml"), &BTreeMap::new()).is_err());
        assert!(r.seen.is_empty());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), SHIPPED);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn freshness() {
        assert!(is_fresh("1000\n", 1000));
        assert!(is_fresh("1000\n", 1000 + 5000));
        assert!(!is_fresh("1000\n", 1000 + 5001));
        assert!(is_fresh("1500\n", 1000), "rounding");
        assert!(!is_fresh("2001\n", 1000), "from the future");
        for bad in [
            "",
            "\n",
            "1000",
            "abc\n",
            "-5\n",
            "10 00\n",
            "+10\n",
            "99999999999999999999999\n",
        ] {
            assert!(!is_fresh(bad, 1000), "{bad:?}");
        }
        assert_eq!(parse_uptime("12345.67 54321.00\n"), Some(12_345_670));
        assert_eq!(parse_uptime("x"), None);
        assert_eq!(parse_uptime("-1 0"), None);
    }

    #[test]
    fn capture_flag_is_private_fresh_and_owned() {
        let dir = temp("flag");
        let flag = dir.join("catostv-key-capture");
        let now = uptime_ms().unwrap();
        assert!(!capture_active_at(&flag, now));
        set_capture_at(&flag, true).unwrap();
        let mode = std::fs::metadata(&flag).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let now = uptime_ms().unwrap();
        assert!(capture_active_at(&flag, now));
        assert!(!capture_active_at(&flag, now + 60_000), "stale");
        // Readable by others: not ours to trust.
        std::fs::set_permissions(&flag, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!capture_active_at(&flag, now));
        set_capture_at(&flag, true).unwrap();
        assert!(capture_active_at(&flag, uptime_ms().unwrap()));
        // A link is not followed.
        let link = dir.join("link");
        std::os::unix::fs::symlink(&flag, &link).unwrap();
        assert!(!capture_active_at(&link, uptime_ms().unwrap()));
        set_capture_at(&flag, false).unwrap();
        set_capture_at(&flag, false).unwrap();
        assert!(!flag.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn capture_lease_writes_refreshes_and_removes() {
        let dir = temp("lease");
        let flag = dir.join("catostv-key-capture");
        let mut lease = CaptureLease::at(flag.clone());
        lease.sync(false).unwrap();
        assert!(!flag.exists() && lease.next_refresh().is_none());
        lease.sync(true).unwrap();
        assert!(capture_active_at(&flag, uptime_ms().unwrap()));
        let first = lease.next_refresh().unwrap();
        lease.sync(true).unwrap();
        assert_eq!(lease.next_refresh(), Some(first), "not rewritten yet");
        lease.sync(false).unwrap();
        assert!(!flag.exists() && lease.next_refresh().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
