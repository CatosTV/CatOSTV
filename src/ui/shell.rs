//! Drawing for `catostv-shell`. Pure presentation of `catostv_core::shell`
//! state: every function reads the state and paints; nothing here decides
//! navigation. Clickable rectangles are registered with `Canvas::hit` so
//! the mouse works everywhere.
//!
//! Layout is on the 1280 × 720 design canvas (see `canvas.rs`).

use crate::canvas::Canvas;
use crate::icons;
use crate::images::Images;
use crate::motion;
use crate::theme::{self, Weight};
use crate::widgets::{self, ButtonStyle, ListRow};
use catostv_core::installer::Scan;
use catostv_core::prefs;
use catostv_core::settings::{self, AppView, Category, RowId, RowKind, ShellContext};
use catostv_core::shell::{
    self, AppOption, BT_OPTIONS, CONFIRM_ITEMS, Overlay, POWER_ITEMS, Page, QUICK_COLS,
    QUICK_ITEMS, QuickApp, QuickAppItem, QuickItem, STORE_CATS, STORE_COLS, SearchFocus, SearchHit,
    Shell, StoreCat, StoreItem, StoreJob, TOP_ITEMS, Target, TopItem,
};
use eframe::egui::{Align2, Color32, Rect};
use std::collections::HashMap;

type C = Canvas<Target>;

/// Local alias for the source-as-key translator (see `crate::i18n`).
fn tr(text: &str) -> String {
    crate::i18n::tr(text)
}

/// Everything the shell screens need besides the core state.
pub struct ShellView<'a> {
    pub shell: &'a Shell,
    pub ctx: &'a ShellContext<'a>,
    pub images: &'a Images,
    /// Flathub app id → appstream icon PNG.
    pub store_icons: &'a HashMap<String, String>,
    /// Toast text and opacity (0–1).
    pub toast: Option<(&'a str, f32)>,
    /// Seconds left on the "keep this resolution?" countdown.
    pub confirm_left: Option<u64>,
    /// Monotonic seconds, for spinners.
    pub now: f64,
    /// The app being opened and seconds since OK (launch bounce).
    pub launching: Option<(&'a str, f32)>,
    /// The launch splash: (app id, seconds since OK, opacity).
    pub launch_splash: Option<(&'a str, f32, f32)>,
    /// That launch also has to start Android.
    pub launch_cold: bool,
    /// Seconds since the shell started (start-up animation).
    pub since_start: f32,
    /// Page-change transition, 0 → 1 over a fraction of a second.
    pub page_t: f32,
    /// Store screenshot URL → downloaded PNG.
    pub shots: &'a HashMap<String, String>,
    /// Recents previews: app id → (capture, blurred copy).
    pub thumbs: &'a HashMap<String, (String, String)>,
    /// CPU and memory per app.
    pub usage: &'a catostv_core::usage::Usage,
    /// Catfyn pictures (URL → cached PNG) and the ones this frame wanted.
    pub fin_cache: &'a HashMap<String, Option<String>>,
    pub fin_wanted: &'a std::cell::RefCell<Vec<String>>,
    /// On top of an app: only Quick settings and the volume panel are
    /// drawn, the app shows through everywhere else.
    pub over_app: bool,
    /// Draw nothing at all (just before the window goes behind an app).
    pub blank: bool,
    /// Volume panel slide-in, 0 → 1.
    pub volume_t: f32,
    /// The screensaver, over everything but the volume panel.
    pub saver: Option<crate::ui::saver::SaverView<'a>>,
    /// Pictures behind the interface (Settings → Customization → Home
    /// background); `None` for the glow.
    pub home_bg: Option<&'a crate::saver::Slideshow>,
}

pub struct Clock {
    pub time: String,
    pub date: String,
    pub hour: u32,
}

/// The wall clock, in 24-hour or 12-hour form (Settings → Customization).
pub fn clock(h24: bool) -> Clock {
    let now = chrono::Local::now();
    Clock {
        time: now
            .format(if h24 { "%H:%M" } else { "%-I:%M %p" })
            .to_string(),
        date: now.format("%A %-d %B").to_string(),
        hour: chrono::Timelike::hour(&now),
    }
}

fn focus_t(c: &C, id: impl std::hash::Hash + std::fmt::Debug, focused: bool) -> f32 {
    c.anim(id, if focused { 1.0 } else { 0.0 })
}

/// Draw one shell frame.
pub fn draw(c: &C, v: &ShellView) {
    if v.blank {
        return;
    }
    let s = v.shell;
    if v.over_app {
        draw_animated_overlay(c, v);
        if let Some((text, alpha)) = v.toast {
            widgets::toast(c, &tr(text), alpha);
        }
        draw_volume_panel(c, v);
        return;
    }
    if let Some(sv) = &v.saver {
        crate::ui::saver::draw(c, sv);
        draw_volume_panel(c, v);
        return;
    }
    let tint = match s.page {
        Page::Home => v
            .ctx
            .apps
            .get(s.rail_index)
            .map(|a| theme::app_rgb(&a.entry.accent)),
        _ => None,
    };
    // Same clock on every page (no jump when leaving Home); only Home
    // keeps frames coming, so elsewhere the light simply holds still.
    backdrop(c, v, tint);
    let fin_open = s.fin.is_some() || s.files.is_some();
    let key = (
        s.page,
        s.store_details.as_ref().map(|(id, _)| id.clone()),
        fin_open,
        v.ctx.prefs.theme,
    );
    let enter = c.entrance("shell-content", key, motion::PAGE);
    let content = c.translated(0.0, 14.0 * (1.0 - enter)).opacity(enter);
    if let Some(f) = &s.fin {
        let pics = crate::ui::fin::FinPics {
            images: v.images,
            cache: v.fin_cache,
            wanted: v.fin_wanted,
        };
        crate::ui::fin::draw(
            &content,
            f,
            &v.ctx.media.accounts,
            v.ctx.prefs,
            &pics,
            v.now,
        );
    } else if let Some(f) = &s.files {
        crate::ui::files::draw(&content, f, v.images, v.now);
    } else {
        match s.page {
            Page::Home => draw_home(&content, v),
            Page::Recents => draw_recents(&content, v),
            Page::Apps => draw_apps(&content, v),
            Page::Store => draw_store(&content, v),
            Page::Search => draw_search(&content, v),
            Page::Settings => draw_settings(&content, v),
        }
    }
    if s.page != Page::Settings && !fin_open {
        draw_top_bar(c, v);
    }
    draw_animated_overlay(c, v);
    if let Some((id, secs, k)) = v.launch_splash {
        draw_launch_splash(c, v, id, secs, k);
    }
    if let Some((text, alpha)) = v.toast {
        widgets::toast(c, &tr(text), alpha);
    }
    if v.since_start < INTRO_SECS {
        draw_intro(c, v.since_start);
    }
    // Last: nothing covers the volume panel.
    draw_volume_panel(c, v);
}

fn draw_animated_overlay(c: &C, v: &ShellView) {
    let current = v.shell.overlay();
    let shown = c.remember("last-overlay", |old: Option<Option<Overlay>>| {
        current.cloned().or_else(|| old.flatten())
    });
    let open = c.anim_ease(
        "overlay-visible",
        if current.is_some() { 1.0 } else { 0.0 },
        motion::SHEET,
    );
    if open < 0.001 {
        return;
    }
    let Some(overlay) = shown else { return };
    let enter = c.entrance(
        "overlay-kind",
        std::mem::discriminant(&overlay),
        motion::SHEET,
    );
    let k = open.min(enter);
    // Keep the scrim still when one panel opens another.
    c.opacity(open).scrim();
    c.hit(c.screen, Target::Outside);
    let side = matches!(
        overlay,
        Overlay::Quick { .. }
            | Overlay::QuickNetwork { .. }
            | Overlay::QuickBluetooth { .. }
            | Overlay::QuickVpn { .. }
            | Overlay::Ethernet { .. }
    );
    let panel = c
        .translated(
            if side { 28.0 * (1.0 - k) } else { 0.0 },
            if side { 0.0 } else { 16.0 * (1.0 - k) },
        )
        .opacity(k)
        .without_scrim();
    let panel = if current.is_some() {
        panel
    } else {
        panel.passive()
    };
    draw_overlay(&panel, v, &overlay);
}

/// Behind every page: the drifting glow, or softly blurred pictures that
/// change slowly, dimmed so the interface reads on any of them.
fn backdrop(c: &C, v: &ShellView, tint: Option<theme::Rgb>) {
    if theme::flat() {
        c.background_at(None, false, v.now);
        return;
    }
    use crate::ui::saver::slide_for;
    let Some(show) = v.home_bg.filter(|s| s.cur.is_some()) else {
        c.background_at(tint, true, v.now);
        return;
    };
    if show.prev.is_none() && show.fade() < 1.0 {
        // The first picture fades in over the glow.
        c.background_at(tint, true, v.now);
    }
    if let Some(p) = &show.prev {
        slide_for(c, p, 1.0, show.secs);
    }
    if let Some(s) = &show.cur {
        slide_for(c, s, show.fade(), show.secs);
    }
    c.fill(c.screen, 0.0, theme::rgba(theme::BG_TOP, 110));
    if let Some(t) = tint {
        c.fill(c.screen, 0.0, theme::rgba(t, 16));
    }
    // Deeper towards the bottom, where the apps and rows are.
    c.vgradient(
        c.screen,
        theme::rgba(theme::BLACK, 0),
        theme::rgba(theme::BLACK, 90),
    );
}

/// How long the start-up animation lasts (seconds).
pub const INTRO_SECS: f32 = 2.6;

/// Start-up: the mark rises out of a soft glow, the name and "a libre TV
/// experience" fade in under it, then everything dissolves into Home
///
fn draw_intro(c: &C, secs: f32) {
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        1.0 - (1.0 - x).powi(3)
    };
    // Whole overlay fades out over the last 0.6 s.
    let out = 1.0 - ease((secs - (INTRO_SECS - 0.6)) / 0.6);
    if out <= 0.0 {
        return;
    }
    let a = |v: f32| (v * out).clamp(0.0, 255.0) as u8;
    c.fill(c.screen, 0.0, theme::rgba(theme::BG_BOTTOM, a(255.0)));
    let accent = theme::accent_rgb();
    let bloom = ease(secs / 1.2);
    c.glow(640.0, 330.0, 260.0 + 220.0 * bloom, accent, a(70.0 * bloom));
    c.glow_ellipse(
        640.0,
        360.0,
        700.0,
        160.0,
        -0.25,
        (232, 116, 52),
        a(26.0 * bloom),
    );
    // The mark: scales up from 70 % with a little overshoot.
    let m = ease(secs / 0.9);
    let size = 96.0 * (0.7 + 0.3 * m + 0.05 * (m * std::f32::consts::PI).sin());
    let rise = 18.0 * (1.0 - m);
    let rect = c.r(640.0 - size / 2.0, 250.0 - size / 2.0 + rise, size, size);
    c.shadow(
        rect,
        size * 0.3,
        10.0,
        50.0,
        theme::rgba(accent, a(120.0 * m)),
    );
    c.fill(rect, size * 0.3, theme::rgba(accent, a(255.0 * m)));
    icons::draw(
        c,
        "tv",
        640.0,
        250.0 + rise + size * 0.04,
        size * 0.55,
        theme::rgba(theme::WHITE, a(255.0 * m)),
    );
    let name = ease((secs - 0.45) / 0.7);
    c.text(
        640.0,
        340.0 + 10.0 * (1.0 - name),
        Align2::CENTER_TOP,
        "CatosTV",
        54.0,
        theme::rgba(theme::INK, a(255.0 * name)),
        Weight::Semibold,
    );
    let line = ease((secs - 0.9) / 0.7);
    c.text(
        640.0,
        414.0 + 8.0 * (1.0 - line),
        Align2::CENTER_TOP,
        &tr("A libre TV experience"),
        20.0,
        theme::rgba(theme::INK, a(150.0 * line)),
        Weight::Regular,
    );
    // A thin shimmer that runs under the text while it settles.
    let sweep = ((secs - 0.9) / 1.2).clamp(0.0, 1.0);
    if sweep > 0.0 && sweep < 1.0 {
        let x = 520.0 + 240.0 * sweep;
        c.glow_ellipse(
            x,
            462.0,
            90.0,
            3.0,
            0.0,
            theme::WHITE,
            a(120.0 * (1.0 - sweep)),
        );
    }
}

// ------------------------------------------------------------------ top bar

fn draw_top_bar(c: &C, v: &ShellView) {
    let s = v.shell;
    let (y, h) = (24.0, 52.0);
    // Brand pill.
    let brand = c.r(52.0, y, 146.0, h);
    c.glass(brand, h / 2.0);
    icons::logo(c, 64.0, y + (h - 32.0) / 2.0, 32.0);
    c.text(
        108.0,
        y + h / 2.0,
        Align2::LEFT_CENTER,
        "CatosTV",
        18.0,
        theme::text(),
        Weight::Semibold,
    );

    // Navigation pill, centred.
    let no_overlay = s.overlay().is_none();
    let items: Vec<(usize, TopItem)> = TOP_ITEMS
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, it)| *it != TopItem::Quick)
        .collect();
    let labels_s: Vec<String> = items.iter().map(|(_, it)| tr(it.label())).collect();
    let labels: Vec<&str> = labels_s.iter().map(String::as_str).collect();
    let selected = items.iter().position(|(_, it)| it.page() == Some(s.page));
    let focus = (no_overlay && s.top_focus)
        .then(|| items.iter().position(|(i, _)| *i == s.top_index))
        .flatten();
    let on_quick = no_overlay && s.top_focus && s.top_index == TOP_ITEMS.len() - 1;
    for ((i, _), rect) in items.iter().zip(widgets::tab_bar(
        c, "top", 640.0, y, h, &labels, selected, focus, on_quick,
    )) {
        c.hit(rect, Target::Top(*i));
    }

    // Status pill = Control Center: clock, then the network, Bluetooth and
    // sound icons evenly spaced; the pill fits its contents (the
    // clock used to touch the first icon while the others drifted apart).
    let quick = TOP_ITEMS.len() - 1;
    let clock = clock(v.ctx.prefs.clock_24h);
    let time_w = c.text_width(&clock.time, 17.0, Weight::Semibold);
    let (pad, gap, icon_step) = (22.0, 22.0, 30.0);
    // A lock first while a VPN is on.
    let vpn_on = v.ctx.sys.vpns.iter().any(|x| x.on());
    let n_icons = if vpn_on { 4.0 } else { 3.0 };
    let w = pad + time_w + gap + n_icons * icon_step - 6.0 + pad;
    let rect = c.r(1228.0 - w, y, w, h);
    let t = focus_t(
        c,
        ("top", quick),
        no_overlay && s.top_focus && s.top_index == quick,
    );
    c.glass(rect, h / 2.0);
    if t > 0.01 {
        widgets::bar_pill(c, rect, h / 2.0, t);
    }
    c.hit(rect, Target::Top(quick));
    let update_available = matches!(
        &v.ctx.sys.updates.check,
        Some(Ok(catostv_core::updates::Check::Available(_)))
    ) || v
        .ctx
        .sys
        .updates
        .apps_check
        .as_ref()
        .is_some_and(|result| result.as_ref().is_ok_and(|apps| !apps.is_empty()));
    if update_available {
        c.circle(1218.0, y + 10.0, 3.5, theme::accent());
    }
    let ink = widgets::mix(theme::text(), theme::on_accent(), t);
    let cy = y + h / 2.0;
    let x0 = 1228.0 - w + pad;
    c.text(
        x0,
        cy,
        Align2::LEFT_CENTER,
        &clock.time,
        17.0,
        ink,
        Weight::Semibold,
    );
    let sys = v.ctx.sys;
    let online = sys.net.as_ref().is_some_and(|n| n.online);
    let muted = sys.volume.is_some_and(|v| v.muted);
    let dim = |on: bool| {
        let base = if on { theme::text2() } else { theme::text3() };
        widgets::mix(base, theme::on_accent(), t)
    };
    let wired = sys.net.as_ref().is_some_and(|n| n.wired());
    let mut ix = x0 + time_w + gap + 12.0;
    if vpn_on {
        icons::draw(
            c,
            "lock",
            ix,
            cy,
            15.0,
            widgets::mix(theme::accent(), theme::on_accent(), t),
        );
        ix += icon_step;
    }
    icons::draw(
        c,
        if wired { "ethernet" } else { "wifi" },
        ix,
        cy,
        16.0,
        dim(online),
    );
    icons::draw(
        c,
        "bluetooth",
        ix + icon_step,
        cy,
        15.0,
        dim(sys.bluetooth.powered),
    );
    icons::draw(
        c,
        if muted { "muted" } else { "speaker" },
        ix + 2.0 * icon_step,
        cy,
        16.0,
        dim(!muted),
    );
}

// --------------------------------------------------------------------- home

/// From OK until the app is on screen: the app's icon on its frosted card,
/// its name, and after a moment a spinner. A line says what is going on
/// when it takes a while.
/// The volume panel on the right edge: mute, the level and the number,
/// with the output it plays on beside it ("‹" = Left changes it). Left
/// opens the outputs list in that place. A ring shows which part has
/// the focus.
fn draw_volume_panel(c: &C, v: &ShellView) {
    use catostv_core::volume_panel::{sink_icon, sink_label};
    let open = c.anim_ease(
        "volume-visible",
        if v.shell.volume.is_some() { 1.0 } else { 0.0 },
        motion::SHEET,
    );
    let shown = c.remember(
        "last-volume",
        |old: Option<Option<catostv_core::volume_panel::VolumePanel>>| {
            v.shell.volume.clone().or_else(|| old.flatten())
        },
    );
    let Some(panel) = shown.filter(|_| open > 0.001) else {
        return;
    };
    let c = c.opacity(open);
    let c = if v.shell.volume.is_some() {
        c
    } else {
        c.passive()
    };
    let c = &c;
    let vol = v.ctx.sys.volume.unwrap_or_default();
    let sinks = &v.ctx.sys.sinks;
    let ease = (1.0 - (1.0 - v.volume_t.clamp(0.0, 1.0)).powi(3)).min(open);
    let (w, h) = (64.0, 280.0);
    let x = 1280.0 - 28.0 - w + (1.0 - ease) * (w + 440.0);
    let y = 220.0;
    let cx = x + w / 2.0;
    let pill = c.r(x, y, w, h);
    if theme::flat() {
        c.fill(pill, w / 2.0, theme::surface(3));
    } else {
        c.sheet(pill, w / 2.0);
    }
    let list_open = panel.outputs.is_some();
    let ring = c.anim("volume-ring", if list_open { 0.0 } else { 1.0 });
    if ring > 0.01 {
        c.outline(
            widgets::grow(pill, 0.0),
            w / 2.0,
            2.0,
            if theme::flat() {
                theme::accent_a((85.0 * ring) as u8)
            } else {
                theme::rgba(theme::WHITE, (150.0 * ring) as u8)
            },
        );
    }

    // Mute: lit while muted (OK toggles it).
    let my = y + 36.0;
    if vol.muted {
        c.circle(cx, my, 22.0, theme::accent());
    } else {
        c.circle(
            cx,
            my,
            22.0,
            if theme::flat() {
                theme::primary_container()
            } else {
                theme::rgba(theme::WHITE, 18)
            },
        );
    }
    icons::draw(
        c,
        if vol.muted { "muted" } else { "speaker" },
        cx,
        my,
        18.0,
        if vol.muted {
            theme::on_accent()
        } else {
            theme::text()
        },
    );

    // The level, filled from the bottom.
    let (tw, ty, th) = (28.0, y + 70.0, 160.0);
    c.fill(
        c.r(cx - tw / 2.0, ty, tw, th),
        tw / 2.0,
        if theme::flat() {
            theme::surface(4)
        } else {
            theme::rgba(theme::WHITE, 22)
        },
    );
    let k = c.anim("volume-level", vol.percent as f32 / 100.0);
    if k > 0.005 {
        let fh = (th * k).max(tw);
        c.fill(
            c.r(cx - tw / 2.0, ty + th - fh, tw, fh),
            tw / 2.0,
            if vol.muted {
                theme::text3()
            } else {
                theme::accent()
            },
        );
    }
    c.text(
        cx,
        y + h - 26.0,
        Align2::CENTER_CENTER,
        &vol.percent.to_string(),
        16.0,
        if vol.muted {
            theme::text3()
        } else {
            theme::text()
        },
        Weight::Semibold,
    );

    let output_label = |i: usize| {
        let label = sink_label(sinks, i);
        if label == sinks[i].name {
            label
        } else {
            tr(&label)
        }
    };
    let current = sinks.iter().position(|s| s.is_default);
    let Some(index) = panel.outputs else {
        // The output it plays on, with a hint that Left changes it.
        let Some(i) = current else {
            return;
        };
        let name = c.fit(&output_label(i), 230.0, 15.0, Weight::Medium);
        let cw = 92.0 + c.text_width(&name, 15.0, Weight::Medium);
        let left = x - 12.0 - cw;
        let ly = y + h - 25.0;
        c.sheet(c.r(left, y + h - 50.0, cw, 50.0), 25.0);
        icons::draw(c, "back", left + 22.0, ly, 12.0, theme::text3());
        icons::draw(
            c,
            sink_icon(sinks[i].kind),
            left + 50.0,
            ly,
            16.0,
            theme::text2(),
        );
        c.text(
            left + 70.0,
            ly,
            Align2::LEFT_CENTER,
            &name,
            15.0,
            theme::text2(),
            Weight::Medium,
        );
        return;
    };

    // The outputs list, in focus; its bottom lines up with the panel.
    let lw = 380.0;
    let lh = 70.0 + sinks.len().max(1) as f32 * 56.0;
    let lx = x - 12.0 - lw;
    let ly = (y + h - lh).max(40.0);
    let list = c.r(lx, ly, lw, lh);
    c.sheet(list, 28.0);
    c.outline(
        list,
        28.0,
        2.0,
        if theme::flat() {
            theme::accent_a(85)
        } else {
            theme::rgba(theme::WHITE, 150)
        },
    );
    c.text(
        lx + 24.0,
        ly + 34.0,
        Align2::LEFT_CENTER,
        &tr("Sound output"),
        17.0,
        theme::text(),
        Weight::Semibold,
    );
    let at = c.anim("volume-output", index as f32 * 56.0);
    widgets::focus_pill(
        c,
        c.r(lx + 10.0, ly + 58.0 + at, lw - 20.0, 50.0),
        25.0,
        1.0,
    );
    for (i, sink) in sinks.iter().enumerate() {
        let ry = ly + 58.0 + i as f32 * 56.0 + 25.0;
        let focused = i == index;
        let ink = if focused {
            theme::text()
        } else {
            theme::text2()
        };
        icons::draw(c, sink_icon(sink.kind), lx + 40.0, ry, 16.0, ink);
        c.text(
            lx + 66.0,
            ry,
            Align2::LEFT_CENTER,
            &c.fit(&output_label(i), lw - 120.0, 15.0, Weight::Medium),
            15.0,
            ink,
            Weight::Medium,
        );
        if sink.is_default {
            icons::draw(c, "check", lx + lw - 34.0, ry, 14.0, theme::accent());
        }
    }
}

