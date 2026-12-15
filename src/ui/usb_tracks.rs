//! A USB stick's songs: the main list, and the details of the one that's selected.

use std::borrow::Cow;

use rune::{Align, El, Tx, col, el, row, text};
use rune_kit::{Cell, Kit, Table, TableColumn, TableStyle};

use crate::app::App;
use crate::library;
use crate::ui::inspector::{ART, field, stat, stat_ink};
use crate::ui::tracks::{INSET, camelot, key_mark, note_name, num, row_of_path, stars, track_color};
use crate::ui::{centred, icons};
use crate::usb_copy::Wanted;
use crate::usb_library::{Contents, List, UsbLibrary};

/// The columns, with the room each needs and its priority, as in the library's list. The place
/// in the playlist comes first: it's the order the player shows.
fn columns() -> Vec<(TableColumn, f32, u8)> {
    vec![
        (TableColumn::new("no", "#").label("Number").width(56.0).min(52.0).max(80.0).align(Align::End).sortable(), 56.0, 2),
        (TableColumn::new("title", "TITLE").label("Title").flex(2.4).min(150.0).sortable(), 150.0, 0),
        (TableColumn::new("artist", "ARTIST").label("Artist").flex(1.5).min(90.0).sortable(), 90.0, 1),
        (TableColumn::new("album", "ALBUM").label("Album").flex(1.2).min(80.0).sortable(), 80.0, 4),
        (TableColumn::new("genre", "GENRE").label("Genre").flex(0.9).min(64.0).max(220.0).sortable(), 64.0, 6),
        (TableColumn::new("bpm", "BPM").width(64.0).min(56.0).max(90.0).align(Align::End).sortable(), 64.0, 2),
        (TableColumn::new("key", "KEY").label("Key").width(92.0).min(48.0).max(130.0).align(Align::Center).sortable(), 92.0, 2),
        (TableColumn::new("time", "TIME").label("Time").width(58.0).min(52.0).max(90.0).align(Align::End).sortable(), 58.0, 3),
        (TableColumn::new("rating", "RATING").label("Rating").width(78.0).resizable(false).sortable(), 78.0, 5),
        (TableColumn::new("added", "ADDED").label("Added").width(104.0).min(96.0).max(140.0).sortable(), 104.0, 7),
    ]
}

pub fn build(s: &App, u: &UsbLibrary, width: f32, k: &Kit) -> El {
    match &u.contents {
        Contents::Reading => return centred(text("Reading this USB…").font(k.ty.ui).color(k.c.text_muted)),
        Contents::Failed(why) => return note(&icons::WARNING, why, "Unplug it, plug it back in and try again.", k),
        Contents::Blank => return note(&icons::USB, "Nothing on this USB yet", "Right-click a playlist or some songs in your library to export them here.", k),
        Contents::Ready(_) => {}
    }
    if u.rows.is_empty() {
        return if !s.search.text.trim().is_empty() {
            note(&icons::SEARCH, "Nothing matches your search", "Try fewer words, or clear the search.", k)
        } else if u.list == List::All {
            note(&icons::USB, "No songs on this USB yet", "Right-click a playlist or some songs in your library to export them here.", k)
        } else {
            note(&icons::PLAYLIST, "Nothing in here", "", k)
        };
    }
    let mut cols = columns();
    let need = |cols: &[(TableColumn, f32, u8)]| cols.iter().map(|c| c.1 + 2.0 * INSET).sum::<f32>();
    while need(&cols) > width && cols.len() > 2 {
        let drop = cols.iter().enumerate().max_by_key(|(_, c)| c.2).map_or(0, |(i, _)| i);
        cols.remove(drop);
    }
    let kit = k.clone();
    let base = Table::new(
        |s: &App| s.usb_library.as_ref().map_or(&s.table, |u| &u.table),
        |s: &mut App| match &mut s.usb_library {
            Some(u) => &mut u.table,
            None => &mut s.table,
        },
        |s: &App| s.usb_library.as_ref().map_or(0, |u| u.rows.len()),
        |s: &App, i| Cow::Owned(s.usb_library.as_ref().and_then(|u| u.rows.get(i)).map_or_else(String::new, |r| r.position.to_string())),
    )
    .name("Tracks on this USB")
    .style(TableStyle { cell_pad: INSET, row_height: 25.0, header_height: 26.0, header_font: crate::ui::theme::caps(), selected: k.c.text_base.alpha(0.16), ..TableStyle::from_kit(k) });
    let table = cols
        .into_iter()
        .fold(base, |t, c| t.column(c.0))
        .cell(move |s: &App, i, col| cell(s, i, col, &kit))
        .on_sort(|s: &mut App, col, dir, _| s.sort_usb(col, dir))
        .on_select(|s: &mut App, _, _| s.sync_usb_artwork())
        .build(s, k)
        .key("usb-tracks")
        .grow(1.0)
        .min_h(0.0);
    col()
        .key("tracks-area")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(table)
        // The deck's keys work from here too, as they do from the library's list.
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| crate::ui::on_key(s, ev, tx))
        .on_secondary_press(|_: &mut App, press, tx: &mut Tx| {
            // As in the library's list, a row that isn't selected is selected first.
            tx.element_at(press.x, press.y, move |s: &mut App, picked, _| {
                let Some(id) = picked.as_ref().and_then(|p| row_of_path(p.path())) else { return };
                let Some(u) = &mut s.usb_library else { return };
                if !u.table.is_selected(&id) {
                    u.table.select(id);
                }
                // A song can be in a playlist twice, and is only copied once.
                let mut ids: Vec<u32> = Vec::new();
                for r in u.selected() {
                    if !ids.contains(&r.id) {
                        ids.push(r.id);
                    }
                }
                s.sync_usb_artwork();
                crate::ui::menus::on_stick_menu(s, Wanted::Songs(ids), press);
            });
        })
}

