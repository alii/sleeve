//! The track list.

use std::borrow::Cow;

use rune::{Align, Color, El, Tx, col, el, oklch, row, text};
use rune_kit::{Cell, Kit, Table, TableColumn, TableStyle};

/// The panel's one horizontal inset: the toolbar title, the deck, every cell and the footer
/// start this far in, so their text lines up.
pub const INSET: f32 = 12.0;

use crate::app::App;
use crate::library;
use crate::metadata::Field;

/// Columns in the order they're shown, with the room each needs and its priority. When the
/// list is narrow, the lowest priorities (highest numbers) go first.
/// The titles are capitals on screen, with a label so VoiceOver reads them as words.
/// A filtered column's title gets a dot, so it's clear the list is narrowed by it.
fn columns(s: &App) -> Vec<(TableColumn, f32, u8)> {
    let t = |id: &str, title: &str| if s.filters.is_on(id) { format!("{title} ●") } else { title.to_owned() };
    // The narrow columns get room for the dot, so the title doesn't truncate to "BP...".
    let dot = |id: &str| if s.filters.is_on(id) { 14.0 } else { 0.0 };
    vec![
        (TableColumn::new("title", "TITLE").label("Title").flex(2.4).min(150.0).sortable(), 150.0, 0),
        (TableColumn::new("artist", t("artist", "ARTIST")).label("Artist").flex(1.5).min(90.0).sortable(), 90.0, 1),
        (TableColumn::new("album", t("album", "ALBUM")).label("Album").flex(1.2).min(80.0).sortable(), 80.0, 3),
        (TableColumn::new("genre", t("genre", "GENRE")).label("Genre").flex(0.9).min(64.0).max(220.0).sortable(), 64.0, 5),
        (TableColumn::new("bpm", t("bpm", "BPM")).width(64.0 + dot("bpm")).min(56.0).max(90.0).align(Align::End).sortable(), 64.0, 2),
        (TableColumn::new("key", t("key", "KEY")).label("Key").width(92.0 + dot("key")).min(48.0).max(130.0).align(Align::Center).sortable(), 92.0, 2),
        (TableColumn::new("time", "TIME").label("Time").width(58.0).min(52.0).max(90.0).align(Align::End).sortable(), 58.0, 3),
        (TableColumn::new("rating", t("rating", "RATING")).label("Rating").width(78.0 + dot("rating")).resizable(false).sortable(), 78.0, 4),
        (TableColumn::new("added", "ADDED").label("Added").width(104.0).min(96.0).max(140.0).sortable(), 104.0, 6),
    ]
}