fn draw_launch_splash(c: &C, v: &ShellView, id: &str, secs: f32, fade: f32) {
    let Some(app) = v.ctx.apps.iter().find(|a| a.entry.id == id) else {
        return;
    };
    let ease = |x: f32| 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3);
    let k = ease(secs / 0.3) * fade;
    let a = |x: f32| (x * k).round().clamp(0.0, 255.0) as u8;
    let tint = theme::app_rgb(&app.entry.accent);
    c.hit(c.screen, Target::Outside);
    c.fill(c.screen, 0.0, theme::rgba(theme::BG_TOP, a(238.0)));
    c.fill(c.screen, 0.0, theme::rgba(tint, a(26.0)));
    let grow = 0.9 + 0.1 * ease(secs / 0.45);
    let side = 196.0 * grow;
    let (cx, cy) = (640.0, 300.0);
    let card = c.r(cx - side / 2.0, cy - side / 2.0, side, side);
    c.shadow(card, 48.0, 22.0, 60.0, theme::rgba(tint, a(90.0)));
    c.fill(card, 48.0, theme::rgba(theme::BG_TOP, a(160.0)));
    c.fill(card, 48.0, theme::rgba(tint, a(56.0)));
    c.frost_edge(card, 48.0, 1.6);
    widgets::app_icon(c, v.images, app, cx, cy, 104.0 * grow, a(255.0));
    let name = c.fit(&app.entry.name, 720.0, 34.0, Weight::Semibold);
    c.text(
        cx,
        cy + side / 2.0 + 30.0,
        Align2::CENTER_TOP,
        &name,
        34.0,
        theme::rgba(theme::INK, a(255.0)),
        Weight::Semibold,
    );
    if fade >= 1.0 && secs > 0.6 {
        widgets::spinner(c, cx, cy + side / 2.0 + 118.0, 16.0, v.now);
    }
    if fade >= 1.0 && secs > 3.0 {
        let line = tr(if v.launch_cold {
            "Starting Android"
        } else {
            "Still opening"
        });
        let t = ease((secs - 3.0) / 0.4);
        c.text(
            cx,
            cy + side / 2.0 + 156.0,
            Align2::CENTER_TOP,
            &line,
            22.0,
            theme::rgba(theme::INK, (150.0 * t) as u8),
            Weight::Regular,
        );
    }
}

fn home_now_playing(
    c: &C,
    v: &ShellView,
    item: &catostv_core::playback::NowPlaying,
    focused: bool,
    width: f32,
) {
    let t = focus_t(c, ("home-player-focus", item.source.app()), focused);
    let rect = c.r(64.0, 122.0, width, 220.0);
    if theme::flat() {
        c.fill(
            rect,
            28.0,
            widgets::mix(theme::surface(2), theme::primary_container(), t),
        );
    } else {
        c.glass(rect, 28.0);
        c.fill(rect, 28.0, theme::accent_a((24.0 * t) as u8));
    }
    if t > 0.001 {
        c.outline(
            rect,
            28.0,
            if theme::flat() { 3.0 } else { 2.5 },
            if theme::flat() {
                theme::focus_edge(t)
            } else {
                theme::accent_a((255.0 * t) as u8)
            },
        );
    }
    let picture = c.r(84.0, 142.0, 304.0, 171.0);
    c.fill(
        picture,
        18.0,
        if theme::flat() {
            theme::surface(3)
        } else {
            theme::glass_hi()
        },
    );
    let pics = crate::ui::fin::FinPics {
        images: v.images,
        cache: v.fin_cache,
        wanted: v.fin_wanted,
    };
    let artwork = item
        .artwork
        .iter()
        .filter_map(|url| pics.get(c, url).map(|tex| (url, tex)))
        .next();
    if let Some((url, tex)) = artwork {
        c.image_rounded_uv(
            picture,
            18.0,
            tex,
            crate::ui::fin::cover(pics.size(url), 304.0, 171.0),
            Color32::WHITE,
        );
    } else {
        icons::draw(c, item.source.icon(), 236.0, 227.5, 76.0, theme::accent());
    }
    let label = tr("Now playing  ·  %1").replace("%1", item.source.label());
    c.text(
        416.0,
        160.0,
        Align2::LEFT_CENTER,
        &label,
        15.0,
        theme::text2(),
        Weight::Semibold,
    );
    let title = c.clipped(416.0, 178.0, width - 384.0, 66.0);
    let title_width = if width < 1152.0 {
        width - 432.0
    } else {
        width - 384.0
    };
    title.text(
        416.0,
        206.0,
        Align2::LEFT_CENTER,
        &title.fit(&item.title, title_width, 30.0, Weight::Semibold),
        30.0,
        theme::text(),
        Weight::Semibold,
    );
    let time = match item.duration {
        Some(d) => format!(
            "{} / {}",
            catostv_core::playback::clock(item.position),
            catostv_core::playback::clock(d)
        ),
        None => catostv_core::playback::clock(item.position),
    };
    let detail = if item.paused {
        tr("Paused  ·  %1").replace("%1", &time)
    } else {
        time
    };
    c.text(
        416.0,
        265.0,
        Align2::LEFT_CENTER,
        &detail,
        16.0,
        theme::text2(),
        Weight::Medium,
    );
    if let Some(f) = item.fraction() {
        let f = c.anim(
            ("home-playback-progress", item.source.app(), &item.title),
            f,
        );
        c.fill(
            c.r(416.0, 302.0, width - 582.0, 4.0),
            2.0,
            if theme::flat() {
                theme::surface(4)
            } else {
                theme::glass_hi()
            },
        );
        c.fill(
            c.r(416.0, 302.0, (width - 582.0) * f, 4.0),
            2.0,
            theme::accent(),
        );
    }
    let button = c.r(width - 132.0, 276.0, 164.0, 44.0);
    c.fill(
        button,
        22.0,
        widgets::mix(
            if theme::flat() {
                theme::surface(3)
            } else {
                theme::glass_hi()
            },
            theme::accent(),
            t,
        ),
    );
    c.text(
        width - 50.0,
        298.0,
        Align2::CENTER_CENTER,
        &tr(if item.paused {
            "Resume video"
        } else {
            "Return to video"
        }),
        15.0,
        widgets::mix(theme::text(), theme::on_accent(), t),
        Weight::Semibold,
    );
    if v.ctx
        .media
        .now_playing
        .iter()
        .any(|p| p.source == item.source)
        && v.shell.home_media.is_none()
    {
        c.hit(rect, Target::NowPlaying(item.source));
    }
}

fn draw_home(c: &C, v: &ShellView) {
    let s = v.shell;
    let flat = theme::flat();
    let apps = v.ctx.apps;
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        1.0 - (1.0 - x).powi(3)
    };
    let bounce_of = |app: &AppView| {
        v.launching
            .filter(|(id, _)| *id == app.entry.id)
            .map_or(0.0, |(_, secs)| widgets::launch_bounce(secs))
    };
    // Down from the apps: the "Continue watching" row (Catfyn)
    // slides up, the apps slide away, and the focused show fills the hero.
    let media = &v.ctx.media.home;
    let server = v
        .ctx
        .media
        .accounts
        .home()
        .map(|a| a.server.as_str())
        .unwrap_or("");
    let pics = crate::ui::fin::FinPics {
        images: v.images,
        cache: v.fin_cache,
        wanted: v.fin_wanted,
    };
    let in_media = s.home_media.is_some() && !media.is_empty();
    let shift = c.anim("home-shift", if in_media { 1.0 } else { 0.0 });
    let player_t = c.anim(
        "home-has-player",
        if !v.ctx.media.now_playing.is_empty() {
            1.0
        } else {
            0.0
        },
    );
    if let Some(it) = s
        .home_media
        .and_then(|(r, i)| v.ctx.media.item(r, i))
        .filter(|_| !flat)
    {
        crate::ui::fin::home_backdrop(c, &pics, server, it);
        crate::ui::fin::home_hero(c, it);
    }
    // Hero: the focused app, large. No marketing copy, no "X is running"
    // banner and no "Android" / "Store app" label
    // an app is an app.
    if !flat
        && shift < 0.5
        && player_t < 0.999
        && let Some(app) = apps.get(s.rail_index)
    {
        let hero = c.opacity(1.0 - player_t);
        let c = &hero;
        let k = ease(c.appear(("hero", &app.entry.id), 0.35));
        let name = c.fit(&app.entry.name, 760.0, 58.0, Weight::Semibold);
        c.text(
            64.0 - 14.0 * (1.0 - k),
            150.0,
            Align2::LEFT_TOP,
            &name,
            58.0,
            theme::rgba(theme::INK, (255.0 * k) as u8),
            Weight::Semibold,
        );
        let sub = &app.entry.subtitle;
        if !sub.is_empty() && sub != "Android" {
            let sub = tr(sub);
            c.text(
                66.0 - 14.0 * (1.0 - k),
                226.0,
                Align2::LEFT_TOP,
                &sub,
                19.0,
                theme::rgba(theme::INK, (165.0 * k) as u8),
                Weight::Regular,
            );
        }
        // Open apps: a green dot after the name, no label.
        if app.running {
            let nw = c.text_width(&name, 58.0, Weight::Semibold);
            widgets::running_dot(c, 64.0 + nw + 22.0, 190.0);
        }
        if !app.installed {
            widgets::chip(c, 64.0, 272.0, &tr("Not installed"), Some(theme::WARNING));
        }
        // Big frosted icon card on the right; it bounces with the tile
        // while the app opens.
        let lift = bounce_of(app);
        let card = c.r(946.0, 118.0 - 26.0 * lift, 220.0, 220.0);
        let tint = theme::app_rgb(&app.entry.accent);
        c.shadow(card, 52.0, 18.0 + 10.0 * lift, 60.0, theme::rgba(tint, 80));
        if theme::flat() {
            c.fill(card, 48.0, theme::surface(2));
        } else {
            c.fill(card, 52.0, theme::rgba(theme::BG_TOP, 150));
            c.fill(card, 52.0, theme::rgba(tint, 52));
        }
        c.frost_edge(card, 52.0, 1.6);
        widgets::app_icon(
            c,
            v.images,
            app,
            1056.0,
            228.0 - 26.0 * lift,
            104.0 * (0.92 + 0.08 * k),
            255,
        );
    }

    if player_t > 0.001 && shift < 0.999 {
        let retained = c.remember(
            "home-playing-item",
            |old: Option<Vec<catostv_core::playback::NowPlaying>>| {
                if v.ctx.media.now_playing.is_empty() {
                    old.unwrap_or_default()
                } else {
                    v.ctx.media.now_playing.clone()
                }
            },
        );
        let width = if retained.len() > 1 { 900.0 } else { 1152.0 };
        let selected = retained
            .iter()
            .position(|p| Some(p.source) == s.home_player)
            .unwrap_or(0);
        let step = width + 24.0;
        let max_scroll = (retained.len() as f32 * step - 24.0 - 1152.0).max(0.0);
        let (scroll, _) = c.spring(
            "home-players-scroll",
            (selected as f32 * step).min(max_scroll),
            0.5,
            0.86,
        );
        let rail = if flat {
            c.clipped(52.0, 94.0, 1176.0, 280.0)
        } else {
            c.clipped(0.0, 94.0, 1280.0, 280.0)
        };
        for (index, item) in retained.iter().enumerate() {
            let x = index as f32 * step - scroll;
            if x + 64.0 + width < 0.0 || x + 64.0 > 1280.0 {
                continue;
            }
            let layer = rail.opacity(player_t * (1.0 - shift)).translated(
                x,
                16.0 * (1.0 - player_t) - if flat { 660.0 } else { 540.0 } * shift,
            );
            home_now_playing(
                &layer,
                v,
                item,
                index == selected && s.home_now_playing && !s.top_focus && s.overlay().is_none(),
                width,
            );
        }
    }
    let up = if flat { 660.0 } else { 540.0 } * shift;
    let heading_y = if flat {
        260.0 + 138.0 * player_t
    } else {
        384.0
    };
    if flat {
        c.text(
            64.0,
            heading_y - up,
            Align2::LEFT_CENTER,
            &tr("Apps"),
            24.0,
            theme::text(),
            Weight::Semibold,
        );
    } else {
        widgets::section(c, 64.0, heading_y - up, &tr("Apps"));
    }
    let (tw, th, gap) = if flat {
        (216.0, 216.0 * 9.0 / 16.0, 24.0)
    } else {
        (208.0, 117.0, 24.0)
    };
    let step = tw + gap;
    let visible = 5usize;
    let row_y = if flat {
        310.0 + 138.0 * player_t
    } else {
        446.0
    };
    let row_x = if flat {
        let n = apps.len().clamp(1, visible) as f32;
        (1280.0 - n * tw - (n - 1.0) * gap) / 2.0
    } else {
        64.0
    };
    let rail_focus = s.overlay().is_none() && !s.top_focus && !in_media && !s.home_now_playing;
    let moving = s.moving && rail_focus;
    // The row runs to the screen's edge, so the next app peeks in there.
    let rail = c
        .clipped(0.0, 90.0, 1280.0, 630.0)
        .opacity(if flat { 1.0 - shift } else { 1.0 });
    let grow = widgets::home_lift();
    let first = s.rail_index.saturating_sub(visible - 1) as f32;
    let (scroll, _) = c.spring("rail-scroll", first * step, 0.5, 0.86);
    // Where each app sits: by app, not by place, so when an app is moved
    // its neighbours glide out of its way.
    let slot = |i: usize, app: &AppView| {
        let push = match rail_focus.then_some(s.rail_index) {
            Some(f) if i < f => -tw * grow * 0.57,
            Some(f) if i > f => tw * grow * 0.57,
            _ => 0.0,
        };
        let damping = if moving { 0.7 } else { 0.86 };
        c.spring(
            ("rail-x", &app.entry.id),
            i as f32 * step + push,
            0.42,
            damping,
        )
    };
    // The picked-up app is drawn last, over its neighbours.
    let order = (0..apps.len())
        .filter(|&i| !(moving && i == s.rail_index))
        .chain(moving.then_some(s.rail_index));
    for i in order {
        let app = &apps[i];
        let (sx, _) = slot(i, app);
        let x = row_x + sx - scroll;
        if x < -tw || x > 1280.0 {
            continue;
        }
        // Tiles rise into place one after another when Home opens.
        let shown = ease(v.page_t * 2.2 - (i as f32 - first).max(0.0) * 0.12);
        let held = moving && s.rail_index == i;
        // The picked-up app floats a little above the others.
        let float = if held { 5.0 } else { 0.0 };
        let y = row_y + 26.0 * (1.0 - shown) - up - float;
        let rect = rail.r(x, y, tw, th);
        let focused = rail_focus && s.rail_index == i;
        let target = if held {
            1.5
        } else if focused {
            1.0
        } else {
            0.0
        };
        let (t, _) = c.spring(("rail-t", &app.entry.id), target, 0.42, 0.62);
        if held {
            widgets::focus_lift(&rail, widgets::lifted_by(&rail, rect, t, grow), 22.0, 1.0);
        }
        widgets::home_glow(
            &rail,
            widgets::lifted_by(&rail, rect, t, grow),
            22.0,
            t.min(1.0),
            theme::app_rgb(&app.entry.accent),
        );
        widgets::app_tile_lift(&rail, v.images, rect, app, t, bounce_of(app), grow);
        if held {
            let big = widgets::lifted_by(&rail, rect, t, grow);
            let (bx, by) = rail.to_design(big.min);
            let (bw, bh) = rail.dsize(big);
            let (k, _) = c.spring("rail-arrows", 1.0, 0.3, 1.0);
            let a = (255.0 * k) as u8;
            if i > 0 {
                move_arrow(c, bx - 30.0, by + bh / 2.0, false, a);
            }
            if i + 1 < apps.len() {
                move_arrow(c, bx + bw + 30.0, by + bh / 2.0, true, a);
            }
        }
        if !in_media {
            rail.hit(rail.r(x, y, tw, th + 36.0), Target::Rail(i));
        }
    }
    if moving {
        move_hint(c, 1244.0, heading_y + 2.0 - up);
    }
    if !media.is_empty() {
        let focus = if in_media { s.home_media } else { None };
        let y = if flat {
            // Show the heading and thumbnail tops as a cue to browse down.
            620.0 + 20.0 * player_t - (432.0 + 20.0 * player_t) * shift
        } else {
            628.0 - 278.0 * shift
        };
        if y < 734.0 {
            crate::ui::fin::home_rows(c, &pics, server, media, focus, y);
        }
    }
    // No rows because the media server is not answering: say so where
    // they would be.
    if media.is_empty()
        && let Some(note) = &v.ctx.media.home_note
    {
        c.text(
            64.0,
            if flat { 620.0 } else { 648.0 },
            Align2::LEFT_CENTER,
            &c.fit(&tr(note), 1150.0, 16.0, Weight::Regular),
            16.0,
            theme::text3(),
            Weight::Regular,
        );
    }
    if apps.is_empty() {
        c.text(
            64.0,
            if flat { 370.0 } else { 470.0 },
            Align2::LEFT_TOP,
            &tr("Nothing here yet. Find apps in the Store"),
            17.0,
            theme::text3(),
            Weight::Regular,
        );
    }
}

