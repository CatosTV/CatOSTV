//! Remap Bluetooth buttons by evdev code, before XKB sees them.

use catostv_core::evdev::{self, EV_KEY, RawEvent};
use catostv_core::ipc::{self, ShellCommand};
use catostv_core::uinput::{self, Front};
use catostv_core::{key_mapper, prefs};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};

const NORMAL: u32 = 2;
const SYNC: u32 = 1;
const GRAB: i32 = 3;
const UNGRAB: i32 = 4;
const OPEN_MANAGED: i32 = -2;
const VIRTUAL_BUS: i32 = 6;
const O_NONBLOCK: i32 = 0o4000;
const AGAIN: i32 = -11;
const EV_REP: u32 = 20;

// This is the libevdev runtime library installed with libinput.
#[link(name = "libevdev.so.2", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn libevdev_new_from_fd(fd: i32, dev: *mut *mut c_void) -> i32;
    fn libevdev_free(dev: *mut c_void);
    fn libevdev_grab(dev: *mut c_void, mode: i32) -> i32;
    fn libevdev_set_id_bustype(dev: *mut c_void, bus: i32);
    fn libevdev_set_name(dev: *mut c_void, name: *const std::ffi::c_char);
    fn libevdev_has_event_code(dev: *const c_void, event: u32, code: u32) -> i32;
    fn libevdev_get_event_value(dev: *const c_void, event: u32, code: u32) -> i32;
    fn libevdev_disable_event_type(dev: *mut c_void, event: u32) -> i32;
    fn libevdev_next_event(dev: *mut c_void, flags: u32, event: *mut RawEvent) -> i32;
    fn libevdev_uinput_create_from_device(
        dev: *const c_void,
        fd: i32,
        relay: *mut *mut c_void,
    ) -> i32;
    fn libevdev_uinput_destroy(relay: *mut c_void);
    fn libevdev_uinput_write_event(relay: *const c_void, event: u32, code: u32, value: i32) -> i32;
}

type Mappings = BTreeMap<u16, key_mapper::Action>;

/// Keep down and up on the same device even if capture or prefs change
/// between them. Mapped actions run once on release.
#[derive(Default)]
struct Keys {
    down: HashSet<u16>,
    consumed: HashMap<u16, bool>,
}

impl Keys {
    fn route(
        &mut self,
        event: &RawEvent,
        capture: bool,
        mappings: &Mappings,
        dispatch: bool,
    ) -> (bool, Option<ShellCommand>) {
        if event.ev_type != EV_KEY {
            return (true, None);
        }
        let code = event.code;
        match event.value {
            1 => {
                self.down.insert(code);
                if dispatch && key_mapper::remote_key_supported(code) {
                    if capture {
                        self.consumed.insert(code, false);
                        return (false, Some(ShellCommand::KeyCaptured(code)));
                    }
                    if mappings.contains_key(&code) {
                        self.consumed.insert(code, true);
                        return (false, None);
                    }
                }
            }
            0 => {
                self.down.remove(&code);
                if let Some(mapped) = self.consumed.remove(&code) {
                    return (
                        false,
                        (mapped && dispatch).then_some(ShellCommand::MappedKey(code)),
                    );
                }
            }
            _ => {}
        }
        (!self.consumed.contains_key(&code), None)
    }
}

struct Device {
    _file: File,
    source: *mut c_void,
    relay: *mut c_void,
    relay_ready: Instant,
    grabbed: bool,
    keys: Keys,
    syncing: bool,
}

impl Device {
    fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK)
            .open(path)?;
        let mut source = ptr::null_mut();
        // SAFETY: libevdev initializes source on success; file outlives it.
        check(unsafe { libevdev_new_from_fd(file.as_raw_fd(), &mut source) })?;
        let mut keys = Keys::default();
        // SAFETY: the source is live and libevdev supplies the initial state.
        keys.down.extend((1..=0x2ffu16).filter(|&code| unsafe {
            libevdev_get_event_value(source, EV_KEY.into(), code.into()) != 0
        }));
        Ok(Self {
            _file: file,
            source,
            relay: ptr::null_mut(),
            relay_ready: Instant::now(),
            grabbed: false,
            keys,
            syncing: false,
        })
    }

    fn should_grab(&self, capture: bool, mappings: &Mappings) -> bool {
        capture
            || mappings.keys().any(|&code| {
                // SAFETY: the source belongs to this thread and is alive.
                unsafe { libevdev_has_event_code(self.source, EV_KEY.into(), code.into()) != 0 }
            })
    }

    fn grab(&mut self, grab: bool) -> io::Result<()> {
        // SAFETY: the source belongs to this thread and is alive.
        check(unsafe { libevdev_grab(self.source, if grab { GRAB } else { UNGRAB }) })?;
        self.grabbed = grab;
        Ok(())
    }

    fn prepare_relay(&mut self) -> io::Result<()> {
        if self.relay.is_null() {
            // SAFETY: source is live and the name is NUL terminated.
            unsafe {
                libevdev_set_id_bustype(self.source, VIRTUAL_BUS);
                libevdev_set_name(self.source, c"CatosTV Bluetooth remote".as_ptr());
                // The physical device supplies repeat events.
                libevdev_disable_event_type(self.source, EV_REP);
                check(libevdev_uinput_create_from_device(
                    self.source,
                    OPEN_MANAGED,
                    &mut self.relay,
                ))?;
            }
            // Give libinput time to open the clone before taking the source.
            self.relay_ready = Instant::now() + Duration::from_millis(300);
        }
        Ok(())
    }

    fn update(
        &mut self,
        capture: bool,
        mappings: &Mappings,
        mut send: impl FnMut(ShellCommand),
    ) -> io::Result<()> {
        let want = self.should_grab(capture, mappings);
        if want {
            self.prepare_relay()?;
        }
        // Drain events queued before the grab; libinput already saw them.
        let mut drained = false;
        for _ in 0..256 {
            let mut event = RawEvent::default();
            let flags = if self.syncing { SYNC } else { NORMAL };
            // SAFETY: RawEvent matches input_event on our 64-bit Linux targets.
            match unsafe { libevdev_next_event(self.source, flags, &mut event) } {
                AGAIN if self.syncing => {
                    self.syncing = false;
                    continue;
                }
                AGAIN => {
                    drained = true;
                    break;
                }
                1 => {
                    self.syncing = true;
                    if event.ev_type == 0 && event.code == 3 {
                        self.keys
                            .consumed
                            .values_mut()
                            .for_each(|mapped| *mapped = false);
                        continue; // SYN_DROPPED; forward the repaired state below.
                    }
                }
                result => check(result)?,
            }
            let dispatch = self.grabbed && !self.syncing;
            let (forward, command) = self.keys.route(&event, capture, mappings, dispatch);
            if self.grabbed && forward {
                // SAFETY: a successful grab requires a live relay.
                check(unsafe {
                    libevdev_uinput_write_event(
                        self.relay,
                        event.ev_type.into(),
                        event.code.into(),
                        event.value,
                    )
                })?;
            }
            if let Some(command) = command {
                send(command);
            }
        }
        if drained && self.keys.down.is_empty() {
            if want && !self.grabbed && self.relay_ready <= Instant::now() {
                // Mouse mode may already own the device. Try again next time.
                let _ = self.grab(true);
            } else if !want && self.grabbed {
                self.grab(false)?;
            }
        }
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: both pointers are owned here and the source fd is open.
        unsafe {
            if !self.relay.is_null() {
                libevdev_uinput_destroy(self.relay);
            }
            libevdev_free(self.source);
        }
    }
}

