//! CatTube and Catfyn as packages from the CatosTV app repository.
//!
//! The repository at [`REPO`] is a signed pacman repository holding only
//! `catostv-cattube` and `catostv-catfyn`. Next to its database lies a tiny
//! catalog, one package per line, tab-separated:
//!
//! ```text
//! catostv-cattube [tab] 1.0.5-1
//! catostv-catfyn  [tab] 1.0.5-1
//! ```
//!
//! and `catalog.tsv.sig`, a detached signature by the release key (the
//! same key as the system updates). The interface only *checks* (this
//! module, as the TV account: catalog, signature, `pacman -Q`). Installing
//! is the root unit [`install_cmd`] starts, which runs pacman with its own
//! config ([`PACMAN_CONF`]): this repository only, signatures required,
//! trusting nothing but the release key. Nothing here unpacks or runs a
//! package.

use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};
use std::path::Path;
use std::time::Duration;

pub const REPO: &str = "https://updates.catostv.com/apps/x86_64";
pub const CATALOG: &str = "catalog.tsv";
/// The release key's public keyring, shared with system updates.
pub const KEYRING: &str = crate::updates::KEYRING;
/// The only key whose signature on the catalog counts.
pub const FINGERPRINT: &str = "4E67D22A40500E2644B5A4EA8F68833C4913F919";
/// pacman config the install unit uses (never /etc/pacman.conf).
pub const PACMAN_CONF: &str = "/etc/catostv/apps-pacman.conf";

const MAX_CATALOG: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    CatTube,
    Catfyn,
}

impl App {
    pub const ALL: [App; 2] = [App::CatTube, App::Catfyn];

    /// Instance name of the install unit.
    pub fn id(self) -> &'static str {
        match self {
            App::CatTube => "cattube",
            App::Catfyn => "catfyn",
        }
    }

    pub fn package(self) -> &'static str {
        match self {
            App::CatTube => "catostv-cattube",
            App::Catfyn => "catostv-catfyn",
        }
    }

    /// What the package installs to start the app.
    pub fn launcher(self) -> &'static str {
        match self {
            App::CatTube => "/usr/bin/catostv-cattube",
            App::Catfyn => "/usr/bin/catostv-catfyn",
        }
    }

    /// The oneshot unit that installs or updates this app.
    pub fn unit(self) -> String {
        format!("catostv-app-install@{}.service", self.id())
    }

    fn from_package(name: &str) -> Option<App> {
        App::ALL.into_iter().find(|a| a.package() == name)
    }
}

/// The current repository and installed versions of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageUpdate {
    pub app: App,
    pub installed: Option<String>,
    pub available: String,
    pub update_available: bool,
}

/// `1.0.5-1`: dotted numbers, a dash, a release number. Nothing else
/// (no epoch, no letters), so comparing needs no vercmp.
fn parse_version(v: &str) -> Option<(Vec<u64>, u64)> {
    if v.len() > 32 {
        return None;
    }
    let (ver, rel) = v.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(rel) || !ver.split('.').all(digits) {
        return None;
    }
    let nums = ver
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    Some((nums, rel.parse().ok()?))
}

/// Whether the repository offers an install or a newer version.
pub fn newer(available: &str, installed: Option<&str>) -> bool {
    match (parse_version(available), installed.map(parse_version)) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(_), Some(None)) => false,
        (Some(a), Some(Some(i))) => a > i,
    }
}

/// The catalog's entries; `None` if anything at all is off: unknown or
/// repeated package, bad version, extra fields, blank lines, too long.
pub fn parse_catalog(text: &str) -> Option<Vec<(App, String)>> {
    if text.len() > MAX_CATALOG || !text.ends_with('\n') {
        return None;
    }
    let mut out: Vec<(App, String)> = Vec::new();
    for line in text[..text.len() - 1].split('\n') {
        let (name, version) = line.split_once('\t')?;
        let app = App::from_package(name)?;
        if version.contains('\t')
            || parse_version(version).is_none()
            || out.iter().any(|(a, _)| *a == app)
        {
            return None;
        }
        out.push((app, version.to_string()));
    }
    Some(out)
}

/// gpgv `--status-fd` output: a good signature made by [`FINGERPRINT`]
/// (directly or with one of its subkeys).
pub fn signed_by_release_key(status: &str) -> bool {
    status.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() >= 3
            && f[0] == "[GNUPG:]"
            && f[1] == "VALIDSIG"
            && (f[2] == FINGERPRINT || f.get(11) == Some(&FINGERPRINT))
    })
}

/// `pacman -Q` lines ("name version") for our packages.
fn parse_installed(stdout: &str) -> Vec<(App, String)> {
    stdout
        .lines()
        .filter_map(|l| {
            let (name, version) = l.trim().split_once(' ')?;
            Some((App::from_package(name)?, version.to_string()))
        })
        .collect()
}