/// A round glass button with a chevron, beside a picked-up app.
fn move_arrow(c: &C, x: f32, y: f32, right: bool, alpha: u8) {
    let r = c.r(x - 20.0, y - 20.0, 40.0, 40.0);
    c.fill(r, 20.0, theme::rgba(theme::WHITE, alpha / 6));
    c.top_highlight(r, 20.0, theme::rgba(theme::WHITE, alpha / 2));
    c.outline(r, 20.0, 1.0, theme::rgba(theme::WHITE, alpha / 5));
    let d = if right { 1.0 } else { -1.0 };
    c.polyline(
        &[
            (x - 4.0 * d, y - 8.0),
            (x + 4.0 * d, y),
            (x - 4.0 * d, y + 8.0),
        ],
        2.6,
        theme::rgba(theme::WHITE, alpha),
    );
}

/// Above the shelf, at its right end, while an app is picked up: how to
/// put it down.
fn move_hint(c: &C, right: f32, cy: f32) {
    let (k, _) = c.spring("move-hint", 1.0, 0.35, 1.0);
    let text = tr("Move with the arrows  ·  OK to place it  ·  Down for options");
    let w = c.text_width(&text, 15.0, Weight::Medium) + 44.0;
    let pill = c.r(right - w, cy - 18.0 + 8.0 * (1.0 - k), w, 36.0);
    c.fill(pill, 18.0, theme::rgba(theme::BG_TOP, (150.0 * k) as u8));
    c.fill(pill, 18.0, theme::rgba(theme::WHITE, (14.0 * k) as u8));
    c.top_highlight(pill, 18.0, theme::rgba(theme::WHITE, (90.0 * k) as u8));
    let (px, py) = c.to_design(pill.center());
    c.text(
        px,
        py,
        Align2::CENTER_CENTER,
        &text,
        15.0,
        theme::rgba(theme::INK, (220.0 * k) as u8),
        Weight::Medium,
    );
}

// ------------------------------------------------------------------ recents

/// Recents: the open apps as cards in a row you slide through.
/// A card is a preview of what the app showed last
/// (captured while it was in front), in the screen's own 16:9 shape,
/// never stretched, and the focused app's preview, softly blurred, fills
/// the page behind. An app not seen yet shows its icon on a glow of its own
/// colour instead. Under each card: name, CPU and memory; the
/// whole system's use sits by the title. An X above each card, "Close all"
/// under the row.
fn draw_recents(c: &C, v: &ShellView) {
    let s = v.shell;
    let ctx = v.ctx;
    let running = ctx.running();
    let n = running.len();
    let active = s.overlay().is_none() && !s.top_focus;
    let on_all = s.recents_index >= n;
    let card_i = if on_all {
        s.recents_card
    } else {
        s.recents_index
    }
    .min(n.saturating_sub(1));
    let thumb = |id: &str| {
        v.thumbs
            .get(id)
            .map(|(shot, blur)| (v.images.get(&c.ctx, shot), v.images.get(&c.ctx, blur)))
    };

    // Backdrop: the focused app's preview, blurred; else its colour as a
    // big soft light.
    if let Some(&i) = running.get(card_i).filter(|_| !theme::flat()) {
        let a = &ctx.apps[i];
        let fade = c.appear(("recents-bg", &a.entry.id), 0.4);
        if let Some((_, Some(blur))) = thumb(&a.entry.id) {
            c.image(
                c.r(-20.0, -20.0, 1320.0, 760.0),
                blur,
                theme::rgba(theme::WHITE, (255.0 * fade) as u8),
            );
            c.fill(c.screen, 0.0, theme::rgba(theme::BG_TOP, 150));
        } else {
            let tint = theme::app_rgb(&a.entry.accent);
            c.glow_ellipse(640.0, 420.0, 760.0, 360.0, 0.0, tint, (90.0 * fade) as u8);
            c.glow_ellipse(
                640.0,
                420.0,
                380.0,
                200.0,
                0.0,
                widgets::lighten(tint, 0.3),
                (50.0 * fade) as u8,
            );
            c.fill(c.screen, 0.0, theme::rgba(theme::BG_TOP, 60));
        }
    }

    widgets::title(c, 64.0, 112.0, &tr("Recents"), 40.0);
    // The whole system's use, by the title.
    if v.usage.mem_total > 0 {
        let text = tr("CPU %1%   ·   Memory %2 of %3")
            .replace("%1", &format!("{:.0}", v.usage.cpu))
            .replace("%2", &catostv_core::usage::bytes_short(v.usage.mem_used))
            .replace("%3", &catostv_core::usage::bytes_short(v.usage.mem_total));
        let tw = c.text_width(&text, 16.0, Weight::Medium);
        let rect = c.r(1216.0 - tw - 40.0, 117.0, tw + 40.0, 40.0);
        c.glass(rect, 20.0);
        c.text(
            1216.0 - 20.0,
            137.0,
            Align2::RIGHT_CENTER,
            &text,
            16.0,
            theme::text2(),
            Weight::Medium,
        );
    }

    if n == 0 {
        let cy = 400.0;
        c.circle(640.0, cy, 58.0, theme::rgba(theme::BG_TOP, 120));
        c.circle(640.0, cy, 58.0, theme::glass());
        c.ring(640.0, cy, 58.0, 1.0, theme::border());
        icons::draw(c, "grid", 640.0, cy, 34.0, theme::text3());
        c.text(
            640.0,
            cy + 98.0,
            Align2::CENTER_CENTER,
            &tr("No background apps"),
            22.0,
            theme::text2(),
            Weight::Medium,
        );
        return;
    }

    // The row: the focused card in the middle, others slide past.
    let (cw, ch, gap, y) = (416.0, 234.0, 44.0, 216.0);
    let target = 640.0 - (card_i as f32 * (cw + gap) + cw / 2.0);
    let x0 = c.anim("recents-scroll", target);

    for (k, &i) in running.iter().enumerate() {
        let a = &ctx.apps[i];
        let x = x0 + k as f32 * (cw + gap);
        if x > 1320.0 || x + cw < -40.0 {
            continue;
        }
        let here = s.recents_index == k && active;
        let t = focus_t(c, ("recent", k), here && !s.recents_close);
        let near = focus_t(c, ("recent-near", k), card_i == k);
        // Cards away from the centre shrink and dim a little.
        let scale = 0.86 + 0.14 * near;
        let (w, h) = (cw * scale, ch * scale);
        let (rx, ry) = (x + (cw - w) / 2.0, y + (ch - h) / 2.0);
        // Focus: lifted with a soft shadow and a sheen.
        let rect = widgets::lifted(c, c.r(rx, ry, w, h), t);
        let radius = 26.0;
        let tint = theme::app_rgb(&a.entry.accent);
        widgets::focus_lift(c, rect, radius, t);
        let (dx, dy) = c.to_design(rect.min);
        let (dw, dh) = c.dsize(rect);
        let (cx, cy) = (dx + dw / 2.0, dy + dh / 2.0);
        let shade = (150.0 + 105.0 * near) as u8;
        if let Some((Some(shot), _)) = thumb(&a.entry.id) {
            c.fill(rect, radius, theme::rgba(theme::BLACK, 255));
            c.image_rounded(rect, radius, shot, theme::rgba(theme::WHITE, shade));
            // The app's icon as a small badge in the corner.
            let (bx, by) = (dx + 34.0, dy + dh - 34.0);
            c.circle(bx, by, 22.0, theme::rgba(theme::BG_TOP, 200));
            c.ring(bx, by, 22.0, 1.0, theme::rgba(theme::WHITE, 40));
            widgets::app_icon(c, v.images, a, bx, by, 28.0, shade);
        } else {
            // Frosted colour: the app's colour as soft light inside the card.
            c.fill(rect, radius, theme::rgba(theme::BG_TOP, 170));
            c.fill(rect, radius, theme::rgba(tint, (48.0 + 30.0 * near) as u8));
            c.glow_ellipse(
                cx,
                cy,
                dw * 0.42,
                dh * 0.42,
                0.0,
                widgets::lighten(tint, 0.35),
                (70.0 * near) as u8,
            );
            widgets::app_icon(c, v.images, a, cx, cy, 96.0 * scale, shade);
        }
        c.frost_edge(rect, radius, 1.0);
        widgets::focus_sheen(c, rect, radius, t);
        // Name, then CPU and memory, under the card.
        let name = c.fit(&a.entry.name, cw - 20.0, 19.0, Weight::Semibold);
        c.text(
            x + cw / 2.0,
            y + ch + 30.0,
            Align2::CENTER_CENTER,
            &name,
            19.0,
            theme::rgba(theme::INK, (120.0 + 135.0 * near) as u8),
            Weight::Semibold,
        );
        if let Some(u) = v.usage.apps.get(&a.entry.id) {
            let line = tr("CPU %1%   ·   %2")
                .replace("%1", &format!("{:.0}", u.cpu.max(0.0)))
                .replace("%2", &catostv_core::usage::bytes_short(u.rss));
            c.text(
                x + cw / 2.0,
                y + ch + 58.0,
                Align2::CENTER_CENTER,
                &line,
                15.0,
                theme::rgba(theme::INK, (70.0 + 110.0 * near) as u8),
                Weight::Medium,
            );
        }
        c.hit(rect, Target::RecentCard(k));

        // The X above the card.
        let xt = focus_t(c, ("recent-x", k), here && s.recents_close);
        let show = (0.35 + 0.65 * near.max(xt)).min(1.0);
        let (bx, by, br) = (cx, dy - 32.0, 20.0 + 4.0 * xt);
        if xt > 0.01 {
            c.glow(bx, by, br * 3.0, theme::DANGER, (70.0 * xt) as u8);
        }
        c.circle(
            bx,
            by,
            br,
            if xt > 0.5 {
                theme::rgb(theme::DANGER)
            } else {
                theme::rgba(theme::BG_TOP, (200.0 * show) as u8)
            },
        );
        c.ring(
            bx,
            by,
            br,
            1.0,
            theme::rgba(theme::WHITE, (50.0 * show) as u8),
        );
        icons::draw(
            c,
            "close",
            bx,
            by,
            15.0,
            theme::rgba(theme::WHITE, (255.0 * show) as u8),
        );
        c.hit(
            c.r(bx - br, by - br, br * 2.0, br * 2.0),
            Target::RecentClose(k),
        );
    }

    // "Close all": a big frosted pill centred under the row.
    {
        let t = focus_t(c, "recent-all", active && on_all);
        let (bw, bh) = (260.0, 64.0);
        let rect = c.r(640.0 - bw / 2.0, 604.0, bw, bh);
        c.fill(rect, bh / 2.0, theme::rgba(theme::BG_TOP, 160));
        c.fill(
            rect,
            bh / 2.0,
            theme::rgba(theme::DANGER, (40.0 + 150.0 * t) as u8),
        );
        c.frost_edge(rect, bh / 2.0, 1.0);
        c.top_highlight(rect, bh / 2.0, theme::rgba(theme::WHITE, (130.0 * t) as u8));
        let label = tr("Close all");
        let lw = c.text_width(&label, 19.0, Weight::Semibold);
        let x = 640.0 - (lw + 30.0) / 2.0;
        icons::draw(c, "close", x + 9.0, 636.0, 15.0, theme::text());
        c.text(
            x + 30.0,
            636.0,
            Align2::LEFT_CENTER,
            &label,
            19.0,
            theme::text(),
            Weight::Semibold,
        );
        c.hit(rect, Target::RecentCloseAll);
    }

    // Where you are in the row: small dots under it.
    if n > 1 {
        let dot_w = 18.0;
        let x = 640.0 - (n as f32 - 1.0) * dot_w / 2.0;
        for k in 0..n {
            let on = k == card_i;
            let w = if on { 22.0 } else { 7.0 };
            c.fill(
                c.r(x + k as f32 * dot_w - w / 2.0, 560.0, w, 7.0),
                3.5,
                if on {
                    theme::text()
                } else {
                    theme::rgba(theme::INK, 70)
                },
            );
        }
    }
}

// --------------------------------------------------------------------- apps

fn draw_apps(c: &C, v: &ShellView) {
    let s = v.shell;
    let flat = theme::flat();
    widgets::title(c, 64.0, 96.0, &tr("Apps"), 30.0);
    let cols = shell::APPS_GRID_COLS;
    let (w, h, gx) = if flat {
        (172.0, 96.75, 24.0)
    } else {
        (174.0, 98.0, 26.0)
    };
    let row_h = h + if flat { 67.25 } else { 58.0 };
    let row = s.grid_index / cols;
    let first_row = row.saturating_sub(2) as f32;
    let scroll = c.anim("grid-scroll", first_row * row_h);
    let focus_ok = s.overlay().is_none() && !s.top_focus;
    let list = if flat {
        c.clipped(48.0, 148.0, 1184.0, 540.0)
    } else {
        c.clone()
    };
    for (i, app) in v.ctx.apps.iter().enumerate() {
        let x = if flat { 64.0 } else { 52.0 } + (i % cols) as f32 * (w + gx);
        let y = 160.0 + (i / cols) as f32 * row_h - scroll;
        if !(90.0..=700.0).contains(&y) {
            continue;
        }
        let t = focus_t(c, ("grid", i), focus_ok && s.grid_index == i);
        widgets::app_tile(&list, v.images, list.r(x, y, w, h), app, t);
        list.hit(
            list.r(x, y, w, h + if flat { 40.0 } else { 34.0 }),
            Target::Grid(i),
        );
    }
}

// -------------------------------------------------------------------- store

fn store_icon_or_mono(c: &C, v: &ShellView, item: &StoreItem, cx: f32, cy: f32, size: f32) {
    use catostv_core::catos_apps::App as CatosApp;
    if let Some(app) = CatosApp::from_storefront_id(&item.id) {
        let tint = theme::app_rgb(if app == CatosApp::CatTube {
            "red"
        } else {
            "violet"
        });
        let r = c.r(cx - size / 2.0, cy - size / 2.0, size, size);
        c.fill(r, size * 0.26, theme::rgba(tint, 90));
        icons::draw(c, app.icon(), cx, cy, size * 0.65, theme::text());
        return;
    }
    if let Some(tex) = v
        .store_icons
        .get(&item.id)
        .and_then(|p| v.images.get(&c.ctx, p))
    {
        let r = c.r(cx - size / 2.0, cy - size / 2.0, size, size);
        c.image(r, tex, eframe::egui::Color32::WHITE);
        return;
    }
    let tint = theme::app_rgb(catostv_core::desktop::accent_for(&item.id));
    let r = c.r(cx - size / 2.0, cy - size / 2.0, size, size);
    c.fill(r, size * 0.26, theme::rgba(tint, 70));
    let mono: String = item.name.chars().take(1).collect();
    c.text(
        cx,
        cy,
        Align2::CENTER_CENTER,
        &mono.to_uppercase(),
        size * 0.5,
        theme::text(),
        Weight::Semibold,
    );
}

fn store_status(v: &ShellView, item: &StoreItem) -> (Option<String>, Option<f32>, bool) {
    use catostv_core::catos_apps::App as CatosApp;
    if let Some(app) = CatosApp::from_storefront_id(&item.id) {
        let store = &v.shell.catos_store;
        let installed = v.shell.store_installed(v.ctx, &item.id);
        let updating = store.has_update(app, v.ctx);
        let label = if store.installing.is_some() && store.installing == app.package() {
            let label = if updating {
                "Updating…"
            } else {
                "Installing…"
            };
            return (Some(tr(label)), Some(0.0), false);
        } else if updating {
            "Update available"
        } else if app == CatosApp::Catfyn
            && store.package(app).is_none_or(|p| p.installed.is_none())
        {
            "Included with CatosTV"
        } else if installed {
            "Installed"
        } else {
            "Not installed"
        };
        return (Some(tr(label)), None, installed && !updating);
    }
    match v.shell.store_job(&item.id) {
        Some(StoreJob::Installing(f)) => (
            Some(match f {
                Some(f) => {
                    tr("Installing %1%").replace("%1", &((f * 100.0).round() as u32).to_string())
                }
                None => tr("Installing…"),
            }),
            Some(f.unwrap_or(0.0)),
            false,
        ),
        Some(StoreJob::Removing) => (Some(tr("Removing…")), None, false),
        None if v.shell.store_installed(v.ctx, &item.id) => (Some(tr("Installed")), None, true),
        None => match v.shell.store_log.iter().find(|e| e.item.id == item.id) {
            Some(e) if matches!(e.state, shell::StoreLogState::Failed(_)) => {
                (Some(tr("Failed")), None, false)
            }
            Some(e) if e.state == shell::StoreLogState::Removed => {
                (Some(tr("Removed")), None, false)
            }
            _ => (None, None, false),
        },
    }
}

/// The Store's sections as the list on the left calls them.
fn section_label(cat: StoreCat) -> &'static str {
    match cat {
        StoreCat::Search => "Search Flathub",
        other => other.label(),
    }
}

/// What the spotlight says when a section has no app to show:
/// (title, one line).
fn store_empty(v: &ShellView, cat: StoreCat, n: usize) -> Option<(String, String)> {
    let s = v.shell;
    if cat == StoreCat::CatosApps {
        return (n == 0).then(|| (tr("No CatosTV apps"), String::new()));
    }
    if !v.ctx.sys.flatpak_available && v.ctx.sys.appliance {
        return Some((
            tr("The Store needs Flatpak"),
            tr("Flatpak is not installed on this TV."),
        ));
    }
    match (cat, &s.store_results) {
        (StoreCat::Search, Scan::Busy) => Some((
            tr("Searching Flathub"),
            tr("Looking for “%1”").replace("%1", &s.store_query),
        )),
        (StoreCat::Search, Scan::Failed(e)) => Some((tr("Search did not work"), tr(e))),
        (StoreCat::Search, Scan::Idle) => Some((
            tr("Search Flathub"),
            tr("Press OK and type the name of an app."),
        )),
        (StoreCat::Search, Scan::Done(r)) if r.is_empty() => Some((
            tr("Nothing found for “%1”").replace("%1", &s.store_query),
            tr("Press OK to try another name."),
        )),
        (StoreCat::Installed, _) if n == 0 => Some((
            tr("Nothing installed yet"),
            tr("Apps you install from the Store are listed here."),
        )),
        (StoreCat::Downloads, _) if n == 0 => Some((
            tr("No downloads"),
            tr("Apps you install or remove show up here while it happens."),
        )),
        _ => None,
    }
}

