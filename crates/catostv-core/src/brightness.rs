use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};
use std::fs;
use std::path::Path;

/// Change an unambiguous display by five percentage points. Returns None
/// when the display exposes no usable brightness control.
pub fn step(r: &mut impl Runner, increase: bool) -> Result<Option<u32>> {
    let devices = fs::read_dir("/sys/class/backlight")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    if let Some(device) = only(devices)
        && let Some(level) = panel_step(r, &device, increase)?
    {
        return Ok(Some(level));
    }

    let Some(bus) = display_bus(Path::new("/sys/class/drm")) else {
        return Ok(None);
    };
    if !Path::new(&format!("/dev/i2c-{bus}")).exists() {
        return Ok(None);
    }
    ddc_step(r, bus, increase)
}

fn panel_step(r: &mut impl Runner, device: &str, increase: bool) -> Result<Option<u32>> {
    let cmd = Cmd::new("brightnessctl").args(["--class=backlight", "--device", device, "-m"]);
    let out = r.run_ok(&cmd.clone().arg("info"));
    let Some((current, max)) = out.ok().and_then(|out| panel_level(&out.stdout)) else {
        return Ok(None);
    };
    let next = target(current, max, increase);
    if next == current {
        return Ok(Some(percent(current, max)));
    }
    let out = r.run_ok(&cmd.args(["set", &next.to_string()]))?;
    let (current, max) = panel_level(&out.stdout)
        .ok_or_else(|| Error::msg("Could not read the new brightness level"))?;
    Ok(Some(percent(current, max)))
}

fn only<T>(mut entries: impl Iterator<Item = T>) -> Option<T> {
    let first = entries.next()?;
    entries.next().is_none().then_some(first)
}

fn display_bus(drm: &Path) -> Option<u32> {
    let connectors = fs::read_dir(drm).ok()?.filter_map(|entry| {
        let path = entry.ok()?.path();
        let status = fs::read_to_string(path.join("status")).ok()?;
        (status.trim() == "connected").then_some(path)
    });
    let ddc = fs::read_link(only(connectors)?.join("ddc")).ok()?;
    ddc.file_name()?
        .to_str()?
        .strip_prefix("i2c-")?
        .parse()
        .ok()
}

fn ddc_step(r: &mut impl Runner, bus: u32, increase: bool) -> Result<Option<u32>> {
    let cmd = Cmd::new("ddcutil").args(["--noconfig", "--bus", &bus.to_string(), "--terse"]);
    let get = cmd.clone().args(["getvcp", "10"]);
    let out = r.run_ok(&get);
    let Some((current, max)) = out.ok().and_then(|out| ddc_level(&out.stdout)) else {
        return Ok(None);
    };
    let next = target(current, max, increase);
    if next != current {
        // ddcutil verifies the write against the monitor by default.
        r.run_ok(&cmd.args(["setvcp", "10", &next.to_string()]))?;
    }
    Ok(Some(percent(next, max)))
}

fn panel_level(out: &str) -> Option<(u32, u32)> {
    let [_, "backlight", current, _, max] = out.trim().split(',').collect::<Vec<_>>()[..] else {
        return None;
    };
    level(current, max)
}

fn ddc_level(out: &str) -> Option<(u32, u32)> {
    out.lines().find_map(|line| {
        let ["VCP", "10", "C", current, max] = line.split_whitespace().collect::<Vec<_>>()[..]
        else {
            return None;
        };
        level(current, max)
    })
}

fn level(current: &str, max: &str) -> Option<(u32, u32)> {
    let (current, max) = (current.parse().ok()?, max.parse().ok()?);
    (max > 0 && current <= max).then_some((current, max))
}

fn target(current: u32, max: u32, increase: bool) -> u32 {
    let step = max.div_ceil(20);
    if increase {
        current.saturating_add(step).min(max)
    } else {
        current.saturating_sub(step).max(1).min(current)
    }
}

fn percent(current: u32, max: u32) -> u32 {
    ((u64::from(current) * 100 + u64::from(max) / 2) / u64::from(max)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{Output, fake::FakeRunner};

    #[test]
    fn panel_brightness_stays_above_zero() {
        let mut r = FakeRunner::new();
        r.push(Output::ok("intel_backlight,backlight,2,2%,100"));
        r.push(Output::ok("intel_backlight,backlight,1,1%,100"));
        assert_eq!(
            panel_step(&mut r, "intel_backlight", false).unwrap(),
            Some(1)
        );
        assert_eq!(
            r.seen[1].args,
            [
                "--class=backlight",
                "--device",
                "intel_backlight",
                "-m",
                "set",
                "1"
            ]
        );
    }

    #[test]
    fn unsupported_or_invalid_brightness_is_never_written() {
        for out in ["VCP 10 ERR", "VCP 10 C 1 0", "VCP 10 C 110 100"] {
            let mut r = FakeRunner::new();
            r.push(Output::ok(out));
            assert_eq!(ddc_step(&mut r, 5, true).unwrap(), None);
            assert_eq!(r.seen.len(), 1);
        }
        assert_eq!(
            panel_step(&mut FakeRunner::new(), "panel", false).unwrap(),
            None
        );
    }

    #[test]
    fn ddc_uses_the_reported_range_and_verifies_the_write() {
        let mut r = FakeRunner::new();
        r.push(Output::ok("VCP 10 C 60 200"));
        assert_eq!(ddc_step(&mut r, 5, true).unwrap(), Some(35));
        assert_eq!(
            r.seen[1].args,
            ["--noconfig", "--bus", "5", "--terse", "setvcp", "10", "70"]
        );
        r.push(Output::ok("VCP 10 C 60 200"));
        r.push(Output::failed(1, "could not verify brightness"));
        assert!(ddc_step(&mut r, 5, true).is_err());
    }
}
