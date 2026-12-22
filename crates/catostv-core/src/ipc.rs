//! Shell IPC: compositor shortcuts → running `catostv-shell`.
//!
//! Transport: one Unix **datagram** per command, plain ASCII, no reply.
//! Socket: `$XDG_RUNTIME_DIR/catostv-shell.sock`
//! (fallback `/tmp/catostv-shell-<uid>.sock` when `XDG_RUNTIME_DIR` is unset).
//!
//! To add a
//! command: add a variant to [`ShellCommand`], extend `ALL` (commands
//! without a number), `as_str` and `parse`, handle it in
//! `shell::Shell::handle_ipc`, and update the docs.
//!
//! Two commands carry a key code: `key-captured CODE` and `mapped-key CODE`
//! (one ASCII space, decimal, no sign or leading zero). Only codes the Key
//! Mapper accepts are valid ([`crate::key_mapper`]); anything else is
//! dropped like any unknown datagram.

use crate::error::{Error, Result};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCommand {
    /// Go to the Home page and close overlays.
    Home,
    /// Open the Control Center over Home.
    Quick,
    Settings,
    Search,
    Apps,
    /// Open the power menu (bound to the hardware power key).
    Power,
    Wake,
    CastPlaying,
    /// Re-read `apps.toml`.
    Reload,
    /// Sent by `catostv-inputd` when the user repeats or holds Back inside an
    /// app (the "escape gesture"). The shell returns to Home only if an app
    /// is in front; inside CatosTV's own screens it is ignored.
    Escape,
    /// Navigation from a game controller (`catostv-inputd`).
    NavUp,
    NavDown,
    NavLeft,
    NavRight,
    NavOk,
    NavBack,
    NavMenu,
    /// `catostv-inputd` captured a controller button for Settings →
    /// Controller navigation (the code is in `pad::CAPTURED_FILE`).
    PadCaptured,
    /// The volume keys (labwc runs `catostv-ctl volume-up` and so on).
    VolumeUp,
    VolumeDown,
    Mute,
    /// The volume panel with its list of sound outputs open (Left on the
    /// panel the Catfyn player draws).
    VolumeOutputs,
    /// `catostv-inputd` saw a key pressed while Settings → Key Mapper waits
    /// for one: the code of a key that can be mapped, or
    /// [`crate::key_mapper::INELIGIBLE`] (0) for any key that cannot.
    KeyCaptured(u16),
    /// A mapped button was released in inputd or labwc.
    MappedKey(u16),
}

impl ShellCommand {
    /// Every command without a key code.
    pub const ALL: [ShellCommand; 22] = [
        Self::Home,
        Self::Quick,
        Self::Settings,
        Self::Search,
        Self::Apps,
        Self::Power,
        Self::Wake,
        Self::CastPlaying,
        Self::Reload,
        Self::Escape,
        Self::NavUp,
        Self::NavDown,
        Self::NavLeft,
        Self::NavRight,
        Self::NavOk,
        Self::NavBack,
        Self::NavMenu,
        Self::PadCaptured,
        Self::VolumeUp,
        Self::VolumeDown,
        Self::Mute,
        Self::VolumeOutputs,
    ];

