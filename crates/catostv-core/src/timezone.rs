//! Time zone choices offered by the installer.

use std::collections::BTreeSet;
use std::sync::LazyLock;

/// Shown in this order. The first entry is the default selection.
pub const COMMON: &[&str] = &[
    "Asia/Kolkata",
    "UTC",
    "Europe/London",
    "Europe/Dublin",
    "Europe/Lisbon",
    "Europe/Paris",
    "Europe/Berlin",
    "Europe/Vienna",
    "Europe/Madrid",
    "Europe/Rome",
    "Europe/Amsterdam",
    "Europe/Stockholm",
    "Europe/Warsaw",
    "Europe/Athens",
    "Europe/Istanbul",
    "Europe/Moscow",
    "Africa/Lagos",
    "Africa/Cairo",
    "Africa/Nairobi",
    "Africa/Johannesburg",
    "Asia/Dubai",
    "Asia/Karachi",
    "Asia/Dhaka",
    "Asia/Bangkok",
    "Asia/Jakarta",
    "Asia/Singapore",
    "Asia/Shanghai",
    "Asia/Hong_Kong",
    "Asia/Manila",
    "Asia/Tokyo",
    "Asia/Seoul",
    "Australia/Perth",
    "Australia/Adelaide",
    "Australia/Sydney",
    "Pacific/Auckland",
    "America/Sao_Paulo",
    "America/Argentina/Buenos_Aires",
    "America/Bogota",
    "America/Mexico_City",
    "America/New_York",
    "America/Toronto",
    "America/Chicago",
    "America/Denver",
    "America/Phoenix",
    "America/Los_Angeles",
    "America/Anchorage",
    "Pacific/Honolulu",
];

pub struct Choice {
    pub name: String,
    pub label: String,
}

struct Zones {
    choices: Vec<Choice>,
    region_starts: Vec<usize>,
}

impl Zones {
    fn from_table(table: &str) -> Self {
        // zone.tab includes a choice for each country, even where several
        // countries share the same rules.
        let extra: BTreeSet<_> = table
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .filter(|name| name.contains('/') && is_valid_name(name) && !COMMON.contains(name))
            .collect();
        let mut choices = Vec::with_capacity(COMMON.len() + extra.len());
        let mut region_starts = vec![0];
        let mut previous_region = None;
        for name in COMMON.iter().copied().chain(extra) {
            if choices.len() >= COMMON.len() {
                let region = name.split_once('/').map(|(region, _)| region);
                if region != previous_region {
                    region_starts.push(choices.len());
                    previous_region = region;
                }
            }
            choices.push(Choice {
                name: name.to_string(),
                label: name.replace('_', " "),
            });
        }
        Self {
            choices,
            region_starts,
        }
    }

    fn adjacent_region(&self, index: usize, forward: bool) -> Option<usize> {
        let after = self.region_starts.partition_point(|&start| start <= index);
        let next = if forward {
            after
        } else {
            after.checked_sub(2)?
        };
        self.region_starts.get(next).copied()
    }
}

static ZONES: LazyLock<Zones> = LazyLock::new(|| {
    let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default();
    Zones::from_table(&table)
});

pub fn choices() -> &'static [Choice] {
    &ZONES.choices
}

pub fn adjacent_region(index: usize, forward: bool) -> Option<usize> {
    ZONES.adjacent_region(index, forward)
}

/// Syntactic validation: rejects anything that could escape
/// `/usr/share/zoneinfo` when used to build the `/etc/localtime` symlink.
/// Existence is checked separately inside the installed system.
pub fn is_valid_name(tz: &str) -> bool {
    !tz.is_empty()
        && tz.len() <= 64
        && !tz.starts_with('/')
        && !tz.ends_with('/')
        && !tz
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        && tz
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_common_zones_are_valid_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for tz in COMMON {
            assert!(is_valid_name(tz), "{tz}");
            assert!(seen.insert(tz), "duplicate {tz}");
        }
    }

    #[test]
    fn lists_country_zones_and_jumps_between_regions() {
        let zones = Zones::from_table(
            "# tzdata\nFI\t+180800-1782500\tPacific/Fiji\n+             NP\t+2743+08519\tAsia/Kathmandu\n+             CZ\t+5005+01426\tEurope/Prague\n+             CH\t+4723+00832\tEurope/Zurich\n+             AT\t+4813+01620\tEurope/Vienna\n+             NP\t+2743+08519\tAsia/Kathmandu\n+             XX\t+0000+00000\t../outside\n",
        );
        let extra = COMMON.len();
        assert_eq!(zones.choices[0].name, "Asia/Kolkata");
        assert_eq!(zones.choices[7].name, "Europe/Vienna");
        assert_eq!(
            zones.choices[extra..]
                .iter()
                .map(|zone| zone.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Asia/Kathmandu",
                "Europe/Prague",
                "Europe/Zurich",
                "Pacific/Fiji"
            ],
        );
        assert_eq!(zones.adjacent_region(0, true), Some(extra));
        assert_eq!(zones.adjacent_region(extra, false), Some(0));
        assert_eq!(zones.adjacent_region(extra + 2, false), Some(extra));
        assert_eq!(zones.adjacent_region(extra + 2, true), Some(extra + 3));
        assert_eq!(zones.adjacent_region(extra + 3, true), None);
        assert_eq!(Zones::from_table("").choices.len(), extra);
    }

    #[test]
    fn rejects_path_tricks() {
        for bad in [
            "",
            "../../etc/shadow",
            "/etc/passwd",
            "Asia//Kolkata",
            "Asia/",
            "a b",
            "Asia/./X",
            "Etc/GMT;rm",
        ] {
            assert!(!is_valid_name(bad), "{bad}");
        }
        assert!(is_valid_name("Etc/GMT+5"));
    }
}
