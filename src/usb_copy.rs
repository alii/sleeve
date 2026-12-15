//! Copying songs from a USB stick into the library.
//!
//! Each song's file is copied to the Music folder, checked byte for byte, and only then added
//! to the library. It brings what the stick knows about it: its details, its cues, and its beat
//! grid and waveforms, so a grid fixed by hand stays fixed. The stick is only read.
//!
//! A song that's already in the library is left as it is there. The stick says which library it
//! came from, and a song copied before is found by its file.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rbl_anlz::cues::{ExportCue, memory_colour_of_row};
use rbl_db::write::{ImportOutcome, ROOT, TrackField, Writer, device_import_name};
use rbl_export::device_import::{Copies, candidate, destination, free_space};
use rbl_export::device_library::{Format, Library, StickFiles, Track};

use crate::analysis;
use crate::app::App;
use crate::edits::songs;
use crate::jobs::{JobKind, Outcome, Reporter};
use crate::store::{Store, WriteError};

/// What to copy off a stick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// Songs, by their ids on the stick.
    Songs(Vec<u32>),
    /// A playlist, or a folder and everything in it, with its songs.
    Playlist(u32),
    /// Every song and every playlist.
    Everything,
}

/// Where a copied song's beat grid and waveforms come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grid {
    /// The stick's, so one fixed by hand stays fixed.
    Keep,
    /// Sleeve analyses the song again once it's copied.
    Analyse,
}

impl Wanted {
    /// The playlists and folders to make, parents first, and every song needed, once each.
    fn plan(&self, l: &Library) -> (Vec<usize>, Vec<u32>) {
        let lists: Vec<usize> = match self {
            Wanted::Songs(_) => Vec::new(),
            Wanted::Everything => (0..l.nodes.len()).collect(),
            Wanted::Playlist(id) => {
                let mut inside = std::collections::HashSet::from([*id]);
                // Parents come first, so one pass finds everything inside.
                l.nodes.iter().enumerate().filter(|(_, n)| n.id == *id || (inside.contains(&n.parent) && inside.insert(n.id))).map(|(i, _)| i).collect()
            }
        };
        let mut seen = std::collections::HashSet::new();
        let mut want: Vec<u32> = match self {
            Wanted::Songs(ids) => ids.clone(),
            _ => lists.iter().flat_map(|&i| l.nodes[i].tracks.iter().copied()).collect(),
        };
        if *self == Wanted::Everything {
            want.extend(l.tracks.iter().map(|t| t.id));
        }
        want.retain(|t| l.track(*t).is_some() && seen.insert(*t));
        (lists, want)
    }
}

/// Where copies go: rekordbox's own folder for them in the Music folder. A demo or test library
/// keeps them beside itself.
fn copies_folder(store: &Store) -> Option<PathBuf> {
    if !store.location.is_real_install {
        return Some(destination(&store.location.share_root.with_file_name("Music")));
    }
    #[cfg(not(windows))]
    let music = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Music"));
    #[cfg(windows)]
    let music = dirs::audio_dir();
    music.map(|m| destination(&m))
}

/// What happened to one song.
enum Song {
    Copied(String),
    Existing(String),
}

enum Trouble {
    /// This song couldn't be copied; the others still might.
    Song(String),
    /// Nothing more will work, such as rekordbox being open.
    All(String),
}

impl From<WriteError> for Trouble {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::Refused(why) => Trouble::All(why),
            WriteError::Failed(e) => Trouble::Song(format!("the library wouldn't take it ({e})")),
        }
    }
}

