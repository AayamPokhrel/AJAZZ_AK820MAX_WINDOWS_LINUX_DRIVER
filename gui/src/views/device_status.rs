//! Hardware telemetry cards + device sleep & factory reset inspector panel.

use crate::engine::math::{pos2, vec2, Align2, Rect};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::{taffy_row, TaffyItem, UiContext};
use crate::ipc::{ConnectionMode, HardwareCoordinator};
use crate::theme::{self, tr};

pub fn details(
    ui: &mut UiContext,
    origin: crate::engine::math::Pos2,
    width: f32,
    hw: &HardwareCoordinator,
) -> f32 {
    let connected = hw.mode != ConnectionMode::Disconnected;
    let link = hw
        .device_info
        .as_ref()
        .map(|d| tr(d.connection_mode.as_str()).to_string())
        .unwrap_or_else(|| {
            if connected {
                tr("Connected").to_string()
            } else {
                tr("Disconnected").to_string()
            }
        });
    let batt = if let Some(st) = &hw.status {
        match st.battery_percentage {
            Some(b) if st.is_charging => format!("{b}% · Chg"),
            Some(b) => format!("{b}%"),
            None => "AC".to_string(),
        }
    } else if hw.device_info.as_ref().is_some_and(|d| d.is_wired) {
        "AC".to_string()
    } else {
        "—".to_string()
    };
    let proto = hw
        .device_info
        .as_ref()
        .map(|d| format!("{:?}", d.protocol))
        .unwrap_or_else(|| "AK820 Max".to_string());

    let mut y = origin.y;
    let card_h = 54.0;
    let cards = [
        (tr("Connection"), link),
        (tr("Battery"), batt),
        ("Rate", "1000 Hz".to_string()),
    ];
    let rects = taffy_row(
        Rect::from_min_size(pos2(origin.x, y), vec2(width, card_h)),
        &[
            TaffyItem::Grow(1.0),
            TaffyItem::Grow(1.0),
            TaffyItem::Grow(1.0),
        ],
        10.0,
    );
    for (idx, ((k, v), r)) in cards.iter().zip(rects.iter()).enumerate() {
        ui.card(*r, 12.0);
        ui.draw.text(
            pos2(r.min.x + 12.0, r.min.y + 10.0),
            Align2::LEFT_TOP,
            *k,
            FontSpec::caption(11.5),
            ui.palette.text_secondary,
        );
        ui.draw.text(
            pos2(r.min.x + 12.0, r.min.y + 30.0),
            Align2::LEFT_TOP,
            v.as_str(),
            FontSpec::tabular(13.5),
            if idx == 0 && connected {
                theme::success_ink(ui.palette.dark)
            } else {
                ui.palette.text_primary
            },
        );
    }
    y += card_h + 10.0;

    let daemon_label = match hw.mode {
        ConnectionMode::ConnectedDaemon => tr("Connected"),
        ConnectionMode::ConnectedDirectHid => "Direct HID",
        ConnectionMode::Disconnected => tr("Disconnected"),
    };
    let second = [
        ("Keys", "82"),
        ("Protocol", proto.as_str()),
        ("Daemon", daemon_label),
    ];
    let rects2 = taffy_row(
        Rect::from_min_size(pos2(origin.x, y), vec2(width, card_h)),
        &[
            TaffyItem::Grow(1.0),
            TaffyItem::Grow(1.0),
            TaffyItem::Grow(1.0),
        ],
        10.0,
    );
    for ((k, v), r) in second.iter().zip(rects2.iter()) {
        ui.card(*r, 12.0);
        ui.draw.text(
            pos2(r.min.x + 12.0, r.min.y + 10.0),
            Align2::LEFT_TOP,
            *k,
            FontSpec::caption(11.5),
            ui.palette.text_secondary,
        );
        ui.draw.text(
            pos2(r.min.x + 12.0, r.min.y + 30.0),
            Align2::LEFT_TOP,
            *v,
            FontSpec::tabular(13.0),
            ui.palette.text_primary,
        );
    }
    y += card_h + 6.0;
    y - origin.y
}

pub fn controls(
    ui: &mut UiContext,
    origin: crate::engine::math::Pos2,
    width: f32,
    hw: &mut HardwareCoordinator,
    sleep_seconds: &mut u16,
    status_message: &mut Option<(String, bool)>,
) -> f32 {
    let mut y = origin.y;
    ui.draw.text(
        pos2(origin.x, y + 10.0),
        Align2::LEFT_CENTER,
        tr("Device"),
        FontSpec::title(18.0),
        ui.palette.text_primary,
    );
    y += 30.0;

    ui.draw.text(
        pos2(origin.x, y),
        Align2::LEFT_TOP,
        tr("Sleep timer"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    y += 18.0;

    let sleep_opts: [(&str, usize); 6] = [
        ("Never", 0),
        ("1 min", 60),
        ("3 min", 180),
        ("5 min", 300),
        ("15 min", 900),
        ("30 min", 1800),
    ];
    let mut sel = usize::from(*sleep_seconds);
    let label = sleep_opts
        .iter()
        .find(|(_, v)| *v == sel)
        .map_or("Custom", |(n, _)| *n);
    if ui
        .picker(
            Id::new("dev_sleep"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            label,
            &sleep_opts,
            &mut sel,
        )
        .changed
    {
        *sleep_seconds = sel as u16;
        let mins = (*sleep_seconds).div_ceil(60).min(255) as u8;
        *status_message = Some(match hw.set_sleep_timeout(mins) {
            Ok(()) => ("Sleep timer updated.".into(), true),
            Err(e) => (e, false),
        });
    }
    y += 42.0;

    let btn_row = taffy_row(
        Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
        &[TaffyItem::Grow(1.0), TaffyItem::Grow(1.0)],
        8.0,
    );
    if ui
        .capsule_button(Id::new("dev_refresh"), btn_row[0], "Refresh", false)
        .clicked
    {
        hw.refresh();
    }
    if ui
        .capsule_button(Id::new("dev_auto_conn"), btn_row[1], "Auto Link", false)
        .clicked
    {
        hw.set_hardware_mode(None);
        *status_message = Some(("Hardware mode set to auto.".into(), true));
    }
    y += 42.0;

    if let Some((msg, ok)) = status_message {
        ui.draw.text_wrapped(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            msg.as_str(),
            FontSpec::caption(12.0),
            if *ok {
                theme::success_ink(ui.palette.dark)
            } else {
                theme::danger_ink(ui.palette.dark)
            },
            width,
        );
        y += 24.0;
    }

    theme::hairline_divider(ui, y, origin.x, origin.x + width);
    y += 12.0;
    y - origin.y
}