fn check(result: i32) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(-result))
    } else {
        Ok(())
    }
}

pub fn start(dev_dir: PathBuf, sys_dir: PathBuf) -> io::Result<()> {
    let sender = UnixDatagram::unbound()?;
    // Never stop forwarding a remote to wait for the shell.
    sender.set_nonblocking(true)?;
    std::thread::Builder::new()
        .name("bluetooth-remotes".into())
        .spawn(move || run(&dev_dir, &sys_dir, sender))?;
    Ok(())
}

fn run(dev_dir: &Path, sys_dir: &Path, sender: UnixDatagram) {
    let socket = ipc::socket_path();
    let mut devices = HashMap::<PathBuf, Device>::new();
    let mut next_scan = Instant::now();
    let mut next_prefs = next_scan;
    let mut mappings = Mappings::new();
    let mut capture = false;
    let mut last = None;
    loop {
        let now = Instant::now();
        if now >= next_scan {
            for info in evdev::scan_devices(dev_dir, sys_dir) {
                if info.bluetooth
                    && info.has_ev_key
                    && info.capturable()
                    && !devices.contains_key(&info.path)
                    && let Ok(device) = Device::open(&info.path)
                {
                    devices.insert(info.path, device);
                }
            }
            next_scan = now + evdev::RESCAN_INTERVAL;
        }
        if !devices.is_empty() && now >= next_prefs {
            mappings = prefs::load().key_map;
            capture = key_mapper::capture_active() && uinput::front() == Front::Shell;
            next_prefs = now + Duration::from_millis(60);
        }
        let mut active = false;
        devices.retain(|path, device| {
            let result = device.update(capture, &mappings, |command| {
                // A remote may emit the same button on two event nodes.
                if last.as_ref().is_some_and(|(prev, prev_path, time)| {
                    *prev == command
                        && prev_path != path
                        && now.duration_since(*time) < Duration::from_millis(50)
                }) {
                    return;
                }
                last = Some((command, path.clone(), now));
                let _ = sender.send_to(command.encode().as_bytes(), &socket);
            });
            active |= device.grabbed;
            result.is_ok()
        });
        std::thread::sleep(if devices.is_empty() {
            next_scan.saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(if active { 8 } else { 40 })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_and_maps_a_button_without_a_labwc_binding() {
        let code = 0x16d; // TV Guide
        let mut keys = Keys::default();
        let mut event = RawEvent {
            ev_type: EV_KEY,
            code,
            value: 1,
            ..RawEvent::default()
        };
        let mut mappings = BTreeMap::new();
        assert_eq!(
            keys.route(&event, true, &mappings, true),
            (false, Some(ShellCommand::KeyCaptured(code)))
        );
        mappings.insert(code, key_mapper::Action::Home);
        event.value = 0;
        assert_eq!(keys.route(&event, false, &mappings, true), (false, None));
        event.value = 1;
        assert_eq!(keys.route(&event, false, &mappings, true), (false, None));
        event.value = 2;
        assert_eq!(keys.route(&event, false, &mappings, true), (false, None));
        event.value = 0;
        assert_eq!(
            keys.route(&event, false, &mappings, true),
            (false, Some(ShellCommand::MappedKey(code)))
        );
    }

    #[test]
    fn preserves_navigation_and_pointer_events_during_capture() {
        let mut keys = Keys::default();
        let mappings = BTreeMap::new();
        for ev_type in [EV_KEY, 2] {
            let event = RawEvent {
                ev_type,
                code: 158,
                value: 1,
                ..RawEvent::default()
            };
            assert_eq!(keys.route(&event, true, &mappings, true), (true, None));
        }
    }
}