/// The job's work. Songs that came without a grid, or whose grid isn't wanted, land in
/// `unanalysed`, for the app to analyse.
pub fn run(store: &Store, mount: &Path, l: &Library, wanted: &Wanted, grid: Grid, unanalysed: &Mutex<Vec<analysis::Track>>, rep: &mut Reporter) -> Outcome {
    if let Some(why) = store.refusal() {
        return Outcome::Failed(why.into());
    }
    let Some(folder) = copies_folder(store) else { return Outcome::Failed("Couldn't find your Music folder".into()) };
    let (lists, want) = wanted.plan(l);
    if want.is_empty() && lists.is_empty() {
        return Outcome::Failed("There's nothing there to copy".into());
    }
    rep.info(format!("Copying {} from {} to {}", songs(want.len()), mount.display(), folder.display()));
    let library_id = match rbl_db::Library::open(store.location.clone(), rbl_db::OpenMode::ReadOnly).and_then(|db| rbl_db::export_info::db_id(db.connection())) {
        Ok(id) => id,
        Err(e) => return Outcome::Failed(format!("Couldn't read your library: {e}")),
    };
    let mut files = StickFiles::new(mount);
    let cues = match cues_by_track(mount, l) {
        Ok(c) => c,
        // Going on would quietly lose every cue.
        Err(e) => return Outcome::Failed(format!("Couldn't read the cues on this USB: {e}")),
    };

    let total = want.len() as u64;
    rep.progress(0, Some(total), "");
    let mut ids: HashMap<u32, String> = HashMap::new();
    let (mut copied, mut existing, mut failed) = (0usize, 0usize, 0usize);
    for (n, track) in want.iter().filter_map(|id| l.track(*id)).enumerate() {
        if rep.is_cancelled() {
            break;
        }
        rep.progress(n as u64, Some(total), track.title.clone());
        let none = Vec::new();
        match song(store, library_id, &folder, &mut files, track, cues.get(&track.id).unwrap_or(&none), grid, unanalysed, rep) {
            Ok(Song::Copied(id)) => {
                copied += 1;
                ids.insert(track.id, id);
            }
            Ok(Song::Existing(id)) => {
                existing += 1;
                rep.info(format!("\"{}\" is already in the library.", track.title));
                ids.insert(track.id, id);
            }
            Err(Trouble::Song(why)) => {
                failed += 1;
                rep.error(format!("Left out \"{}\": {why}. File: {}", track.title, track.path));
            }
            Err(Trouble::All(why)) => {
                rep.error(format!("Stopped at \"{}\": {why}", track.title));
                return Outcome::Failed(if copied == 0 { why } else { format!("Stopped after copying {}: {why}", songs(copied)) });
            }
        }
    }
    if rep.is_cancelled() {
        return Outcome::Stopped(format!("Stopped after copying {}. They stay in your library.", songs(copied)));
    }
    rep.progress(total, Some(total), "");
    if ids.is_empty() && failed > 0 {
        return Outcome::Failed(if failed == 1 { "Couldn't copy that song".to_owned() } else { format!("Couldn't copy any of the {}", songs(failed)) });
    }

    let mut made = 0;
    if !lists.is_empty() {
        let name = |w: &mut Writer| make_lists(w, l, &lists, &ids);
        match store.write(name) {
            Ok(n) => made = n,
            Err(e) => {
                rep.error(format!("Couldn't make the playlists: {e} ({e:?})"));
                return Outcome::Failed(format!("Copied {}, but couldn't make the playlists: {e}", songs(copied)));
            }
        }
    }
    let mut msg = if copied > 0 { format!("Copied {}", songs(copied)) } else if existing > 0 { format!("{} already in your library", songs(existing)) } else { String::new() };
    if copied > 0 && existing > 0 {
        msg += &format!(", {existing} already there");
    }
    if made > 0 {
        let lists = if made == 1 { "1 playlist".to_owned() } else { format!("{made} playlists") };
        msg += &if msg.is_empty() { format!("Added {lists}") } else { format!(", added {lists}") };
    }
    if failed > 0 {
        msg += &format!(". {failed} couldn't be copied");
    }
    Outcome::Completed(msg)
}