fn draw_store(c: &C, v: &ShellView) {
    let s = v.shell;
    let no_overlay = s.overlay().is_none() && !s.top_focus;
    let busy = !s.store_jobs.is_empty();
    let catos_updates = s.catos_updates(v.ctx).count();

    // Sections: a plain list down the left. The one shown is lit; the
    // focused one gets the focus pill.
    let mut y = 102.0;
    for (i, cat) in STORE_CATS.iter().enumerate() {
        if *cat == StoreCat::Downloads {
            // Your own apps sit apart from the catalogue.
            c.fill(
                c.r(56.0, y + 6.0, 168.0, 1.0),
                0.0,
                theme::rgba(theme::WHITE, 22),
            );
            y += 14.0;
        }
        let rect = c.r(40.0, y, 200.0, 42.0);
        let shown = s.store_cat == i;
        let t = focus_t(c, ("scat", i), no_overlay && !s.store_grid && shown);
        if t > 0.01 {
            widgets::card(c, rect, 14.0, t);
        } else if shown {
            c.fill(
                rect,
                14.0,
                if theme::flat() {
                    theme::primary_container()
                } else {
                    theme::rgba(theme::WHITE, 16)
                },
            );
        }
        c.hit(rect, Target::StoreCat(i));
        c.text(
            58.0,
            y + 21.0,
            Align2::LEFT_CENTER,
            &tr(section_label(*cat)),
            16.0,
            if shown || t > 0.5 {
                theme::text()
            } else {
                theme::text2()
            },
            if shown {
                Weight::Semibold
            } else {
                Weight::Medium
            },
        );
        let right = match cat {
            StoreCat::Installed if !v.ctx.sys.flatpaks.is_empty() => {
                Some(v.ctx.sys.flatpaks.len().to_string())
            }
            StoreCat::CatosApps if catos_updates > 0 => Some(catos_updates.to_string()),
            StoreCat::Updates => {
                let count = v.ctx.sys.updates.app_updates().len() + catos_updates;
                (count > 0).then(|| count.to_string())
            }
            _ => None,
        };
        if let Some(r) = right {
            c.text(
                224.0,
                y + 21.0,
                Align2::RIGHT_CENTER,
                &r,
                13.5,
                theme::text3(),
                Weight::Medium,
            );
        }
        if *cat == StoreCat::Downloads && busy {
            widgets::spinner(c, 216.0, y + 21.0, 7.0, v.now);
        }
        y += 46.0;
    }

    let enter = c.entrance("store-section", s.store_cat, motion::PAGE);
    let content = c
        .translated(0.0, 10.0 * (1.0 - enter))
        .opacity(0.35 + 0.65 * enter);
    let c = &content;
    if s.current_store_cat() == StoreCat::Updates {
        draw_store_updates(c, v);
        return;
    }
    let x0 = 280.0;
    let cat = s.current_store_cat();
    let items = s.store_items(v.ctx);
    let grid_focus = no_overlay && s.store_grid;

    // Spotlight: the focused app (or the section's first) in large type.
    let empty = store_empty(v, cat, items.len());
    let tile = c.r(x0, 104.0, 128.0, 128.0);
    c.shadow(tile, 30.0, 14.0, 36.0, theme::rgba(theme::BLACK, 90));
    c.fill(tile, 30.0, theme::glass_hi());
    c.outline(tile, 30.0, 1.0, theme::border());
    let tx = x0 + 156.0;
    let spot = items.get(s.store_index.min(items.len().saturating_sub(1)));
    match (&empty, spot) {
        (Some((title, line)), _) => {
            icons::draw(c, cat.icon(), x0 + 64.0, 168.0, 34.0, theme::text2());
            c.text(
                tx,
                132.0,
                Align2::LEFT_CENTER,
                &c.fit(title, 760.0, 32.0, Weight::Semibold),
                32.0,
                theme::text(),
                Weight::Semibold,
            );
            let searching = cat == StoreCat::Search && matches!(s.store_results, Scan::Busy);
            let mut lx = tx;
            if searching {
                widgets::spinner(c, tx + 10.0, 176.0, 9.0, v.now);
                lx += 28.0;
            }
            c.text(
                lx,
                176.0,
                Align2::LEFT_CENTER,
                &c.fit(line, 740.0, 17.0, Weight::Regular),
                17.0,
                theme::text2(),
                Weight::Regular,
            );
        }
        (None, Some(item)) => {
            store_icon_or_mono(c, v, item, x0 + 64.0, 168.0, 84.0);
            c.text(
                tx,
                132.0,
                Align2::LEFT_CENTER,
                &c.fit(&item.name, 760.0, 34.0, Weight::Semibold),
                34.0,
                theme::text(),
                Weight::Semibold,
            );
            // No description line: the rest moves up.
            let lift = if item.blurb.is_empty() || cat == StoreCat::CatosApps {
                30.0
            } else {
                0.0
            };
            if !item.blurb.is_empty() {
                let blurb = if cat == StoreCat::CatosApps {
                    tr(&item.blurb)
                } else {
                    item.blurb.clone()
                };
                c.text(
                    tx,
                    174.0,
                    Align2::LEFT_CENTER,
                    &c.fit(&blurb, 760.0, 18.0, Weight::Regular),
                    18.0,
                    theme::text2(),
                    Weight::Regular,
                );
            }
            if cat != StoreCat::CatosApps {
                let fit = tr(shell::remote_fit(&item.id).unwrap_or("From Flathub"));
                c.text(
                    tx,
                    204.0 - lift,
                    Align2::LEFT_CENTER,
                    &fit,
                    14.5,
                    theme::text3(),
                    Weight::Medium,
                );
            }
            // Where it stands: installed, installing, or nothing yet.
            let (label, frac, installed) = store_status(v, item);
            if let Some(f) = frac {
                widgets::progress_bar(c, tx, 224.0 - lift, 220.0, f, v.now);
            }
            if let Some(l) = label {
                let lx = if frac.is_some() { tx + 236.0 } else { tx };
                if installed {
                    icons::draw(
                        c,
                        "check",
                        lx + 7.0,
                        230.0 - lift,
                        12.0,
                        theme::rgb(theme::SUCCESS),
                    );
                }
                c.text(
                    if installed { lx + 22.0 } else { lx },
                    230.0 - lift,
                    Align2::LEFT_CENTER,
                    &l,
                    14.5,
                    if installed {
                        theme::rgb(theme::SUCCESS)
                    } else {
                        theme::text2()
                    },
                    Weight::Medium,
                );
            }
        }
        (None, None) => {}
    }

    // The section's apps: icon tiles, five to a row.
    let mut top = 276.0;
    if cat == StoreCat::Search && !s.store_query.is_empty() && !items.is_empty() {
        widgets::section(
            c,
            x0 + 4.0,
            280.0,
            &tr("Results for “%1”").replace("%1", &s.store_query),
        );
        top = 300.0;
    }
    let cols = STORE_COLS as f32;
    let gap = 20.0;
    let w = (948.0 - gap * (cols - 1.0)) / cols;
    let (h, row_h) = (112.0, 156.0);
    let row = s.store_index / STORE_COLS;
    let scroll = c.anim("store-scroll", row.saturating_sub(1) as f32 * row_h);
    for (i, item) in items.iter().enumerate() {
        let x = x0 + (i % STORE_COLS) as f32 * (w + gap);
        let y = top + 12.0 + (i / STORE_COLS) as f32 * row_h - scroll;
        // Rows scrolled up go under the spotlight: not drawn.
        if !(top - 4.0..=700.0).contains(&y) {
            continue;
        }
        let t = focus_t(c, ("sitem", i), grid_focus && s.store_index == i);
        let base = c.r(x, y, w, h);
        widgets::card(c, widgets::grow(base, t), 24.0, t);
        c.hit(c.r(x, y, w, h + 30.0), Target::StoreItem(i));
        store_icon_or_mono(c, v, item, x + w / 2.0, y + h / 2.0, 60.0);
        let label_size = if theme::flat() { 17.0 } else { 15.0 };
        c.text(
            x + w / 2.0,
            y + h + 18.0,
            Align2::CENTER_CENTER,
            &c.fit(&item.name, w - 8.0, label_size, Weight::Medium),
            label_size,
            if t > 0.5 {
                theme::text()
            } else {
                theme::text2()
            },
            Weight::Medium,
        );
        // Installed: a small tick in the corner. Installing: a thin bar
        // along the bottom of the tile.
        let (_, frac, installed) = store_status(v, item);
        let update = catostv_core::catos_apps::App::from_storefront_id(&item.id)
            .is_some_and(|app| s.catos_store.has_update(app, v.ctx));
        if update && frac.is_none() {
            c.circle(x + w - 18.0, y + 18.0, 10.0, theme::primary_container());
            icons::draw(c, "download", x + w - 18.0, y + 18.0, 12.0, theme::text());
        } else if installed {
            c.circle(x + w - 18.0, y + 18.0, 9.0, theme::rgb(theme::SUCCESS));
            icons::draw(
                c,
                "check",
                x + w - 18.0,
                y + 18.0,
                9.0,
                theme::rgb(theme::BG_BOTTOM),
            );
        } else if let Some(f) = frac {
            let track = c.r(x + 18.0, y + h - 14.0, w - 36.0, 4.0);
            c.fill(track, 2.0, theme::rgba(theme::WHITE, 36));
            if f > 0.0 {
                c.fill(
                    c.r(
                        x + 18.0,
                        y + h - 14.0,
                        ((w - 36.0) * f.clamp(0.0, 1.0)).max(4.0),
                        4.0,
                    ),
                    2.0,
                    theme::accent(),
                );
            } else {
                widgets::spinner(c, x + w - 18.0, y + 18.0, 7.0, v.now);
            }
        } else if v.shell.store_job(&item.id).is_some() {
            widgets::spinner(c, x + w - 18.0, y + 18.0, 7.0, v.now);
        }
    }
}

// ------------------------------------------------------------------- search

fn draw_store_updates(c: &C, v: &ShellView) {
    use shell::StoreUpdateItem;
    let s = v.shell;
    let u = &v.ctx.sys.updates;
    widgets::title(c, 280.0, 104.0, &tr("Updates"), 34.0);
    let catos_updates = s.catos_updates(v.ctx).count();
    let status = if s.catos_store.checking || u.apps_checking {
        tr("Checking…")
    } else if catos_updates > 0 {
        let count = u.app_updates().len() + catos_updates;
        tr(if count == 1 {
            "%1 update available"
        } else {
            "%1 updates available"
        })
        .replace("%1", &count.to_string())
    } else if v.ctx.sys.flatpak_available {
        tr(&u.app_status())
    } else {
        tr("The Store needs Flatpak")
    };
    c.text(
        280.0,
        168.0,
        Align2::LEFT_CENTER,
        &c.fit(&status, 948.0, 18.0, Weight::Regular),
        18.0,
        theme::text2(),
        Weight::Regular,
    );
    let focus = s.overlay().is_none() && !s.top_focus && s.store_grid;
    let first = s.store_index.saturating_sub(5);
    let scroll = c.anim("store-updates-scroll", first as f32 * 76.0);
    let list = c.clipped(268.0, 192.0, 972.0, 496.0);
    let busy = u.apps_checking || u.apps_installing;
    let check_busy = busy || s.catos_store.checking || s.catos_store.installing.is_some();
    for (i, item) in s.store_update_items(v.ctx).iter().enumerate() {
        let y = 204.0 + i as f32 * 76.0 - scroll;
        if y + 64.0 < 192.0 || y > 688.0 {
            continue;
        }
        let t = focus_t(c, ("store-update", i), focus && s.store_index == i);
        let rect = list.r(280.0, y, 948.0, 64.0);
        let (title, subtitle, value, icon, kind, disabled) = match item {
            StoreUpdateItem::Check => (
                "Check for updates",
                "",
                "",
                "refresh",
                if check_busy {
                    RowKind::Info
                } else {
                    RowKind::Action
                },
                check_busy,
            ),
            StoreUpdateItem::Install => (
                if u.apps_installing {
                    "Updating…"
                } else if catos_updates > 0 {
                    "Update all Flathub apps"
                } else {
                    "Update all"
                },
                "",
                "",
                "download",
                if busy {
                    RowKind::Info
                } else {
                    RowKind::Primary
                },
                busy || !s.store_jobs.is_empty(),
            ),
            StoreUpdateItem::App(app) => {
                let app = &u.app_updates()[*app];
                (
                    app.name.as_str(),
                    "Release notes",
                    app.version.as_str(),
                    "download",
                    RowKind::Action,
                    false,
                )
            }
            StoreUpdateItem::CatosApp(app) => (
                app.name(),
                "CatosTV Apps",
                s.catos_store
                    .package(*app)
                    .map_or("", |p| p.available.as_str()),
                "download",
                RowKind::Action,
                false,
            ),
        };
        let title = match item {
            StoreUpdateItem::App(_) | StoreUpdateItem::CatosApp(_) => title.to_owned(),
            _ => tr(title),
        };
        let subtitle = tr(subtitle);
        widgets::list_row(
            &list,
            rect,
            &ListRow {
                title: &title,
                subtitle: &subtitle,
                value,
                kind: Some(kind),
                icon: Some(icon),
                disabled,
            },
            t,
        );
        if matches!(item, StoreUpdateItem::Check) && (u.apps_checking || s.catos_store.checking)
            || matches!(item, StoreUpdateItem::Install) && u.apps_installing
        {
            widgets::spinner(&list, 1200.0, y + 32.0, 10.0, v.now);
        }
        list.hit(rect, Target::StoreItem(i));
    }
}

fn draw_search(c: &C, v: &ShellView) {
    let s = v.shell;
    let kb_focus = s.overlay().is_none() && !s.top_focus && s.search_focus == SearchFocus::Keyboard;
    widgets::text_field(
        c,
        c.r(52.0, 96.0, 1176.0, 64.0),
        &s.search_osk,
        &tr("Search"),
        kb_focus,
        true,
    );
    let panel = c.r(52.0, 184.0, 600.0, widgets::keys_height() + 48.0);
    c.glass(panel, 30.0);
    widgets::keys(
        c,
        &s.search_osk,
        76.0,
        208.0,
        552.0,
        kb_focus,
        "search-osk",
        &|r, col| Target::SearchKey(r, col),
    );

    let hits = s.search_results(v.ctx);
    let title = if s.search_osk.text().is_empty() {
        "All apps"
    } else {
        "Results"
    };
    widgets::section(c, 684.0, 196.0, &tr(title));
    if hits.is_empty() {
        c.text(
            684.0,
            222.0,
            Align2::LEFT_TOP,
            &tr("No matches"),
            17.0,
            theme::text3(),
            Weight::Regular,
        );
    }
    let res_focus = s.overlay().is_none() && !s.top_focus && s.search_focus == SearchFocus::Results;
    let first = s.search_index.saturating_sub(6);
    for (k, hit) in hits.iter().enumerate().skip(first).take(7) {
        let y = 218.0 + (k - first) as f32 * 68.0;
        let t = focus_t(c, ("hit", k), res_focus && s.search_index == k);
        let (title, subtitle, icon, value) = match hit {
            SearchHit::App(i) => {
                let a = &v.ctx.apps[*i];
                let state = if !a.installed {
                    tr("Not installed")
                } else {
                    String::new()
                };
                (
                    a.entry.name.clone(),
                    state,
                    a.entry.icon.clone(),
                    String::new(),
                )
            }
            SearchHit::Setting {
                category,
                row,
                title,
            } => (
                settings_row_title(*row, title),
                tr("Settings · %1").replace("%1", &tr(category.title())),
                category.icon().to_string(),
                String::new(),
            ),
            // Not installed yet: OK opens its page with Install first.
            SearchHit::Store(item) => (
                item.name.clone(),
                "Flathub".to_string(),
                "store".to_string(),
                tr("Install"),
            ),
            SearchHit::Media(item) => {
                let what = tr(match item.kind() {
                    catostv_core::jellyfin::Kind::Series => "Show",
                    _ => "Movie",
                });
                let sub = match item.year {
                    Some(y) => format!("Catfyn · {what} · {y}"),
                    None => format!("Catfyn · {what}"),
                };
                (
                    item.title().to_string(),
                    sub,
                    "media".to_string(),
                    tr("Open"),
                )
            }
        };
        let rect = c.r(676.0, y, 552.0, 60.0);
        widgets::list_row(
            c,
            rect,
            &ListRow {
                title: &title,
                subtitle: &subtitle,
                value: &value,
                kind: None,
                icon: Some(&icon),
                disabled: false,
            },
            t,
        );
        if let SearchHit::App(i) = hit
            && v.ctx.apps[*i].running
        {
            widgets::running_dot(c, 1228.0 - 26.0, y + 30.0);
        }
        c.hit(rect, Target::SearchHit(k));
    }
}

// ----------------------------------------------------------------- settings

/// Icon for a settings row (drawn in a round badge).
fn row_icon(id: settings::RowId) -> Option<&'static str> {
    use settings::RowId as R;
    Some(match id {
        R::WifiRadio => "wifi",
        R::NetworkStatus => "globe",
        R::Ethernet => "ethernet",
        R::WifiHeading => "wifi",
        R::WifiNet(_) => "wifi",
        R::VpnHeading | R::Vpn(_) => "lock",
        R::VpnAdd => "plus",
        R::BtRadio | R::BtDevice(_) => "bluetooth",
        R::BtPair => "plus",
        R::Controller(_) => "game",
        R::Resolution | R::VideoOutput => "display",
        R::AdaptiveSync => "sync",
        R::Hdr => "hdr",
        R::Scale => "grid",
        R::PictureFit => "tv",
        R::Volume | R::AudioOutput | R::HdmiAudio => "speaker",
        R::Mute => "muted",
        R::Accent | R::Theme => "palette",
        R::Language => "globe",
        R::App(_) => return None,
        R::AppSearch => "search",
        R::HiddenApps => "lock",
        R::AndroidState | R::AndroidSetup | R::AndroidVariant | R::AndroidCertify => "android",
        R::AndroidRetry => "refresh",
        R::AndroidApk => "usb",
        R::AndroidSettings => "gear",
        R::AndroidStore => "store",
        R::AndroidRepair | R::AndroidRestart => "refresh",
        R::CastReceiver => "cast",
        R::PhoneRemote | R::KdeConnect | R::KdeDevice(_) => "phone",
        R::KeyMapper => "remote",
        R::KeyGuide | R::KeyboardLayout => "keyboard",
        R::PadNav | R::PadBind(_) | R::PadBindReset => "game",
        R::About => "info",
        R::Kernel => "chip",
        R::RestartShell => "refresh",
        R::Reboot => "restart",
        R::PowerOff => "power",
        R::UpdateStatus | R::UpdateCheck | R::UpdateInstall => "download",
        R::Storage => "disk",
        R::ClockFormat => "clock",
        R::HomeBackground => "image",
        R::Screensaver => "moon",
        R::SaverPictures => "image",
        R::SaverMinutes => "timer",
        R::IpAddress => "pin",
        R::DebugSsh => "terminal",
        R::HdmiProfiles => "speaker",
        R::DebugLogin => "lock",
        R::DebugPassword => "key",
        R::DebugRemoveOld => "trash",
        R::DebugRelay => "android",
        R::DebugGpu => "chip",
        R::DebugBuild => "info",
    })
}

/// The short status chip at the top right of a settings page (only where
/// it adds something the rows below do not already say).
fn category_status(cat: Category, ctx: &ShellContext) -> Option<(String, Option<theme::Rgb>)> {
    let sys = ctx.sys;
    match cat {
        Category::Network => Some(match sys.net.as_ref().map(|n| n.online) {
            Some(true) => (tr("Online"), Some(theme::SUCCESS)),
            _ => (tr("Offline"), Some(theme::WARNING)),
        }),
        Category::Display => ctx.output().map(|o| (o.display_name(), None)),
        Category::Sound => sys
            .sinks
            .iter()
            .find(|k| k.is_default)
            .map(|k| (k.name.clone(), None)),
        Category::Android => Some(if sys.android_restarting {
            (tr("Restarting…"), None)
        } else if sys.android_repairing {
            (tr("Resetting…"), None)
        } else if sys.android.initialized {
            (tr("Ready"), Some(theme::SUCCESS))
        } else {
            (tr("Not set up"), None)
        }),
        _ => None,
    }
}

/// Settings' category list: row pitch and height (design units).
const CAT_STEP: f32 = 47.0;
const CAT_H: f32 = 42.0;
/// Where the category list starts: under the "Settings" title, level with
/// the first row on the right.
const CAT_TOP: f32 = 114.0;

/// Device, network and app names belong to their providers.
fn settings_row_title(id: RowId, title: &str) -> String {
    match id {
        RowId::WifiNet(_)
        | RowId::Vpn(_)
        | RowId::BtDevice(_)
        | RowId::KdeDevice(_)
        | RowId::Controller(_)
        | RowId::App(_) => title.to_owned(),
        _ => tr(title),
    }
}