pub fn build(s: &App, width: f32, k: &Kit) -> El {
    let kit = k.clone();
    let mut cols = columns(s);
    // Drop the least important column until the rest fit, cell padding included.
    let need = |cols: &[(TableColumn, f32, u8)]| cols.iter().map(|c| c.1 + 2.0 * INSET).sum::<f32>();
    while need(&cols) > width && cols.len() > 2 {
        let drop = cols.iter().enumerate().max_by_key(|(_, c)| c.2).map_or(0, |(i, _)| i);
        cols.remove(drop);
    }
    // Remembered for the filter popover, which opens under its column's header when it's shown.
    *s.shown_columns.borrow_mut() = cols.iter().map(|c| c.0.id().to_owned()).collect();
    let base = Table::new(|s: &App| &s.table, |s: &mut App| &mut s.table, |s: &App| s.rows.len(), |s: &App, i| Cow::Owned(s.track_id(i)))
        .name("Tracks")
        .style(TableStyle { cell_pad: INSET, row_height: 25.0, header_height: 26.0, header_font: crate::ui::theme::caps(), selected: k.c.text_base.alpha(0.16),  ..TableStyle::from_kit(k) });
    let table = cols
        .into_iter()
        .fold(base, |t, c| t.column(c.0))
        .cell(move |s: &App, i, col| cell(s, i, col, &kit))
        .on_sort(|s: &mut App, col, dir, _| s.set_sort(col, dir))
        .on_select(|s: &mut App, id, tx| {
            s.sync_artwork();
            s.track_clicked(id, tx);
            s.select_loads(id, tx);
        })
        // A double click (or Return) puts the track on the deck, as in rekordbox. It's not a
        // click to edit, so a cell waiting to turn into a field stays as it is.
        .on_open(|s: &mut App, id, tx| {
            s.edit_armed = None;
            // A slow double click may have opened the field already: it's a load, not an edit.
            if s.editing.as_ref().is_some_and(|e| e.id == id && !e.in_panel) {
                s.cancel_edit();
            }
            s.load_track(id, tx);
        })
        .build(s, k)
        .key("tracks")
        .grow(1.0)
        .min_h(0.0);
    col()
        .key("tracks-area")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table)
        // With a row clicked, the table has focus and the window's own shortcuts are skipped:
        // Rune would take Space as a press on the table. Keys the table doesn't use (Space, C,
        // 1 to 8...) come up here first, so they go to the same shortcuts as everywhere else.
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| crate::ui::on_key(s, ev, tx))
        .on_secondary_press(|_: &mut App, press, tx: &mut Tx| {
        // Right-clicking a row that isn't selected selects it first, as Finder does, so the menu
        // always acts on what's highlighted.
        tx.element_at(press.x, press.y, move |s: &mut App, picked, tx| {
            // On a column's header: that column's filter.
            if let Some(col) = picked.as_ref().and_then(|p| column_of_path(p.path())) {
                crate::ui::filters::header_pressed(s, &col, press, tx);
                return;
            }
            if let Some(id) = picked.as_ref().and_then(|p| row_of_path(p.path()))
                && !s.table.is_selected(&id)
            {
                s.table.clear_selection();
                s.table.select(id);
                s.sync_artwork();
            }
            crate::ui::menus::track_menu(s, press);
        });
    })
}

/// The column id in an element path inside the table's header: the segment after `header`.
fn column_of_path(path: &str) -> Option<String> {
    let mut parts = path.split('/');
    parts.by_ref().find(|p| *p == "header")?;
    parts.next().filter(|id| !id.is_empty() && *id != "rule").map(str::to_owned)
}

/// The track id in an element path inside the table: the segment after `rows`.
pub fn row_of_path(path: &str) -> Option<String> {
    let mut parts = path.split('/');
    parts.by_ref().find(|p| *p == "rows")?;
    parts.next().filter(|id| id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty()).map(str::to_owned)
}

fn cell(s: &App, i: usize, col: &str, k: &Kit) -> Cell {
    let (Some(l), Some(&row_ix)) = (s.loaded(), s.rows.get(i)) else { return Cell::text("") };
    let f = library::fields(&l.index, row_ix);
    if let Some(field) = Field::of_column(col) {
        return Cell::el(editable_cell(s, row_ix, field, &f, k));
    }
    match col {
        "bpm" => Cell::el(num(library::bpm(f.bpm_x100), k.c.text_base)),
        "key" => match camelot(f.key, k.dark) {
            Some((label, ink)) => {
                let name = note_name(&label).unwrap_or_default();
                Cell::el(key_mark(label, name, ink, k))
            }
            None => Cell::text(f.key).muted(),
        },
        "time" => Cell::el(num(library::duration(f.length_sec), k.c.text_muted)),
        "rating" => Cell::el(stars(f.rating, k)),
        "added" => Cell::el(num(f.date_added.to_owned(), k.c.text_muted)),
        _ => Cell::text(""),
    }
}

