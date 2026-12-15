//! Fixed states for headless snapshots: `sleeve --snap out.png --scene busy`.

use crate::app::App;
use crate::jobs::{JobKind, Level, Outcome, Phase};

pub fn selected(s: &mut App) {
    // The first track with a waveform, so the details panel shows one.
    let analysed = s.loaded().and_then(|l| s.rows.iter().position(|&r| !l.index.analysis_path.get(r as usize).is_empty()));
    if let Some(id) = analysed.map(|i| s.track_id(i)) {
        s.table.select(id);
        s.sync_artwork();
    }
}

/// A track on the deck, a third of the way in.
pub fn playing(s: &mut App) {
    selected(s);
    if let Some(id) = s.table.cursor().map(str::to_owned) {
        s.player.stage(&id, 0.34);
        s.sync_deck_wave();
    }
    // Then pick another track: the deck must keep showing what's playing.
    if let Some(other) = (!s.rows.is_empty()).then(|| s.track_id(2)) {
        s.table.clear_selection();
        s.table.select(other);
        s.sync_artwork();
    }
}

/// A track on the deck whose iCloud download failed, with its Try again button.
pub fn failed(s: &mut App) {
    selected(s);
    if let Some(id) = s.table.cursor().map(str::to_owned) {
        s.player.stage(&id, 0.0);
        s.player.playing = false;
        s.player.error = Some("Couldn't play Audio, Video, Disco: couldn't download it from iCloud. Check you're online and try again.".into());
        s.sync_deck_wave();
    }
}

/// The demo's one title from the far corners of Unicode, alone in the list, to check fallback.
pub fn glyphs(s: &mut App) {
    s.search = rune::TextEdit::new("✧");
    s.refresh_rows();
    if !s.rows.is_empty() {
        let id = s.track_id(0);
        s.table.select(id);
        s.sync_artwork();
    }
}

/// Four jobs, more than the footer holds, with the Activity panel open.
pub fn activity(s: &mut App) {
    busy(s);
    s.jobs.stage(JobKind::Export, "Exporting to SANDISK", "Undertow (Dub)", 40, Some(120), Phase::Running);
    s.activity_open = true;
}

/// A failed analysis with its log open, as clicking its chip shows it.
pub fn log(s: &mut App) {
    selected(s);
    s.jobs.stage(JobKind::Export, "Exporting to KINGSTON", "Halcyon Drift", 212, Some(540), Phase::Running);
    let failed = Outcome::Failed("Couldn't analyse All Around: couldn't download it from iCloud".into());
    let id = s.jobs.stage(JobKind::Analysis, "Analysing 1 track", "All Around", 1, Some(1), Phase::Done { outcome: failed, at: 0.0 });
    s.jobs.stage_log(
        id,
        &[
            (Level::Info, "Started: Analysing 1 track"),
            (Level::Info, "1 track to analyse, 1 at a time. Library: /Users/you/Library/Pioneer/rekordbox"),
            (Level::Info, "\"All Around\": only in iCloud (68.2 MB). Downloading it first."),
            (Level::Error, "\"All Around\": couldn't download it from iCloud. iCloud download failed: Resource deadlock avoided (os error 11) (errno 11, Deadlock). File: /Users/you/Music/Break/Symmetry/All Around.aiff"),
            (Level::Error, "Failed after 0.4s: Couldn't analyse All Around: couldn't download it from iCloud"),
        ],
    );
    s.activity_open = true;
    s.log_open = Some(id);
}

/// The sidebar closed: the toolbar sits right beside the traffic lights.
pub fn collapsed(s: &mut App) {
    s.sidebar.toggle();
}

pub fn busy(s: &mut App) {
    selected(s);
    s.jobs.stage(JobKind::Export, "Exporting to KINGSTON", "Halcyon Drift", 212, Some(540), Phase::Running);
    s.jobs.stage(JobKind::Analysis, "Analysing 48 tracks", "Paper Orbit", 17, Some(48), Phase::Running);
    s.jobs.stage(JobKind::Analysis, "Analysing 12 tracks", "", 3, Some(12), Phase::Stopping);
}