fn draw_settings(c: &C, v: &ShellView) {
    let s = v.shell;
    let no_overlay = s.overlay().is_none();
    // Flat gives the content a higher tone than the navigation panel.
    c.glass(c.r(32.0, 32.0, 300.0, 656.0), 32.0);
    widgets::title(c, 60.0, 60.0, &tr("Settings"), 28.0);
    for (i, cat) in Category::ALL.iter().enumerate() {
        // All 12 categories (Debug included) end at 673, inside the
        // panels' 688 edge.
        let rect = c.r(44.0, CAT_TOP + i as f32 * CAT_STEP, 276.0, CAT_H);
        let selected = s.settings_cat == i;
        let t = focus_t(
            c,
            ("cat", i),
            no_overlay && !s.settings_rows_focus && selected,
        );
        // The open category keeps a quiet pane; focus is glass, inside
        // the pill.
        if selected {
            c.fill(
                rect,
                CAT_H / 2.0,
                if theme::flat() {
                    theme::primary_container()
                } else {
                    theme::rgba(theme::WHITE, 18)
                },
            );
        }
        widgets::focus_pill(c, rect, CAT_H / 2.0, t);
        c.hit(rect, Target::SettingsCat(i));
        let y = CAT_TOP + CAT_H / 2.0 + i as f32 * CAT_STEP;
        icons::draw(
            c,
            cat.icon(),
            72.0,
            y,
            18.0,
            if selected {
                theme::accent()
            } else {
                theme::text3()
            },
        );
        c.text(
            98.0,
            y,
            Align2::LEFT_CENTER,
            &tr(cat.title()),
            16.0,
            if selected {
                theme::text()
            } else {
                theme::text2()
            },
            // One weight for every entry: the pill and colour mark the
            // selected one, so the list doesn't change size as you move.
            Weight::Medium,
        );
    }

    let right = c.r(344.0, 32.0, 884.0, 656.0);
    if theme::flat() {
        c.fill(right, 32.0, theme::surface(2));
    } else {
        c.glass(right, 32.0);
    }
    let rows_on = c.anim(
        ("settings-rows-focus", s.current_category().title()),
        if no_overlay && s.settings_rows_focus {
            1.0
        } else {
            0.0
        },
    );
    let cat = s.current_category();
    let enter = c.entrance("settings-category", s.settings_cat, motion::PAGE);
    let content = c
        .translated(0.0, 10.0 * (1.0 - enter))
        .opacity(0.35 + 0.65 * enter);
    let c = &content;
    widgets::title(c, 384.0, 60.0, &tr(cat.title()), 28.0);
    if let Some((label, dot)) = category_status(cat, v.ctx) {
        let label = c.fit(&label, 300.0, 13.0, Weight::Medium);
        let w = widgets::chip_width(c, &label, dot.is_some());
        widgets::chip(c, 1188.0 - w, 66.0, &label, dot);
    }
    let rows = s.settings_rows(v.ctx);
    // 8 rows end at 670, inside the 688 panel edge (nothing on or
    // past the glass edge).
    let (row_h, gap, top) = (60.0, 10.0, 120.0);
    let step = row_h + gap;
    let visible = 8usize;
    // Smooth scrolling: the list glides to keep the focused row on screen,
    // drawn through a clip so rows slide in and out at the edges.
    let first = s.settings_row.saturating_sub(visible - 1);
    let scroll = c.anim(("settings-scroll", cat.title()), first as f32 * step);
    // Clipped to the glass: rows slide in and out under the panel's top
    // and bottom margins, never past its edge.
    let list = c.clipped(356.0, top - 8.0, 860.0, 682.0 - (top - 8.0));
    // One focus highlight that glides from row to row, drawn under
    // the rows' text; it fades when focus leaves the list.
    if rows_on > 0.01 && !rows.is_empty() && !theme::flat() {
        let at = c.anim(
            ("settings-highlight", cat.title()),
            s.settings_row.min(rows.len() - 1) as f32 * step,
        );
        let primary = rows
            .get(s.settings_row)
            .is_some_and(|r| matches!(r.kind, RowKind::Primary | RowKind::Heading));
        if !primary {
            let hl = list.r(368.0, top + at - scroll, 836.0, row_h);
            widgets::focus_pill(&list, hl, widgets::ROW_RADIUS, rows_on);
        }
    }
    let from = (scroll / step).floor().max(0.0) as usize;
    for (k, row) in rows.iter().enumerate().skip(from).take(visible + 1) {
        let y = top + k as f32 * step - scroll;
        let t = focus_t(
            c,
            ("row", cat.title(), k),
            no_overlay && s.settings_rows_focus && s.settings_row == k,
        );
        let rect = list.r(368.0, y, 836.0, row_h);
        let accent_row = row.id == settings::RowId::Accent;
        // Being changed with Left/Right (after OK): arrows round the value,
        // an accent edge and a line saying how to finish.
        let editing = no_overlay
            && s.settings_rows_focus
            && s.settings_row == k
            && s.settings_editing == Some((s.settings_cat, k));
        let kind = match row.kind {
            _ if accent_row => RowKind::Info,
            // A choice reads like any row you open until you do.
            RowKind::Choice if !editing => RowKind::Action,
            k => k,
        };
        let focused = no_overlay && s.settings_rows_focus && s.settings_row == k;
        let slides = accent_row || matches!(row.kind, RowKind::Slider(_));
        let subtitle = match () {
            // Nothing on a slider or the colours says OK opens it.
            _ if !editing && focused && slides && !row.disabled && row.subtitle.is_empty() => {
                tr("OK to change")
            }
            _ if !editing => match row.id {
                RowId::HdmiAudio => row.subtitle.clone(),
                RowId::Resolution if v.ctx.output().is_some() => row.subtitle.clone(),
                _ => tr(&row.subtitle),
            },
            _ if accent_row => tr("Left and Right to pick a colour, OK to use it"),
            _ => tr("Left and Right to change, OK when done"),
        };
        // Apps show their own icon.
        let app = match row.id {
            settings::RowId::App(i) => v.ctx.apps.get(i),
            _ => None,
        };
        let title = if row.id == RowId::AppSearch && !s.apps_filter.trim().is_empty() {
            row.title.clone()
        } else {
            settings_row_title(row.id, &row.title)
        };
        let value = match row.id {
            RowId::Accent => String::new(),
            RowId::HdmiProfiles | RowId::DebugGpu => row.value.clone(),
            RowId::VideoOutput if !v.ctx.display.primary.is_empty() => row.value.clone(),
            RowId::AudioOutput if v.ctx.sys.sinks.iter().any(|sink| sink.is_default) => {
                row.value.clone()
            }
            RowId::NetworkStatus
                if v.ctx.sys.net.as_ref().is_some_and(|net| {
                    net.connections
                        .iter()
                        .any(|conn| !catostv_core::vpn::is_vpn_type(&conn.kind))
                }) =>
            {
                row.value.clone()
            }
            _ => tr(&row.value),
        };
        widgets::list_row_under_highlight(
            &list,
            rect,
            &ListRow {
                title: &title,
                subtitle: &subtitle,
                value: &value,
                kind: Some(kind),
                icon: if app.is_some() {
                    Some("")
                } else {
                    row_icon(row.id)
                },
                disabled: row.kind == RowKind::Soon || row.disabled,
            },
            t,
        );
        if let Some(a) = app {
            widgets::app_icon(
                &list,
                v.images,
                a,
                368.0 + 20.0 + 19.84,
                y + row_h / 2.0,
                26.0,
                255,
            );
        }
        if row.busy {
            // Left of the toggle (its right edge is 18 px inside the row).
            widgets::spinner(
                &list,
                368.0 + 836.0 - 18.0 - 44.0 - 22.0,
                y + row_h / 2.0,
                9.0,
                v.now,
            );
        }
        if editing {
            list.outline(
                rect,
                widgets::ROW_RADIUS,
                1.5,
                theme::rgba(theme::accent_rgb(), 200),
            );
        }
        if accent_row {
            let pick = if editing { s.accent_pick } else { None };
            draw_accent_swatches(&list, v, 1180.0, y + row_h / 2.0, pick);
        }
        if y > top - row_h * 0.5 && y < top + visible as f32 * step - row_h * 0.5 {
            c.hit(rect, Target::SettingsRow(k));
        }
    }
    // Updates: the release notes as one box under the buttons.
    if cat == Category::Updates
        && let Some(Ok(check)) = &v.ctx.sys.updates.check
        && let Some((version, notes)) = catostv_core::updates::shown_notes(check)
        && !notes.is_empty()
    {
        let y0 = top + rows.len() as f32 * step + 14.0;
        let h = (58.0 + notes.len() as f32 * 34.0).min(668.0 - y0);
        if h > 70.0 {
            let rect = list.r(368.0, y0, 836.0, h);
            list.fill(rect, widgets::ROW_RADIUS, theme::rgba(theme::WHITE, 10));
            list.frost_edge(rect, widgets::ROW_RADIUS, 0.5);
            list.text(
                392.0,
                y0 + 28.0,
                Align2::LEFT_CENTER,
                &tr("What's new in %1").replace("%1", version),
                17.0,
                theme::text(),
                Weight::Semibold,
            );
            for (i, n) in notes.iter().enumerate() {
                let ny = y0 + 62.0 + i as f32 * 34.0;
                if ny > y0 + h - 12.0 {
                    break;
                }
                list.circle(400.0, ny, 3.5, theme::accent());
                list.text(
                    416.0,
                    ny,
                    Align2::LEFT_CENTER,
                    &list.fit(n, 770.0, 15.5, Weight::Regular),
                    15.5,
                    theme::text2(),
                    Weight::Regular,
                );
            }
        }
    }
}

/// The accent swatches: the current colour has a check; `pick` (Left/Right
/// on the row, before OK) a ring.
fn draw_accent_swatches(c: &C, v: &ShellView, right: f32, cy: f32, pick: Option<usize>) {
    let current = &v.ctx.prefs.accent;
    let n = prefs::ACCENTS.len() as f32;
    let step = 34.0;
    let x0 = right - (n - 1.0) * step - 12.0;
    for (i, (name, _)) in prefs::ACCENTS.iter().enumerate() {
        let x = x0 + i as f32 * step;
        let col = theme::accent_rgb_of(name);
        if name == current {
            c.shadow(
                c.r(x - 12.0, cy - 12.0, 24.0, 24.0),
                12.0,
                0.0,
                16.0,
                theme::rgba(col, 140),
            );
            c.circle(x, cy, 12.0, theme::rgb(col));
            c.ring(x, cy, 16.0, 2.0, theme::text());
            icons::draw(c, "check", x, cy, 12.0, theme::rgb((12, 14, 22)));
        } else if pick == Some(i) {
            c.circle(x, cy, 12.0, theme::rgb(col));
            c.ring(x, cy, 16.0, 2.0, theme::text());
        } else {
            c.circle(x, cy, 10.0, theme::rgb(col));
        }
    }
}

// ----------------------------------------------------------------- overlays

fn quick_tile(item: QuickItem, ctx: &ShellContext) -> (&'static str, &'static str, String, bool) {
    let sys = ctx.sys;
    match item {
        // what it is connected to, like Android's tiles.
        QuickItem::Network => {
            let wired = sys.ethernet.as_ref().is_some_and(|e| e.connected);
            let wifi = sys
                .net
                .as_ref()
                .and_then(|n| {
                    n.connections.iter().find(|c| {
                        c.kind != "ethernet"
                            && c.kind != "loopback"
                            && c.kind != "bridge"
                            && !catostv_core::vpn::is_vpn_type(&c.kind)
                    })
                })
                .map(|c| c.name.clone());
            (
                if wired { "ethernet" } else { "wifi" },
                "Network",
                match (wired, wifi, sys.wifi_on) {
                    (true, _, _) => tr("Ethernet"),
                    (false, Some(n), _) => n,
                    (false, None, Some(false)) => tr("Wi-Fi off"),
                    _ => tr("Not connected"),
                },
                wired || sys.net.as_ref().is_some_and(|n| n.online),
            )
        }
        QuickItem::Bluetooth => {
            // Remotes and controllers stay out of it, like the panel.
            let connected: Vec<_> = sys
                .bt_details
                .iter()
                .filter(|d| d.connected && !d.is_input())
                .collect();
            (
                "bluetooth",
                "Bluetooth",
                if !sys.bluetooth.available {
                    tr("Unavailable")
                } else if !sys.bluetooth.powered {
                    tr("Off")
                } else {
                    match connected.as_slice() {
                        [] => tr("On"),
                        [one] => match one.battery {
                            Some(b) => format!("{} · {b}%", one.name),
                            None => one.name.clone(),
                        },
                        many => tr("%1 devices").replace("%1", &many.len().to_string()),
                    }
                },
                sys.bluetooth.powered,
            )
        }
        QuickItem::Vpn => {
            let on = sys.vpns.iter().find(|v| v.on());
            (
                "lock",
                "VPN",
                match (on, sys.vpns.is_empty()) {
                    (Some(v), _) => v.name.clone(),
                    (None, true) => tr("Not set up"),
                    (None, false) => tr("Off"),
                },
                on.is_some(),
            )
        }
        QuickItem::Settings => ("gear", "Settings", String::new(), false),
        QuickItem::Sleep => ("moon", "Sleep", String::new(), false),
        QuickItem::Power => ("power", "Power", String::new(), false),
    }
}

/// Modal header: optional icon + title. Returns the y below it.
/// Reset Android's confirmation. The copy sentence matches
/// `android-keystore-check --force`: the data folder is moved to
/// `data.previous-<stamp>`, and the copy before it is deleted.
const RESET_TITLE: &str = "Reset Android?";
const RESET_TEXT: &str = "This removes all Android apps, sign-ins and app data, and sets Android up again. It takes a few minutes. CatosTV, your media and your settings aren't affected. A copy of the previous Android data is kept until the next reset. Afterwards, Google Play needs this TV registered again; Settings → Android shows the new ID.";

fn modal_header(c: &C, mx: f32, my: f32, icon: Option<&str>, title: &str, w: f32) -> f32 {
    let mut tx = mx + 36.0;
    if let Some(i) = icon {
        icons::draw(c, i, mx + 50.0, my + 50.0, 24.0, theme::accent());
        tx = mx + 76.0;
    }
    c.text(
        tx,
        my + 50.0,
        Align2::LEFT_CENTER,
        &c.fit(title, w - (tx - mx) - 36.0, 24.0, Weight::Semibold),
        24.0,
        theme::text(),
        Weight::Semibold,
    );
    my + 92.0
}

/// Vertical list of buttons; registers `Target::Item(k)`.
/// The power menu: three tiles side by side (Left/Right, OK; Back closes).
/// The focused tile lifts and fills with the accent, Power off with red.
fn draw_power(c: &C, index: usize) {
    let (tw, th, gap) = (150.0, 118.0, 16.0);
    let n = POWER_ITEMS.len() as f32;
    let w = 64.0 + n * tw + (n - 1.0) * gap;
    let m = widgets::modal(c, w, 280.0);
    c.hit(m, Target::Item(usize::MAX));
    let (mx, my) = c.to_design(m.min);
    let y = modal_header(c, mx, my, Some("power"), &tr("Power"), w) + 6.0;
    for (k, item) in POWER_ITEMS.iter().enumerate() {
        let t = focus_t(c, ("power", k), index == k);
        let off = *item == shell::PowerItem::PowerOff;
        let rect = widgets::lifted(c, c.r(mx + 32.0 + k as f32 * (tw + gap), y, tw, th), t);
        let tint: theme::Rgb = if off {
            theme::DANGER
        } else {
            theme::accent_rgb()
        };
        widgets::focus_lift(c, rect, 20.0, t);
        if t > 0.01 {
            c.soft_shadow(rect, 20.0, 20.0, 2.0, theme::rgba(tint, (110.0 * t) as u8));
        }
        if theme::flat() {
            c.fill(
                rect,
                20.0,
                widgets::mix(theme::surface(2), theme::rgb(tint), t),
            );
        } else {
            c.fill(
                rect,
                20.0,
                theme::rgba(theme::WHITE, (14.0 * (1.0 - t)) as u8),
            );
            c.fill(rect, 20.0, theme::rgba(tint, (255.0 * t) as u8));
            c.outline(
                rect,
                20.0,
                1.0,
                theme::rgba(theme::WHITE, (18.0 * (1.0 - t)) as u8),
            );
            widgets::focus_pill(c, rect, 20.0, t * 0.6);
        }
        let (rx, ry) = c.to_design(rect.min);
        let (rw, _) = c.dsize(rect);
        let cx = rx + rw / 2.0;
        let on = if off {
            theme::rgb((40, 10, 10))
        } else {
            theme::on_accent()
        };
        let icon_ink = widgets::mix(theme::rgb(tint), on, t);
        icons::draw(c, item.icon(), cx, ry + 44.0, 30.0, icon_ink);
        c.text(
            cx,
            ry + 86.0,
            Align2::CENTER_CENTER,
            &tr(item.label()),
            16.0,
            widgets::mix(theme::text(), on, t),
            Weight::Semibold,
        );
        c.hit(rect, Target::Item(k));
    }
    c.text(
        mx + w / 2.0,
        y + th + 28.0,
        Align2::CENTER_CENTER,
        &tr("Back to cancel"),
        13.0,
        theme::text3(),
        Weight::Regular,
    );
}

fn button_column(
    c: &C,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    labels: &[(&str, ButtonStyle)],
    index: usize,
) {
    for (k, (label, style)) in labels.iter().enumerate() {
        let t = focus_t(c, (id, k), index == k);
        let rect = c.r(x, y + k as f32 * 62.0, w, 52.0);
        widgets::button(c, rect, label, *style, t);
        c.hit(rect, Target::Item(k));
    }
}

/// Height of a list modal showing `rows` rows (at most `visible`).
/// Height of the "searching" radar shown in an empty Wi-Fi / Bluetooth list.
const RADAR_H: f32 = 220.0;

fn list_modal_h(rows: usize, visible: usize) -> f32 {
    132.0 + rows.clamp(1, visible) as f32 * 60.0
}

/// Scrollable list of rows in a modal; registers `Target::Item(k)`.
/// A Quick settings panel: the same sheet as Quick settings, with
/// a title and a back hint. Returns the y where its rows start.
fn qs_panel(c: &C, icon: &str, title: &str) -> f32 {
    c.scrim();
    let panel = c.r(836.0, 20.0, 424.0, 680.0);
    c.sheet(panel, 32.0);
    c.hit(panel, Target::Item(usize::MAX));
    icons::draw(c, "back", 880.0, 66.0, 16.0, theme::text3());
    icons::draw(c, icon, 916.0, 66.0, 20.0, theme::accent());
    c.text(
        940.0,
        66.0,
        Align2::LEFT_CENTER,
        &tr(title),
        24.0,
        theme::text(),
        Weight::Semibold,
    );
    112.0
}

#[allow(clippy::too_many_arguments)]
fn modal_list(
    c: &C,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    rows: &[ListRow],
    index: usize,
    visible: usize,
) {
    let first = index.saturating_sub(visible - 1);
    // One highlight gliding between rows, like Settings.
    if index < rows.len() && rows[index].kind != Some(RowKind::Primary) && !theme::flat() {
        let at = c.anim((id, "highlight"), (index - first) as f32 * 60.0);
        widgets::focus_pill(c, c.r(x, y + at, w, 52.0), widgets::ROW_RADIUS, 1.0);
    }
    for (k, row) in rows.iter().enumerate().skip(first).take(visible) {
        let t = focus_t(c, (id, k), index == k);
        let rect = c.r(x, y + (k - first) as f32 * 60.0, w, 52.0);
        widgets::list_row_under_highlight(c, rect, row, t);
        c.hit(rect, Target::Item(k));
    }
}

fn status_line(c: &C, x: f32, y: f32, text: &str) {
    if !text.is_empty() {
        c.text(
            x,
            y,
            Align2::LEFT_CENTER,
            text,
            14.0,
            theme::text3(),
            Weight::Regular,
        );
    }
}