/// Title, artist, album or genre: a text box while it's being edited, otherwise its value. It
/// notes when the pointer is over it, so a click on the row knows which column to edit. That
/// watching never takes the click itself, so selecting and double-clicking work as before.
fn editable_cell(s: &App, row_ix: rbl_index::Row, field: Field, f: &library::TrackFields<'_>, k: &Kit) -> El {
    let id = s.loaded().map(|l| l.index.ids[row_ix as usize].to_string()).unwrap_or_default();
    if s.is_editing(&id, field, false) {
        return crate::ui::inspector::edit_box(s, k.ty.ui, k);
    }
    let stored = match field {
        Field::Title => f.title,
        Field::Artist => f.artist,
        Field::Album => f.album,
        _ => f.genre,
    };
    let value = s.shown(row_ix, field).unwrap_or(stored).to_owned();
    let ink = if matches!(field, Field::Album | Field::Genre) { k.c.text_muted } else { k.c.text_base };
    let mut cell = row().w_full().h_full().gap(6.0).center_y().min_w(0.0).child(text(value).font(k.ty.ui).color(ink).truncate().shrink());
    if field == Field::Title {
        // The colour follows the title, so titles line up with their header.
        if let Some(ink) = track_color(f.color) {
            cell = cell.child(el().size(6.0, 6.0).radius(3.0).fill(ink));
        }
        if s.evicted.contains(&row_ix) {
            cell = cell.child(rune::icon(&crate::ui::icons::CLOUD, 13.0).color(k.c.icon_faint).help("In iCloud. It downloads when you play it."));
        }
    }
    cell.on_hover_change(move |s: &mut App, inside, _| {
        if inside {
            s.hover_field = Some(field);
        } else if s.hover_field == Some(field) {
            s.hover_field = None;
        }
    })
}

/// A number in the readout face, so columns of them line up.
pub fn num(s: String, ink: Color) -> El {
    text(s).font(crate::ui::theme::digits(12.0)).color(ink)
}

pub fn stars(n: u8, k: &Kit) -> El {
    (0..5).fold(row().gap(1.0).center_y(), |r, i| {
        let on = i < n;
        let icon = if on { k.glyph_star_filled() } else { k.glyph_star() };
        r.child(rune::icon(icon, 11.0).color(if on { k.c.text_base } else { k.c.text_faint.alpha(0.35) }))
    })
}

/// A key in Camelot notation with its note name beside it. The bar's colour is its place on the
/// wheel, so keys that mix well share a colour family.
pub fn key_mark(label: String, name: String, ink: Color, k: &Kit) -> El {
    let font = rune::TextStyle { size: 11.0, ..k.ty.mono };
    row()
        .gap(7.0)
        .h(18.0)
        .center()
        .child(el().size(3.0, 12.0).fill(ink))
        .child(row().w(26.0).child(text(label).font(font).color(k.c.text_base)))
        .child(row().w(30.0).child(text(name).font(font).color(k.c.text_faint)))
}

/// A Camelot code ("8A", "8B") as a note name ("Am", "CMaj"). Flats everywhere except F#, the
/// way rekordbox spells them.
pub fn note_name(camelot: &str) -> Option<String> {
    const NAMES: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
    // 1A to 12A as pitch classes; each B is its relative major, three semitones up.
    const MINOR: [usize; 12] = [8, 3, 10, 5, 0, 7, 2, 9, 4, 11, 6, 1];
    let letter = camelot.chars().last()?;
    let num: usize = camelot.get(..camelot.len() - 1)?.parse().ok()?;
    let minor = *MINOR.get(num.checked_sub(1)?)?;
    match letter {
        'A' => Some(format!("{}m", NAMES[minor])),
        'B' => Some(format!("{}Maj", NAMES[(minor + 3) % 12])),
        _ => None,
    }
}