/// Fetch and verify the catalog, compare with the installed packages.
/// Runs `curl`, `gpgv` and `pacman -Q`; call from a worker thread.
pub fn check(r: &mut dyn Runner) -> Result<Vec<PackageUpdate>> {
    if !Path::new(KEYRING).exists() {
        return Err(Error::msg("No CatosTV signing key on this TV"));
    }
    let dir = crate::env::runtime_dir().join(format!("catostv-apps-check-{}", std::process::id()));
    let result = check_in(r, &dir, KEYRING);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn check_in(r: &mut dyn Runner, dir: &Path, keyring: &str) -> Result<Vec<PackageUpdate>> {
    std::fs::create_dir_all(dir).map_err(|e| Error::msg(e.to_string()))?;
    let (cat, sig) = (dir.join(CATALOG), dir.join(format!("{CATALOG}.sig")));
    for (path, url) in [
        (&cat, format!("{REPO}/{CATALOG}")),
        (&sig, format!("{REPO}/{CATALOG}.sig")),
    ] {
        let out = r.run(
            &Cmd::new("curl")
                .args([
                    "-fsSL",
                    "--proto",
                    "=https",
                    "--max-filesize",
                    "65536",
                    "-o",
                ])
                .arg(path.to_string_lossy())
                .arg(url)
                .timeout(Duration::from_secs(30)),
        )?;
        if !out.success() {
            return Err(Error::msg("Can't reach the CatosTV app repository"));
        }
    }
    let out = r.run(
        &Cmd::new("gpgv")
            .args(["--status-fd", "1", "--keyring", keyring])
            .arg(sig.to_string_lossy())
            .arg(cat.to_string_lossy())
            .timeout(Duration::from_secs(20)),
    )?;
    if !out.success() || !signed_by_release_key(&out.stdout) {
        return Err(Error::msg("The app list is not signed by CatosTV. Ignored"));
    }
    let text = std::fs::read_to_string(&cat).map_err(|e| Error::msg(e.to_string()))?;
    let catalog = parse_catalog(&text).ok_or_else(|| Error::msg("The app list is damaged"))?;

    // Exit status 1 just means one of them isn't installed.
    let out = r.run(
        &Cmd::new("pacman")
            .arg("-Q")
            .args(App::ALL.map(App::package))
            .timeout(Duration::from_secs(10)),
    )?;
    let installed = parse_installed(&out.stdout);
    Ok(catalog
        .into_iter()
        .map(|(app, available)| {
            let have = installed
                .iter()
                .find(|(a, _)| *a == app)
                .map(|(_, v)| v.clone());
            let update_available = newer(&available, have.as_deref());
            PackageUpdate {
                app,
                installed: have,
                available,
                update_available,
            }
        })
        .collect())
}

/// Start the app's install unit (polkit lets the TV account start exactly
/// these two units, nothing else).
pub fn install_cmd(app: App) -> Cmd {
    Cmd::new("systemctl")
        .args(["--no-ask-password", "start"])
        .arg(app.unit())
        .timeout(Duration::from_secs(31 * 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Output;
    use crate::process::fake::FakeRunner;
    use crate::testutil::TempDir;

    const VALIDSIG: &str = "[GNUPG:] VALIDSIG 4E67D22A40500E2644B5A4EA8F68833C4913F919 \
        2026-12-09 1765238400 0 4 0 22 10 00 4E67D22A40500E2644B5A4EA8F68833C4913F919\n";

    fn repo_file(rel: &str) -> String {
        std::fs::read_to_string(format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    #[test]
    fn catalog_is_parsed_strictly() {
        let good = "catostv-cattube\t1.0.5-1\ncatostv-catfyn\t1.0.5-1\n";
        assert_eq!(
            parse_catalog(good).unwrap(),
            vec![
                (App::CatTube, "1.0.5-1".to_string()),
                (App::Catfyn, "1.0.5-1".to_string()),
            ]
        );
        for bad in [
            "",
            "\n",
            "catostv-cattube\t1.0.5-1",
            "catostv-cattube\t1.0.5-1\n\n",
            "catostv-cattube\t1.0.5-1\r\n",
            "catostv-cattube 1.0.5-1\n",
            "catostv-cattube\t1.0.5-1\textra\n",
            "catostv-cattube\t1.0.5\n",
            "catostv-cattube\t1:1.0.5-1\n",
            "catostv-cattube\t1.0.5rc1-1\n",
            "catostv-cattube\t../x-1\n",
            "catostv-cattube\t1.0.5-1\ncatostv-cattube\t1.0.6-1\n",
            "catostv-shell\t1.0.5-1\n",
            "cattube\t1.0.5-1\n",
        ] {
            assert!(parse_catalog(bad).is_none(), "{bad:?}");
        }
        assert!(parse_catalog(&"catostv-cattube\t1.0.5-1\n".repeat(400)).is_none());
    }

    #[test]
    fn versions_compare_like_pacman() {
        assert!(newer("1.0.5-1", None));
        assert!(newer("1.0.5-1", Some("1.0.4-1")));
        assert!(newer("1.0.5-2", Some("1.0.5-1")));
        assert!(newer("1.0.10-1", Some("1.0.9-3")));
        assert!(newer("1.0.5.1-1", Some("1.0.5-1")));
        assert!(!newer("1.0.5-1", Some("1.0.5-1")));
        assert!(!newer("1.0.4-1", Some("1.0.5-1")));
        assert!(!newer("1.0.5-1", Some("1.0.5.r3.gabc-1")));
        assert!(!newer("junk", None));
    }

    #[test]
    fn only_the_release_key_counts() {
        assert!(signed_by_release_key(VALIDSIG));
        let other = VALIDSIG.replace("4E67D22A", "0E67D22A");
        assert!(!signed_by_release_key(&other));
        assert!(!signed_by_release_key(
            "[GNUPG:] GOODSIG 8F68833C4913F919 CatosTV\n"
        ));
    }

    #[test]
    fn check_reports_both_installed_and_available_versions() {
        let tmp = TempDir::new("first-party");
        tmp.write(
            CATALOG,
            "catostv-cattube\t1.0.5-1\ncatostv-catfyn\t1.0.5-1\n",
        );
        let mut r = FakeRunner::new();
        r.push(Output::ok(""))
            .push(Output::ok(""))
            .push(Output::ok(VALIDSIG))
            .push(Output {
                code: Some(1),
                stdout: "catostv-cattube 1.0.5-1\n".into(),
                stderr: "error: package 'catostv-catfyn' was not found\n".into(),
                timed_out: false,
            });
        let got = check_in(&mut r, tmp.path(), "/k.gpg").unwrap();
        assert_eq!(
            got,
            vec![
                PackageUpdate {
                    app: App::CatTube,
                    installed: Some("1.0.5-1".into()),
                    available: "1.0.5-1".into(),
                    update_available: false,
                },
                PackageUpdate {
                    app: App::Catfyn,
                    installed: None,
                    available: "1.0.5-1".into(),
                    update_available: true,
                },
            ]
        );
        assert!(r.seen[0].args.contains(&format!("{REPO}/{CATALOG}")));
        assert_eq!(r.seen[2].program, "gpgv");
        assert!(r.seen[2].args.contains(&"/k.gpg".to_string()));
        assert_eq!(r.seen[3].args, ["-Q", "catostv-cattube", "catostv-catfyn"]);

        // A signature by any other key: nothing is offered.
        let mut r = FakeRunner::new();
        r.push(Output::ok(""))
            .push(Output::ok(""))
            .push(Output::ok(VALIDSIG.replace("4E67D22A", "0E67D22A")));
        assert!(check_in(&mut r, tmp.path(), "/k.gpg").is_err());
        assert_eq!(
            r.seen.len(),
            3,
            "pacman never runs without a good signature"
        );
    }

    #[test]
    fn install_starts_only_the_fixed_units() {
        assert_eq!(
            install_cmd(App::CatTube).display(),
            "systemctl --no-ask-password start catostv-app-install@cattube.service"
        );
        assert_eq!(App::Catfyn.unit(), "catostv-app-install@catfyn.service");
    }

    #[test]
    fn root_side_matches_the_backend() {
        let rule = repo_file("target-root/etc/polkit-1/rules.d/53-catostv-apps.rules");
        assert!(rule.contains(r"/^catostv-app-install@(cattube|catfyn)\.service$/"));
        assert!(rule.contains(r#"action.lookup("verb") == "start""#));

        let unit = repo_file("target-root/etc/systemd/system/catostv-app-install@.service");
        assert!(unit.contains("ExecStart=/usr/local/lib/catostv/app-install %i\n"));

        let script = repo_file("target-root/usr/local/lib/catostv/app-install");
        assert!(script.contains(&format!("FINGERPRINT = \"{FINGERPRINT}\"")));
        assert!(script.contains(&format!("CONF = \"{PACMAN_CONF}\"")));
        for app in App::ALL {
            assert!(script.contains(&format!("\"{}\": \"{}\"", app.id(), app.package())));
        }

        // One repository, ours, signatures required everywhere; no Include
        // could pull in the Arch mirrors.
        let conf = repo_file(&format!("target-root{PACMAN_CONF}"));
        let sections: Vec<&str> = conf
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('['))
            .collect();
        assert_eq!(sections, ["[options]", "[catostv-apps]"]);
        let active: Vec<&str> = conf
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        assert!(!active.iter().any(|l| l.starts_with("Include")));
        assert!(active.contains(&"DBPath = /var/lib/pacman/"));
        assert!(active.contains(&"SigLevel = Required"));
        assert!(
            !active.iter().any(|l| {
                l.contains("Optional") || l.contains("Never") || l.contains("TrustAll")
            })
        );
        let servers: Vec<&str> = active
            .iter()
            .copied()
            .filter(|l| l.starts_with("Server"))
            .collect();
        assert_eq!(
            servers,
            [format!("Server = {}", REPO.replace("x86_64", "$arch"))]
        );
    }
}