fn draw_overlay(c: &C, v: &ShellView, overlay: &Overlay) {
    let s = v.shell;
    let ctx = v.ctx;
    match overlay {
        Overlay::HiddenPin(_) | Overlay::HiddenApps { .. } | Overlay::HiddenAppOptions { .. } => {
            draw_hidden(c, v, overlay)
        }
        Overlay::Quick { index } => {
            c.scrim();
            let panel = c.r(
                836.0,
                20.0,
                424.0,
                if s.quick_offset() > 0 { 668.0 } else { 572.0 },
            );
            c.sheet(panel, 32.0);
            c.hit(panel, Target::Item(usize::MAX));
            let clock = clock(v.ctx.prefs.clock_24h);
            c.text(
                872.0,
                52.0,
                Align2::LEFT_TOP,
                &clock.time,
                46.0,
                theme::text(),
                Weight::Semibold,
            );
            c.text(
                874.0,
                110.0,
                Align2::LEFT_TOP,
                &clock.date,
                15.0,
                theme::text2(),
                Weight::Regular,
            );
            // Opened from inside an app: its controls first.
            let off = s.quick_offset();
            let mut top = 150.0;
            if off > 0 {
                let app = s.quick_app.clone().unwrap_or(QuickApp {
                    name: tr("App"),
                    mouse: None,
                });
                c.text(
                    870.0,
                    146.0,
                    Align2::LEFT_CENTER,
                    &c.fit(&app.name, 340.0, 13.0, Weight::Semibold),
                    13.0,
                    theme::text3(),
                    Weight::Semibold,
                );
                let items = s.quick_app_items();
                let (step, w) = (184.0, 172.0);
                for (k, item) in items.iter().enumerate() {
                    let (icon, label_, on) = match item {
                        QuickAppItem::Mouse => ("pointer", "Mouse", app.mouse == Some(true)),
                        QuickAppItem::Close => ("close", "Close", false),
                    };
                    let label = tr(label_);
                    let x = 868.0 + k as f32 * step;
                    let t = focus_t(c, ("quick-app", k), *index == k);
                    let base = c.r(x, 162.0, w, 64.0);
                    let rect = widgets::grow(base, t);
                    widgets::card(c, rect, 20.0, t);
                    c.hit(base, Target::Item(k));
                    let col = if *item == QuickAppItem::Close && t > 0.5 {
                        theme::rgb(theme::DANGER)
                    } else if on {
                        theme::accent()
                    } else {
                        theme::text()
                    };
                    icons::draw(c, icon, x + w / 2.0, 182.0, 16.0, col);
                    c.text(
                        x + w / 2.0,
                        208.0,
                        Align2::CENTER_CENTER,
                        &c.fit(&label, w - 8.0, 12.5, Weight::Medium),
                        12.5,
                        if t > 0.5 {
                            theme::text()
                        } else {
                            theme::text2()
                        },
                        Weight::Medium,
                    );
                    if on {
                        // Mouse mode is on for this app: a dot under its name.
                        c.circle(x + w / 2.0, 222.0, 2.5, theme::accent());
                    }
                }
                top = 246.0;
            }
            for (i, item) in QUICK_ITEMS.iter().enumerate() {
                let (icon, label, state, active) = quick_tile(*item, ctx);
                let label = tr(label);
                let x = 868.0 + (i % QUICK_COLS) as f32 * 184.0;
                let y = top + (i / QUICK_COLS) as f32 * 108.0;
                let t = focus_t(c, ("quick", i), *index == off + i);
                let base = c.r(x, y, 172.0, 96.0);
                let rect = widgets::grow(base, t);
                widgets::card(c, rect, 24.0, t);
                c.hit(base, Target::Item(off + i));
                widgets::icon_badge(c, x + 36.0, y + 48.0, 20.0, icon, active, t);
                let ty = if state.is_empty() { y + 48.0 } else { y + 38.0 };
                let label_size = if theme::flat() { 16.0 } else { 15.0 };
                let state_size = if theme::flat() { 13.5 } else { 12.5 };
                c.text(
                    x + 66.0,
                    ty,
                    Align2::LEFT_CENTER,
                    &c.fit(&label, 96.0, label_size, Weight::Medium),
                    label_size,
                    theme::text(),
                    Weight::Medium,
                );
                if !state.is_empty() {
                    c.text(
                        x + 66.0,
                        y + 60.0,
                        Align2::LEFT_CENTER,
                        &c.fit(&state, 96.0, state_size, Weight::Regular),
                        state_size,
                        if theme::flat() {
                            widgets::mix(theme::text3(), theme::text2(), t)
                        } else {
                            theme::text3()
                        },
                        Weight::Regular,
                    );
                }
            }
            if let Some(vol) = ctx.sys.volume {
                let vi = off + QUICK_ITEMS.len();
                let t = focus_t(c, ("quick", vi), *index == vi);
                let vy = top + 338.0;
                let base = c.r(868.0, vy, 360.0, 56.0);
                let bar = widgets::grow(base, t * 0.4);
                widgets::card(c, bar, 28.0, t);
                c.hit(base, Target::Item(vi));
                icons::draw(
                    c,
                    if vol.muted { "muted" } else { "speaker" },
                    896.0,
                    vy + 28.0,
                    17.0,
                    theme::text2(),
                );
                widgets::level(
                    c,
                    "quick-volume",
                    920.0,
                    vy + 25.0,
                    240.0,
                    vol.percent as f32 / 100.0,
                    if vol.muted {
                        theme::text3()
                    } else {
                        theme::accent()
                    },
                );
                c.text(
                    1206.0,
                    vy + 28.0,
                    Align2::RIGHT_CENTER,
                    &format!("{}%", vol.percent),
                    14.0,
                    theme::text2(),
                    Weight::Medium,
                );
            }
        }
        Overlay::AppUpdateNotes { app, index } => {
            let Some(app) = ctx
                .sys
                .updates
                .apps_check
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|apps| apps.get(*app))
            else {
                return;
            };
            let m = widgets::modal(c, 880.0, 530.0);
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(
                c,
                mx,
                my,
                Some("download"),
                &format!("{} {}", app.name, app.version),
                880.0,
            );
            let lines = app.note_lines();
            let top = (*index).min(lines.len().saturating_sub(12));
            for (i, line) in lines.iter().skip(top).take(12).enumerate() {
                c.text(
                    mx + 32.0,
                    y + 22.0 + i as f32 * 29.0,
                    Align2::LEFT_CENTER,
                    &c.fit(line, 816.0, 16.0, Weight::Regular),
                    16.0,
                    theme::text2(),
                    Weight::Regular,
                );
            }
        }
        Overlay::AppOptions {
            app,
            index,
            movable,
        } => {
            let Some(a) = ctx.apps.get(*app) else { return };
            let opts = shell::app_options(a.running, shell::is_removable(ctx, *app), *movable);
            let h = 150.0 + opts.len() as f32 * 62.0;
            let m = widgets::modal(c, 440.0, h);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let tile = c.r(mx + 32.0, my + 30.0, 64.0, 64.0);
            c.fill(tile, 18.0, theme::rgba(theme::app_rgb(&a.entry.accent), 70));
            widgets::app_icon(c, v.images, a, mx + 64.0, my + 62.0, 34.0, 255);
            c.text(
                mx + 114.0,
                my + 50.0,
                Align2::LEFT_CENTER,
                &c.fit(&a.entry.name, 290.0, 22.0, Weight::Semibold),
                22.0,
                theme::text(),
                Weight::Semibold,
            );
            let state = tr(if a.installed { "" } else { "Not installed" });
            let mut sx = mx + 114.0;
            if a.running {
                widgets::running_dot(c, sx + 5.0, my + 76.0);
                sx += 18.0;
            }
            status_line(c, sx, my + 76.0, &state);
            let names: Vec<String> = opts.iter().map(|o| tr(o.label())).collect();
            let labels: Vec<(&str, ButtonStyle)> = opts
                .iter()
                .zip(&names)
                .map(|(o, n)| {
                    (
                        n.as_str(),
                        match o {
                            AppOption::Close | AppOption::Uninstall => ButtonStyle::Danger,
                            AppOption::Open | AppOption::Resume => ButtonStyle::Primary,
                            _ => ButtonStyle::Secondary,
                        },
                    )
                })
                .collect();
            button_column(c, "appopt", mx + 32.0, my + 120.0, 376.0, &labels, *index);
        }
        Overlay::Power { index } => draw_power(c, *index),
        Overlay::QuickNetwork { index } => {
            let y = qs_panel(c, "globe", "Network");
            let sys = ctx.sys;
            let eth = sys
                .ethernet
                .as_ref()
                .map(|e| tr(&settings::ethernet_summary(e)));
            let nets = s.wifi_results();
            let rows_ids = s.quick_net_rows(ctx);
            let status = match (&s.wifi_scan, &s.wifi_connecting) {
                (_, Some(ssid)) => tr("Joining %1…").replace("%1", ssid),
                _ if sys.wifi_on != Some(true) => String::new(),
                (Scan::Busy, _) => tr("Searching…"),
                (Scan::Failed(e), _) => tr(e),
                (Scan::Done(n), _) if n.is_empty() => tr("No Wi-Fi networks found"),
                _ => String::new(),
            };
            let l_eth = tr("Ethernet");
            let l_connected = tr("Connected");
            let l_again = tr("Search again");
            let rows: Vec<ListRow> = rows_ids
                .iter()
                .map(|r| match r {
                    shell::NetRow::WifiSwitch => ListRow {
                        icon: Some("wifi"),
                        kind: Some(RowKind::Toggle(sys.wifi_on)),
                        ..ListRow::simple("Wi-Fi")
                    },
                    shell::NetRow::Ethernet => ListRow {
                        icon: Some("ethernet"),
                        subtitle: eth.as_deref().unwrap_or(""),
                        kind: Some(RowKind::Action),
                        ..ListRow::simple(&l_eth)
                    },
                    shell::NetRow::Wifi(i) => {
                        let n = &nets[*i];
                        ListRow {
                            icon: Some(if n.secure { "lock" } else { "wifi" }),
                            subtitle: if n.in_use { &l_connected } else { "" },
                            ..ListRow::simple(&n.ssid)
                        }
                    }
                    shell::NetRow::ScanAgain => ListRow {
                        icon: Some("refresh"),
                        kind: Some(RowKind::Action),
                        ..ListRow::simple(&l_again)
                    },
                })
                .collect();
            let busy = s.wifi_connecting.is_some() || matches!(s.wifi_scan, Scan::Busy);
            let top = if status.is_empty() {
                y
            } else {
                widgets::busy_line(c, 872.0, y + 4.0, &status, busy, v.now);
                y + 30.0
            };
            modal_list(c, "qs-net", 868.0, top, 360.0, &rows, *index, 9);
        }
        Overlay::QuickBluetooth { index } => {
            let y = qs_panel(c, "bluetooth", "Bluetooth");
            let sys = ctx.sys;
            let rows_ids = shell::quick_bt_rows(ctx);
            let names: Vec<String> = sys.bt_devices.iter().map(|d| d.name.clone()).collect();
            let states: Vec<String> = sys
                .bt_devices
                .iter()
                .map(|d| {
                    if s.bt_busy.as_deref() == Some(d.address.as_str()) {
                        tr("Connecting…")
                    } else if shell::bt_connected(sys, &d.address) {
                        tr(&shell::bt_connected_label(sys, &d.address))
                    } else if shell::bt_unpaired(sys, &d.address) {
                        tr("Pair again")
                    } else {
                        tr("Not connected")
                    }
                })
                .collect();
            let l_pair = tr("Pair a new device");
            let l_bt = tr("Bluetooth");
            let rows: Vec<ListRow> = rows_ids
                .iter()
                .map(|r| match r {
                    shell::BtRow::Switch => ListRow {
                        icon: Some("bluetooth"),
                        kind: Some(RowKind::Toggle(Some(sys.bluetooth.powered))),
                        ..ListRow::simple(&l_bt)
                    },
                    shell::BtRow::Device(i) => ListRow {
                        icon: Some("bluetooth"),
                        subtitle: &states[*i],
                        ..ListRow::simple(&names[*i])
                    },
                    shell::BtRow::Pair => ListRow {
                        icon: Some("plus"),
                        kind: Some(RowKind::Action),
                        ..ListRow::simple(&l_pair)
                    },
                })
                .collect();
            modal_list(c, "qs-bt", 868.0, y, 360.0, &rows, *index, 9);
            // The device being connected: a spinner at the right of its row.
            if let Some(k) = rows_ids.iter().position(|r| {
                matches!(r, shell::BtRow::Device(i)
                    if sys.bt_devices.get(*i).map(|d| d.address.as_str()) == s.bt_busy.as_deref())
            }) {
                let first = index.saturating_sub(8);
                if k >= first && k < first + 9 {
                    widgets::spinner(
                        c,
                        868.0 + 360.0 - 30.0,
                        y + (k - first) as f32 * 60.0 + 26.0,
                        9.0,
                        v.now,
                    );
                }
            }
        }
        Overlay::Ethernet { index } => {
            let y = qs_panel(c, "ethernet", "Ethernet");
            let Some(e) = ctx.sys.ethernet.as_ref() else {
                return;
            };
            let Some(d) = s.eth_draft.as_ref() else {
                return;
            };
            // What it has now.
            let facts = [
                ("Status", settings::ethernet_summary(e)),
                ("Gateway", e.gateway.clone().unwrap_or_else(|| "-".into())),
                (
                    "DNS",
                    if e.dns.is_empty() {
                        "-".into()
                    } else {
                        e.dns.join(", ")
                    },
                ),
                (
                    "MAC",
                    if e.mac.is_empty() {
                        "-".into()
                    } else {
                        e.mac.clone()
                    },
                ),
            ];
            let mut fy = y + 8.0;
            for (k, val) in facts {
                let k = tr(k);
                c.text(
                    872.0,
                    fy,
                    Align2::LEFT_CENTER,
                    &k,
                    14.0,
                    theme::text3(),
                    Weight::Medium,
                );
                c.text(
                    1224.0,
                    fy,
                    Align2::RIGHT_CENTER,
                    &c.fit(&val, 250.0, 14.0, Weight::Medium),
                    14.0,
                    theme::text2(),
                    Weight::Medium,
                );
                fy += 26.0;
            }
            let eth_rows = s.eth_rows();
            let method = tr(if d.manual { "Manual" } else { "Automatic" });
            let l_ip = tr("IP settings");
            let l_save = tr("Save");
            let field_labels: Vec<String> = eth_rows
                .iter()
                .map(|r| match r {
                    shell::EthRow::Field(f) => tr(f.label()),
                    _ => String::new(),
                })
                .collect();
            let rows: Vec<ListRow> = eth_rows
                .iter()
                .enumerate()
                .map(|(j, r)| match r {
                    shell::EthRow::Method => ListRow {
                        value: &method,
                        kind: Some(RowKind::Choice),
                        ..ListRow::simple(&l_ip)
                    },
                    shell::EthRow::Field(f) => ListRow {
                        value: f.value(d),
                        kind: Some(RowKind::Action),
                        ..ListRow::simple(&field_labels[j])
                    },
                    shell::EthRow::Save => ListRow {
                        icon: Some("check"),
                        kind: Some(RowKind::Action),
                        ..ListRow::simple(&l_save)
                    },
                })
                .collect();
            modal_list(c, "qs-eth", 868.0, fy + 12.0, 360.0, &rows, *index, 6);
        }
        Overlay::EthField { field, osk } => {
            let m = widgets::modal(c, 760.0, 470.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("ethernet"), &tr(field.label()), 760.0);
            widgets::keyboard(
                c,
                osk,
                mx + 40.0,
                y - 8.0,
                680.0,
                &tr(field.label()),
                true,
                "eth-osk",
                &|r, col| Target::OverlayKey(r, col),
            );
        }
        Overlay::WifiPassword { ssid, osk } => {
            let m = widgets::modal(c, 760.0, 470.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("lock"), ssid, 760.0);
            widgets::keyboard(
                c,
                osk,
                mx + 40.0,
                y - 8.0,
                680.0,
                &tr("Password"),
                s.wifi_connecting.is_none(),
                "wifi-osk",
                &|r, col| Target::OverlayKey(r, col),
            );
            if s.wifi_connecting.is_some() {
                widgets::busy_line(c, mx + 40.0, my + 446.0, &tr("Joining…"), true, v.now);
            }
        }
        Overlay::DebugPassword { osk, first } => {
            let m = widgets::modal(c, 760.0, 470.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title = if first.is_some() {
                "Type the new password again"
            } else {
                "New password for catostv"
            };
            let y = modal_header(c, mx, my, Some("lock"), &tr(title), 760.0);
            widgets::keyboard(
                c,
                osk,
                mx + 40.0,
                y - 8.0,
                680.0,
                &tr("Password"),
                true,
                "debug-osk",
                &|r, col| Target::OverlayKey(r, col),
            );
        }
        Overlay::BtScan { index } => {
            let radar = matches!(s.bt_scan, Scan::Busy) && s.bt_scan.items().is_empty();
            let extra = if radar { RADAR_H } else { 0.0 };
            let m = widgets::modal(
                c,
                640.0,
                list_modal_h(s.bt_scan.items().len() + 1, 6) + extra,
            );
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let busy = s.bt_busy.is_some() || matches!(s.bt_scan, Scan::Busy);
            let y = modal_header(c, mx, my, Some("bluetooth"), &tr("Pair a device"), 640.0);
            let status = match (&s.bt_scan, &s.bt_busy) {
                (_, Some(_)) => tr("Pairing…"),
                (Scan::Busy, _) => tr("Searching. Put your device in pairing mode"),
                (Scan::Failed(e), _) => tr(e),
                (Scan::Done(d), _) if d.is_empty() => tr("No devices found"),
                _ => String::new(),
            };
            widgets::busy_line(c, mx + 36.0, y - 18.0, &status, busy && !radar, v.now);
            if radar {
                // Discovery radar: rings sweep out from the Bluetooth glyph.
                widgets::radar(c, mx + 320.0, y + RADAR_H / 2.0 - 6.0, "bluetooth", v.now);
            }
            let y = y + extra;
            let found = s.bt_scan.items();
            let l_pairing = tr("Pairing…");
            let l_again = tr("Search again");
            let mut rows: Vec<ListRow> = found
                .iter()
                .map(|d| ListRow {
                    icon: Some("bluetooth"),
                    value: if s.bt_busy.as_deref() == Some(d.address.as_str()) {
                        &l_pairing
                    } else {
                        ""
                    },
                    ..ListRow::simple(&d.name)
                })
                .collect();
            rows.push(ListRow {
                icon: Some("refresh"),
                kind: Some(RowKind::Action),
                ..ListRow::simple(&l_again)
            });
            modal_list(c, "bt", mx + 32.0, y, 576.0, &rows, *index, 6);
        }
        Overlay::QuickVpn { index } => {
            let y = qs_panel(c, "lock", "VPN");
            let vpns = &ctx.sys.vpns;
            let subs: Vec<String> = vpns
                .iter()
                .map(|v| {
                    if s.vpn_busy.as_deref() == Some(v.uuid.as_str())
                        || v.state == catostv_core::vpn::State::Connecting
                    {
                        tr("Connecting…")
                    } else {
                        v.kind.label().to_string()
                    }
                })
                .collect();
            let mut rows: Vec<ListRow> = vpns
                .iter()
                .zip(&subs)
                .map(|(v, sub)| ListRow {
                    icon: Some("lock"),
                    subtitle: sub,
                    kind: Some(RowKind::Toggle(Some(v.on()))),
                    ..ListRow::simple(&v.name)
                })
                .collect();
            let l_vpn_sub = tr("From a WireGuard or OpenVPN file");
            let l_vpn_add = tr("Add a VPN");
            rows.push(ListRow {
                icon: Some("plus"),
                subtitle: &l_vpn_sub,
                kind: Some(RowKind::Action),
                ..ListRow::simple(&l_vpn_add)
            });
            modal_list(c, "qs-vpn", 868.0, y, 360.0, &rows, *index, 9);
        }
        Overlay::VpnOptions { vpn, index } => {
            let Some(v) = ctx.sys.vpns.get(*vpn) else {
                return;
            };
            let opts = shell::VPN_OPTIONS;
            let m = widgets::modal(c, 460.0, 130.0 + opts.len() as f32 * 62.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("lock"), &v.name, 460.0);
            let auto = tr(if v.autoconnect {
                "Connect by itself: on"
            } else {
                "Connect by itself: off"
            });
            let l_off = tr("Turn off");
            let l_on = tr("Turn on");
            let l_rm = tr("Remove");
            let labels: Vec<(&str, ButtonStyle)> = opts
                .iter()
                .map(|o| match o {
                    shell::VpnOption::Switch if v.on() => (l_off.as_str(), ButtonStyle::Primary),
                    shell::VpnOption::Switch => (l_on.as_str(), ButtonStyle::Primary),
                    shell::VpnOption::Autoconnect => (auto.as_str(), ButtonStyle::Secondary),
                    shell::VpnOption::Remove => (l_rm.as_str(), ButtonStyle::Danger),
                })
                .collect();
            button_column(c, "vpnopt", mx + 32.0, y, 396.0, &labels, *index);
        }
        Overlay::VpnAdd { index } => {
            let files = s.vpn_files.items();
            let m = widgets::modal(c, 760.0, list_modal_h(files.len().max(1), 7) + 24.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("lock"), &tr("Add a VPN"), 760.0);
            let status = match &s.vpn_files {
                Scan::Busy => tr("Looking for VPN files…"),
                Scan::Done(f) if f.is_empty() => {
                    tr("Put your .conf or .ovpn file in Downloads, then reopen Add a VPN")
                }
                _ => tr("Pick the file your VPN provider gave you"),
            };
            widgets::busy_line(
                c,
                mx + 36.0,
                y - 18.0,
                &c.fit(&status, 690.0, 14.0, Weight::Regular),
                matches!(s.vpn_files, Scan::Busy),
                v.now,
            );
            let titles: Vec<String> = files
                .iter()
                .map(|p| catostv_core::vpn::file_title(p))
                .collect();
            let wheres: Vec<String> = files
                .iter()
                .map(|p| {
                    p.parent()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default()
                })
                .collect();
            let rows: Vec<ListRow> = titles
                .iter()
                .zip(&wheres)
                .map(|(t, w)| ListRow {
                    icon: Some("lock"),
                    subtitle: w,
                    kind: Some(RowKind::Action),
                    ..ListRow::simple(t)
                })
                .collect();
            modal_list(c, "vpnadd", mx + 32.0, y + 6.0, 696.0, &rows, *index, 7);
        }
        Overlay::BtDevice { device, index } => {
            let name = ctx
                .sys
                .bt_devices
                .get(*device)
                .map(|d| d.name.clone())
                .unwrap_or_default();
            let m = widgets::modal(c, 420.0, 130.0 + BT_OPTIONS.len() as f32 * 62.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("bluetooth"), &name, 420.0);
            let names: Vec<String> = BT_OPTIONS.iter().map(|o| tr(o.label())).collect();
            let labels: Vec<(&str, ButtonStyle)> = BT_OPTIONS
                .iter()
                .zip(&names)
                .map(|(o, n)| {
                    (
                        n.as_str(),
                        match o {
                            shell::BtOption::Forget => ButtonStyle::Danger,
                            shell::BtOption::Connect => ButtonStyle::Primary,
                            _ => ButtonStyle::Secondary,
                        },
                    )
                })
                .collect();
            button_column(c, "btopt", mx + 32.0, y, 356.0, &labels, *index);
        }
        Overlay::KdeDevice { device, index } => {
            let Some(d) = ctx.sys.kde.get(*device) else {
                return;
            };
            let opts = shell::kde_options(d);
            let m = widgets::modal(c, 420.0, 130.0 + opts.len() as f32 * 62.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("phone"), &d.name, 420.0);
            let names: Vec<String> = opts.iter().map(|o| tr(o.label())).collect();
            let labels: Vec<(&str, ButtonStyle)> = opts
                .iter()
                .zip(&names)
                .map(|(o, n)| {
                    (
                        n.as_str(),
                        match o {
                            shell::KdeOption::Unpair | shell::KdeOption::Decline => {
                                ButtonStyle::Danger
                            }
                            shell::KdeOption::Accept | shell::KdeOption::Pair => {
                                ButtonStyle::Primary
                            }
                            shell::KdeOption::Ping => ButtonStyle::Secondary,
                        },
                    )
                })
                .collect();
            button_column(c, "kdeopt", mx + 32.0, y, 356.0, &labels, *index);
        }
        Overlay::VideoOutputs { index } => {
            let width = 560.0;
            let m = widgets::modal(c, width, list_modal_h(ctx.video_outputs().count() + 1, 6));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("display"), &tr("TV output"), width);
            let outputs: Vec<_> = ctx.video_outputs().collect();
            let names: Vec<_> = outputs.iter().map(|o| o.display_name()).collect();
            let mut rows = vec![ListRow {
                value: if ctx.display.primary.is_empty() {
                    "Current"
                } else {
                    ""
                },
                ..ListRow::simple("Automatic")
            }];
            rows.extend(outputs.iter().zip(&names).map(|(o, name)| ListRow {
                subtitle: &o.name,
                value: if o.name == ctx.display.primary {
                    "Current"
                } else {
                    ""
                },
                ..ListRow::simple(name)
            }));
            modal_list(c, "tv-output", mx + 32.0, y, width - 64.0, &rows, *index, 6);
        }
        Overlay::DisplayModes { index } => {
            let m = widgets::modal(c, 560.0, list_modal_h(s.menu_modes(ctx).len(), 8));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let name = ctx.output().map(|o| o.display_name()).unwrap_or_default();
            let y = modal_header(c, mx, my, Some("display"), &tr("Resolution"), 560.0);
            status_line(c, mx + 36.0, y - 18.0, &name);
            let modes = s.menu_modes(ctx);
            let labels: Vec<String> = modes.iter().map(|m| tr(&m.label())).collect();
            let l_current = tr("Current");
            let l_recommended = tr("Recommended");
            let rows: Vec<ListRow> = modes
                .iter()
                .zip(&labels)
                .map(|(m, l)| ListRow {
                    value: if m.current {
                        &l_current
                    } else if m.preferred {
                        &l_recommended
                    } else {
                        ""
                    },
                    ..ListRow::simple(l)
                })
                .collect();
            modal_list(c, "modes", mx + 32.0, y, 496.0, &rows, *index, 8);
        }
        Overlay::Certify => {
            let m = widgets::modal(c, 640.0, 300.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(
                c,
                mx,
                my,
                Some("android"),
                &tr("Google Play certification"),
                640.0,
            );
            let id = v
                .ctx
                .sys
                .gsf_id
                .clone()
                .unwrap_or_else(|| tr("not available yet"));
            c.paragraph(
                mx + 36.0,
                y - 8.0,
                568.0,
                &tr("Google only lets certified devices sign in. Once, on a phone or computer, open google.com/android/uncertified, sign in with your Google account and enter this id. Then sign in to Google Play on the TV (a restart may be needed)."),
                15.0,
                theme::text2(),
                Weight::Regular,
            );
            let pill = c.r(mx + 36.0, y + 92.0, 568.0, 52.0);
            c.glass(pill, 26.0);
            c.text(
                mx + 320.0,
                y + 118.0,
                Align2::CENTER_CENTER,
                &id,
                24.0,
                theme::text(),
                Weight::Semibold,
            );
            let rect = c.r(mx + 36.0, y + 160.0, 216.0, 52.0);
            widgets::button(c, rect, &tr("OK"), ButtonStyle::Primary, 1.0);
            c.hit(rect, Target::Item(0));
        }
        Overlay::StoreChoice { index } => {
            // Two cards, nothing else ("nice, clutter-free").
            choice_sheet(
                c,
                "store-choice",
                *index,
                "Which app store?",
                "You can switch later from Settings → Android (Android is set up again).",
                &[
                    (
                        "store",
                        "Google Play",
                        "Google's TV store. Needs a Google account and a one-time device registration (CatosTV shows the id).",
                        "Recommended",
                    ),
                    (
                        "android",
                        "Aurora Store",
                        "The Play catalogue without an account. Some downloads are phone apps and need a mouse.",
                        "No account",
                    ),
                ],
            );
        }
        Overlay::RepairConfirm { index } => {
            // Resetting erases Android's apps and sign-ins: plain
            // words, Cancel first and focused by default.
            let m = widgets::modal(c, 640.0, 296.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("refresh"), &tr(RESET_TITLE), 640.0);
            c.paragraph(
                mx + 36.0,
                y - 14.0,
                568.0,
                &tr(RESET_TEXT),
                15.0,
                theme::text2(),
                Weight::Regular,
            );
            for (k, label) in ["Cancel", "Reset Android"].iter().enumerate() {
                let label = &tr(label);
                let focused = *index == k;
                let t = focus_t(c, ("reset", k), focused);
                let rect = c.r(mx + 36.0 + k as f32 * 292.0, my + 214.0, 276.0, 52.0);
                let style = match (focused, k) {
                    (false, _) => ButtonStyle::Secondary,
                    (true, 0) => ButtonStyle::Primary,
                    (true, _) => ButtonStyle::Danger,
                };
                widgets::button(c, rect, label, style, t);
                c.hit(rect, Target::Item(k));
            }
        }
        Overlay::PadCapture { action } => {
            let m = widgets::modal(c, 560.0, 240.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            widgets::pulse(c, mx + 280.0, my + 86.0, 30.0, v.now);
            icons::draw(c, "game", mx + 280.0, my + 86.0, 22.0, theme::accent());
            c.text(
                mx + 280.0,
                my + 150.0,
                Align2::CENTER_CENTER,
                &tr("Press the button for %1").replace("%1", &tr(action.label())),
                22.0,
                theme::text(),
                Weight::Semibold,
            );
            c.text(
                mx + 280.0,
                my + 188.0,
                Align2::CENTER_CENTER,
                &tr("On the controller · Back cancels"),
                14.0,
                theme::text3(),
                Weight::Regular,
            );
        }
        Overlay::KeyMapper(step) => draw_key_mapper(c, v, step),
        Overlay::KdeRequest { name, index, .. } => {
            let m = widgets::modal(c, 520.0, 224.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title =
                tr("Pair with %1?").replace("%1", &c.fit(name, 300.0, 22.0, Weight::Semibold));
            let y = modal_header(c, mx, my, Some("phone"), &title, 520.0);
            status_line(c, mx + 36.0, y - 14.0, "KDE Connect");
            for (k, label) in ["Accept", "Decline"].iter().enumerate() {
                let label = &tr(label);
                let focused = *index == k;
                let t = focus_t(c, ("kde", k), focused);
                let rect = c.r(mx + 36.0 + k as f32 * 232.0, y + 30.0, 216.0, 52.0);
                let style = if focused {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Secondary
                };
                widgets::button(c, rect, label, style, t);
                c.hit(rect, Target::Item(k));
            }
        }
        Overlay::DisplayConfirm { index } => {
            let m = widgets::modal(c, 520.0, 224.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title = if s.hdr_pending {
                "Keep HDR?"
            } else {
                "Keep this resolution?"
            };
            let y = modal_header(c, mx, my, Some("display"), &tr(title), 520.0);
            let left = v.confirm_left.unwrap_or(shell::DISPLAY_CONFIRM_SECS);
            let new = s
                .display_pending
                .as_ref()
                .map(|p| p.new.label())
                .unwrap_or_default();
            let line = if s.hdr_pending {
                tr("Turning HDR off in %1 s").replace("%1", &left.to_string())
            } else if new.is_empty() {
                tr("Reverting in %1 s").replace("%1", &left.to_string())
            } else {
                tr("%1 · reverting in %2 s")
                    .replace("%1", &new)
                    .replace("%2", &left.to_string())
            };
            status_line(c, mx + 36.0, y - 14.0, &line);
            for (k, item) in CONFIRM_ITEMS.iter().enumerate() {
                let focused = *index == k;
                let t = focus_t(c, ("confirm", k), focused);
                let rect = c.r(mx + 36.0 + k as f32 * 232.0, y + 30.0, 216.0, 52.0);
                let label = tr(match item {
                    shell::ConfirmItem::Keep => "Keep",
                    shell::ConfirmItem::Revert if s.hdr_pending => "Turn off",
                    shell::ConfirmItem::Revert => "Revert",
                });
                // The focused choice carries the accent; Revert starts focused.
                let style = if focused {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Secondary
                };
                widgets::button(c, rect, &label, style, t);
                c.hit(rect, Target::Item(k));
            }
        }
        Overlay::KeyboardLayouts { index } => {
            use catostv_core::keyboard::LAYOUTS;
            let width = 500.0;
            let m = widgets::modal(c, width, list_modal_h(LAYOUTS.len(), 8));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("keyboard"), &tr("Keyboard layout"), width);
            let rows: Vec<ListRow> = LAYOUTS
                .iter()
                .map(|&(layout, name, _)| ListRow {
                    value: if layout == ctx.sys.keyboard_layout {
                        "Current"
                    } else {
                        ""
                    },
                    ..ListRow::simple(name)
                })
                .collect();
            modal_list(
                c,
                "keyboard-layout",
                mx + 32.0,
                y,
                width - 64.0,
                &rows,
                *index,
                8,
            );
        }
        Overlay::HdmiProfiles { index } => {
            let profiles = &ctx.sys.hdmi_profiles;
            let width = 610.0;
            let m = widgets::modal(c, width, list_modal_h(profiles.len(), 6));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("speaker"), &tr("HDMI audio format"), width);
            let rows: Vec<ListRow> = profiles
                .iter()
                .map(|p| ListRow {
                    subtitle: &p.card_description,
                    value: if p.active { "Current" } else { "" },
                    ..ListRow::simple(&p.profile_description)
                })
                .collect();
            modal_list(
                c,
                "hdmi-formats",
                mx + 32.0,
                y,
                width - 64.0,
                &rows,
                *index,
                6,
            );
        }
        Overlay::DebugSsh { index } => {
            use catostv_core::debug::SshMode;
            let width = 460.0;
            let m = widgets::modal(c, width, list_modal_h(SshMode::ALL.len(), 3));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("terminal"), &tr("Debug SSH"), width);
            let rows = SshMode::ALL.map(|mode| ListRow {
                subtitle: if mode == SshMode::Always && !ctx.sys.debug.password_changed {
                    "SSH key required with the default password"
                } else {
                    ""
                },
                value: if mode == ctx.sys.debug.ssh_mode {
                    "Current"
                } else {
                    ""
                },
                ..ListRow::simple(mode.label())
            });
            modal_list(c, "ssh-mode", mx + 32.0, y, width - 64.0, &rows, *index, 3);
        }
        Overlay::AudioOutputs { index } => {
            let m = widgets::modal(c, 560.0, list_modal_h(ctx.sys.sinks.len(), 6));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("speaker"), &tr("Sound output"), 560.0);
            let subs: Vec<String> = ctx
                .sys
                .sinks
                .iter()
                .map(|snk| tr(snk.kind.label()))
                .collect();
            let l_current = tr("Current");
            let rows: Vec<ListRow> = ctx
                .sys
                .sinks
                .iter()
                .zip(&subs)
                .map(|(snk, sub)| ListRow {
                    subtitle: sub,
                    value: if snk.is_default { &l_current } else { "" },
                    ..ListRow::simple(&snk.name)
                })
                .collect();
            modal_list(c, "sinks", mx + 32.0, y, 496.0, &rows, *index, 6);
        }
        Overlay::StoreApp { item, index } => draw_store_app(c, v, item, *index),
        Overlay::StoreSearch { osk } => {
            let m = widgets::modal(c, 760.0, 470.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("search"), &tr("Search Flathub"), 760.0);
            widgets::keyboard(
                c,
                osk,
                mx + 40.0,
                y - 8.0,
                680.0,
                &tr("App name"),
                true,
                "store-osk",
                &|r, col| Target::OverlayKey(r, col),
            );
        }
        Overlay::AppsSearch { osk } => {
            let m = widgets::modal(c, 760.0, 470.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("search"), &tr("Search apps"), 760.0);
            widgets::keyboard(
                c,
                osk,
                mx + 40.0,
                y - 8.0,
                680.0,
                &tr("App name"),
                true,
                "apps-osk",
                &|r, col| Target::OverlayKey(r, col),
            );
        }
        Overlay::KeyGuide => {
            let m = widgets::modal(c, 700.0, 520.0);
            c.hit(m, Target::Item(0));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("keyboard"), &tr("Keys"), 700.0);
            let h = widgets::key_guide(c, mx + 40.0, y - 10.0, 620.0, 48.0);
            let t = focus_t(c, "keys-ok", true);
            let rect = c.r(mx + 40.0, y + h, 180.0, 50.0);
            widgets::button(c, rect, &tr("Got it"), ButtonStyle::Primary, t);
        }
        Overlay::ApkList { index } => {
            // Folder / APK picker: any storage, only
            // folders and .apk files; Back goes up a folder.
            let items = s.apks.items();
            let m = widgets::modal(c, 760.0, list_modal_h(items.len(), 7) + 24.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title = s
                .apk_stack
                .last()
                .map(|(d, _)| d.rsplit('/').next().unwrap_or(d).to_string())
                .unwrap_or_else(|| tr("Install an Android app"));
            let y = modal_header(
                c,
                mx,
                my,
                Some(if s.apk_stack.is_empty() {
                    "android"
                } else {
                    "folder"
                }),
                &title,
                760.0,
            );
            let status = match &s.apks {
                Scan::Busy => tr("Looking…"),
                Scan::Failed(e) => tr(e),
                Scan::Done(found) if found.is_empty() => {
                    tr("No folders or APK files here. Back goes up")
                }
                _ if s.apk_stack.is_empty() => tr("Choose where your APK is"),
                _ => tr("OK opens a folder or installs an APK · Back goes up"),
            };
            let busy = matches!(s.apks, Scan::Busy);
            widgets::busy_line(c, mx + 36.0, y - 18.0, &status, busy, v.now);
            let rows: Vec<ListRow> = items
                .iter()
                .map(|e| ListRow {
                    subtitle: if s.apk_stack.is_empty() { &e.path } else { "" },
                    icon: Some(if e.dir { "folder" } else { "android" }),
                    kind: Some(if e.dir {
                        RowKind::Action
                    } else {
                        RowKind::Info
                    }),
                    ..ListRow::simple(&e.name)
                })
                .collect();
            modal_list(c, "apk", mx + 32.0, y + 6.0, 696.0, &rows, *index, 7);
        }
    }
}

