//! Where plugins show: their views, and their part of Settings.

use std::sync::Arc;

use egui::{Rect, Sense, UiBuilder};
use serde_json::json;

use super::settings::{RowText, filtered_note, filtered_row};
use super::widgets;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;
use crate::plugins::manifest::{Kind, Manifest, Permissions, Setting, Surface};
use crate::plugins::worker::View;
use crate::theme::{self, Icon, Palette};

/// Draws the lyrics panel's contents with a plugin, if one does that.
pub fn panel(app: &mut App, ui: &mut egui::Ui) -> bool {
    let rect = ui.available_rect_before_wrap();
    let palette = app.palette;
    view(app, ui, rect, "panel", palette)
}

/// Draws full screen lyrics with a plugin, if one does that. The queue keeps
/// its column.
pub fn fullscreen(app: &mut App, ui: &mut egui::Ui, rect: Rect) -> bool {
    if app.plugins.drawing(Surface::Lyrics).is_none() {
        return false;
    }
    let mut room = rect;
    room.min.y += theme::titlebar_inset(ui.ctx());
    if app.show_queue_panel {
        let width = app.settings.queue_width.clamp(
            super::queue::FULLSCREEN_COLUMN_MIN,
            super::queue::FULLSCREEN_COLUMN_MAX,
        );
        room.max.x -= width + 48.0;
        let column = Rect::from_min_max(
            egui::pos2(room.right() + 24.0, room.top() + 24.0),
            egui::pos2(rect.right() - 24.0, rect.bottom() - 24.0),
        );
        let mut queue = ui.new_child(UiBuilder::new().max_rect(column));
        super::queue::fullscreen_column(app, &mut queue);
    }
    view(app, ui, room, "fullscreen", Palette::dark())
}

fn view(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: Rect,
    mode: &'static str,
    palette: Palette,
) -> bool {
    let Some(id) = app.plugins.drawing(Surface::Lyrics) else {
        return false;
    };
    if !rect.is_positive() {
        return true;
    }
    let ground = ui.scope_id().with("plugin-view").with(&id).with(mode);
    let hovered_id = ground.with("hovered");
    let blank = ui.interact(rect, ground, Sense::click());
    let pointer = ui
        .input(|input| input.pointer.hover_pos())
        .filter(|at| rect.contains(*at) && ui.rect_contains_pointer(rect));
    let hex = |color: egui::Color32| {
        let [r, g, b, _] = color.to_srgba_unmultiplied();
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let told = View {
        size: rect.size(),
        mode,
        pointer: pointer.map(|at| (at - rect.min).to_pos2()),
        hovered: ui.data(|data| data.get_temp::<String>(hovered_id)),
        reduced_motion: crate::motion::reduced(ui.ctx()),
        dark: palette.dark,
        accent: hex(palette.accent),
        text: hex(palette.text),
    };
    let fps = app.visualiser_fps();
    let ctx = ui.ctx().clone();
    let drawn = app.plugins.draw(&ctx, &id, told, rect.min.to_vec2(), fps);
    if blank.clicked()
        && let Some(at) = blank.interact_pointer_pos()
    {
        let at = at - rect.min;
        app.plugins
            .click(&id, "click", json!({ "id": null, "x": at.x, "y": at.y }));
    }
    if pointer.is_some() {
        let by = ui.input(|input| input.smooth_scroll_delta);
        if by != egui::Vec2::ZERO {
            app.plugins
                .send(&id, "scroll", json!({ "x": -by.x, "y": -by.y }));
        }
    }
    let Some((frame, shapes)) = drawn else {
        return true;
    };
    let clip = ui.clip_rect().intersect(rect);
    for clipped in shapes {
        ui.painter()
            .with_clip_rect(clip.intersect(clipped.clip_rect))
            .add(clipped.shape);
    }
    let mut hovered = None;
    let mut seen = std::collections::HashMap::new();
    for hit in &frame.hits {
        // Two of one name would share a click.
        let count: &mut u32 = seen.entry(&hit.id).or_default();
        *count += 1;
        let response = ui.interact(
            hit.rect.translate(rect.min.to_vec2()).intersect(rect),
            ground.with(&hit.id).with(*count),
            Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &hit.label)
        });
        theme::focus_ring(ui, &response);
        if response.hovered() {
            hovered = Some(hit.id.clone());
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            app.plugins.click(&id, "click", json!({ "id": hit.id }));
        }
    }
    ui.data_mut(|data| match hovered {
        Some(hovered) => {
            data.insert_temp(hovered_id, hovered);
        }
        None => data.remove::<String>(hovered_id),
    });
    true
}

/// What a plugin may do, in words.
fn permissions(app: &App, permissions: &Permissions) -> Vec<String> {
    let locale = app.locale;
    let mut list = Vec::new();
    if !permissions.network.is_empty() {
        list.push(
            // Translators: Keep {hosts} unchanged. It is a list of web addresses.
            gettext(locale, "Connects to {hosts}")
                .replace("{hosts}", &permissions.network.join(", ")),
        );
    }
    if permissions.playback {
        list.push(gettext(locale, "Controls playback").into_owned());
    }
    if permissions.lyrics {
        list.push(gettext(locale, "Reads the lyrics of the playing song").into_owned());
    }
    if permissions.audio {
        list.push(gettext(locale, "Sees the sound being played").into_owned());
    }
    list
}

/// A plugin's row in Settings.
pub(super) struct Entry {
    row: RowText<'static>,
    manifest: Option<Arc<Manifest>>,
}