    /// The command's name (without its key code; see [`Self::encode`]).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Quick => "quick",
            Self::Settings => "settings",
            Self::Search => "search",
            Self::Apps => "apps",
            Self::Power => "power",
            Self::Wake => "wake",
            Self::CastPlaying => "cast-playing",
            Self::Reload => "reload",
            Self::Escape => "escape",
            Self::NavUp => "nav-up",
            Self::NavDown => "nav-down",
            Self::NavLeft => "nav-left",
            Self::NavRight => "nav-right",
            Self::NavOk => "nav-ok",
            Self::NavBack => "nav-back",
            Self::NavMenu => "nav-menu",
            Self::PadCaptured => "pad-captured",
            Self::VolumeUp => "volume-up",
            Self::VolumeDown => "volume-down",
            Self::Mute => "mute",
            Self::VolumeOutputs => "volume-outputs",
            Self::KeyCaptured(_) => "key-captured",
            Self::MappedKey(_) => "mapped-key",
        }
    }

    /// The datagram: the name, then the key code if there is one.
    pub fn encode(self) -> String {
        match self {
            Self::KeyCaptured(code) | Self::MappedKey(code) => {
                format!("{} {code}", self.as_str())
            }
            _ => self.as_str().to_string(),
        }
    }

    pub fn has_code(self) -> bool {
        matches!(self, Self::KeyCaptured(_) | Self::MappedKey(_))
    }

    /// `MappedKey` from `catostv-ctl mapped-key CODE`'s argument.
    pub fn mapped_key(code: &str) -> Option<Self> {
        parse_code(code)
            .filter(|&c| crate::key_mapper::remote_key_supported(c))
            .map(Self::MappedKey)
    }

    /// The navigation action of a `nav-*` command.
    pub fn nav_action(self) -> Option<crate::input::Action> {
        use crate::input::Action;
        Some(match self {
            Self::NavUp => Action::Up,
            Self::NavDown => Action::Down,
            Self::NavLeft => Action::Left,
            Self::NavRight => Action::Right,
            Self::NavOk => Action::Ok,
            Self::NavBack => Action::Back,
            Self::NavMenu => Action::Options,
            _ => return None,
        })
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(c) = Self::ALL.into_iter().find(|c| c.as_str() == s) {
            return Some(c);
        }
        let (name, code) = s.split_once(' ')?;
        match name {
            "key-captured" => parse_code(code)
                .filter(|&c| {
                    c == crate::key_mapper::INELIGIBLE || crate::key_mapper::remote_key_supported(c)
                })
                .map(Self::KeyCaptured),
            "mapped-key" => Self::mapped_key(code),
            _ => None,
        }
    }

    pub fn usage() -> String {
        let names: Vec<&str> = Self::ALL.iter().map(|c| c.as_str()).collect();
        format!("usage: catostv-ctl <{}|mapped-key CODE>", names.join("|"))
    }
}

/// A key code as written in a datagram: 1 to 5 ASCII digits, no leading
/// zero (except "0" itself), at most 65535.
fn parse_code(s: &str) -> Option<u16> {
    let canonical = !s.is_empty()
        && s.len() <= 5
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'));
    if canonical { s.parse().ok() } else { None }
}

pub(crate) fn current_uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(0)
}

pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("catostv-shell.sock"),
        None => PathBuf::from(format!("/tmp/catostv-shell-{}.sock", current_uid())),
    }
}

pub fn send(command: ShellCommand) -> Result<()> {
    send_to(&socket_path(), command)
}

pub fn send_to(path: &Path, command: ShellCommand) -> Result<()> {
    let sock = UnixDatagram::unbound()?;
    sock.send_to(command.encode().as_bytes(), path)
        .map_err(|e| {
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) {
                Error::msg(format!(
                    "CatosTV shell is not running (no socket at {})",
                    path.display()
                ))
            } else {
                Error::msg(format!("sending '{}' failed: {e}", command.as_str()))
            }
        })?;
    Ok(())
}

