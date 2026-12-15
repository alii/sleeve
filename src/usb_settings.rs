//! The settings a USB stick carries to the player: its name and colours, how waveforms and keys
//! are drawn, and what the browse and sort menus offer. Read when the dialog opens, changed in
//! memory, and written together when Save is pressed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use rbl_core::durable::VolumeIdentity;
use rbl_devices::settings::{DevSetting, DeviceSettings, export_root, read, write_changes};
use rbl_onelibrary::settings::{MenuSlot, StickSettings, renumbered};
use rune::TextEdit;
use rune_kit::SelectState;

use crate::app::App;
use crate::jobs::{JobKind, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Display,
    Browse,
    Sort,
    Colours,
}

impl Tab {
    pub const ALL: [(Tab, &str); 4] = [(Tab::Display, "Display"), (Tab::Browse, "Browse menu"), (Tab::Sort, "Sort menu"), (Tab::Colours, "Colour names")];
}

/// The open dialog.
pub struct UsbSettings {
    pub mount: PathBuf,
    /// Which drive was read, so a different one at the same path isn't written to.
    volume: VolumeIdentity,
    was: DeviceSettings,
    /// None when the stick's display settings file is there but can't be read.
    pub dev: Option<DevSetting>,
    pub library: StickSettings,
    background: Option<i64>,
    pub name: TextEdit,
    pub colours: Vec<TextEdit>,
    pub tab: Tab,
    pub column: SelectState,
}

impl UsbSettings {
    pub fn open(mount: &Path) -> Result<UsbSettings, String> {
        let name = || mount.file_name().map_or_else(|| mount.display().to_string(), |n| n.to_string_lossy().into_owned());
        let volume = VolumeIdentity::capture(mount).map_err(|e| format!("Couldn't read {}: {e}", name()))?;
        let was = read(mount);
        let Some(library) = was.library.clone() else {
            return Err(format!("Couldn't read the settings on {}.", name()));
        };
        // A stick with no display file gets one. A file that's there but unreadable is left alone.
        let dev = was.dev.clone().or_else(|| (!export_root(mount).join("DEVSETTING.DAT").exists()).then(DevSetting::default));
        let colours = library.colors.iter().map(|c| TextEdit::new(&c.name)).collect();
        Ok(UsbSettings { mount: mount.to_owned(), volume, dev, name: TextEdit::new(&library.device_name), colours, library, background: None, was, tab: Tab::Display, column: SelectState::default() })
    }

    pub fn background(&self) -> i64 {
        self.background.unwrap_or(self.library.background_color_type)
    }

    pub fn set_background(&mut self, colour: i64) {
        self.background = Some(colour);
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

    fn save(&self) -> Result<(), String> {
        if rbl_db::is_rekordbox_app_running() {
            return Err("rekordbox is open. Quit it first, then save again.".to_owned());
        }
        self.volume.check(&self.mount).map_err(|_| "That drive was unplugged or swapped, so nothing was saved.".to_owned())?;
        write_changes(&self.mount, &self.was, &self.wanted()).map_err(|e| format!("Couldn't save the settings: {e}"))
    }
}

pub type Opening = Receiver<Result<UsbSettings, String>>;

impl App {
    /// Reads a stick's settings on a worker, then opens the dialog.
    pub fn open_usb_settings(&mut self, mount: PathBuf) {
        let (tx, rx) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UsbSettings::open(&mount));
            if let Some(w) = waker {
                w();
            }
        });
        self.usb_settings_rx = Some(rx);
    }

    pub fn poll_usb_settings(&mut self) -> bool {
        let Some(Ok(opened)) = self.usb_settings_rx.as_ref().map(Receiver::try_recv) else { return false };
        self.usb_settings_rx = None;
        match opened {
            Ok(settings) => self.usb_settings = Some(settings),
            Err(message) => {
                self.jobs.spawn(JobKind::UsbSettings, "Opening USB settings", move |_| Outcome::Failed(message));
            }
        }
        true
    }

    pub fn save_usb_settings(&mut self) {
        if !self.usb_settings.as_ref().is_some_and(|u| u.can_save() && !self.exporting_to(&u.mount)) {
            return;
        }
        let Some(settings) = self.usb_settings.take() else { return };
        let name = self.sticks.iter().find(|s| s.mount == settings.mount).map_or_else(|| settings.name.text.trim().to_owned(), |s| s.name.clone());
        let mount = settings.mount.clone();
        let id = self.jobs.spawn(JobKind::UsbSettings, format!("Saving settings to {name}"), move |_| match settings.save() {
            Ok(()) => Outcome::Completed(format!("Saved the settings on {name}.")),
            Err(message) => Outcome::Failed(message),
        });
        // Nothing else may write to the stick, or eject it, until this is done.
        self.export_targets.insert(id, mount);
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
        assert!(!u.can_save(), "a stick needs a name");
        u.name = TextEdit::new("  FRIDAY ");
        assert!(u.can_save());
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
        // `save` itself refuses while rekordbox is open, which a test can't control.
        write_changes(&stick.0, &u.was, &u.wanted()).unwrap();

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
        write_changes(&stick.0, &u.was, &u.wanted()).unwrap();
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
}
