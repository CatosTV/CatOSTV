//! Drawing for `catostv-installer` (wizard logic: `catostv_core::installer`).
//!
//! Copy rule (2026-10-14): short labels,
//! no taglines, no marketing sentences. One line of help at most per page.

use crate::canvas::Canvas;
use crate::icons;
use crate::theme::{self, Weight};
use crate::widgets::{self, ListRow};
use catostv_core::installer::{Installer, STAGES, Scan, Step, Target};
use catostv_core::settings::RowKind;
use catostv_core::{install, keyboard, timezone};
use eframe::egui::{Align2, Color32, Rect, pos2, text::LayoutJob};

type C = Canvas<Target>;

const X0: f32 = 372.0;
const MAIN_W: f32 = 836.0;
const ERASE: theme::Rgb = (242, 184, 181);

fn t(c: &C, id: impl std::hash::Hash + std::fmt::Debug, on: bool) -> f32 {
    c.anim(id, if on { 1.0 } else { 0.0 })
}

/// Draw one installer frame. `now`: monotonic seconds (spinner).
pub fn draw(c: &C, f: &Installer, now: f64) {
    c.fill(c.screen, 0.0, theme::surface(1));
    draw_sidebar(c, f);
    let enter = c.entrance("installer-step", f.step, crate::motion::PAGE);
    let content = c.translated(0.0, 8.0 * (1.0 - enter)).opacity(enter);
    let c = &content;
    match f.step {
        Step::Welcome => draw_welcome(c, f),
        Step::Keyboard => draw_keyboard(c, f),
        Step::Network => draw_network(c, f, now),
        Step::WifiPassword => draw_password(c, f),
        Step::Disk => draw_disks(c, f, now),
        Step::Timezone => draw_timezone(c, f),
        Step::Confirm => draw_confirm(c, f),
        Step::Installing => draw_installing(c, f),
        Step::Done => draw_done(c, f),
        Step::Failed => draw_failed(c, f),
    }
    if f.can_go_back() && f.step != Step::Confirm {
        let rect = c.r(X0 + MAIN_W - 112.0, 64.0, 112.0, 44.0);
        button(c, rect, &crate::i18n::tr("Back"), ButtonStyle::Tonal, 0.0);
        c.hit(rect, Target::Back);
    }
    if let Some(n) = &f.notice {
        let ok = n.starts_with("Connected");
        let n = crate::i18n::tr(n);
        status_text(
            c,
            X0,
            642.0,
            MAIN_W,
            n,
            1,
            if ok {
                theme::rgb(theme::SUCCESS)
            } else {
                theme::text2()
            },
        );
    }
}

fn title(c: &C, heading: &str, body: &str) {
    c.text(
        X0,
        64.0,
        Align2::LEFT_TOP,
        heading,
        34.0,
        theme::text(),
        Weight::Semibold,
    );
    if !body.is_empty() {
        c.text(
            X0,
            120.0,
            Align2::LEFT_TOP,
            body,
            17.0,
            theme::text2(),
            Weight::Regular,
        );
    }
}

fn draw_sidebar(c: &C, f: &Installer) {
    // One full-height rail keeps the current step visible from across the room.
    let rail = Rect::from_min_max(c.screen.min, pos2(c.p(308.0, 0.0).x, c.screen.max.y));
    c.fill(rail, 0.0, theme::surface(0));
    icons::logo(c, 56.0, 64.0, 40.0);
    c.text(
        112.0,
        84.0,
        Align2::LEFT_CENTER,
        "CatosTV",
        24.0,
        theme::text(),
        Weight::Semibold,
    );
    let stage = f.step.stage();
    for (i, name) in STAGES.iter().enumerate() {
        let y = 176.0 + i as f32 * 56.0;
        let (ink, weight) = if i == stage {
            c.circle(76.0, y, 9.0, theme::accent());
            (theme::text(), Weight::Semibold)
        } else if i < stage {
            icons::draw(c, "check", 76.0, y, 18.0, theme::text2());
            (theme::text2(), Weight::Medium)
        } else {
            c.ring(76.0, y, 6.0, 1.5, theme::text3());
            (theme::text3(), Weight::Regular)
        };
        if i + 1 < STAGES.len() {
            c.segment((76.0, y + 16.0), (76.0, y + 40.0), 1.0, theme::border_hi());
        }
        c.text(
            108.0,
            y,
            Align2::LEFT_CENTER,
            &crate::i18n::tr(name),
            18.0,
            ink,
            weight,
        );
    }
    if f.dry_run {
        c.text(
            56.0,
            652.0,
            Align2::LEFT_CENTER,
            &crate::i18n::tr("Dry run · no disk is erased"),
            14.0,
            theme::rgb(theme::WARNING),
            Weight::Medium,
        );
    }
}