/// Copies one song and adds it to the library with everything the stick knows about it.
#[allow(clippy::too_many_arguments)]
fn song(store: &Store, library_id: u64, folder: &Path, files: &mut StickFiles, t: &Track, cues: &[ExportCue], grid: Grid, unanalysed: &Mutex<Vec<analysis::Track>>, rep: &Reporter) -> Result<Song, Trouble> {
    // Exported from this very library, and still in it.
    if library_id != 0 && t.master_db_id == library_id {
        let id = t.master_content_id.to_string();
        if let Some(file) = library_file(store, &id)? {
            if std::fs::symlink_metadata(&file).is_err() {
                rep.warn(format!("\"{}\" is in the library, but its file is missing: {file}", t.title));
            }
            return Ok(Song::Existing(id));
        }
    }
    let source = safe(files, &t.path).ok_or_else(|| Trouble::Song("the USB doesn't say where its file is".into()))?;
    let size = std::fs::metadata(&source).map_err(|e| Trouble::Song(format!("its file can't be read ({e})")))?.len();
    let file_name = source.file_name().and_then(|n| n.to_str()).ok_or_else(|| Trouble::Song("its file has a name that can't be read".into()))?;
    let wanted = candidate(folder, &t.artist, &t.album, file_name);
    let io = |e: std::io::Error| Trouble::Song(format!("copying it failed ({e})"));

    let mut copies = Copies::new();
    let path = match Copies::existing_copy(&source, &wanted).map_err(io)? {
        Some(path) => path,
        None => {
            // Room for the song and a little over, so the disk is never filled to the brim.
            if free_space(folder).map_err(io)? < size.saturating_add(200_000_000) {
                return Err(Trouble::All("There isn't enough free space on your computer".into()));
            }
            copies.copy(&source, &wanted).map_err(io)?
        }
    };
    let added = store.write(|w| w.import_files(std::slice::from_ref(&path)));
    let id = match added.map(|mut o| o.pop()) {
        Ok(Some(ImportOutcome::Added(id))) => id,
        Ok(Some(ImportOutcome::Existing(id))) => return Ok(Song::Existing(id)),
        Ok(Some(ImportOutcome::Refused(why))) => {
            let _ = copies.roll_back();
            return Err(Trouble::Song(why.to_string()));
        }
        Ok(None) => {
            let _ = copies.roll_back();
            return Err(Trouble::Song("the library didn't add it".into()));
        }
        Err(e) => {
            let _ = copies.roll_back();
            return Err(e.into());
        }
    };
    rep.info(format!("Copied \"{}\" with {} cues. File: {}", t.title, cues.len(), path.display()));

    // The song is in. Anything that goes wrong from here is worth a line in the log, not its removal.
    let warn = |what: &str, e: &dyn std::fmt::Display| rep.warn(format!("\"{}\": couldn't bring its {what}: {e}", t.title));
    if let Err(e) = store.write(|w| details(w, &id, t)) {
        warn("details", &e);
    }
    if let Some(art) = safe(files, &t.artwork_path).filter(|p| p.is_file())
        && let Err(e) = store.write(|w| w.set_artwork(&id, Some(&large(&art))))
    {
        warn("cover", &e);
    }
    let brought = safe(files, &t.analysis_path).filter(|_| grid == Grid::Keep).map(|dat| analysis::adopt(store, &id, &path, &dat, t.bpm_x100, &t.key));
    match brought {
        Some(Ok(())) => {}
        other => {
            if let Some(Err(e)) = other {
                warn("beat grid, so it'll be analysed again", &e);
            }
            unanalysed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(analysis::Track {
                id: id.clone(),
                title: t.title.clone(),
                path: path.display().to_string(),
                analysis_path: String::new(),
            });
        }
    }
    for cue in cues {
        if let Err(e) = store.write(|w| add_cue(w, &id, cue)) {
            warn("cue", &e);
        }
    }
    Ok(Song::Copied(id))
}

/// Where a library track's file is, or None if the track isn't in the library.
fn library_file(store: &Store, id: &str) -> Result<Option<String>, Trouble> {
    let read = || -> rbl_db::Result<Option<String>> {
        let db = rbl_db::Library::open(store.location.clone(), rbl_db::OpenMode::ReadOnly)?;
        let mut found = db.connection().prepare("SELECT COALESCE(FolderPath, '') FROM djmdContent WHERE ID = ?1 AND rb_local_deleted = 0")?;
        let mut rows = found.query([id])?;
        Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
    };
    read().map_err(|e| Trouble::All(format!("Couldn't read your library: {e}")))
}

/// A file the stick's database names. None if it names nothing, or somewhere off the stick.
fn safe(files: &mut StickFiles, relative: &str) -> Option<PathBuf> {
    let mut parts = relative.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").peekable();
    parts.peek()?;
    (!parts.any(|p| p == "..")).then(|| files.locate(relative))
}

/// The bigger version of a cover, which sits beside the one the database names.
fn large(art: &Path) -> PathBuf {
    let stem = art.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = art.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let big = art.with_file_name(format!("{stem}_m.{ext}"));
    if big.is_file() { big } else { art.to_path_buf() }
}