fn draw_key_mapper(c: &C, v: &ShellView, step: &shell::KeyStep) {
    use catostv_core::key_mapper::{Action, remote_key_name};
    use shell::{KeyChoice, KeyStep};
    let ctx = v.ctx;
    let key = |code: u16| {
        remote_key_name(code).map_or_else(|| tr("Key %1").replace("%1", &code.to_string()), tr)
    };
    // What the key does now; an app by its name (hidden apps stay unnamed).
    let current = |code: u16| {
        ctx.prefs.key_map.get(&code).map(|a| match a {
            Action::App(id) => {
                shell::key_app_name(id, ctx).map_or_else(|| tr("Open app"), str::to_owned)
            }
            a => tr(a.label()),
        })
    };
    let width = 560.0;
    match step {
        KeyStep::Capture { .. } | KeyStep::Confirm { .. } => {
            let m = widgets::modal(c, width, 228.0);
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let (title, prompt, warn) = match step {
                KeyStep::Confirm { code, left } => (
                    tr("%1 is set to %2")
                        .replace("%1", &key(*code))
                        .replace("%2", &current(*code).unwrap_or_default()),
                    if *left == 1 {
                        tr("Press %1 once more to change it").replace("%1", &key(*code))
                    } else {
                        tr("Press %1 twice more to change it").replace("%1", &key(*code))
                    },
                    false,
                ),
                KeyStep::Capture { unsupported: true } => {
                    (tr("Key Mapper"), tr("This key can't be mapped"), true)
                }
                _ => (tr("Key Mapper"), tr("Press the key you want to map"), false),
            };
            let y = modal_header(c, mx, my, Some("remote"), &title, width);
            c.text(
                mx + 36.0,
                y + 12.0,
                Align2::LEFT_CENTER,
                &c.fit(&prompt, width - 72.0, 18.0, Weight::Regular),
                18.0,
                if warn {
                    theme::rgb(theme::WARNING)
                } else {
                    theme::text()
                },
                Weight::Regular,
            );
            let rect = c.r(mx + 32.0, my + 144.0, 144.0, 52.0);
            let t = focus_t(c, "key-mapper-cancel", true);
            widgets::button(c, rect, &tr("Cancel"), ButtonStyle::Secondary, t);
            c.hit(rect, Target::Item(0));
        }
        KeyStep::Actions { code, index } => {
            let mapped = ctx.prefs.key_map.get(code);
            let choices = shell::key_choices(mapped.is_some());
            let visible = choices.len();
            let m = widgets::modal(c, width, list_modal_h(visible, visible));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title = tr("Map %1").replace("%1", &key(*code));
            let y = modal_header(c, mx, my, Some("remote"), &title, width);
            let labels: Vec<String> = choices.iter().map(|k| tr(k.label())).collect();
            let now = mapped.map(KeyChoice::of);
            let l_current = current(*code).unwrap_or_default();
            let rows: Vec<ListRow> = choices
                .iter()
                .zip(&labels)
                .map(|(&k, label)| ListRow {
                    value: if now == Some(k) { &l_current } else { "" },
                    kind: match k {
                        KeyChoice::System | KeyChoice::App => Some(RowKind::Action),
                        KeyChoice::Remove => None,
                    },
                    ..ListRow::simple(label)
                })
                .collect();
            modal_list(
                c,
                "key-actions",
                mx + 32.0,
                y,
                width - 64.0,
                &rows,
                *index,
                visible,
            );
        }
        KeyStep::System { code, index } => {
            let actions = shell::SYSTEM_KEY_ACTIONS;
            let visible = actions.len();
            let m = widgets::modal(c, width, list_modal_h(visible, visible));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let title = tr(KeyChoice::System.label());
            let y = modal_header(c, mx, my, Some("gear"), &title, width);
            status_line(c, mx + 36.0, y - 18.0, &key(*code));
            let labels: Vec<String> = actions.iter().map(|a| tr(a.label())).collect();
            let mapped = ctx.prefs.key_map.get(code);
            let l_current = tr("Current");
            let rows: Vec<ListRow> = actions
                .iter()
                .zip(&labels)
                .map(|(action, label)| ListRow {
                    value: if mapped == Some(action) {
                        &l_current
                    } else {
                        ""
                    },
                    ..ListRow::simple(label)
                })
                .collect();
            modal_list(
                c,
                "key-system-actions",
                mx + 32.0,
                y,
                width - 64.0,
                &rows,
                *index,
                visible,
            );
        }
        KeyStep::Apps { code, index } => {
            let apps = shell::key_mapper_apps(ctx);
            let m = widgets::modal(c, width, list_modal_h(apps.len(), 7));
            c.hit(m, Target::Item(usize::MAX));
            let (mx, my) = c.to_design(m.min);
            let y = modal_header(c, mx, my, Some("grid"), &tr("Open app"), width);
            status_line(c, mx + 36.0, y - 18.0, &key(*code));
            let mapped = match ctx.prefs.key_map.get(code) {
                Some(Action::App(id)) => Some(id.as_str()),
                _ => None,
            };
            let l_current = tr("Current");
            let l_none = tr("No apps");
            let rows: Vec<ListRow> = if apps.is_empty() {
                vec![ListRow {
                    disabled: true,
                    ..ListRow::simple(&l_none)
                }]
            } else {
                apps.iter()
                    .map(|a| ListRow {
                        value: if mapped == Some(a.entry.id.as_str()) {
                            &l_current
                        } else {
                            ""
                        },
                        ..ListRow::simple(&a.entry.name)
                    })
                    .collect()
            };
            modal_list(c, "key-apps", mx + 32.0, y, width - 64.0, &rows, *index, 7);
        }
    }
}