#[allow(dead_code)]
pub fn finished(s: &mut App) {
    s.jobs.stage(JobKind::Export, "", "", 1, Some(1), Phase::Done { outcome: Outcome::Completed("Exported 540 tracks to KINGSTON".into()), at: 0.0 });
}

/// Renaming the second playlist in place.
pub fn renaming(s: &mut App) {
    if let Some(id) = s.tree.get(1).map(|n| n.id) {
        s.start_rename(id);
    }
}

/// The question before a playlist is deleted.
pub fn confirm(s: &mut App) {
    if let Some(id) = s.tree.first().map(|n| n.id) {
        s.confirm = Some(crate::edits::Confirm::DeletePlaylist(id));
    }
}

/// The menu beside the Analyse button, open on a selection.
pub fn analyse_menu(s: &mut App) {
    selected(s);
    s.analyse_menu = true;
}

/// The right-click menu on a song, with a drive to export to.
pub fn track_menu(s: &mut App) {
    selected(s);
    s.sticks = vec![crate::export::Stick { name: "KINGSTON".into(), player_name: None, mount: "/Volumes/KINGSTON".into(), free_bytes: 20_000_000_000, total_bytes: 32_000_000_000, file_system: "FAT32".into(), export: None }];
    s.menu = Some(crate::ui::menus::OpenMenu { what: crate::ui::menus::Context::Tracks(s.selected_ids()), at: (480.0, 260.0), sub: false });
}

/// A made-up stick clicked in the sidebar, its settings under the library.
pub fn usb(s: &mut App) {
    selected(s);
    let root = std::env::temp_dir().join(format!("sleeve-scene-{}", std::process::id()));
    let dir = root.join("KINGSTON");
    let _ = std::fs::create_dir_all(&dir);
    if rbl_export::create_library(&dir, None, &[], None).is_ok() {
        s.usb.settings = crate::usb_settings::UsbSettings::open(&dir).ok();
    }
    let _ = std::fs::remove_dir_all(&root);
    s.sticks = vec![crate::export::Stick { name: "KINGSTON".into(), player_name: None, mount: dir.clone(), free_bytes: 20_000_000_000, total_bytes: 32_000_000_000, file_system: "FAT32".into(), export: None }];
    s.usb.shown = Some(dir);
}

/// Exports a few made-up songs and playlists to the folder standing in for a stick.
pub fn fill_stick(dir: &std::path::Path) -> Result<(), String> {
    use rbl_export::{SourcePlaylist, SourceTrack};
    const SONGS: [(&str, &str, &str, &str, u32, u16); 6] = [
        ("Halcyon Drift", "Mira Vale", "Slow Weather", "Am", 12_400, 372),
        ("Undertow (Dub)", "Northbound", "Undertow", "Fm", 12_600, 415),
        ("Paper Orbit", "Kite Season", "Paper Orbit", "C", 12_850, 298),
        ("Glass Harbour", "Mira Vale", "Slow Weather", "Dm", 12_200, 351),
        ("Night Ferry", "Olive Tran", "Crossings", "Gm", 13_000, 390),
        ("Second Sun", "Northbound", "Undertow", "Em", 12_700, 342),
    ];
    let files = dir.with_extension("songs");
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    let mut tracks = Vec::new();
    for (id, (title, artist, album, key, bpm, secs)) in (1..).zip(SONGS) {
        let path = files.join(format!("{title}.mp3"));
        std::fs::write(&path, format!("not really a song, but this is {title}")).map_err(|e| e.to_string())?;
        tracks.push(SourceTrack {
            id,
            source_path: path,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            key: key.into(),
            genre: "House".into(),
            date_added: "2026-11-02".into(),
            bpm_x100: bpm,
            duration_sec: secs,
            rating: u8::try_from(id % 6).unwrap_or(0),
            ..SourceTrack::default()
        });
    }
    let list = |id, name: &str, parent_id, folder, songs: &[usize]| SourcePlaylist { id, name: name.into(), parent_id, folder, track_indices: songs.to_vec(), ..SourcePlaylist::default() };
    let playlists = [list(1, "Saturday", 0, true, &[]), list(2, "Warm up", 1, false, &[3, 0, 1]), list(3, "Peak time", 1, false, &[4, 2, 5]), list(4, "Closers", 0, false, &[1, 4])];
    let done = rbl_export::export(dir, &tracks, &playlists).map(|_| ()).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&files);
    done
}