#[derive(Clone, Copy)]
enum ButtonStyle {
    Filled,
    Tonal,
    Text,
    Danger,
}

fn button(c: &C, rect: Rect, label: &str, style: ButtonStyle, focus: f32) {
    let radius = 12.0;
    let (fill, ink) = match style {
        ButtonStyle::Filled => (Some(theme::accent()), theme::on_accent()),
        ButtonStyle::Danger => (Some(theme::rgb(ERASE)), theme::rgb((62, 20, 19))),
        ButtonStyle::Text => (None, theme::text2()),
        ButtonStyle::Tonal => (Some(theme::surface(3)), theme::text()),
    };
    if let Some(fill) = fill {
        c.fill(rect, radius, fill);
    }
    if focus > 0.01 {
        c.outline(
            rect.expand(5.0 * c.s),
            radius + 5.0,
            3.0,
            theme::focus_edge(focus),
        );
    }
    let label = c.fit(label, rect.width() / c.s - 32.0, 18.0, Weight::Medium);
    c.painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        c.font(18.0, Weight::Medium),
        ink,
    );
}

fn two_buttons(
    c: &C,
    f: &Installer,
    a: (&str, ButtonStyle),
    b: (&str, ButtonStyle),
    y: f32,
    focus: usize,
) {
    for (k, (label, style)) in [a, b].into_iter().enumerate() {
        let x = X0 + k as f32 * 236.0;
        let rect = c.r(x, y, 220.0, 56.0);
        button(
            c,
            rect,
            label,
            style,
            t(c, ("btn", f.step as u8, k), focus == k),
        );
        c.hit(rect, Target::Item(k));
    }
}

fn draw_welcome(c: &C, f: &Installer) {
    c.text(
        X0,
        232.0,
        Align2::LEFT_TOP,
        &crate::i18n::tr("Welcome to CatosTV"),
        52.0,
        theme::text(),
        Weight::Semibold,
    );
    c.text(
        X0,
        312.0,
        Align2::LEFT_TOP,
        &crate::i18n::tr("A libre TV experience"),
        18.0,
        theme::text2(),
        Weight::Regular,
    );
    two_buttons(
        c,
        f,
        (&crate::i18n::tr("Continue"), ButtonStyle::Filled),
        (&crate::i18n::tr("Power off"), ButtonStyle::Text),
        392.0,
        f.choice,
    );
}

#[allow(clippy::too_many_arguments)]
fn list_rows(
    c: &C,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    rows: &[ListRow],
    index: usize,
    visible: usize,
    row_h: f32,
) {
    let first = index
        .saturating_sub(visible / 2)
        .min(rows.len().saturating_sub(visible));
    for (k, row) in rows.iter().enumerate().skip(first).take(visible) {
        let top = y + (k - first) as f32 * (row_h + 4.0);
        let rect = c.r(x, top, w, row_h);
        widgets::list_row(c, rect, row, t(c, (id, k), index == k));
        if k + 1 < rows.len().min(first + visible) {
            c.segment(
                (x + 22.0, top + row_h + 2.0),
                (x + w - 22.0, top + row_h + 2.0),
                1.0,
                theme::border(),
            );
        }
        c.hit(rect, Target::Item(k));
    }
}

fn draw_keyboard(c: &C, f: &Installer) {
    title(c, &crate::i18n::tr("Pick your keyboard"), "");
    let rows: Vec<ListRow> = keyboard::LAYOUTS
        .iter()
        .map(|(_, name, _)| ListRow::simple(name))
        .collect();
    list_rows(c, "kb", X0, 140.0, 440.0, &rows, f.kb_index, 9, 52.0);
    // Try-it field.
    let bx = X0 + 472.0;
    c.text(
        bx,
        156.0,
        Align2::LEFT_CENTER,
        &crate::i18n::tr("Test it here"),
        16.0,
        theme::text2(),
        Weight::Medium,
    );
    let field = c.r(bx, 180.0, MAIN_W - 472.0, 56.0);
    c.fill(field, 12.0, theme::surface(2));
    c.outline(field, 12.0, 1.0, theme::border_hi());
    let shown = c.fit(&f.kb_test, 320.0, 20.0, Weight::Medium);
    let r = c.text(
        bx + 20.0,
        208.0,
        Align2::LEFT_CENTER,
        &shown,
        20.0,
        theme::text(),
        Weight::Medium,
    );
    let cx = if f.kb_test.is_empty() {
        bx + 20.0
    } else {
        (r.max.x - c.origin.x) / c.s + 3.0
    };
    c.segment((cx, 196.0), (cx, 220.0), 2.0, theme::text2());
}