/// Full-screen Store page: icon, name, developer,
/// summary, actions, description and a row of screenshots. Back returns.
fn draw_store_app(c: &C, v: &ShellView, item: &StoreItem, index: usize) {
    use catostv_core::catos_apps::App as CatosApp;
    let s = v.shell;
    let native = CatosApp::from_storefront_id(&item.id);
    let tint = theme::app_rgb(catostv_core::desktop::accent_for(&item.id));
    c.fill(c.screen, 0.0, theme::rgb(theme::BG_BOTTOM));
    c.background(Some(tint), true);
    // Behind it all: the app's first screenshot, blurred and dimmed.
    let shots = s.store_shots(&item.id);
    if let Some(tex) = shots
        .first()
        .and_then(|u| v.shots.get(&format!("{u}#blur")))
        .and_then(|p| v.images.get(&c.ctx, p))
    {
        let k = c.appear(("store-backdrop", &item.id), 0.5);
        c.image(c.screen, tex, Color32::from_white_alpha((255.0 * k) as u8));
        c.fill(c.screen, 0.0, theme::rgba(theme::BG_TOP, 180));
        c.vgradient(
            c.screen,
            theme::rgba(theme::BLACK, 0),
            theme::rgba(theme::BLACK, 120),
        );
    }
    c.hit(c.screen, Target::Item(usize::MAX));
    let details = match &s.store_details {
        Some((id, d)) if *id == item.id => Some(d),
        _ => None,
    };
    let ready = match details {
        Some(shell::Details::Ready(d)) => Some(d),
        _ => None,
    };

    // Header: icon tile, name, developer, summary.
    let tile = c.r(64.0, 72.0, 136.0, 136.0);
    c.shadow(tile, 30.0, 14.0, 40.0, theme::rgba(theme::BLACK, 110));
    c.fill(tile, 30.0, theme::glass_hi());
    c.outline(tile, 30.0, 1.0, theme::border());
    store_icon_or_mono(c, v, item, 132.0, 140.0, 96.0);
    let name = ready
        .map(|d| d.name.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(&item.name);
    c.text(
        228.0,
        76.0,
        Align2::LEFT_TOP,
        &c.fit(name, 980.0, 42.0, Weight::Semibold),
        42.0,
        theme::text(),
        Weight::Semibold,
    );
    // "Developer · how it works with the remote".
    let developer = ready.map(|d| d.developer.clone()).filter(|d| !d.is_empty());
    let remote_fit = if native.is_none() {
        shell::remote_fit(&item.id)
    } else {
        None
    };
    let byline = [developer.as_deref(), remote_fit]
        .into_iter()
        .flatten()
        .map(tr)
        .collect::<Vec<String>>()
        .join("  ·  ");
    c.text(
        230.0,
        132.0,
        Align2::LEFT_TOP,
        &c.fit(&byline, 980.0, 16.0, Weight::Medium),
        16.0,
        theme::text3(),
        Weight::Medium,
    );
    let summary = ready
        .map(|d| d.summary.as_str())
        .filter(|t| !t.is_empty())
        .unwrap_or(&item.blurb);
    let summary = if native.is_some() {
        tr(summary)
    } else {
        summary.to_string()
    };
    c.text(
        230.0,
        if byline.is_empty() { 137.0 } else { 162.0 },
        Align2::LEFT_TOP,
        &c.fit(&summary, 980.0, 19.0, Weight::Regular),
        19.0,
        theme::text2(),
        Weight::Regular,
    );

    // Install, or Open and Remove. While it installs: how far along.
    let acts = s.actions_for(item, v.ctx);
    let button_step = if native.is_some() { 208.0 } else { 180.0 };
    for (k, a) in acts.iter().enumerate() {
        let t = focus_t(c, ("storeact", k), index == k);
        let rect = c.r(
            228.0 + k as f32 * button_step,
            214.0,
            button_step - 16.0,
            52.0,
        );
        let style = match a {
            shell::StoreAction::Install
            | shell::StoreAction::Open
            | shell::StoreAction::UpdateCatos => ButtonStyle::Primary,
            _ => ButtonStyle::Secondary,
        };
        widgets::button(c, rect, &tr(a.label()), style, t);
        c.hit(rect, Target::Item(k));
    }
    let after_buttons =
        228.0 + acts.len() as f32 * button_step + if acts.is_empty() { 4.0 } else { 12.0 };
    let (label, frac, installed) = store_status(v, item);
    if let Some(f) = frac {
        widgets::progress_bar(c, after_buttons, 232.0, 260.0, f, v.now);
    }
    if let Some(l) = label.filter(|_| native.is_some() || !installed || acts.is_empty()) {
        let y = if frac.is_some() { 256.0 } else { 240.0 };
        status_line(c, after_buttons, y, &l);
    }

    if let Some(app) = native {
        let mut y = 308.0;
        if let Some(url) = app.repository() {
            widgets::section(c, 64.0, y, &tr("Source repository"));
            c.text(
                64.0,
                y + 30.0,
                Align2::LEFT_CENTER,
                url,
                17.0,
                theme::text2(),
                Weight::Regular,
            );
            y += 78.0;
        }
        if let Some(installed) = s
            .catos_store
            .package(app)
            .and_then(|p| p.installed.as_ref())
        {
            status_line(
                c,
                64.0,
                y,
                &tr("Installed package %1").replace("%1", installed),
            );
            y += 32.0;
        } else if app == CatosApp::CatTube
            && let Some(version) = shell::catos_entry(app, v.ctx)
                .and_then(|entry| s.catos_store.bundled_version(entry))
        {
            status_line(
                c,
                64.0,
                y,
                &tr("Bundled version %1").replace("%1", &version.to_string()),
            );
            y += 32.0;
        }
        if let Some(package) = s.catos_store.package(app) {
            status_line(
                c,
                64.0,
                y,
                &tr("Repository package %1").replace("%1", &package.available),
            );
        } else if app.package().is_some() && s.catos_store.checking {
            widgets::busy_line(c, 64.0, y, &tr("Checking…"), true, v.now);
        } else if app.package().is_some() && s.catos_store.check_failed {
            status_line(c, 64.0, y, &tr("Could not check CatosTV app packages"));
        }
        return;
    }

    // Description (a few lines) or the loading state.
    let mut y = 300.0;
    match details {
        Some(shell::Details::Loading) | None => {
            widgets::busy_line(c, 64.0, y + 10.0, &tr("Loading details…"), true, v.now);
        }
        Some(shell::Details::Failed(e)) => status_line(c, 64.0, y + 10.0, &tr(e)),
        Some(shell::Details::Ready(d)) => {
            let mut text = String::new();
            for p in &d.description {
                if text.len() + p.len() > 520 {
                    if text.is_empty() {
                        text = p.chars().take(500).collect::<String>() + "…";
                    }
                    break;
                }
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(p);
            }
            if text.is_empty() {
                text = item.blurb.clone();
            }
            y += c.paragraph(
                64.0,
                y,
                1150.0,
                &text,
                17.0,
                theme::text2(),
                Weight::Regular,
            );
        }
    }

    // Screenshots: one row, the focused one lifted; glides to stay visible.
    if shots.is_empty() {
        return;
    }
    let (w, h, gap) = (448.0, 252.0, 28.0);
    let row_y = (y + 24.0).clamp(420.0, 440.0);
    let focus = index.checked_sub(acts.len());
    let target = match focus {
        Some(k) => (64.0 - (k as f32 * (w + gap) - (1216.0 - 64.0 - w) / 2.0).max(0.0)).min(64.0),
        None => 64.0,
    };
    let x0 = c.anim(("shots-scroll", &item.id), target);
    for (k, url) in shots.iter().enumerate() {
        let x = x0 + k as f32 * (w + gap);
        if x > 1290.0 || x + w < -10.0 {
            continue;
        }
        let here = focus == Some(k);
        let t = focus_t(c, ("shot", k), here);
        let rect = widgets::lifted(c, c.r(x, row_y, w, h), t);
        widgets::focus_lift(c, rect, 18.0, t);
        match v.shots.get(url).and_then(|p| v.images.get(&c.ctx, p)) {
            Some(tex) => c.image_rounded(rect, 18.0, tex, Color32::WHITE),
            None => {
                c.fill(rect, 18.0, theme::glass());
                let (rx, ry) = c.to_design(rect.min);
                widgets::spinner(c, rx + w / 2.0, ry + h / 2.0, 14.0, v.now);
            }
        }
        c.outline(rect, 18.0, 1.0, theme::rgba(theme::WHITE, 24));
        widgets::focus_sheen(c, rect, 18.0, t);
        c.hit(rect, Target::Item(acts.len() + k));
    }
}

/// Hit-test helper: the topmost target under `pos`.
pub fn hit_test(hits: &[(Rect, Target)], pos: eframe::egui::Pos2) -> Option<Target> {
    hits.iter()
        .rev()
        .find(|(r, _)| r.contains(pos))
        .map(|(_, t)| *t)
        .filter(|t| *t != Target::Item(usize::MAX))
}

/// A sheet with a title, a line of context and two cards; OK picks the
/// focused card (the store chooser, the repair confirmation).
/// `cards`: (icon, title, blurb, tag).
fn choice_sheet(
    c: &C,
    key: &'static str,
    index: usize,
    title: &str,
    subtitle: &str,
    cards: &[(&str, &str, &str, &str); 2],
) {
    let m = widgets::modal(c, 880.0, 400.0);
    c.hit(m, Target::Item(usize::MAX));
    let (mx, my) = c.to_design(m.min);
    c.text(
        mx + 440.0,
        my + 46.0,
        Align2::CENTER_CENTER,
        &tr(title),
        26.0,
        theme::text(),
        Weight::Semibold,
    );
    c.text(
        mx + 440.0,
        my + 78.0,
        Align2::CENTER_CENTER,
        &tr(subtitle),
        14.0,
        theme::text3(),
        Weight::Regular,
    );
    for (i, (icon, title_, blurb_, tag_)) in cards.iter().enumerate() {
        let title = tr(title_);
        let blurb = tr(blurb_);
        let tag = tr(tag_);
        let x = mx + 44.0 + i as f32 * 408.0;
        let rect = c.r(x, my + 108.0, 384.0, 232.0);
        let t = focus_t(c, (key, i), index == i);
        c.fill(rect, 24.0, theme::rgba(theme::WHITE, 14));
        c.frost_edge(rect, 24.0, 0.7);
        widgets::focus_pill(c, rect, 24.0, t);
        c.circle(
            x + 56.0,
            my + 160.0,
            26.0,
            theme::rgba(theme::accent_rgb(), 70),
        );
        icons::draw(c, icon, x + 56.0, my + 160.0, 20.0, theme::accent());
        c.text(
            x + 98.0,
            my + 160.0,
            Align2::LEFT_CENTER,
            &title,
            22.0,
            theme::text(),
            Weight::Semibold,
        );
        let pill_w = c.text_width(&tag, 12.5, Weight::Semibold) + 20.0;
        let px = x + 384.0 - 24.0 - pill_w;
        let pill = c.r(px, my + 148.0, pill_w, 24.0);
        c.fill(
            pill,
            12.0,
            theme::rgba(theme::accent_rgb(), (40.0 + 60.0 * t) as u8),
        );
        c.text(
            px + pill_w / 2.0,
            my + 160.0,
            Align2::CENTER_CENTER,
            &tag,
            12.5,
            theme::text(),
            Weight::Semibold,
        );
        c.paragraph(
            x + 28.0,
            my + 204.0,
            328.0,
            &blurb,
            15.0,
            theme::text2(),
            Weight::Regular,
        );
        c.text(
            x + 192.0,
            my + 306.0,
            Align2::CENTER_CENTER,
            &tr(if index == i { "OK to choose" } else { "" }),
            13.5,
            theme::text3(),
            Weight::Medium,
        );
        c.hit(rect, Target::Item(i));
    }
}

fn draw_hidden(c: &C, v: &ShellView, overlay: &Overlay) {
    match overlay {
        Overlay::HiddenPin(entry) => {
            let panel = widgets::modal(c, 384.0, 480.0);
            let (x, y) = c.to_design(panel.min);
            c.hit(panel, Target::Item(usize::MAX));
            modal_header(c, x, y, Some("lock"), &tr(entry.title()), 384.0);
            c.text(
                x + 32.0,
                y + 82.0,
                Align2::LEFT_CENTER,
                &tr("Enter four digits to continue"),
                16.0,
                theme::text2(),
                Weight::Regular,
            );
            for index in 0..4 {
                let px = x + 138.0 + index as f32 * 36.0;
                if index < entry.filled() {
                    c.circle(px, y + 118.0, 7.0, theme::text());
                } else {
                    c.ring(px, y + 118.0, 7.0, 1.5, theme::text3());
                }
            }
            if let Some(error) = &entry.error {
                c.text(
                    x + 32.0,
                    y + 147.0,
                    Align2::LEFT_CENTER,
                    &c.fit(&tr(error), 320.0, 15.0, Weight::Medium),
                    15.0,
                    theme::rgb(theme::DANGER),
                    Weight::Medium,
                );
            }
            if entry.stage == catostv_core::hidden_apps::Stage::Busy {
                widgets::spinner(c, x + 192.0, y + 256.0, 24.0, v.since_start as f64);
                return;
            }
            for (index, label) in catostv_core::hidden_apps::Entry::KEYS.iter().enumerate() {
                let rect = c.r(
                    x + 32.0 + (index % 3) as f32 * 112.0,
                    y + 168.0 + (index / 3) as f32 * 64.0,
                    96.0,
                    52.0,
                );
                widgets::button(
                    c,
                    rect,
                    &tr(label),
                    ButtonStyle::Secondary,
                    focus_t(c, ("hidden-pin", entry.ticket, index), entry.index == index),
                );
                c.hit(rect, Target::Item(index));
            }
            c.text(
                x + 32.0,
                y + 448.0,
                Align2::LEFT_CENTER,
                &tr("Back to cancel"),
                14.0,
                theme::text3(),
                Weight::Regular,
            );
        }
        Overlay::HiddenApps { index } => {
            let panel = widgets::modal(c, 700.0, 620.0);
            let (x, y) = c.to_design(panel.min);
            c.hit(panel, Target::Item(usize::MAX));
            let top = modal_header(c, x, y, Some("lock"), &tr("Hidden apps"), 700.0);
            c.text(
                x + 40.0,
                top + 6.0,
                Align2::LEFT_TOP,
                &tr(if v.ctx.sys.hidden_apps.is_empty() {
                    "No hidden apps"
                } else {
                    "OK to open · Hold OK for options"
                }),
                15.0,
                theme::text2(),
                Weight::Regular,
            );
            let mut rows: Vec<ListRow> = v
                .ctx
                .sys
                .hidden_apps
                .iter()
                .map(|app| ListRow {
                    icon: Some(&app.entry.icon),
                    ..ListRow::simple(&app.entry.name)
                })
                .collect();
            let l_pin = tr("Change PIN");
            let l_back = tr("Back");
            rows.push(ListRow {
                icon: Some("key"),
                ..ListRow::simple(&l_pin)
            });
            rows.push(ListRow {
                icon: Some("back"),
                ..ListRow::simple(&l_back)
            });
            modal_list(
                c,
                "hidden-apps",
                x + 40.0,
                top + 44.0,
                620.0,
                &rows,
                *index,
                6,
            );
        }
        Overlay::HiddenAppOptions { id, index } => {
            let l_hidden = tr("Hidden app");
            let name = v
                .ctx
                .sys
                .hidden_apps
                .iter()
                .find(|app| app.entry.id == *id)
                .map_or(l_hidden.as_str(), |app| app.entry.name.as_str());
            let panel = widgets::modal(c, 480.0, 330.0);
            let (x, y) = c.to_design(panel.min);
            c.hit(panel, Target::Item(usize::MAX));
            let top = modal_header(c, x, y, Some("lock"), name, 480.0);
            let l_open = tr("Open");
            let l_unhide = tr("Unhide");
            let l_back = tr("Back");
            let rows = [
                ListRow::simple(&l_open),
                ListRow::simple(&l_unhide),
                ListRow::simple(&l_back),
            ];
            modal_list(
                c,
                "hidden-app-options",
                x + 40.0,
                top,
                400.0,
                &rows,
                *index,
                3,
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_row_names_are_verbatim_even_when_they_match_a_catalog_key() {
        for id in [
            RowId::WifiNet(0),
            RowId::Vpn(0),
            RowId::BtDevice(0),
            RowId::KdeDevice(0),
            RowId::Controller(0),
            RowId::App(0),
        ] {
            assert_eq!(settings_row_title(id, "settings.title"), "settings.title");
        }
    }
}
