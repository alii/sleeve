//! The settings a USB stick carries to the player: its name and colours, how waveforms and keys
//! are drawn, and what the browse and sort menus offer. Read when the stick is clicked in the
//! sidebar, changed in memory, and written together when Save is pressed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use rbl_devices::settings::{DevSetting, DeviceSettings, export_root, read, write_changes};
use rbl_onelibrary::settings::{MenuSlot, StickSettings, renumbered};
use rune::TextEdit;
use rune_kit::SelectState;

use crate::app::App;
use crate::jobs::{JobId, JobKind, Outcome, Phase};

/// Which of the player's menus a list edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Browse,
    Sort,
}

/// A part of the panel that folds away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Browse,
    Sort,
    Colours,
}

/// One stick's settings, with any changes not saved yet.
pub struct UsbSettings {
    pub mount: PathBuf,
    /// Which drive was read, so a different one at the same path isn't written to. Not a file
    /// handle: one held open would stop the stick being ejected.
    volume: String,
    was: DeviceSettings,
    /// What Save would have written when the stick was read. Anything else is a change.
    clean: DeviceSettings,
    /// None when the stick's display settings file is there but can't be read.
    pub dev: Option<DevSetting>,
    pub library: StickSettings,
    background: Option<i64>,
    pub name: TextEdit,
    pub colours: Vec<TextEdit>,
    pub column: SelectState,
}

impl UsbSettings {
    pub fn open(mount: &Path) -> Result<UsbSettings, String> {
        let name = || mount.file_name().map_or_else(|| mount.display().to_string(), |n| n.to_string_lossy().into_owned());
        let volume = rbl_devices::volume_id(mount);
        let was = read(mount);
        let Some(library) = was.library.clone() else {
            return Err(if was.has_one_library { format!("Sleeve couldn't read the settings on {}.", name()) } else { "Export something to this USB first. Then you can change its settings here.".to_owned() });
        };
        // A stick with no display file gets one. A file that's there but unreadable is left alone.
        let dev = was.dev.clone().or_else(|| (!export_root(mount).join("DEVSETTING.DAT").exists()).then(DevSetting::default));
        let colours = library.colors.iter().map(|c| TextEdit::new(&c.name)).collect();
        let device_name = if library.device_name.trim().is_empty() { name() } else { library.device_name.clone() };
        let mut settings = UsbSettings { mount: mount.to_owned(), volume, dev, name: TextEdit::new(&device_name), colours, library, background: None, clean: was.clone(), was, column: SelectState::default() };
        settings.clean = settings.wanted();
        Ok(settings)
    }

    pub fn background(&self) -> i64 {
        self.background.unwrap_or(self.library.background_color_type)
    }

    pub fn set_background(&mut self, colour: i64) {
        self.background = Some(colour);
    }

    pub fn is_changed(&self) -> bool {
        self.wanted() != self.clean
    }

    /// An XDJ-AZ may not list a stick with no name, so one is needed.
    pub fn can_save(&self) -> bool {
        !self.name.text.trim().is_empty()
    }

    /// The list a tab edits: shown entries in the player's order, then the hidden ones by name.
    pub fn slots(&self, tab: Tab) -> Vec<MenuSlot> {
        let mut slots = renumbered(if tab == Tab::Sort { &self.library.sorts } else { &self.library.categories });
        slots.sort_by(|a, b| (!a.visible, a.seq, &a.name).cmp(&(!b.visible, b.seq, &b.name)));
        slots
    }

    fn set_slots(&mut self, tab: Tab, slots: &[MenuSlot]) {
        let slots = renumbered(slots);
        if tab == Tab::Sort {
            self.library.sorts = slots;
        } else {
            self.library.categories = slots;
        }
    }

    /// Shows a hidden entry at the end of the menu, or hides a shown one.
    pub fn toggle_slot(&mut self, tab: Tab, id: i64) {
        let mut slots = self.slots(tab);
        // The last one stays: a player's menu shouldn't end up empty.
        let shown = slots.iter().filter(|s| s.visible).count();
        if let Some(s) = slots.iter_mut().find(|s| s.id == id)
            && !(s.visible && shown == 1)
        {
            s.visible = !s.visible;
            s.seq = 0;
        }
        self.set_slots(tab, &slots);
    }

