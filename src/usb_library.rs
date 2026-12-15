//! The songs and playlists already on a USB stick, shown in the main list when it's clicked.
//!
//! They come from the stick's own database, not this library: its songs are copies with their
//! own ids. Reading happens on a worker, as a stick can be slow. Nothing here changes the stick.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

use rbl_export::device_library::{self, Format, Library, Node, Track};
use rbl_index::SearchField;
use rbl_index::device::{DeviceRow, DeviceView};
use rune_kit::{SortDir, TableState};

use crate::app::App;

/// Which of the stick's lists is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    All,
    /// A playlist or folder, by its id on the stick.
    Playlist(u32),
}

/// The size and time of the stick's database, so one that hasn't changed isn't read again.
type Stamp = Option<(u64, SystemTime)>;

enum Read {
    /// The database is as it was at the last read.
    Same,
    /// The library, or none for a stick nothing was ever exported to.
    New(Option<Arc<Library>>, Stamp),
    Failed(String),
}

pub enum Contents {
    Reading,
    /// Nothing has been exported to this stick.
    Blank,
    Ready(Arc<Library>),
    Failed(String),
}

/// The list's columns, by id.
pub const COLUMNS: [&str; 10] = ["no", "title", "artist", "album", "genre", "bpm", "key", "time", "rating", "added"];

/// The stick whose songs are in the main list.
pub struct UsbLibrary {
    pub mount: PathBuf,
    pub contents: Contents,
    pub list: List,
    /// The songs in view. A row's id in the table is its place in the list, as a playlist can
    /// hold the same song twice.
    pub rows: Vec<DeviceRow>,
    pub table: TableState,
    pub sort: (String, bool),
    /// Folders closed in the sidebar.
    pub closed: HashSet<u32>,
    /// The cover of the song in the details panel, and that song's id.
    pub artwork: Option<(u32, rune::Image)>,
    stamp: Stamp,
    rx: Option<Receiver<Read>>,
}

impl UsbLibrary {
    fn new(mount: PathBuf) -> UsbLibrary {
        let mut table = TableState::new().key("usb-tracks").multi_select(true);
        table.set_sort("no", SortDir::Ascending);
        UsbLibrary {
            mount,
            contents: Contents::Reading,
            list: List::All,
            rows: Vec::new(),
            table,
            sort: ("no".into(), false),
            closed: HashSet::new(),
            artwork: None,
            stamp: None,
            rx: None,
        }
    }

    pub fn library(&self) -> Option<&Arc<Library>> {
        match &self.contents {
            Contents::Ready(l) => Some(l),
            Contents::Reading | Contents::Blank | Contents::Failed(_) => None,
        }
    }

    /// The playlists and folders to show in the sidebar, with how deep each sits. What's inside
    /// a closed folder is left out.
    pub fn tree(&self) -> Vec<(&Node, u8)> {
        let Some(l) = self.library() else { return Vec::new() };
        let mut depths: HashMap<u32, u8> = HashMap::new();
        let mut out = Vec::new();
        // Parents come before what's inside them, so a missing parent is one that's hidden.
        for n in &l.nodes {
            let depth = if n.parent == 0 {
                0
            } else {
                match depths.get(&n.parent) {
                    Some(d) if !self.closed.contains(&n.parent) => d.saturating_add(1),
                    _ => continue,
                }
            };
            depths.insert(n.id, depth);
            out.push((n, depth));
        }
        out
    }

    /// The song the cursor is on, if it's in view.
    pub fn focused(&self) -> Option<&DeviceRow> {
        let id: u32 = self.table.cursor()?.parse().ok()?;
        self.rows.iter().find(|r| r.position == id)
    }

    pub fn selected(&self) -> Vec<&DeviceRow> {
        self.rows.iter().filter(|r| self.table.is_selected(&r.position.to_string())).collect()
    }

    /// Nothing selected, and the cursor nowhere: a place in the last list would be some other
    /// song in this one. The sort and any resized columns stay.
    fn forget_selection(&mut self) {
        let mut table = TableState::new().key("usb-tracks").multi_select(true);
        table.set_sort(self.sort.0.as_str(), if self.sort.1 { SortDir::Descending } else { SortDir::Ascending });
        for col in COLUMNS {
            if let Some(w) = self.table.column_width(col) {
                table.set_column_width(col, w);
            }
        }
        self.table = table;
    }

