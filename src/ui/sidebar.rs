//! The sidebar: the collection, the playlist tree and the sticks plugged in.

use rune::{El, col};
use rune_kit::Kit;
use rune_kit::shell::{Sidebar, SidebarHeader, SidebarRow, SidebarSection};

use crate::app::{App, DropTarget};
use crate::library::{Browse, PlaylistKind};
use crate::ui::icons;
use crate::usb_library::{List, UsbLibrary};

pub fn build(s: &App, k: &Kit) -> El {
    let total = s.loaded().map_or(0, |l| l.index.len());
    let collection = SidebarRow::new("Collection")
        .icon(&icons::COLLECTION)
        .detail(thousands(total))
        .height(27.0)
        .selected(s.is_browsing(Browse::Collection) || s.drop_over == Some(DropTarget::Collection))
        .on_select(|s: &mut App, tx| s.browse_to(Browse::Collection, tx))
        .build(k)
        .key("nav-collection")
        // Dropped here, songs go into the library and no playlist, whatever's on screen.
        .on_drop_files(|s: &mut App, files, _| s.import(files.to_vec(), None))
        .accepts_files(crate::import::accepts)
        .on_drop_hover(|s: &mut App, over, _| s.drop_over = over.then_some(DropTarget::Collection));

    let rows = s.tree.iter().map(|n| {
        let id = n.id;
        let icon = match n.kind {
            PlaylistKind::Folder => &icons::FOLDER,
            PlaylistKind::Smart => &icons::SMART,
            PlaylistKind::Playlist => &icons::PLAYLIST,
        };
        let mut row = SidebarRow::new(n.name.clone())
            .icon(icon)
            .depth(n.depth)
            .height(25.0)
            .selected(s.is_browsing(Browse::Playlist(id)) || s.drop_over == Some(DropTarget::Playlist(id)))
            .on_select(move |s: &mut App, tx| s.browse_to(Browse::Playlist(id), tx));
        if s.renaming == Some(id) {
            row = row.renaming(&s.rename, |s: &mut App| &mut s.rename, |s: &mut App, _| s.commit_rename(), |s: &mut App, _| s.cancel_rename());
        }
        if n.kind == PlaylistKind::Folder {
            // A folder opens or closes on a double click and selects on a single one, as Finder's
            // sidebar does.
            row = row.on_double_click(move |s: &mut App, _| {
                if !s.collapsed.remove(&id) {
                    s.collapsed.insert(id);
                }
                s.refresh_tree();
            });
        } else {
            // A double click renames, as in Finder.
            row = row.on_double_click(move |s: &mut App, _| s.start_rename(id));
            if n.kind == PlaylistKind::Playlist {
                row = row.detail(n.count.to_string());
            }
        }
        let row = row.build(k).key(format!("nav-pl-{id}")).on_secondary_press(move |s: &mut App, press, _: &mut rune::Tx| {
            crate::ui::menus::playlist_menu(s, id, press);
        });
        // Songs dropped on a playlist go into the library and into that playlist.
        if n.kind == PlaylistKind::Playlist {
            row.on_drop_files(move |s: &mut App, files, _| s.import(files.to_vec(), Some(id)))
                .accepts_files(crate::import::accepts)
                .on_drop_hover(move |s: &mut App, over, _| s.drop_over = over.then_some(DropTarget::Playlist(id)))
        } else {
            row
        }
    });
    let header = SidebarHeader::new("Playlists")
        .count(s.tree.iter().filter(|n| n.kind != PlaylistKind::Folder).count())
        .collapsed(s.playlists_closed)
        .on_toggle(|s: &mut App, _| s.playlists_closed ^= true)
        .action(
            rune_kit::IconButton::new(&icons::PLUS)
                .variant(rune_kit::IconButtonVariant::GhostMuted)
                .control_size(rune_kit::ControlSize::Small)
                .label("New playlist or folder")
                .help("New playlist or folder")
                .on_press(|s: &mut App| crate::ui::menus::new_menu(s))
                .build(k)
                .key("nav-new")
                // The glyph's right edge lines up with the counts on the rows, not the button's.
                .mr(-4.5),
        )
        .build(k)
        // Without Rune's 4 points of top padding, which puts the title below the middle of the hover fill.
        .pt(0.0);
    let rows = (!s.playlists_closed).then_some(rows).into_iter().flatten();
    let playlists = col().key("nav-playlists").role("group").label("Playlists").w_full().gap(2.0).motion(k.motion.disclosure).child(header).children(rows);

    let sticks = s.sticks.iter().flat_map(|d| {
        let busy = s.exporting_to(&d.mount);
        let show = d.mount.clone();
        let mut row = SidebarRow::new(d.name.clone())
            .icon(&icons::USB)
            .height(if d.other_name().is_some() { 42.0 } else { 28.0 })
            .selected(s.usb_library.as_ref().is_some_and(|u| u.mount == d.mount && u.list == List::All))
            .on_select(move |s: &mut App, tx| {
                s.open_usb(show.clone());
                tx.scroll_to_instant("usb-tracks", 0.0, 0.0);
            });
        if let Some(name) = d.other_name() {
            row = row.subtitle(name);
        }
        let mount = d.mount.clone();
        let eject = rune_kit::IconButton::new(&icons::EJECT)
            .variant(rune_kit::IconButtonVariant::GhostMuted)
            .control_size(rune_kit::ControlSize::Small)
            .label(format!("Eject {}", d.name))
            .help(format!("Eject {}", d.name))
            .on_press(move |s: &mut App| s.eject(mount.clone()))
            .build(k)
            .key(format!("nav-eject-{}", d.mount.display()));
        row = if busy {
            row.trailing(rune_kit::Spinner::new().size(12.0).build(k))
        } else {
            row.detail(format!("{} free", bytes(d.free_bytes))).trailing(eject)
        };
        let tracks = d.export.as_ref().map_or(0, |e| e.tracks);
        let help = if tracks > 0 { format!("{} · {tracks} tracks exported", d.file_system) } else { d.file_system.clone() };
        let help = match d.other_name() {
            Some(name) => format!("{help}\nCalled {name} on the player"),
            None => help,
        };
        let mount = d.mount.clone();
        let stick = row.build(k).key(format!("nav-stick-{}", d.mount.display())).help(help).on_secondary_press(move |s: &mut App, press, _: &mut rune::Tx| {
            crate::ui::menus::stick_menu(s, mount.clone(), press);
        });
        let open = s.usb_library.as_ref().filter(|u| u.mount == d.mount);
        std::iter::once(stick).chain(open.into_iter().flat_map(|u| usb_playlists(u, k)))
    });
    let devices = SidebarSection::new("Devices").key("nav-devices").count(s.sticks.len()).rows(sticks);
    // The same 8 points either side as the gap around the main panel.
    let mut sb = Sidebar::new().label("Library").inset(0.0).header(collection).child(playlists);
    if !s.sticks.is_empty() {
        sb = sb.section(devices);
    }
    if let Some(card) = crate::ui::update::card(s, k) {
        sb = sb.footer(card);
    }
    sb.build(k)
}