/// Diagnostics may contain several lines of command output. Leave room for the
/// actions below and ellipsize the last visible line.
fn status_text(c: &C, x: f32, y: f32, width: f32, text: String, rows: usize, ink: Color32) -> f32 {
    let mut job = LayoutJob::simple(text, c.font(16.0, Weight::Regular), ink, c.len(width));
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    let galley = c.painter.layout_job(job);
    let height = galley.size().y / c.s;
    c.painter.galley(c.p(x, y), galley, ink);
    height
}

fn draw_network(c: &C, f: &Installer, now: f64) {
    title(c, &crate::i18n::tr("Get online"), "");
    let (label, col) = if f.online {
        ("Connected", theme::SUCCESS)
    } else {
        ("Not connected", theme::WARNING)
    };
    let label = crate::i18n::tr(label);
    let tw = c.text_width(&label, 16.0, Weight::Medium);
    c.circle(X0 + 4.0, 144.0, 4.0, theme::rgb(col));
    c.text(
        X0 + 20.0,
        144.0,
        Align2::LEFT_CENTER,
        &label,
        16.0,
        theme::text2(),
        Weight::Medium,
    );
    let status = match &f.wifi {
        Scan::Busy => crate::i18n::tr("Searching for Wi-Fi…"),
        Scan::Failed(e) => crate::i18n::tr(e),
        // Online already (a cable): nothing to ask for.
        Scan::Done(v) if v.is_empty() && f.online => String::new(),
        Scan::Done(v) if v.is_empty() => crate::i18n::tr("No Wi-Fi networks. Plug in a cable"),
        _ => String::new(),
    };
    let busy = matches!(f.wifi, Scan::Busy);
    let sx = X0 + tw + 52.0;
    if busy {
        widgets::spinner(c, sx + 8.0, 144.0, 8.0, now);
    }
    let status_x = if busy { sx + 28.0 } else { sx };
    status_text(
        c,
        status_x,
        134.0,
        X0 + MAIN_W - status_x,
        status,
        1,
        theme::text2(),
    );
    let nets = f.wifi.items();
    let subs: Vec<String> = nets
        .iter()
        .map(|n| {
            crate::i18n::tr(match (n.in_use, n.secure) {
                (true, _) => "Connected",
                (false, true) => "Secured",
                (false, false) => "Open network",
            })
        })
        .collect();
    let again = crate::i18n::tr("Search again");
    let cont = crate::i18n::tr("Continue");
    let mut rows: Vec<ListRow> = nets
        .iter()
        .zip(&subs)
        .map(|(n, s)| ListRow {
            subtitle: s,
            icon: Some("wifi"),
            ..ListRow::simple(&n.ssid)
        })
        .collect();
    rows.push(ListRow {
        icon: Some("refresh"),
        kind: Some(RowKind::Action),
        ..ListRow::simple(&again)
    });
    rows.push(ListRow {
        kind: Some(RowKind::Action),
        disabled: !f.online && !f.dry_run,
        ..ListRow::simple(&cont)
    });
    list_rows(c, "net", X0, 180.0, MAIN_W, &rows, f.net_index, 7, 56.0);
}

fn draw_password(c: &C, f: &Installer) {
    title(
        c,
        &c.fit(
            &crate::i18n::tr("Join %1").replace("%1", &f.ssid),
            MAIN_W - 136.0,
            34.0,
            Weight::Semibold,
        ),
        "",
    );
    widgets::keyboard(
        c,
        &f.osk,
        X0,
        140.0,
        MAIN_W,
        &crate::i18n::tr("Wi-Fi password"),
        f.connecting.is_none(),
        "inst-osk",
        &|r, col| Target::Key(r, col),
    );
}