fn cell(s: &App, i: usize, col: &str, k: &Kit) -> Cell {
    let Some(r) = s.usb_library.as_ref().and_then(|u| u.rows.get(i)) else { return Cell::text("") };
    let words = |t: &str, ink| Cell::el(text(t.to_owned()).font(k.ty.ui).color(ink).truncate());
    match col {
        "no" => Cell::el(num(r.position.to_string(), k.c.text_faint)),
        "title" => {
            let dot = track_color(r.color).map(|ink| el().size(6.0, 6.0).radius(3.0).fill(ink));
            Cell::el(row().w_full().h_full().gap(6.0).center_y().min_w(0.0).child(text(r.title.clone()).font(k.ty.ui).color(k.c.text_base).truncate().shrink()).children(dot))
        }
        "artist" => words(&r.artist, k.c.text_base),
        "album" => words(&r.album, k.c.text_muted),
        "genre" => words(&r.genre, k.c.text_muted),
        "bpm" => Cell::el(num(library::bpm(r.bpm_x100), k.c.text_base)),
        "key" => match camelot(&r.key, k.dark) {
            Some((label, ink)) => {
                let name = note_name(&label).unwrap_or_default();
                Cell::el(key_mark(label, name, ink, k))
            }
            None => Cell::text(r.key.clone()).muted(),
        },
        "time" => Cell::el(num(library::duration(r.duration_sec), k.c.text_muted)),
        "rating" => Cell::el(stars(r.rating, k)),
        "added" => Cell::el(num(r.date_added.clone(), k.c.text_muted)),
        _ => Cell::text(""),
    }
}

fn note(icon: &'static rune::Icon, head: &str, tip: &str, k: &Kit) -> El {
    centred(
        col()
            .key("empty")
            .gap(6.0)
            .items_center()
            .max_w(360.0)
            .child(rune::icon(icon, 22.0).color(k.c.icon_faint))
            .child(text(head.to_owned()).font(k.ty.ui_medium).color(k.c.text_base).wrap().align(rune::Align::Center))
            .children((!tip.is_empty()).then(|| text(tip.to_owned()).font(k.ty.small).color(k.c.text_muted).wrap().align(rune::Align::Center))),
    )
}

/// The details panel for a song on the stick. It can't be edited here, so nothing offers to.
pub fn details(u: &UsbLibrary, k: &Kit) -> El {
    let c = &k.c;
    let Some(r) = u.focused() else {
        return col()
            .key("inspector-empty")
            .w_full()
            .h_full()
            .center()
            .gap(8.0)
            .child(rune::icon(&icons::USB, 20.0).color(c.icon_faint))
            .child(text("Select a track to see its details").font(k.ty.small).color(c.text_faint));
    };
    let art = match &u.artwork {
        Some((id, img)) if *id == r.id => el().size(ART, ART).radius(k.radius.lg).fill(c.layer_02).pixels(img.pixels()),
        _ => el()
            .size(ART, ART)
            .radius(k.radius.lg)
            .linear_gradient(2.4, &[(0.0, c.layer_02), (1.0, c.layer_04)])
            .center()
            .child(rune::icon(&icons::COLLECTION, 40.0).color(c.icon_faint)),
    };
    let heading = col()
        .gap(2.0)
        .w_full()
        .child(text(r.title.clone()).key("insp-title").font(k.ty.body_medium).color(c.text_base).wrap())
        .child(text(r.artist.clone()).key("insp-artist").font(k.ty.ui).color(c.text_muted).wrap());
    let key = match camelot(&r.key, k.dark) {
        Some((label, ink)) => stat_ink("Key", label, ink, k),
        None => stat("Key", r.key.clone(), k),
    };
    let stats = row().gap(-1.0).w_full().child(stat("BPM", library::bpm(r.bpm_x100), k)).child(key).child(stat("Time", library::duration(r.duration_sec), k));
    // Which of the stick's playlists it's in.
    let lists: Vec<&str> = u.library().map_or_else(Vec::new, |l| l.nodes.iter().filter(|n| n.tracks.contains(&r.id)).map(|n| n.name.as_str()).collect());
    let file = r.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let fields = col()
        .w_full()
        .child(field("Album", &r.album, k))
        .child(field("Genre", &r.genre, k))
        .child(field("Label", &r.label, k))
        .child(field("Added", &r.date_added, k))
        .child(field("Comment", &r.comment, k))
        .child(field("In", &lists.join(", "), k))
        .child(field("File", &file, k));
    col()
        .key("inspector")
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| crate::ui::on_key(s, ev, tx))
        .w_full()
        .padding(16.0)
        .gap(16.0)
        .child(art.key("insp-art"))
        .child(heading)
        .child(stats)
        .child(fields)
        .scroll(rune::ScrollSpec { stick_bottom: false })
}