pub(super) fn entries(app: &App) -> Vec<Entry> {
    let locale = app.locale;
    app.plugins
        .found()
        .iter()
        .map(|found| match &found.manifest {
            Ok(manifest) => {
                let mut title = format!("{} {}", manifest.name, manifest.version);
                if !manifest.author.is_empty() {
                    title = format!("{title} · {}", manifest.author);
                }
                let mut lines = Vec::new();
                if !manifest.description.is_empty() {
                    lines.push(manifest.description.clone());
                }
                lines.extend(permissions(app, &manifest.permissions));
                if app.plugins.changed_permissions(manifest) {
                    lines.push(
                        gettext(
                            locale,
                            "Its permissions changed. Turn it on again to allow them.",
                        )
                        .into_owned(),
                    );
                }
                if let Some(error) = app.plugins.failure(&manifest.id) {
                    lines.push(
                        // Translators: Keep {error} unchanged. It is the original failure detail.
                        gettext(locale, "Stopped: {error}").replace("{error}", &error),
                    );
                }
                Entry {
                    row: RowText::new(title, lines.join("\n")),
                    manifest: Some(Arc::clone(manifest)),
                }
            }
            Err(error) => Entry {
                row: RowText::new(
                    found.folder_name(),
                    // Translators: Keep {error} unchanged. It is the original failure detail.
                    gettext(locale, "Can't be used: {error}").replace("{error}", error),
                ),
                manifest: None,
            },
        })
        .collect()
}

pub(super) fn folder_row(app: &App) -> RowText<'static> {
    RowText::new(
        gettext(app.locale, "Plugins folder"),
        gettext(
            app.locale,
            "Each plugin is a folder in here. A plugin runs its author's code, so turn on only those you trust.",
        ),
    )
}

pub(super) fn visible(app: &App, needle: &str, title: &str, entries: &[Entry]) -> bool {
    folder_row(app).matches(needle, title)
        || entries.iter().any(|entry| entry.row.matches(needle, title))
}

pub(super) fn settings(
    app: &mut App,
    ui: &mut egui::Ui,
    needle: &str,
    title: &str,
    entries: &[Entry],
) {
    let palette = app.palette;
    let locale = app.locale;
    filtered_row(ui, &palette, needle, title, &folder_row(app), |ui| {
        let open = gettext(locale, "Open folder");
        if theme::soft_button(ui, &palette, Some(Icon::ExternalLink), &open, false).clicked() {
            app.actions.push(Action::OpenPluginsFolder);
        }
        let reload = gettext(locale, "Refresh");
        if theme::soft_button(ui, &palette, Some(Icon::Refresh), &reload, false).clicked() {
            app.actions.push(Action::ReloadPlugins);
        }
    });
    for entry in entries {
        let Some(manifest) = &entry.manifest else {
            filtered_note(ui, &palette, needle, title, &entry.row);
            continue;
        };
        let mut on = app.plugins.enabled(manifest);
        filtered_row(ui, &palette, needle, title, &entry.row, |ui| {
            if widgets::switch(ui, &palette, &manifest.name, &mut on).changed() {
                app.actions.push(Action::SetPlugin(manifest.id.clone(), on));
            }
        });
        if !app.plugins.enabled(manifest) || !entry.row.matches(needle, title) {
            continue;
        }
        ui.push_id(&manifest.id, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 20,
                    ..egui::Margin::ZERO
                })
                .show(ui, |ui| {
                    for setting in &manifest.settings {
                        choice(app, ui, &palette, &manifest.id, setting);
                    }
                });
        });
    }
}

fn choice(app: &mut App, ui: &mut egui::Ui, palette: &Palette, id: &str, setting: &Setting) {
    let held = app
        .plugins
        .setting(id, &setting.key)
        .unwrap_or_else(|| setting.default());
    let mut chosen = None;
    let mut pressed = false;
    widgets::setting_row(
        ui,
        palette,
        &setting.title,
        &setting.description,
        |ui| match &setting.kind {
            Kind::Toggle { .. } => {
                let mut on = held.as_bool().unwrap_or_default();
                if widgets::switch(ui, palette, &setting.title, &mut on).changed() {
                    chosen = Some(on.into());
                }
            }
            Kind::Select { options, .. } => {
                let current = held.as_str().unwrap_or_default();
                let shown = options
                    .iter()
                    .find(|(value, _)| value == current)
                    .map_or(current, |(_, name)| name);
                let response = egui::ComboBox::from_id_salt(&setting.key)
                    .selected_text(shown)
                    .width(200.0_f32.min(ui.available_width()))
                    .show_ui(ui, |ui| {
                        for (value, name) in options {
                            if ui.selectable_label(value == current, name).clicked() {
                                chosen = Some(value.as_str().into());
                            }
                        }
                    });
                response.response.widget_info(|| {
                    let mut info = egui::WidgetInfo::labeled(
                        egui::Role::ComboBox,
                        ui.is_enabled(),
                        &setting.title,
                    );
                    info.current_text_value = Some(shown.to_owned());
                    info
                });
            }
            Kind::Range { min, max, .. } => {
                let mut value = held.as_f64().unwrap_or(*min);
                let moved = super::settings::setting_slider(
                    ui,
                    palette,
                    &mut value,
                    *min..=*max,
                    |slider| slider.step_by(1.0),
                    |value| value.max_decimals(0),
                );
                if moved.changed() {
                    chosen = Some(value.into());
                }
            }
            Kind::Button => {
                pressed = theme::soft_button(ui, palette, None, &setting.title, false).clicked();
            }
        },
    );
    if let Some(value) = chosen {
        app.plugins.set_setting(id, &setting.key, value);
        ui.request_repaint();
    }
    if pressed {
        app.plugins
            .click(id, "action", json!({ "key": setting.key }));
    }
}