/// A stick's songs in the main list, with one selected.
pub fn usb_songs(s: &mut App) {
    usb(s);
    let root = std::env::temp_dir().join(format!("sleeve-scene-{}", std::process::id()));
    let dir = root.join("KINGSTON");
    let _ = std::fs::create_dir_all(&dir);
    if let Err(e) = fill_stick(&dir) {
        eprintln!("sleeve: couldn't make the pretend USB: {e}");
    }
    s.usb.folded = true;
    s.open_usb_library(dir);
    s.read_usb_library_now();
    let _ = std::fs::remove_dir_all(&root);
    if let Some(u) = &mut s.usb_library {
        u.table.select("2");
    }
}

/// One of its playlists.
pub fn usb_playlist(s: &mut App) {
    usb_songs(s);
    let id = s.usb_library.as_ref().and_then(|u| u.library()?.nodes.iter().find(|n| !n.folder).map(|n| n.id));
    if let Some(id) = id {
        s.show_usb_list(crate::usb_library::List::Playlist(id));
        if let Some(u) = &mut s.usb_library {
            u.table.select("1");
        }
    }
}

/// The right-click menu on a song on the stick.
pub fn usb_menu(s: &mut App) {
    usb_songs(s);
    let ids = s.usb_library.as_ref().map_or_else(Vec::new, |u| u.selected().iter().map(|r| r.id).collect());
    s.menu = Some(crate::ui::menus::OpenMenu { what: crate::ui::menus::Context::OnStick(crate::usb_copy::Wanted::Songs(ids)), at: (420.0, 130.0), sub: false });
}

/// The same stick, with a name on the player that isn't the computer's, a change to save and a menu's entries showing.
pub fn usb_changed(s: &mut App) {
    usb(s);
    s.sticks[0].player_name = Some("poggies".into());
    if let Some(u) = &mut s.usb.settings {
        u.set_background(8);
    }
    s.usb.open = vec![crate::usb_settings::Section::Sort, crate::usb_settings::Section::Colours];
}

/// A search that matches nothing.
pub fn empty(s: &mut App) {
    s.search = rune::TextEdit::new("zzzz nothing");
    s.refresh_rows();
}

/// A newer build coming down in the background.
pub fn update_downloading(s: &mut App) {
    selected(s);
    s.update.status = crate::update::Status::Downloading { build: 14, done: 17_400_000, total: 41_760_823 };
}

/// Downloaded, and now being checked and unpacked.
pub fn update_preparing(s: &mut App) {
    selected(s);
    s.update.status = crate::update::Status::Preparing { build: 14 };
}

/// A newer build downloaded and checked, waiting for Restart.
pub fn update_ready(s: &mut App) {
    selected(s);
    s.update.status = crate::update::Status::Ready { build: 14 };
}

/// The download failed, with a way to try again.
pub fn update_failed(s: &mut App) {
    selected(s);
    s.update.status = crate::update::Status::Failed { build: 14, why: "couldn't reach GitHub. Check you're online".into() };
}

/// Sleeve is running from its disk image, so it can't replace itself.
pub fn update_manual(s: &mut App) {
    selected(s);
    s.update.status = crate::update::Status::Manual { build: 14, why: "Sleeve is running from its disk image. Drag it to your Applications folder and open it from there.".into() };
}

/// Check for Updates from the menu found nothing new.
pub fn update_current(s: &mut App) {
    selected(s);
    s.update.manual = Some(crate::update::Manual::UpToDate);
}