/// Converts rekordbox's key names ("Am", "F#m", "Db", "8A") to Camelot and a wheel colour.
pub fn camelot(key: &str, dark: bool) -> Option<(String, Color)> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let (num, letter) = if let Some(n) = key.strip_suffix(['A', 'B']).and_then(|n| n.parse::<u8>().ok()) {
        (n, key.chars().last()?)
    } else {
        let minor = key.ends_with('m');
        let root = key.trim_end_matches('m');
        let pc = match root {
            "C" => 0,
            "C#" | "Db" => 1,
            "D" => 2,
            "D#" | "Eb" => 3,
            "E" => 4,
            "F" => 5,
            "F#" | "Gb" => 6,
            "G" => 7,
            "G#" | "Ab" => 8,
            "A" => 9,
            "A#" | "Bb" => 10,
            "B" => 11,
            _ => return None,
        };
        // Major C is 8B; each fifth up adds one. Minor A is 8A.
        let fifths = |pc: i32| (pc * 7).rem_euclid(12);
        if minor {
            (((fifths(pc) - fifths(9) + 7).rem_euclid(12) + 1) as u8, 'A')
        } else {
            (((fifths(pc) + 7).rem_euclid(12) + 1) as u8, 'B')
        }
    };
    if !(1..=12).contains(&num) {
        return None;
    }
    let hue = (f32::from(num) - 1.0) * 30.0 + 140.0;
    let ink = match (dark, letter == 'A') {
        (true, true) => oklch(0.74, 0.13, hue),
        (true, false) => oklch(0.80, 0.11, hue),
        (false, true) => oklch(0.52, 0.14, hue),
        (false, false) => oklch(0.58, 0.12, hue),
    };
    Some((format!("{num}{letter}"), ink))
}

/// rekordbox's eight track colours.
pub fn track_color(c: u8) -> Option<Color> {
    Some(match c {
        1 => oklch(0.72, 0.17, 350.0),
        2 => oklch(0.64, 0.21, 25.0),
        3 => oklch(0.74, 0.16, 55.0),
        4 => oklch(0.88, 0.16, 100.0),
        5 => oklch(0.76, 0.17, 145.0),
        6 => oklch(0.80, 0.11, 200.0),
        7 => oklch(0.62, 0.17, 260.0),
        8 => oklch(0.62, 0.19, 300.0),
        _ => return None,
    })
}

trait StarGlyphs {
    fn glyph_star(&self) -> &'static rune::Icon;
    fn glyph_star_filled(&self) -> &'static rune::Icon;
}

impl StarGlyphs for Kit {
    fn glyph_star(&self) -> &'static rune::Icon {
        &rune_kit::glyphs::STAR
    }
    fn glyph_star_filled(&self) -> &'static rune::Icon {
        &rune_kit::glyphs::STAR_FILLED
    }
}

#[cfg(test)]
mod tests {
    use super::{camelot, note_name};

    #[test]
    fn keys_map_to_camelot() {
        assert_eq!(camelot("Am", true).unwrap().0, "8A");
        assert_eq!(camelot("C", true).unwrap().0, "8B");
        assert_eq!(camelot("Em", true).unwrap().0, "9A");
        assert_eq!(camelot("G", true).unwrap().0, "9B");
        assert_eq!(camelot("F#m", true).unwrap().0, "11A");
        assert_eq!(camelot("Db", true).unwrap().0, "3B");
        assert_eq!(camelot("5A", true).unwrap().0, "5A");
        assert!(camelot("", true).is_none());
    }

    #[test]
    fn camelot_maps_back_to_note_names() {
        assert_eq!(note_name("8A").as_deref(), Some("Am"));
        assert_eq!(note_name("8B").as_deref(), Some("CMaj"));
        assert_eq!(note_name("1A").as_deref(), Some("Abm"));
        assert_eq!(note_name("1B").as_deref(), Some("BMaj"));
        assert_eq!(note_name("3A").as_deref(), Some("Bbm"));
        assert_eq!(note_name("11A").as_deref(), Some("F#m"));
        assert_eq!(note_name("10A").as_deref(), Some("Bm"));
        assert_eq!(note_name("13A"), None);
        assert_eq!(note_name("0B"), None);
        // Every rekordbox spelling round-trips through Camelot to the same key.
        for key in ["C", "Db", "C#m", "F#", "Gbm", "Bb", "Bbm", "B"] {
            let code = camelot(key, true).unwrap().0;
            let name = note_name(&code).unwrap();
            assert_eq!(camelot(name.trim_end_matches("Maj"), true).unwrap().0, code, "{key}");
        }
    }
}