/// What the stick says about a song, over what its file's tags say. Anything blank on the stick
/// keeps the tag.
fn details(w: &mut Writer, id: &str, t: &Track) -> rbl_db::Result<()> {
    for (field, value) in [
        (TrackField::Title, &t.title),
        (TrackField::Artist, &t.artist),
        (TrackField::Album, &t.album),
        (TrackField::Genre, &t.genre),
        (TrackField::Label, &t.label),
    ] {
        if !value.trim().is_empty() {
            w.set_field(id, field, value)?;
        }
    }
    if !t.comment.trim().is_empty() {
        w.set_comment(id, &t.comment)?;
    }
    if t.rating > 0 {
        w.set_rating(id, t.rating)?;
    }
    if t.color > 0 {
        w.set_color(id, Some(&t.color.to_string()))?;
    }
    Ok(())
}

/// Makes the playlists and folders, in the stick's order. Returns how many playlists. One at the
/// top whose name is taken gets a number, as rekordbox does, so nothing of yours is changed.
fn make_lists(w: &mut Writer, l: &Library, lists: &[usize], ids: &HashMap<u32, String>) -> rbl_db::Result<usize> {
    let mut siblings: Vec<String> = {
        let mut found = w.library().connection().prepare("SELECT COALESCE(Name, '') FROM djmdPlaylist WHERE ParentID = ?1 AND rb_local_deleted = 0")?;
        found.query_map([ROOT], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    let mut made: HashMap<u32, String> = HashMap::new();
    let mut playlists = 0;
    for n in lists.iter().map(|&i| &l.nodes[i]) {
        let parent = made.get(&n.parent).cloned();
        let name = if parent.is_some() { n.name.clone() } else { device_import_name(&n.name, &siblings) };
        if parent.is_none() {
            siblings.push(name.clone());
        }
        let parent = parent.unwrap_or_else(|| ROOT.to_owned());
        if n.folder {
            made.insert(n.id, w.create_folder(&name, &parent)?);
            continue;
        }
        let id = w.create_playlist(&name, &parent)?;
        let members: Vec<String> = n.tracks.iter().filter_map(|t| ids.get(t).cloned()).collect();
        if !members.is_empty() {
            w.add_tracks_allowing(&id, &members, true)?;
        }
        playlists += 1;
    }
    Ok(playlists)
}

/// One cue from the stick.
fn add_cue(w: &mut Writer, id: &str, c: &ExportCue) -> rbl_db::Result<()> {
    let memory = c.is_memory();
    let end = c.loop_time_ms.filter(|end| *end > c.time_ms);
    // Colour 0 on a hot cue is the pad's own colour, which the plain calls give it.
    if memory || (1..=64).contains(&c.color_code) {
        let cue = rbl_db::write::PlayerCue {
            // An active loop with no end is only a cue.
            kind: if c.kind == 4 && end.is_none() { 0 } else { c.kind },
            in_ms: c.time_ms,
            out_ms: end,
            colour: if memory { memory_colour_of_row(c.color_id) } else { None },
            color_table_index: if memory { 0 } else { c.color_code },
            comment: c.comment.clone(),
            beat_loop: (c.loop_numerator > 0 && c.loop_denominator > 0).then_some((c.loop_numerator, c.loop_denominator)),
        };
        w.save_player_cue(id, &cue)?;
        return Ok(());
    }
    let cue = match end {
        Some(end) => w.add_beat_loop(id, c.kind, c.time_ms, end, (c.loop_numerator > 0 && c.loop_denominator > 0).then_some((c.loop_numerator, c.loop_denominator)))?,
        None => w.add_cue(id, c.kind, c.time_ms)?,
    };
    if !c.comment.is_empty() {
        w.set_cue_comment(&cue, &c.comment)?;
    }
    Ok(())
}

/// Every song's cues. OneLibrary keeps them in its database. The older library keeps them only
/// in each song's analysis files, which also hold the memory cues' colours for both.
fn cues_by_track(mount: &Path, l: &Library) -> Result<BTreeMap<u32, Vec<ExportCue>>, String> {
    let mut out: BTreeMap<u32, Vec<ExportCue>> = BTreeMap::new();
    if l.format == Format::OneLibrary {
        let name = rbl_export::export_root_name(mount).map_err(|e| e.to_string())?;
        let path = mount.join(name).join("rekordbox").join(l.format.file_name());
        let db = rbl_onelibrary::ExportLibrary::open_read_only(&path).map_err(|e| e.to_string())?;
        let mut read = || -> rusqlite::Result<()> {
            let mut q = db.connection().prepare(
                "SELECT content_id, COALESCE(kind,0), COALESCE(colorTableIndex,0), COALESCE(cueComment,''), COALESCE(isActiveLoop,0),
                        COALESCE(beatLoopNumerator,0), COALESCE(beatLoopDenominator,0), COALESCE(inUsec,0), COALESCE(outUsec,-1)
                 FROM cue WHERE content_id IS NOT NULL ORDER BY cue_id",
            )?;
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                let small = |i| -> rusqlite::Result<u16> { Ok(u16::try_from(r.get::<_, i64>(i)?).unwrap_or(0)) };
                let ms = |i| -> rusqlite::Result<Option<u32>> { Ok(u32::try_from(r.get::<_, i64>(i)?.div_euclid(1000)).ok()) };
                let (Ok(kind), Some(time_ms)) = (u8::try_from(r.get::<_, i64>(1)?), ms(7)?) else { continue };
                out.entry(r.get(0)?).or_default().push(ExportCue {
                    kind,
                    time_ms,
                    loop_time_ms: ms(8)?,
                    color_id: 0,
                    color_code: u8::try_from(small(2)?).unwrap_or(0),
                    comment: r.get(3)?,
                    active_loop: r.get::<_, i64>(4)? != 0,
                    loop_numerator: small(5)?,
                    loop_denominator: small(6)?,
                });
            }
            Ok(())
        };
        read().map_err(|e| e.to_string())?;
    }
    let mut files = StickFiles::new(mount);
    for t in &l.tracks {
        let known = out.get(&t.id).is_some_and(|c| !c.is_empty());
        if known && !out[&t.id].iter().any(ExportCue::is_memory) {
            continue;
        }
        let Some(dat) = safe(&mut files, &t.analysis_path) else { continue };
        let mut entries = rbl_anlz::Anlz::read(&rbl_anlz::sibling(&dat, "EXT")).map(|a| a.cue_entries()).unwrap_or_default();
        if entries.is_empty() {
            entries = rbl_anlz::Anlz::read(&dat).map(|a| a.legacy_cue_entries()).unwrap_or_default();
        }
        if known {
            for cue in out.entry(t.id).or_default().iter_mut().filter(|c| c.is_memory()) {
                if let Some(e) = entries.iter().find(|e| e.hot_cue == 0 && e.time_ms == cue.time_ms) {
                    cue.color_id = e.color_id;
                }
            }
        } else if l.format == Format::DeviceLibrary {
            let cues = entries.iter().map(|e| ExportCue {
                kind: u8::try_from(e.library_kind()).unwrap_or(0),
                time_ms: e.time_ms,
                loop_time_ms: (e.kind == 2).then_some(e.loop_time_ms),
                color_id: e.color_id,
                color_code: e.library_color_table_index(),
                comment: e.comment.clone().unwrap_or_default(),
                active_loop: e.active_loop,
                loop_numerator: 0,
                loop_denominator: 0,
            });
            out.insert(t.id, cues.collect());
        }
    }
    Ok(out)
}

impl App {
    /// Copies songs or playlists off the stick on screen into the library, as a job.
    pub fn copy_from_usb(&mut self, wanted: Wanted, grid: Grid) {
        let Some(u) = &self.usb_library else { return };
        let (Some(contents), mount) = (u.library().cloned(), u.mount.clone()) else { return };
        if self.exporting_to(&mount) {
            return;
        }
        let Some(store) = self.loaded().map(|l| l.store.clone()) else { return };
        let name = self.sticks.iter().find(|s| s.mount == mount).map_or_else(|| "USB".to_owned(), |s| s.name.clone());
        let unanalysed = crate::import::Added::default();
        let (out, from) = (Arc::clone(&unanalysed), mount.clone());
        let job = self.jobs.spawn(JobKind::UsbCopy, format!("Copying from {name}"), move |rep| run(&store, &from, &contents, &wanted, grid, &out, rep));
        // The stick can't be ejected or written to while it's being read.
        self.export_targets.insert(job, mount);
        self.analyse_after(job, unanalysed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::{click_track, setup, wait};
    use crate::jobs::{Jobs, Phase};
    use rbl_export::{SourcePlaylist, SourceTrack, device_library};

    fn cue(kind: u8, time_ms: u32, end: Option<u32>, color_id: u8, color_code: u8, comment: &str) -> ExportCue {
        ExportCue { kind, time_ms, loop_time_ms: end, color_id, color_code, comment: comment.into(), ..ExportCue::default() }
    }

    /// A stick with two songs, the first analysed and with cues, in a folder's playlist.
    fn stick(dir: &Path, store: &Arc<Store>, library_id: u64) -> PathBuf {
        let mount = dir.join("STICK");
        std::fs::create_dir_all(&mount).unwrap();
        let (a, b) = (dir.join("first.wav"), dir.join("second.wav"));
        click_track(&a);
        click_track(&b);
        // Its last moment is silent, so the two files differ.
        let mut bytes = std::fs::read(&b).unwrap();
        let end = bytes.len() - 4000;
        bytes[end..].fill(0);
        std::fs::write(&b, bytes).unwrap();
        // Analysed by Sleeve itself, in the test's library, to get real files.
        let id = rbl_db::fixture::track_id(0);
        let t = analysis::Track { id: id.clone(), title: "x".into(), path: a.display().to_string(), analysis_path: String::new() };
        analysis::analyse_now(store, &t).unwrap();
        let dat = rbl_anlz::resolve(&store.location.share_root, &store.write(|w| w.analysis_data_path_for(&id)).unwrap());
        let files = [("DAT", dat.clone()), ("EXT", rbl_anlz::sibling(&dat, "EXT")), ("2EX", rbl_anlz::sibling(&dat, "2EX"))];
        let song = |id, path: &Path, title: &str| SourceTrack { id, source_path: path.into(), title: title.into(), artist: "Mira Vale".into(), album: "Slow Weather".into(), key: "Am".into(), bpm_x100: 12_000, duration_sec: 30, rating: 4, comment: "from a friend".into(), ..SourceTrack::default() };
        let mut first = song(101, &a, "Halcyon Drift");
        first.analysis = files.iter().map(|(e, p)| ((*e).to_owned(), std::fs::read(p).unwrap())).collect();
        first.cues = Some(vec![cue(1, 1000, None, 0, 22, "drop"), cue(2, 2000, None, 0, 0, ""), cue(0, 4000, Some(6000), 3, 0, "mix")]);
        let tracks = [first, song(102, &b, "Second Sun")];
        let list = |id, name: &str, parent_id, folder, at: &[usize]| SourcePlaylist { id, name: name.into(), parent_id, folder, track_indices: at.to_vec(), ..SourcePlaylist::default() };
        let lists = [list(1, "Saturday", 0, true, &[]), list(2, "Warm up", 1, false, &[1, 0])];
        let sync = rbl_export::SyncSource { db_id: library_id, ..Default::default() };
        rbl_export::export_full(&mount, &tracks, &lists, &[], None, Some(&sync), &mut |_| {}).unwrap();
        mount
    }

    fn copy(store: &Arc<Store>, mount: &Path, wanted: Wanted, grid: Grid) -> (Phase, usize) {
        let l = device_library::read(mount, Format::OneLibrary).unwrap();
        let (s, m, out) = (store.clone(), mount.to_owned(), crate::import::Added::default());
        let left = out.clone();
        let mut jobs = Jobs::default();
        let id = jobs.spawn(JobKind::UsbCopy, "c", move |rep| run(&s, &m, &l, &wanted, grid, &out, rep));
        let phase = wait(&mut jobs, id);
        let n = left.lock().unwrap().len();
        (phase, n)
    }

    fn said(phase: &Phase) -> &str {
        match phase {
            Phase::Done { outcome: Outcome::Completed(m), .. } => m,
            other => panic!("{other:?}"),
        }
    }

    fn all_files(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                all_files(&p, out);
            } else {
                out.insert(p.clone(), std::fs::read(&p).unwrap());
            }
        }
    }

    #[test]
    fn a_folder_comes_over_with_its_songs_cues_and_grid_and_the_stick_is_untouched() {
        let (dir, store) = setup("usb-copy", 1);
        let mount = stick(&dir, &store, 999);
        let mut before = BTreeMap::new();
        all_files(&mount, &mut before);
        let l = device_library::read(&mount, Format::OneLibrary).unwrap();
        let folder = l.nodes.iter().find(|n| n.folder).unwrap().id;

        let (phase, unanalysed) = copy(&store, &mount, Wanted::Playlist(folder), Grid::Keep);
        assert_eq!(said(&phase), "Copied 2 songs, added 1 playlist");
        // The second song has no grid on the stick, so it's left to analyse.
        assert_eq!(unanalysed, 1);

        let db = rbl_db::Library::open(store.location.clone(), rbl_db::OpenMode::ReadOnly).unwrap();
        let index = rbl_index::load(&db).unwrap().0;
        let find = |title: &str| (0..index.len()).find(|&i| index.title.get(i) == title).unwrap();
        let first = find("Halcyon Drift");
        let row = u32::try_from(first).unwrap();
        assert_eq!((index.artist_name(row), index.album_name(row), index.key_name(row), index.bpm_x100[first], index.rating[first]), ("Mira Vale", "Slow Weather", "Am", 12_000, 4));
        let file = Path::new(index.folder_path.get(first));
        assert!(file.starts_with(dir.join("lib")), "{}", file.display());
        assert_eq!(std::fs::read(file).unwrap(), std::fs::read(dir.join("first.wav")).unwrap());

        let dat = rbl_anlz::Anlz::read(&rbl_anlz::resolve(&store.location.share_root, index.analysis_path.get(first))).unwrap();
        assert!(dat.beat_grid().unwrap().len() > 50);
        assert!(dat.cue_entries().is_empty() && dat.legacy_cue_entries().is_empty());
        assert_eq!(dat.path().unwrap(), "?/first.wav");

        let mut cues: Vec<_> = index.cues_of(row).iter().map(|c| (c.kind, c.position_ms)).collect();
        cues.sort_unstable();
        assert_eq!(cues, [(0, 4000), (1, 1000), (2, 2000)]);
        let memory: (i64, i64, String) = db.connection().query_row("SELECT OutMsec, Color, Comment FROM djmdCue WHERE Kind = 0 AND InMsec = 4000 AND rb_local_deleted = 0", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(memory, (6000, 2, "mix".into()));

        let pl = index.playlists();
        let list = (0..pl.len()).find(|&i| pl.name(i) == "Warm up").unwrap();
        assert_eq!(pl.name(pl.parent[list] as usize), "Saturday");
        assert_eq!(pl.members[list].iter().map(|&r| index.title.get(r as usize)).collect::<Vec<_>>(), ["Second Sun", "Halcyon Drift"]);
        drop(pl);

        // Again: no song twice, and the list beside the first one rather than over it.
        let (phase, _) = copy(&store, &mount, Wanted::Playlist(folder), Grid::Keep);
        assert_eq!(said(&phase), "2 songs already in your library, added 1 playlist");
        let mut after = BTreeMap::new();
        all_files(&mount, &mut after);
        assert!(before == after, "the stick was changed");
    }

    #[test]
    fn songs_to_analyse_again_keep_their_cues_but_not_the_grid() {
        let (dir, store) = setup("usb-copy-fresh", 1);
        let mount = stick(&dir, &store, 999);
        let (phase, unanalysed) = copy(&store, &mount, Wanted::Everything, Grid::Analyse);
        assert_eq!(said(&phase), "Copied 2 songs, added 1 playlist");
        assert_eq!(unanalysed, 2);
        let db = rbl_db::Library::open(store.location.clone(), rbl_db::OpenMode::ReadOnly).unwrap();
        let index = rbl_index::load(&db).unwrap().0;
        let first = (0..index.len()).find(|&i| index.title.get(i) == "Halcyon Drift").unwrap();
        assert!(index.analysis_path.get(first).is_empty());
        assert_eq!(index.cues_of(u32::try_from(first).unwrap()).len(), 3);
    }

    #[test]
    fn a_song_exported_from_this_library_is_not_copied_back() {
        let (dir, store) = setup("usb-copy-own", 1);
        let own = {
            let db = rbl_db::Library::open(store.location.clone(), rbl_db::OpenMode::ReadOnly).unwrap();
            rbl_db::export_info::db_id(db.connection()).unwrap()
        };
        let mount = stick(&dir, &store, own);
        let mut l = device_library::read(&mount, Format::OneLibrary).unwrap();
        l.tracks[0].master_db_id = own;
        l.tracks[0].master_content_id = rbl_db::fixture::track_id(0).parse().unwrap();
        let id = l.tracks[0].id;
        let (s, m) = (store.clone(), mount.clone());
        let mut jobs = Jobs::default();
        let job = jobs.spawn(JobKind::UsbCopy, "c", move |rep| run(&s, &m, &l, &Wanted::Songs(vec![id]), Grid::Keep, &Mutex::default(), rep));
        assert_eq!(said(&wait(&mut jobs, job)), "1 song already in your library");
        assert!(!dir.join("lib/Music").exists());
    }
}