/// Check for Updates from the menu couldn't reach GitHub.
pub fn update_check_failed(s: &mut App) {
    selected(s);
    s.update.manual = Some(crate::update::Manual::Failed("couldn't reach GitHub. Check you're online".into()));
}

/// Sleeve's own title bar, as Windows shows it. A Mac draws no caption buttons in it.
pub fn windows_titlebar(s: &mut App) {
    selected(s);
    s.preview_titlebar = true;
}

/// The Sleeve menu open in the Windows title bar.
pub fn windows_menu(s: &mut App) {
    windows_titlebar(s);
    s.app_menu = true;
}

/// The Windows title bar with the sidebar closed.
pub fn windows_collapsed(s: &mut App) {
    windows_titlebar(s);
    s.sidebar.toggle();
}

/// The Windows chrome with the inspector closed: the caption buttons over the toolbar's end.
pub fn windows_no_inspector(s: &mut App) {
    windows_titlebar(s);
    s.inspector.toggle();
}

/// An update ready with the sidebar closed: the card floats in the corner instead.
pub fn update_collapsed(s: &mut App) {
    update_ready(s);
    s.sidebar.toggle();
}

/// The `playing` scene with tempo changes in the deck track's grid, zoomed out to show them: a
/// ramp up 8 BPM just before the playhead, and an instant drop back down just after.
pub fn tempo_change(s: &mut App) {
    playing(s);
    deck_grid_now(s);
    s.zoom_secs = 8.0;
    let Some(total) = s.deck_duration_ms() else { return };
    let playhead = s.player.now() * total;
    let Some(beats) = with_tempo_changes(s.deck_beats(), playhead, total) else { return };
    if let Some(w) = s.deck_wave.as_mut() {
        w.runs = crate::grid_map::runs(&beats);
        w.beats = beats;
    }
}

/// `beats` speeding up by 8 BPM over six beats from 3 s before `at`, holding the new tempo for
/// four beats, then dropping straight back to the old one until the end of the track.
fn with_tempo_changes(beats: &[rbl_anlz::Beat], at: f64, total: f64) -> Option<Vec<rbl_anlz::Beat>> {
    let start = crate::grid_map::nearest(beats, at - 3000.0)?;
    let slow = f64::from(beats[start].tempo_x100) / 100.0;
    let fast = slow + 8.0;
    let mut t = f64::from(beats[start].time_ms);
    let mut times = Vec::new();
    let tempos = (1..=6).map(|k| slow + 8.0 * f64::from(k) / 7.0).chain(std::iter::repeat_n(fast, 4)).chain(std::iter::repeat(slow));
    for bpm in tempos {
        if t >= total {
            break;
        }
        times.push(t);
        t += 60_000.0 / bpm;
    }
    crate::grid_map::splice(beats, start..beats.len(), &times, total)
}

/// The deck track's grid read now, not on the deck's worker, whose copy would land after the
/// scene and put the grid on disk back.
fn deck_grid_now(s: &mut App) {
    s.deck_grid_rx = None;
    let (Some(l), Some(row)) = (s.loaded(), s.deck_row()) else { return };
    let (share, rel) = (l.location.share_root.clone(), l.index.analysis_path.get(row as usize).to_owned());
    let beats = crate::deck::read_beats(&share, &rel);
    if let Some(w) = s.deck_wave.as_mut() {
        w.runs = crate::grid_map::runs(&beats);
        w.beats = beats;
        w.detail = crate::waveform::load_detail(&share, &rel);
    }
}

/// Grid on and TEMPO pressed in a steady stretch: a new tempo change waiting for its tempo.
pub fn tempo_new(s: &mut App) {
    playing(s);
    deck_grid_now(s);
    s.zoom_secs = 8.0;
    s.toggle_grid_edit();
    s.start_ramp();
}

/// The `tempo-change` scene with Grid on and its ramp opened with TEMPO.
pub fn tempo_edit(s: &mut App) {
    tempo_change(s);
    s.toggle_grid_edit();
    let Some(total) = s.deck_duration_ms() else { return };
    s.start_ramp_at(s.player.now() * total - 2000.0);
}