fn draw_disks(c: &C, f: &Installer, now: f64) {
    title(
        c,
        &crate::i18n::tr("Where should CatosTV live?"),
        &crate::i18n::tr("This disk will be wiped clean."),
    );
    let disks = f.disks.items();
    let status = match &f.disks {
        Scan::Busy => Some(crate::i18n::tr("Looking for disks…")),
        Scan::Failed(e) => Some(crate::i18n::tr("Could not list disks: %1").replace("%1", e)),
        Scan::Done(v) if v.is_empty() => Some(crate::i18n::tr("No disks found")),
        _ => None,
    };
    let mut y = 172.0;
    if let Some(s) = status {
        let busy = matches!(f.disks, Scan::Busy);
        if busy {
            widgets::spinner(c, X0 + 11.0, 186.0, 10.0, now);
        }
        let inset = if busy { 32.0 } else { 0.0 };
        y += status_text(c, X0 + inset, y + 4.0, MAIN_W - inset, s, 2, theme::text2()) + 28.0;
    }
    let total = disks.len() + 1;
    let visible = 5usize;
    let first = f.disk_index.saturating_sub(visible - 1);
    for k in first..total.min(first + visible) {
        let tt = t(c, ("disk", k), f.disk_index == k);
        if k == disks.len() {
            let rect = c.r(X0, y, MAIN_W, 52.0);
            let again = crate::i18n::tr("Search again");
            widgets::list_row(
                c,
                rect,
                &ListRow {
                    icon: Some("refresh"),
                    kind: Some(RowKind::Action),
                    ..ListRow::simple(&again)
                },
                tt,
            );
            c.hit(rect, Target::Item(k));
            break;
        }
        let d = &disks[k];
        let rect = c.r(X0, y, MAIN_W, 76.0);
        c.hit(rect, Target::Item(k));
        c.fill(rect, 16.0, theme::surface(2));
        widgets::focus_pill(c, rect, 16.0, tt);
        let ok = d.eligible();
        icons::draw(
            c,
            "disk",
            X0 + 34.0,
            y + 38.0,
            24.0,
            if ok { theme::text2() } else { theme::text3() },
        );
        c.text(
            X0 + 64.0,
            y + 26.0,
            Align2::LEFT_CENTER,
            &c.fit(&d.title(), MAIN_W - 88.0, 18.0, Weight::Semibold),
            18.0,
            if ok { theme::text() } else { theme::text3() },
            Weight::Semibold,
        );
        let (line, color) = match &d.blocked {
            Some(reason) => (
                format!("{} · {}", d.detail(), crate::i18n::tr(reason)),
                theme::rgb(theme::DANGER),
            ),
            None if !d.warnings.is_empty() => (
                format!(
                    "{} · {}",
                    d.detail(),
                    d.warnings
                        .iter()
                        .map(|w| crate::i18n::tr(w))
                        .collect::<Vec<_>>()
                        .join(" · ")
                ),
                theme::rgb(theme::WARNING),
            ),
            None => (d.detail(), theme::text3()),
        };
        c.text(
            X0 + 64.0,
            y + 52.0,
            Align2::LEFT_CENTER,
            &c.fit(&line, MAIN_W - 88.0, 15.0, Weight::Regular),
            15.0,
            color,
            Weight::Regular,
        );
        y += 84.0;
    }
}

fn draw_timezone(c: &C, f: &Installer) {
    let previous = timezone::adjacent_region(f.tz_index, false);
    let next = timezone::adjacent_region(f.tz_index, true);
    let hint = if previous.is_some() || next.is_some() {
        crate::i18n::tr("Use Left and Right to jump between regions.")
    } else {
        "".into()
    };
    title(c, &crate::i18n::tr("Your time zone"), &hint);
    for (index, label, x) in [
        (previous, "Previous region", 728.0),
        (next, "Next region", 908.0),
    ] {
        if let Some(index) = index {
            let rect = c.r(x, 60.0, 176.0, 48.0);
            button(c, rect, &crate::i18n::tr(label), ButtonStyle::Text, 0.0);
            c.hit(rect, Target::TimezoneRegion(index));
        }
    }
    let rows: Vec<_> = timezone::choices()
        .iter()
        .map(|zone| ListRow::simple(&zone.label))
        .collect();
    list_rows(c, "tz", X0, 152.0, MAIN_W, &rows, f.tz_index, 9, 52.0);
}