/// Bind the socket and deliver each valid command to `on_command` from a
/// background thread. Unknown datagrams are ignored. Returns an error if the
/// socket cannot be bound (the shell keeps working without IPC).
pub fn spawn_listener<F>(path: PathBuf, on_command: F) -> Result<thread::JoinHandle<()>>
where
    F: Fn(ShellCommand) + Send + 'static,
{
    // A stale socket from a previous (crashed) shell would make bind fail.
    let _ = std::fs::remove_file(&path);
    let sock = UnixDatagram::bind(&path)
        .map_err(|e| Error::msg(format!("IPC bind failed at {}: {e}", path.display())))?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let handle = thread::Builder::new()
        .name("catostv-ipc".into())
        .spawn(move || {
            let mut buf = [0u8; 128];
            loop {
                match sock.recv(&mut buf) {
                    Ok(n) => {
                        if let Some(cmd) = std::str::from_utf8(&buf[..n])
                            .ok()
                            .and_then(ShellCommand::parse)
                        {
                            on_command(cmd);
                        }
                    }
                    Err(e) => {
                        eprintln!("catostv-shell: IPC receive failed: {e}");
                        break;
                    }
                }
            }
        })?;
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn parse_round_trip() {
        for c in ShellCommand::ALL {
            assert_eq!(ShellCommand::parse(c.as_str()), Some(c));
        }
        assert_eq!(ShellCommand::parse(" home\n"), Some(ShellCommand::Home));
        assert_eq!(ShellCommand::parse("rm -rf"), None);
        assert!(ShellCommand::usage().contains("home|quick|settings"));
        assert!(ShellCommand::usage().contains("|mapped-key CODE>"));
        assert!(ShellCommand::ALL.iter().all(|c| !c.has_code()));
    }

    #[test]
    fn key_codes_round_trip_and_nothing_else_parses() {
        use ShellCommand::{KeyCaptured, MappedKey};
        for c in [
            KeyCaptured(148),
            KeyCaptured(0),
            KeyCaptured(365),
            MappedKey(148),
            MappedKey(226),
            MappedKey(365),
        ] {
            assert!(c.has_code());
            assert_eq!(ShellCommand::parse(&c.encode()), Some(c), "{}", c.encode());
        }
        assert_eq!(MappedKey(148).encode(), "mapped-key 148");
        assert_eq!(KeyCaptured(0).encode(), "key-captured 0");
        assert_eq!(MappedKey(148).as_str(), "mapped-key");
        assert_eq!(
            ShellCommand::parse("mapped-key 148\n"),
            Some(MappedKey(148))
        );
        assert_eq!(ShellCommand::mapped_key("150"), Some(MappedKey(150)));
        for bad in [
            "mapped-key",
            "mapped-key ",
            "mapped-key 0",   // the "cannot be mapped" marker is not a key
            "mapped-key 158", // Back stays available for navigation.
            "mapped-key 768", // beyond KEY_MAX
            "mapped-key 0148",
            "mapped-key +148",
            "mapped-key -148",
            "mapped-key 148 1",
            "mapped-key  148",
            "mapped-key\t148",
            "mapped-key 65536",
            "mapped-key 1480000",
            "mapped-key 0x94",
            "mapped-key 1e2",
            "key-captured",
            "key-captured 768",
            "key-captured 00",
            "key-captured 158",
            "home 1",
            "pad-captured 148",
            "Mapped-key 148",
        ] {
            assert_eq!(ShellCommand::parse(bad), None, "{bad:?}");
        }
        for bad in ["", "0", "158", "0148", " 148", "148 ", "65536"] {
            assert_eq!(ShellCommand::mapped_key(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn send_and_receive_over_socket() {
        let path =
            std::env::temp_dir().join(format!("catostv-ipc-test-{}.sock", std::process::id()));
        let (tx, rx) = mpsc::channel();
        spawn_listener(path.clone(), move |c| {
            let _ = tx.send(c);
        })
        .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        send_to(&path, ShellCommand::Quick).unwrap();
        send_to(&path, ShellCommand::Power).unwrap();
        // Garbage is ignored, not delivered.
        UnixDatagram::unbound()
            .unwrap()
            .send_to(b"garbage", &path)
            .unwrap();
        send_to(&path, ShellCommand::Home).unwrap();
        // Key codes arrive as they were sent; one that cannot be mapped is
        // dropped.
        send_to(&path, ShellCommand::KeyCaptured(148)).unwrap();
        send_to(&path, ShellCommand::KeyCaptured(148)).unwrap();
        UnixDatagram::unbound()
            .unwrap()
            .send_to(b"mapped-key 158", &path)
            .unwrap();
        send_to(&path, ShellCommand::KeyCaptured(0)).unwrap();
        send_to(&path, ShellCommand::MappedKey(226)).unwrap();
        let got: Vec<_> = (0..7)
            .map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap())
            .collect();
        assert_eq!(
            got,
            vec![
                ShellCommand::Quick,
                ShellCommand::Power,
                ShellCommand::Home,
                ShellCommand::KeyCaptured(148),
                ShellCommand::KeyCaptured(148),
                ShellCommand::KeyCaptured(0),
                ShellCommand::MappedKey(226),
            ]
        );
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn sending_without_shell_gives_clear_error() {
        let err = send_to(Path::new("/nonexistent/catostv.sock"), ShellCommand::Home).unwrap_err();
        assert!(err.message().contains("not running"), "{err}");
    }
}