    fn refresh_rows(&mut self, query: &str) {
        let Some(l) = self.library() else {
            self.rows.clear();
            return;
        };
        let spec = rbl_index::ViewSpec {
            source: rbl_index::TrackSource::Collection,
            sort: crate::library::sort_column(&self.sort.0),
            descending: self.sort.1,
            query: query.to_owned(),
            filter: Default::default(),
        };
        self.rows = DeviceView::open(rows_of(l, &self.mount, self.list), &spec, SearchField::All).rows;
    }

    /// Takes in what a worker read. Returns whether anything changed.
    fn land(&mut self, read: Read, query: &str) -> bool {
        match read {
            Read::Same => return false,
            // A stick that can't be read just now keeps what it showed; the next look may work.
            Read::Failed(_) if self.library().is_some() => return false,
            Read::Failed(why) => self.contents = Contents::Failed(why),
            Read::New(library, stamp) => {
                self.stamp = stamp;
                self.contents = library.map_or(Contents::Blank, Contents::Ready);
            }
        }
        // A playlist that's gone from the stick leaves the screen.
        if let List::Playlist(id) = self.list
            && self.library().is_none_or(|l| l.node(id).is_none())
        {
            self.list = List::All;
            self.forget_selection();
        }
        // The ids are places in the list, so after a change they could name other songs.
        let was: Vec<(u32, u32)> = self.selected().iter().map(|r| (r.position, r.id)).collect();
        self.refresh_rows(query);
        let kept = was.iter().all(|(place, id)| self.rows.iter().any(|r| r.position == *place && r.id == *id));
        if !kept {
            self.forget_selection();
        }
        self.artwork = None;
        true
    }
}

/// The songs of one list, in its own order.
fn rows_of(l: &Library, mount: &Path, list: List) -> Vec<DeviceRow> {
    let tracks: Vec<&Track> = match list {
        List::All => l.tracks.iter().collect(),
        List::Playlist(id) => match l.node(id) {
            Some(n) if n.folder => {
                let mut seen = HashSet::new();
                inside(l, id).into_iter().flat_map(|n| &n.tracks).filter(|t| seen.insert(**t)).filter_map(|&t| l.track(t)).collect()
            }
            Some(n) => n.tracks.iter().filter_map(|&t| l.track(t)).collect(),
            None => Vec::new(),
        },
    };
    (1..).zip(tracks).map(|(position, t)| row(t, position, mount)).collect()
}

/// Every playlist in a folder, however deep.
fn inside(l: &Library, folder: u32) -> Vec<&Node> {
    let mut folders = HashSet::from([folder]);
    let mut out = Vec::new();
    for n in l.nodes.iter().filter(|n| n.id != folder) {
        if folders.contains(&n.parent) {
            if n.folder {
                folders.insert(n.id);
            } else {
                out.push(n);
            }
        }
    }
    out
}