fn draw_confirm(c: &C, f: &Installer) {
    title(c, &crate::i18n::tr("Review installation"), "");
    if let Some(disk) = f.selected_disk() {
        let target = c.r(X0, 140.0, MAIN_W, 120.0);
        c.fill(target, 12.0, theme::surface(2));
        icons::draw(c, "disk", X0 + 36.0, 196.0, 28.0, theme::text2());
        c.text(
            X0 + 72.0,
            166.0,
            Align2::LEFT_CENTER,
            &crate::i18n::tr("Target disk"),
            14.0,
            theme::text2(),
            Weight::Medium,
        );
        c.text(
            X0 + 72.0,
            197.0,
            Align2::LEFT_CENTER,
            &c.fit(&disk.title(), MAIN_W - 100.0, 21.0, Weight::Semibold),
            21.0,
            theme::text(),
            Weight::Semibold,
        );
        c.text(
            X0 + 72.0,
            232.0,
            Align2::LEFT_CENTER,
            &c.fit(&disk.detail(), MAIN_W - 100.0, 14.0, Weight::Regular),
            14.0,
            theme::text2(),
            Weight::Regular,
        );
        c.text(
            X0,
            290.0,
            Align2::LEFT_CENTER,
            &crate::i18n::tr("All data on this disk will be erased."),
            17.0,
            theme::rgb(ERASE),
            Weight::Semibold,
        );
        let warnings = disk
            .warnings
            .iter()
            .map(|w| crate::i18n::tr(w))
            .collect::<Vec<_>>()
            .join(" · ");
        if !warnings.is_empty() {
            c.text(
                X0,
                318.0,
                Align2::LEFT_CENTER,
                &c.fit(&warnings, MAIN_W, 14.0, Weight::Medium),
                14.0,
                theme::rgb(theme::WARNING),
                Weight::Medium,
            );
        }
    }
    let tz_label = crate::i18n::tr("Time zone");
    let kb_label = crate::i18n::tr("Keyboard");
    for (x, label, value) in [
        (X0, tz_label.as_str(), f.timezone().replace('_', " ")),
        (
            X0 + 420.0,
            kb_label.as_str(),
            keyboard::label(f.keyboard()).to_owned(),
        ),
    ] {
        c.text(
            x,
            365.0,
            Align2::LEFT_CENTER,
            label,
            14.0,
            theme::text2(),
            Weight::Medium,
        );
        c.text(
            x,
            394.0,
            Align2::LEFT_CENTER,
            &c.fit(&value, 390.0, 18.0, Weight::Medium),
            18.0,
            theme::text(),
            Weight::Medium,
        );
    }
    c.text(
        X0,
        446.0,
        Align2::LEFT_CENTER,
        &crate::i18n::tr("Graphics driver"),
        14.0,
        theme::text2(),
        Weight::Medium,
    );
    let summary = crate::i18n::tr(&f.drivers().summary);
    c.text(
        X0,
        475.0,
        Align2::LEFT_CENTER,
        &c.fit(&summary, MAIN_W - 180.0, 18.0, Weight::Medium),
        18.0,
        theme::text(),
        Weight::Medium,
    );
    let graphics = c.r(X0 + MAIN_W - 140.0, 438.0, 140.0, 48.0);
    button(
        c,
        graphics,
        &crate::i18n::tr("Change"),
        ButtonStyle::Text,
        t(c, "installed-graphics", f.confirm_index == 2),
    );
    c.hit(graphics, Target::Item(2));
    let back = crate::i18n::tr("Back");
    let erase = crate::i18n::tr("Erase disk and install");
    for (index, label, style, width, x) in [
        (0, back.as_str(), ButtonStyle::Tonal, 140.0, X0),
        (
            1,
            erase.as_str(),
            ButtonStyle::Danger,
            280.0,
            X0 + MAIN_W - 280.0,
        ),
    ] {
        let rect = c.r(x, 548.0, width, 56.0);
        button(
            c,
            rect,
            label,
            style,
            t(c, ("confirm", index), f.confirm_index == index),
        );
        c.hit(rect, Target::Item(index));
    }
}