/// The playlists on the stick that's open, under its row.
fn usb_playlists(u: &UsbLibrary, k: &Kit) -> Vec<El> {
    u.tree()
        .into_iter()
        .map(|(n, depth)| {
            let (id, folder) = (n.id, n.folder);
            let mut row = SidebarRow::new(n.name.clone())
                .icon(if folder { &icons::FOLDER } else { &icons::PLAYLIST })
                .depth(depth.saturating_add(1))
                .height(25.0)
                .selected(u.list == List::Playlist(id))
                .on_select(move |s: &mut App, tx| {
                    s.show_usb_list(List::Playlist(id));
                    tx.scroll_to_instant("usb-tracks", 0.0, 0.0);
                });
            if folder {
                row = row.on_double_click(move |s: &mut App, _| {
                    if let Some(u) = &mut s.usb_library
                        && !u.closed.remove(&id)
                    {
                        u.closed.insert(id);
                    }
                });
            } else {
                row = row.detail(n.tracks.len().to_string());
            }
            row.build(k).key(format!("nav-usb-pl-{id}")).on_secondary_press(move |s: &mut App, press, _: &mut rune::Tx| {
                crate::ui::menus::on_stick_menu(s, crate::usb_copy::Wanted::Playlist(id), press);
            })
        })
        .collect()
}

pub fn bytes(b: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    let g = b as f64 / GB;
    if g >= 10.0 { format!("{g:.0} GB") } else if g >= 1.0 { format!("{g:.1} GB") } else { format!("{:.0} MB", b as f64 / 1_000_000.0) }
}

pub fn thousands(n: usize) -> String {
    let d = n.to_string();
    d.chars().enumerate().fold(String::new(), |mut out, (i, ch)| {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
        out
    })
}