    /// Moves a shown entry one place up or down.
    pub fn move_slot(&mut self, tab: Tab, id: i64, up: bool) {
        let mut slots = self.slots(tab);
        let shown = slots.iter().filter(|s| s.visible).count();
        let Some(i) = slots[..shown].iter().position(|s| s.id == id) else { return };
        let to = if up { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < shown) };
        if let Some(j) = to {
            let seq = slots[i].seq;
            slots[i].seq = slots[j].seq;
            slots[j].seq = seq;
        }
        self.set_slots(tab, &slots);
    }

    /// What Save writes: everything as it was read, with the changes on top.
    fn wanted(&self) -> DeviceSettings {
        let mut library = self.library.clone();
        self.name.text.trim().clone_into(&mut library.device_name);
        for (colour, edit) in library.colors.iter_mut().zip(&self.colours) {
            let name = edit.text.trim();
            if !name.is_empty() {
                name.clone_into(&mut colour.name);
            }
        }
        let mut next = DeviceSettings { dev: self.dev.clone(), ..self.was.clone() };
        // One choice here sets both libraries' copies, so every player shows the same colour.
        if let Some(b) = self.background {
            library.background_color_type = b;
            if next.device_library_background.is_some() {
                next.device_library_background = u8::try_from(b).ok();
            }
        }
        next.library = Some(library);
        next
    }

    /// The write, ready to go to a worker.
    fn pending(&self) -> Pending {
        Pending { mount: self.mount.clone(), volume: self.volume.clone(), was: self.was.clone(), wanted: self.wanted() }
    }
}

struct Pending {
    mount: PathBuf,
    volume: String,
    was: DeviceSettings,
    wanted: DeviceSettings,
}

impl Pending {
    fn write(&self) -> Result<(), String> {
        if rbl_db::is_rekordbox_app_running() {
            return Err("rekordbox is open. Quit it first, then save again.".to_owned());
        }
        self.write_unguarded()
    }

    fn write_unguarded(&self) -> Result<(), String> {
        if rbl_devices::volume_id(&self.mount) != self.volume || read(&self.mount) != self.was {
            return Err("That USB changed since its settings were read, so nothing was saved. Press Revert and try again.".to_owned());
        }
        write_changes(&self.mount, &self.was, &self.wanted).map_err(|e| format!("Couldn't save the settings: {e}"))
    }
}

pub type Opening = Receiver<(PathBuf, Result<UsbSettings, String>)>;

/// What settings just read from a stick do to the ones on show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reread {
    /// Take their place, changes and all.
    Replace,
    /// Take their place unless there are changes.
    Refresh,
    /// Become what later changes are measured against. Anything changed during the save stays.
    Saved,
}

/// What the panel under the library shows: the stick last clicked.
#[derive(Default)]
pub struct UsbPanel {
    /// The stick on show. None when the panel is closed.
    pub shown: Option<PathBuf>,
    /// Only the panel's title shows, leaving the sidebar to the stick's playlists.
    pub folded: bool,
    /// The last stick's settings. Changes that aren't saved stay here if the panel is closed.
    pub settings: Option<UsbSettings>,
    /// Why the stick on show has no settings to change.
    pub problem: Option<String>,
    pub open: Vec<Section>,
    rx: Option<(Opening, Reread)>,
    /// The save under way, and what it's writing.
    saving: Option<(JobId, DeviceSettings)>,
    /// Stands in for a field whose settings have just gone.
    pub spare: TextEdit,
    pub spare_select: SelectState,
}

impl UsbPanel {
    /// The settings of the stick on show.
    pub fn current(&self) -> Option<&UsbSettings> {
        self.settings.as_ref().filter(|u| Some(&u.mount) == self.shown.as_ref())
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    fn changed(&self) -> bool {
        self.settings.as_ref().is_some_and(UsbSettings::is_changed)
    }
}

impl App {
    /// A stick was clicked: its songs fill the list, and its settings wait folded under the
    /// library. If they're already on show they stay as they are.
    pub fn open_usb(&mut self, mount: PathBuf) {
        if self.usb.shown.as_ref() != Some(&mount) {
            self.show_usb(mount.clone());
            self.usb.folded = true;
        }
        self.open_usb_library(mount);
    }

    /// Shows a stick's settings under the library, in the sidebar.
    pub fn show_usb(&mut self, mount: PathBuf) {
        self.usb.folded = false;
        self.sidebar.set_open(true);
        self.usb.shown = Some(mount.clone());
        self.usb.problem = None;
        let keep = self.usb.saving.is_some() || (self.usb.changed() && self.usb.settings.as_ref().is_some_and(|u| u.mount == mount));
        if !keep {
            self.read_usb(mount, Reread::Replace);
        }
    }