fn draw_installing(c: &C, f: &Installer) {
    title(c, &crate::i18n::tr("Installing CatosTV"), "");
    let p = &f.progress;
    let label = if p.label.is_empty() {
        crate::i18n::tr("Preparing installation")
    } else {
        crate::i18n::tr(&p.label)
    };
    c.text(
        X0,
        232.0,
        Align2::LEFT_CENTER,
        &c.fit(&label, MAIN_W - 200.0, 22.0, Weight::Semibold),
        22.0,
        theme::text(),
        Weight::Semibold,
    );
    let detail = if p.detail.is_empty() {
        crate::i18n::tr("Step %1 of %2")
            .replace("%1", &(p.index + 1).min(p.total.max(1)).to_string())
            .replace("%2", &p.total.max(1).to_string())
    } else {
        crate::i18n::tr(&p.detail)
    };
    c.text(
        X0,
        262.0,
        Align2::LEFT_CENTER,
        &c.fit(&detail, MAIN_W - 200.0, 15.0, Weight::Regular),
        15.0,
        theme::text2(),
        Weight::Regular,
    );
    c.text(
        X0 + MAIN_W,
        246.0,
        Align2::RIGHT_CENTER,
        &format!("{}%", (p.fraction() * 100.0).round() as u32),
        28.0,
        theme::text(),
        Weight::Semibold,
    );
    widgets::level(
        c,
        "install-progress",
        X0,
        312.0,
        MAIN_W,
        p.fraction(),
        theme::accent(),
    );
    // What is done and what is left (1.0): the last finished steps ticked,
    // then how many remain.
    let mut y = 372.0;
    let shown = p.done.len().saturating_sub(5);
    for label in &p.done[shown..] {
        let label = crate::i18n::tr(label);
        icons::draw(c, "check", X0 + 12.0, y, 16.0, theme::text2());
        c.text(
            X0 + 40.0,
            y,
            Align2::LEFT_CENTER,
            &c.fit(&label, MAIN_W - 60.0, 16.0, Weight::Regular),
            16.0,
            theme::text2(),
            Weight::Regular,
        );
        y += 36.0;
    }
    let left = p.total.saturating_sub(p.index + 1);
    if left > 0 {
        let more = crate::i18n::tr(if left == 1 {
            "%1 more step after this one"
        } else {
            "%1 more steps after this one"
        })
        .replace("%1", &left.to_string());
        c.text(
            X0 + 40.0,
            y,
            Align2::LEFT_CENTER,
            &more,
            15.0,
            theme::text3(),
            Weight::Regular,
        );
    }
    let note = if f.dry_run {
        crate::i18n::tr("Dry run: commands are only simulated.")
    } else {
        crate::i18n::tr("Keep the USB drive connected.")
    };
    c.text(
        X0,
        596.0,
        Align2::LEFT_CENTER,
        &note,
        15.0,
        if f.dry_run {
            theme::rgb(theme::WARNING)
        } else {
            theme::text3()
        },
        Weight::Medium,
    );
}

fn draw_done(c: &C, f: &Installer) {
    title(
        c,
        &crate::i18n::tr("Installation complete"),
        &crate::i18n::tr("Remove the USB drive and restart."),
    );
    widgets::key_guide(c, X0, 180.0, MAIN_W, 48.0);
    two_buttons(
        c,
        f,
        (&crate::i18n::tr("Restart"), ButtonStyle::Filled),
        (&crate::i18n::tr("Power off"), ButtonStyle::Text),
        568.0,
        f.choice,
    );
}

fn draw_failed(c: &C, f: &Installer) {
    title(c, &crate::i18n::tr("Installation stopped"), "");
    let (msg, modified) = f.failure.clone().unwrap_or_default();
    let msg = crate::i18n::tr(&msg);
    let height = status_text(c, X0 + 24.0, 148.0, MAIN_W - 24.0, msg, 6, theme::text());
    c.fill(
        c.r(X0, 148.0, 4.0, height.max(24.0)),
        2.0,
        theme::rgb(ERASE),
    );
    let state = crate::i18n::tr(if modified {
        "The disk was partly written. Try again on the same or another disk."
    } else {
        "Nothing on your disks was changed."
    });
    c.text(
        X0,
        316.0,
        Align2::LEFT_TOP,
        &state,
        16.0,
        theme::text(),
        Weight::Regular,
    );
    let log = crate::i18n::tr("Log: %1").replace("%1", install::LOG_PATH);
    c.text(
        X0,
        346.0,
        Align2::LEFT_TOP,
        &log,
        14.0,
        theme::text3(),
        Weight::Regular,
    );
    two_buttons(
        c,
        f,
        (&crate::i18n::tr("Try again"), ButtonStyle::Filled),
        (&crate::i18n::tr("Power off"), ButtonStyle::Text),
        400.0,
        f.choice,
    );
}

/// The topmost target under `pos`.
pub fn hit_test(hits: &[(Rect, Target)], pos: eframe::egui::Pos2) -> Option<Target> {
    hits.iter()
        .rev()
        .find(|(r, _)| r.contains(pos))
        .map(|(_, t)| *t)
}