fn row(t: &Track, position: u32, mount: &Path) -> DeviceRow {
    DeviceRow {
        id: t.id,
        position,
        path: on_stick(mount, &t.path).unwrap_or_default(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        genre: t.genre.clone(),
        label: t.label.clone(),
        key: t.key.clone(),
        comment: t.comment.clone(),
        date_added: t.date_added.clone(),
        bpm_x100: t.bpm_x100,
        duration_sec: t.duration_sec,
        rating: t.rating,
        color: t.color,
        analysed: !t.analysis_path.is_empty(),
        has_artwork: !t.artwork_path.is_empty(),
        cues: Vec::new(),
    }
}

/// A path the stick's database gives, under its mount point. None for an empty one, or one that
/// tries to climb out of the stick.
fn on_stick(mount: &Path, relative: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = relative.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    (!parts.is_empty() && !parts.contains(&"..")).then(|| parts.iter().fold(mount.to_path_buf(), |path, part| path.join(part)))
}

fn stamp(mount: &Path, format: Format) -> Stamp {
    let name = rbl_export::export_root_name(mount).ok()?;
    let meta = std::fs::metadata(mount.join(name).join("rekordbox").join(format.file_name())).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn read(mount: &Path, last: Stamp) -> Read {
    // A stick can hold both kinds. The newer players only read OneLibrary, so that one wins.
    let formats = device_library::formats(mount);
    let Some(format) = [Format::OneLibrary, Format::DeviceLibrary].into_iter().find(|f| formats.contains(f)) else {
        return Read::New(None, None);
    };
    // Taken before reading, so a change made while reading is noticed next time.
    let now = stamp(mount, format);
    if now.is_some() && now == last {
        return Read::Same;
    }
    match device_library::read(mount, format) {
        Ok(l) => Read::New(Some(Arc::new(l)), now),
        Err(e) => Read::Failed(format!("Couldn't read what's on this USB: {e}")),
    }
}

impl App {
    /// Puts a stick's songs in the main list.
    pub fn open_usb_library(&mut self, mount: PathBuf) {
        if let Some(u) = &mut self.usb_library
            && u.mount == mount
        {
            if u.list != List::All {
                self.show_usb_list(List::All);
            }
            return;
        }
        // Nothing in the library stays selected, so no button or key acts on songs out of sight.
        self.cancel_edit();
        self.table.clear_selection();
        self.sync_artwork();
        self.filter_open = None;
        self.filter_menu = false;
        self.analyse_menu = false;
        self.usb_library = Some(UsbLibrary::new(mount));
        self.read_usb_library();
    }

    pub fn show_usb_list(&mut self, list: List) {
        let query = self.search.text.trim().to_owned();
        let Some(u) = &mut self.usb_library else { return };
        u.list = list;
        u.forget_selection();
        u.artwork = None;
        u.refresh_rows(&query);
    }

    pub fn sort_usb(&mut self, col: &str, dir: SortDir) {
        let query = self.search.text.trim().to_owned();
        let Some(u) = &mut self.usb_library else { return };
        u.sort = (col.to_owned(), dir == SortDir::Descending);
        u.table.set_sort(col, dir);
        u.refresh_rows(&query);
    }

    /// The search box changed.
    pub fn search_usb(&mut self) {
        let query = self.search.text.trim().to_owned();
        if let Some(u) = &mut self.usb_library {
            u.refresh_rows(&query);
        }
    }

    /// Reads the stick on screen again, on a worker. Waits while something is writing to it:
    /// the list of sticks is read again when that's done, which comes back here.
    fn read_usb_library(&mut self) {
        let Some(mount) = self.usb_library.as_ref().map(|u| u.mount.clone()) else { return };
        if self.exporting_to(&mount) {
            return;
        }
        let waker = self.waker.clone();
        let Some(u) = &mut self.usb_library else { return };
        let last = u.stamp;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(read(&mount, last));
            if let Some(w) = waker {
                w();
            }
        });
        u.rx = Some(rx);
    }

    /// Takes in a read that's finished. Returns whether anything changed on screen.
    pub fn poll_usb_library(&mut self) -> bool {
        let query = self.search.text.trim().to_owned();
        let Some(u) = &mut self.usb_library else { return false };
        let Some(Ok(read)) = u.rx.as_ref().map(Receiver::try_recv) else { return false };
        u.rx = None;
        let changed = u.land(read, &query);
        if changed {
            self.sync_usb_artwork();
        }
        changed
    }

    /// After the list of sticks is read again: one that's gone leaves the screen, and one that
    /// may have been written to is read again.
    pub fn usb_library_sticks_changed(&mut self) {
        let Some(u) = &self.usb_library else { return };
        if self.sticks.iter().any(|s| s.mount == u.mount) {
            self.read_usb_library();
        } else {
            self.usb_library = None;
        }
    }

    /// Loads the cover of the song the cursor is on, if that changed.
    pub fn sync_usb_artwork(&mut self) {
        let Some(u) = &self.usb_library else { return };
        let id = u.focused().map(|r| r.id);
        if id == u.artwork.as_ref().map(|a| a.0) {
            return;
        }
        let art = id.and_then(|id| {
            let path = on_stick(&u.mount, &u.library()?.track(id)?.artwork_path)?;
            Some((id, self.images.as_ref()?.file(&path, 268.0, 2.0)))
        });
        if let Some(u) = &mut self.usb_library {
            u.artwork = art;
        }
    }

    /// The name of the list on screen, for the toolbar.
    pub fn usb_list_name(&self) -> Option<String> {
        let u = self.usb_library.as_ref()?;
        if let List::Playlist(id) = u.list {
            return u.library()?.node(id).map(|n| n.name.clone());
        }
        self.sticks.iter().find(|s| s.mount == u.mount).map(|s| s.name.clone())
    }

    /// Reads the stick there and then, for a snapshot.
    pub fn read_usb_library_now(&mut self) {
        let query = self.search.text.trim().to_owned();
        if let Some(u) = &mut self.usb_library {
            u.rx = None;
            let got = read(&u.mount, None);
            u.land(got, &query);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u32, title: &str) -> Track {
        Track { id, title: title.into(), path: format!("/Contents/{title}.mp3"), ..Track::default() }
    }

    fn node(id: u32, parent: u32, folder: bool, tracks: &[u32]) -> Node {
        Node { id, parent, name: format!("n{id}"), folder, sequence: id, tracks: tracks.to_vec() }
    }

    fn open(nodes: Vec<Node>) -> UsbLibrary {
        let mut u = UsbLibrary::new("/Volumes/X".into());
        let l = Library { format: Format::OneLibrary, nodes, tracks: vec![track(1, "One"), track(2, "Two"), track(3, "Three")] };
        assert!(u.land(Read::New(Some(Arc::new(l)), None), ""));
        u
    }

    fn ids(u: &UsbLibrary) -> Vec<u32> {
        u.rows.iter().map(|r| r.id).collect()
    }

    fn tree() -> Vec<Node> {
        vec![node(1, 0, true, &[]), node(2, 1, false, &[3, 1, 3]), node(3, 1, true, &[]), node(4, 3, false, &[1, 2]), node(5, 0, false, &[2])]
    }

    #[test]
    fn a_playlist_keeps_its_order_and_its_doubles() {
        let mut u = open(tree());
        assert_eq!(ids(&u), [1, 2, 3]);
        u.list = List::Playlist(2);
        u.refresh_rows("");
        assert_eq!(ids(&u), [3, 1, 3]);
        assert_eq!(u.rows.iter().map(|r| r.position).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(u.rows[1].path, Path::new("/Volumes/X/Contents/One.mp3"));
    }

    #[test]
    fn a_folder_shows_each_song_inside_once() {
        let mut u = open(tree());
        u.list = List::Playlist(1);
        u.refresh_rows("");
        assert_eq!(ids(&u), [3, 1, 2]);
    }

    #[test]
    fn a_closed_folder_hides_everything_inside() {
        let mut u = open(tree());
        let shown = |u: &UsbLibrary| u.tree().iter().map(|(n, d)| (n.id, *d)).collect::<Vec<_>>();
        assert_eq!(shown(&u), [(1, 0), (2, 1), (3, 1), (4, 2), (5, 0)]);
        u.closed.insert(1);
        assert_eq!(shown(&u), [(1, 0), (5, 0)]);
    }

    #[test]
    fn a_playlist_deleted_elsewhere_leaves_the_screen() {
        let mut u = open(tree());
        u.list = List::Playlist(5);
        u.refresh_rows("");
        u.table.select("1");
        let l = Library { format: Format::OneLibrary, nodes: Vec::new(), tracks: vec![track(1, "One")] };
        assert!(u.land(Read::New(Some(Arc::new(l)), None), ""));
        assert_eq!((u.list, ids(&u)), (List::All, vec![1]));
        assert!(u.selected().is_empty() && u.focused().is_none());
    }

    #[test]
    fn a_failed_second_read_keeps_the_list() {
        let mut u = open(tree());
        assert!(!u.land(Read::Failed("no".into()), ""));
        assert_eq!(ids(&u), [1, 2, 3]);
    }

    #[test]
    fn paths_stay_on_the_stick() {
        let mount = Path::new("/Volumes/X");
        assert_eq!(on_stick(mount, "/PIONEER/Artwork/a.jpg"), Some("/Volumes/X/PIONEER/Artwork/a.jpg".into()));
        assert_eq!(on_stick(mount, "/../../etc/passwd"), None);
        assert_eq!(on_stick(mount, ""), None);
    }

    #[test]
    fn a_real_export_reads_back_and_is_read_once() {
        let dir = std::env::temp_dir().join(format!("sleeve-usb-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(read(&dir, None), Read::New(None, None)));
        crate::scenes::fill_stick(&dir).unwrap();
        let Read::New(Some(l), seen) = read(&dir, None) else { panic!("the stick wasn't read") };
        assert_eq!(l.format, Format::OneLibrary);
        assert!(l.tracks.len() > 3 && l.nodes.iter().any(|n| n.folder));
        assert!(matches!(read(&dir, seen), Read::Same));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