    /// Drops any changes and reads the stick again.
    pub fn revert_usb(&mut self) {
        if let Some(mount) = self.usb.shown.clone() {
            self.read_usb(mount, Reread::Replace);
        }
    }

    fn read_usb(&mut self, mount: PathBuf, why: Reread) {
        let (tx, rx) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let opened = UsbSettings::open(&mount);
            let _ = tx.send((mount, opened));
            if let Some(w) = waker {
                w();
            }
        });
        self.usb.rx = Some((rx, why));
    }

    /// Takes in settings read from a stick. Returns whether anything changed on screen.
    pub fn poll_usb(&mut self) -> bool {
        let Some((rx, why)) = &self.usb.rx else { return false };
        let (Ok((mount, opened)), why) = (rx.try_recv(), *why) else { return false };
        self.usb.rx = None;
        let same = self.usb.settings.as_ref().is_some_and(|u| u.mount == mount);
        if same && self.usb.changed() {
            match (why, &opened, &mut self.usb.settings) {
                (Reread::Refresh, ..) => return false,
                (Reread::Saved, Ok(read), Some(u)) => {
                    u.was = read.was.clone();
                    u.clean = read.clean.clone();
                    return true;
                }
                _ => {}
            }
        }
        match opened {
            Ok(settings) => {
                self.usb.settings = Some(settings);
                self.usb.problem = None;
            }
            Err(message) => {
                self.usb.settings = None;
                if self.usb.shown.as_ref() == Some(&mount) {
                    self.usb.problem = Some(message);
                }
            }
        }
        true
    }

    /// After the list of sticks is read again: one that's gone leaves the panel, and one that
    /// may have been exported to is read again, unless it has changes not saved yet.
    pub fn usb_sticks_changed(&mut self) {
        let here = |m: &PathBuf| self.sticks.iter().any(|s| s.mount == *m);
        if self.usb.settings.as_ref().is_some_and(|u| !here(&u.mount)) {
            self.usb.settings = None;
        }
        match self.usb.shown.clone() {
            Some(mount) if !here(&mount) => self.usb.shown = None,
            Some(mount) if !self.usb.changed() && self.usb.saving.is_none() && self.usb.rx.is_none() => self.read_usb(mount, Reread::Refresh),
            _ => {}
        }
    }

    pub fn save_usb(&mut self) {
        let Some(u) = self.usb.current() else { return };
        if !u.can_save() || self.usb.is_saving() || self.exporting_to(&u.mount) {
            return;
        }
        let pending = u.pending();
        let saved = pending.wanted.clone();
        let mount = pending.mount.clone();
        let name = u.name.text.trim().to_owned();
        let id = self.jobs.spawn(JobKind::UsbSettings, format!("Saving settings to {name}"), move |_| match pending.write() {
            Ok(()) => Outcome::Completed(format!("Saved the settings on {name}.")),
            Err(message) => Outcome::Failed(message),
        });
        // Nothing else may write to the stick, or eject it, until this is done.
        self.export_targets.insert(id, mount);
        self.usb.saving = Some((id, saved));
    }

    /// A save that worked reads the stick back. One that failed keeps the changes to try again.
    pub fn usb_saved(&mut self, finished: &[(JobId, JobKind)]) {
        let Some((id, saved)) = self.usb.saving.take_if(|(id, _)| finished.iter().any(|(f, _)| f == id)) else { return };
        if matches!(self.jobs.get(id).map(|j| &j.phase), Some(Phase::Done { outcome: Outcome::Completed(_), .. }))
            && let Some(u) = &mut self.usb.settings
        {
            u.clean = saved;
            let mount = u.mount.clone();
            self.read_usb(mount, Reread::Saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbl_devices::settings::{KeyDisplay, WaveformColor};

    struct Stick(PathBuf);
    impl Stick {
        fn new(name: &str) -> Stick {
            let dir = std::env::temp_dir().join(format!("sleeve-usb-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            assert!(rbl_export::create_library(&dir, None, &[], None).unwrap());
            Stick(dir)
        }
    }
    impl Drop for Stick {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_setting_is_there_when_read_back() {
        let stick = Stick::new("all");
        let mut u = UsbSettings::open(&stick.0).unwrap();
        assert_eq!(u.name.text, stick.0.file_name().unwrap().to_string_lossy(), "a stick with no name is offered its own");
        assert!(!u.is_changed());
        u.name = TextEdit::new(" ");
        assert!(!u.can_save(), "a stick needs a name");
        u.name = TextEdit::new("  FRIDAY ");
        assert!(u.can_save() && u.is_changed());
        u.set_background(8);
        u.colours[0] = TextEdit::new("Warm up");
        u.colours[1] = TextEdit::new("  ");
        let red = u.library.colors[1].name.clone();
        let dev = u.dev.as_mut().expect("a new stick gets display settings");
        dev.color = WaveformColor::TriBand;
        dev.key_display = KeyDisplay::Alphanumeric;
        let first = u.slots(Tab::Browse)[0].clone();
        let second = u.slots(Tab::Browse)[1].clone();
        u.move_slot(Tab::Browse, first.id, false);
        let sort = u.slots(Tab::Sort)[0].clone();
        u.toggle_slot(Tab::Sort, sort.id);
        // `write` itself refuses while rekordbox is open, which a test can't control.
        u.pending().write_unguarded().unwrap();

        let back = UsbSettings::open(&stick.0).unwrap();
        assert_eq!(back.name.text, "FRIDAY");
        assert_eq!((back.background(), back.was.device_library_background), (8, Some(8)));
        assert_eq!((back.colours[0].text.as_str(), &back.colours[1].text), ("Warm up", &red), "a blank colour name keeps the old one");
        let dev = back.dev.as_ref().unwrap();
        assert_eq!((dev.color, dev.key_display), (WaveformColor::TriBand, KeyDisplay::Alphanumeric));
        let browse = back.slots(Tab::Browse);
        assert_eq!((browse[0].id, browse[1].id), (second.id, first.id));
        assert!(!back.slots(Tab::Sort).iter().find(|s| s.id == sort.id).unwrap().visible);
    }

    #[test]
    fn a_display_file_sleeve_cant_read_is_left_alone() {
        let stick = Stick::new("unreadable");
        let path = export_root(&stick.0).join("DEVSETTING.DAT");
        std::fs::write(&path, b"something newer").unwrap();
        let mut u = UsbSettings::open(&stick.0).unwrap();
        assert!(u.dev.is_none());
        u.name = TextEdit::new("FRIDAY");
        u.pending().write_unguarded().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"something newer");
    }

    #[test]
    fn the_last_entry_in_a_menu_cant_be_hidden() {
        let stick = Stick::new("last");
        let mut u = UsbSettings::open(&stick.0).unwrap();
        for s in u.slots(Tab::Sort) {
            if s.visible {
                u.toggle_slot(Tab::Sort, s.id);
            }
        }
        assert_eq!(u.slots(Tab::Sort).iter().filter(|s| s.visible).count(), 1);
    }

    #[test]
    fn a_stick_changed_since_it_was_read_is_left_alone() {
        let stick = Stick::new("changed");
        let mut first = UsbSettings::open(&stick.0).unwrap();
        let mut second = UsbSettings::open(&stick.0).unwrap();
        second.name = TextEdit::new("SECOND");
        second.pending().write_unguarded().unwrap();
        first.name = TextEdit::new("FIRST");
        assert!(first.pending().write_unguarded().is_err());
        assert_eq!(UsbSettings::open(&stick.0).unwrap().name.text, "SECOND");
    }

    #[test]
    fn a_read_in_the_background_never_drops_changes() {
        let stick = Stick::new("background");
        let mut app = App::new();
        app.usb.shown = Some(stick.0.clone());
        let arrives = |app: &mut App, why| {
            let (tx, rx) = channel();
            tx.send((stick.0.clone(), UsbSettings::open(&stick.0))).unwrap();
            app.usb.rx = Some((rx, why));
            app.poll_usb();
        };
        arrives(&mut app, Reread::Replace);
        app.usb.settings.as_mut().unwrap().set_background(3);
        arrives(&mut app, Reread::Refresh);
        assert_eq!(app.usb.settings.as_ref().unwrap().background(), 3);

        // Saved, then changed again before it's read back: the new change is kept and can be saved.
        let saved = app.usb.settings.as_ref().unwrap().pending();
        saved.write_unguarded().unwrap();
        app.usb.settings.as_mut().unwrap().set_background(5);
        arrives(&mut app, Reread::Saved);
        let u = app.usb.settings.as_ref().unwrap();
        assert!(u.is_changed());
        assert_eq!(u.background(), 5);
        u.pending().write_unguarded().unwrap();

        arrives(&mut app, Reread::Replace);
        assert!(!app.usb.settings.as_ref().unwrap().is_changed());
        assert_eq!(app.usb.settings.as_ref().unwrap().background(), 5);
    }
}
