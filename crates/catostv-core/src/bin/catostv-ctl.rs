//! `catostv-ctl <command>`, send one IPC command to the running shell, or
//! change the volume or brightness.
//!
//! Used by labwc key bindings (Home, Control Center, power key, volume).
//! Exit codes: 0 sent, 1 shell not reachable / volume failed, 2 usage error.
//!
//! `raise <window>` brings that window (its Wayland app id) to the front,
//! straight through the window manager: CatTube's player uses it to put
//! CatTube's list over a video that keeps playing, and back again.
//!
//! `volume-up`, `volume-down` and `mute` go to the shell, which shows its
//! volume panel (over apps too). Without a shell they are handled here:
//! `wpctl`, and the level as a notification drawn by mako.
//!
//! `mapped-key <code>` is what the Key Mapper's labwc bindings run
//! (`catostv_core::key_mapper`): it tells the shell that key was pressed,
//! and the shell does what the key is mapped to. Only codes of keys that
//! can be mapped are accepted.

use catostv_core::ipc::{self, ShellCommand};
use catostv_core::process::{Cmd, Runner, SystemRunner};
use catostv_core::{audio, brightness};

/// Keep the notification ID so the next adjustment replaces the same bar.
fn show_level(r: &mut impl Runner, control: &str, app_name: &str, title: String, value: u32) {
    let id_path = catostv_core::env::runtime_dir().join(format!("catostv-{control}-nid"));
    let mut cmd = Cmd::new("notify-send").args([
        "-a",
        app_name,
        "-t",
        "1500",
        "-p",
        "-h",
        &format!("int:value:{value}"),
    ]);
    if let Some(id) = std::fs::read_to_string(&id_path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    {
        cmd = cmd.args(["-r", &id.to_string()]);
    }
    if let Ok(out) = r.run_ok(&cmd.arg(title)) {
        let id = out.stdout.trim();
        if id.parse::<u32>().is_ok() {
            let _ = std::fs::write(&id_path, id);
        }
    }
}

fn adjust_brightness(increase: bool) -> catostv_core::error::Result<()> {
    // Key presses can overlap while a DDC/CI transaction is in progress.
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(catostv_core::env::runtime_dir().join("catostv-brightness-lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
    }
    let mut r = SystemRunner;
    if let Some(level) = brightness::step(&mut r, increase)? {
        show_level(
            &mut r,
            "brightness",
            "brightness-osd",
            format!("Brightness {level}%"),
            level,
        );
    } else {
        return Err(catostv_core::error::Error::msg(
            "Brightness control is unavailable",
        ));
    }
    Ok(())
}

fn prepare_cast() {
    use catostv_core::{env, mpv, playback::Source, uinput};
    let mut r = SystemRunner;
    let _ = ipc::send(ShellCommand::Wake);
    let _ = r.run(&Cmd::new("wlopm").args(["--on", "*"]));
    for source in [Source::Catfyn, Source::Cast, Source::Player] {
        let _ = mpv::ipc_request(
            &env::runtime_dir().join(source.socket()),
            &[
                mpv::Arg::Str("set_property"),
                mpv::Arg::Str("pause"),
                mpv::Arg::Bool(true),
            ],
        );
    }
    let front = uinput::front();
    let external_player = front == uinput::Front::App
        && catostv_core::toplevel::list().is_ok_and(|windows| {
            windows
                .iter()
                .any(|window| window.activated && Source::from_window(&window.app_id).is_none())
        });
    if front == uinput::Front::Android || external_player {
        let _ = uinput::KeySender::new("CatosTV cast controls").tap("XF86AudioPause");
    }
    if let Ok(bus) = r.run_ok(&Cmd::new("busctl").args(["--user", "--no-legend", "list"])) {
        for name in bus
            .stdout
            .lines()
            .filter_map(|line| line.split_whitespace().next())
        {
            if name.starts_with("org.mpris.MediaPlayer2.") {
                let _ = r.run(&Cmd::new("busctl").args([
                    "--user",
                    "--timeout=1s",
                    "call",
                    name,
                    "/org/mpris/MediaPlayer2",
                    "org.mpris.MediaPlayer2.Player",
                    "Pause",
                ]));
            }
        }
    }
}

fn volume(arg: &str) -> Option<i32> {
    let mut r = SystemRunner;
    let device = catostv_core::cec::kernel_device();
    let res = match arg {
        "volume-up" => audio::step_with_tv(&mut r, audio::VOLUME_STEP, device.as_deref()),
        "volume-down" => audio::step_with_tv(&mut r, -audio::VOLUME_STEP, device.as_deref()),
        "mute" => audio::toggle_mute(&mut r),
        _ => return None,
    };
    match res {
        Ok(v) => {
            let (title, value) = if v.muted {
                ("Muted".to_string(), 0)
            } else {
                (format!("Volume {}%", v.percent), v.percent)
            };
            show_level(&mut r, "volume", "CatosTV", title, value.into());
            Some(0)
        }
        Err(e) => {
            eprintln!("catostv-ctl: {e}");
            Some(1)
        }
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "home".into());
    if matches!(arg.as_str(), "-h" | "--help" | "help") {
        println!("{}", ShellCommand::usage());
        println!("raise <window>  bring that window to the front");
        println!("mapped-key <code>  a Key Mapper key was pressed (run by labwc)");
        println!("brightness-up / brightness-down  adjust display brightness");
        println!("socket: {}", ipc::socket_path().display());
        return;
    }
    if matches!(arg.as_str(), "brightness-up" | "brightness-down") {
        if let Err(e) = adjust_brightness(arg == "brightness-up") {
            eprintln!("catostv-ctl: {e}");
            std::process::exit(1);
        }
        return;
    }
    if arg == "prepare-cast" {
        prepare_cast();
        return;
    }
    if arg == "show-cast" {
        use catostv_core::{compositor, playback::Source, toplevel};
        let player = Source::CatTube.window();
        if toplevel::list().is_ok_and(|windows| windows.iter().any(|w| w.app_id == player))
            && compositor::show_app_workspace(&mut SystemRunner, true).is_ok()
            && toplevel::activate_fullscreen(player).unwrap_or(false)
        {
            let _ = ipc::send(ShellCommand::CastPlaying);
            return;
        }
        std::process::exit(1);
    }
    if arg == "mapped-key" {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        let cmd = match rest.as_slice() {
            [code] => ShellCommand::mapped_key(code),
            _ => None,
        };
        let Some(cmd) = cmd else {
            eprintln!("usage: catostv-ctl mapped-key <code of a key the Key Mapper can map>");
            std::process::exit(2);
        };
        if let Err(e) = ipc::send(cmd) {
            eprintln!("catostv-ctl: {e}");
            std::process::exit(1);
        }
        return;
    }
    if arg == "raise" {
        let Some(window) = std::env::args().nth(2).filter(|w| !w.is_empty()) else {
            eprintln!("usage: catostv-ctl raise <window>");
            std::process::exit(2);
        };
        match catostv_core::toplevel::activate(&window) {
            Ok(true) => return,
            Ok(false) => eprintln!("catostv-ctl: no window {window}"),
            Err(e) => eprintln!("catostv-ctl: {e}"),
        }
        std::process::exit(1);
    }
    // A key code only comes through `mapped-key` above; `key-captured` is
    // catostv-inputd's alone.
    let Some(cmd) = ShellCommand::parse(&arg).filter(|c| !c.has_code()) else {
        eprintln!("{}", ShellCommand::usage());
        std::process::exit(2);
    };
    let is_volume = matches!(
        cmd,
        ShellCommand::VolumeUp | ShellCommand::VolumeDown | ShellCommand::Mute
    );
    if let Err(e) = ipc::send(cmd) {
        if is_volume && let Some(code) = volume(&arg) {
            std::process::exit(code);
        }
        eprintln!("catostv-ctl: {e}");
        std::process::exit(1);
    }
}
