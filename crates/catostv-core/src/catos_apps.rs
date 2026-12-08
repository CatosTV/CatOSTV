//! CatosTV's own apps, local discovery, and bundled CatTube version.

use crate::apps::{AppEntry, AppSource, FIN_COMMAND};
use crate::desktop;
use crate::process::{Cmd, Runner, find_executable};
use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Catfyn,
    CatTube,
    Catremio,
}

impl App {
    pub const ALL: [Self; 3] = [Self::Catfyn, Self::CatTube, Self::Catremio];

    pub fn name(self) -> &'static str {
        match self {
            Self::Catfyn => "Catfyn",
            Self::CatTube => "CatTube",
            Self::Catremio => "Catremio",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Catfyn => "catfyn",
            Self::CatTube => crate::cattube::BINARY,
            Self::Catremio => "catremio",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Self::Catfyn => "Jellyfin and Plex",
            Self::CatTube => "YouTube",
            Self::Catremio => "Stremio for TV screens",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Catfyn => "catfyn",
            Self::CatTube => "play",
            Self::Catremio => "media",
        }
    }

    pub fn repository(self) -> Option<&'static str> {
        match self {
            Self::Catfyn => Some("https://github.com/coderastic/Catfyn"),
            Self::CatTube => Some("https://github.com/coderastic/CatTube"),
            Self::Catremio => None,
        }
    }

    pub fn matches_entry(self, entry: &AppEntry) -> bool {
        if self == Self::Catfyn {
            return entry.command == FIN_COMMAND
                || Some(entry.command.as_str()) == self.package_launcher();
        }
        let program = entry.program();
        let binary = Path::new(&program).file_name().and_then(|n| n.to_str());
        matches!(entry.source, AppSource::Configured)
            && (binary == Some(self.id()) || Some(program.as_str()) == self.package_launcher())
    }

    pub fn package(self) -> Option<crate::first_party::App> {
        match self {
            Self::Catfyn => Some(crate::first_party::App::Catfyn),
            Self::CatTube => Some(crate::first_party::App::CatTube),
            Self::Catremio => None,
        }
    }

    pub fn package_launcher(self) -> Option<&'static str> {
        self.package().map(crate::first_party::App::launcher)
    }

    pub fn storefront_id(self) -> &'static str {
        match self {
            Self::Catfyn => "catostv:store:catfyn",
            Self::CatTube => "catostv:store:cattube",
            Self::Catremio => "catostv:store:catremio",
        }
    }

    pub fn from_storefront_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|app| app.storefront_id() == id)
    }

    pub fn local_entry(self, program: String) -> AppEntry {
        AppEntry {
            id: self.id().into(),
            name: self.name().into(),
            subtitle: self.blurb().into(),
            icon: self.icon().into(),
            accent: match self {
                Self::CatTube => "red",
                _ => "violet",
            }
            .into(),
            command: desktop::join_command(&[program]),
            singleton: true,
            icon_path: None,
            source: AppSource::Configured,
        }
    }
}

/// Discover only the native standalone apps this Store knows. Catremio's
/// installer also writes a stable desktop ID for non-standard install paths.
pub fn discover(home: &Path) -> Vec<AppEntry> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    [App::CatTube, App::Catremio]
        .into_iter()
        .filter_map(|app| {
            let binary = app.id();
            let path = find_executable(binary)
                .or_else(|| app.package_launcher().and_then(find_executable))
                .or_else(|| {
                    (app == App::Catremio)
                        .then(|| {
                            desktop_program(&data.join("applications/catremio.desktop"), binary)
                        })
                        .flatten()
                })?;
            Some(app.local_entry(path.to_str()?.to_string()))
        })
        .collect()
}

fn desktop_program(file: &Path, binary: &str) -> Option<std::path::PathBuf> {
    let entry = desktop::parse_desktop_entry(&std::fs::read_to_string(file).ok()?)?;
    if !entry.is_launchable() {
        return None;
    }
    let argv = desktop::exec_argv(&entry.exec).ok()?;
    let program = Path::new(argv.first()?);
    if !program.is_absolute() || program.file_name()?.to_str()? != binary {
        return None;
    }
    find_executable(program.to_str()?)
}

/// Published standalone app versions. These projects use three numeric parts
/// for stable releases. A development or pre-release build stays unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            if (part.len() > 1 && part.starts_with('0'))
                || !part.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            part.parse().ok()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// CatTube handles --version before opening a window, its player, or user
/// data. This probe is only needed for copies bundled before pacman packaging.
pub fn bundled_cattube_version(r: &mut dyn Runner, entry: &AppEntry) -> Option<(String, Version)> {
    let program = entry.program();
    if !App::CatTube.matches_entry(entry)
        || Some(program.as_str()) == App::CatTube.package_launcher()
    {
        return None;
    }
    let executable = find_executable(&program)?;
    let output = r
        .run_ok(&Cmd::new(executable.to_str()?).arg("--version"))
        .ok()?;
    let version = Version::parse(output.stdout.trim().strip_prefix("cattube ")?)?;
    Some((program, version))
}
