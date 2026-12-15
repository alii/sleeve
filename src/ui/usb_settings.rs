//! The panel under the library for a USB stick: what it tells the player to show.

use std::path::Path;

use rbl_devices::settings::{KeyDisplay, OverviewWaveform, WaveformColor, WaveformPosition};
use rune::{El, col, el, row, spacer, text};
use rune_kit::shell::SidebarHeader;
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, IconButton, IconButtonVariant, Kit, SegmentedControl, SegmentedMetrics, Select, SelectOption, TextInput};

use crate::app::App;
use crate::ui::icons;
use crate::ui::sidebar::bytes;
use crate::ui::tracks::track_color;
use crate::usb_settings::{Section, Tab, UsbSettings};

const BACKGROUNDS: [&str; 9] = ["Default", "Pink", "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple"];

/// `mount`'s name, space and settings.
pub fn panel(s: &App, mount: &Path, k: &Kit, layer: &mut Vec<El>) -> El {
    let stick = s.sticks.iter().find(|d| d.mount == mount);
    let name = stick.map_or_else(|| mount.file_name().map_or_else(|| "USB".to_owned(), |n| n.to_string_lossy().into_owned()), |d| d.name.clone());
    if s.usb.folded {
        // Changes not saved yet are easy to forget in a folded panel.
        let title = if s.usb.current().is_some_and(UsbSettings::is_changed) { "USB settings, not saved" } else { "USB settings" };
        let header = SidebarHeader::new(title).collapsed(true).on_toggle(|s: &mut App, _| s.usb.folded = false).build(k).key("usb-unfold");
        return col().key("usb-panel").w_full().px(4.0).py(6.0).child(header);
    }
    let space = stick.map(|d| format!("{} free of {} · {}", bytes(d.free_bytes), bytes(d.total_bytes), d.file_system));
    let tracks = stick.and_then(|d| d.export.as_ref()).map_or(0, |e| e.tracks);
    let mut about = col().w_full().gap(2.0).child(text(name).key("usb-title").font(k.ty.body_medium).color(k.c.text_base).wrap());
    about = about.children(space.map(|t| text(t).font(k.ty.small).color(k.c.text_muted)));
    if tracks > 0 {
        about = about.child(text(if tracks == 1 { "1 track on it".to_owned() } else { format!("{tracks} tracks on it") }).font(k.ty.small).color(k.c.text_muted));
    }
    let head = row().w_full().gap(12.0).child(about.grow(1.0).min_w(0.0)).child(
        IconButton::new(&icons::CLOSE)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label("Close USB settings")
            .help("Close USB settings")
            // With its songs on screen the title stays, so the settings are a click away.
            .on_press(|s: &mut App| {
                if s.usb_library.is_some() {
                    s.usb.folded = true;
                } else {
                    s.usb.shown = None;
                }
            })
            .build(k)
            .key("usb-close"),
    );
    let mut body = col().key("usb-body").w_full().px(12.0).py(14.0).gap(14.0).child(head);
    let Some(u) = s.usb.current() else {
        let note = s.usb.problem.clone().unwrap_or_else(|| "Reading its settings…".to_owned());
        return col().key("usb-panel").w_full().h_full().child(body.child(text(note).font(k.ty.small).color(k.c.text_muted).w_full().wrap()));
    };
    body = body.child(display(u, k));
    for (section, title) in [(Section::Browse, "Browse menu"), (Section::Sort, "Sort menu"), (Section::Colours, "Colour names")] {
        let open = s.usb.open.contains(&section);
        let header = SidebarHeader::new(title)
            .collapsed(!open)
            .on_toggle(move |s: &mut App, _| {
                if open {
                    s.usb.open.retain(|o| *o != section);
                } else {
                    s.usb.open.push(section);
                }
            })
            .build(k)
            .key(format!("usb-section-{title}"));
        let mut part = col().w_full().gap(6.0).child(header);
        if open {
            part = part.child(match section {
                Section::Browse => slots(u, Tab::Browse, "What you can browse by on the player, in this order.", None, k),
                Section::Sort => {
                    let column = column(u, k, layer);
                    slots(u, Tab::Sort, "How you can sort songs on the player, in this order.", Some(column), k)
                }
                Section::Colours => colours(u, k),
            });
        }
        body = body.child(part);
    }
    let busy = s.exporting_to(&u.mount);
    let mut out = col().key("usb-panel").w_full().h_full().min_h(0.0).child(col().key("usb-scroll").w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(body));
    if u.is_changed() {
        // Why Save can't be pressed, if it can't.
        let note = if s.usb.is_saving() {
            Some("Saving…")
        } else if busy {
            Some("Wait for the export to finish.")
        } else if !u.can_save() {
            Some("Give it a name first.")
        } else {
            None
        };
        let buttons = row()
            .w_full()
            .gap(8.0)
            .child(Button::new("Revert").variant(ButtonVariant::Outline).disabled(s.usb.is_saving()).on_press(|s: &mut App| s.revert_usb()).build(k).key("usb-revert").grow(1.0))
            .child(Button::new("Save").variant(ButtonVariant::Contrast).disabled(busy || !u.can_save()).on_press(|s: &mut App| s.save_usb()).build(k).key("usb-save").grow(1.0));
        out = out.child(col().key("usb-footer").w_full().px(12.0).py(10.0).gap(8.0).children(note.map(|t| text(t).font(k.ty.small).color(k.c.text_muted).wrap())).child(buttons));
    }
    out
}

/// A setting's name above its control: the panel is narrow.
fn setting(label: &str, control: El, k: &Kit) -> El {
    col().w_full().gap(6.0).child(text(label).font(k.ty.small).color(k.c.text_muted)).child(control)
}

/// A choice that changes one display setting.
fn choice(key: &str, label: &str, options: &[&str], on: usize, set: impl Fn(&mut rbl_devices::settings::DevSetting, usize) + Clone + 'static, k: &Kit) -> El {
    // Less padding than usual, so three options fit in the sidebar.
    let mut tight = k.clone();
    tight.metrics.segmented = Some(SegmentedMetrics { padding_x: 6.0, ..SegmentedMetrics::kit(k) });
    let control = SegmentedControl::new(options, Some(on))
        .label(label)
        .width(None)
        .on_pick(move |s: &mut App, i, _| {
            if let Some(dev) = s.usb.settings.as_mut().and_then(|u| u.dev.as_mut()) {
                set(dev, i);
            }
        })
        .build(&tight)
        .key(key.to_owned());
    setting(label, control, k)
}

fn display(u: &UsbSettings, k: &Kit) -> El {
    let name = TextInput::new(&u.name)
        .placeholder("Name")
        .width(None)
        .on_edit(|s: &mut App| match &mut s.usb.settings {
            Some(u) => &mut u.name,
            None => &mut s.usb.spare,
        })
        .build(k)
        .key("usb-name");
    let picked = usize::try_from(u.background()).unwrap_or(0);
    let swatches = BACKGROUNDS.iter().enumerate().map(|(i, label)| {
        let ink = u8::try_from(i).ok().and_then(track_color).unwrap_or(k.c.layer_03);
        let ring = if i == picked { k.c.text_base } else { rune::Color::TRANSPARENT };
        el().key(format!("usb-background-{i}"))
            .size(20.0, 20.0)
            .radius(k.radius.sm)
            .border(1.5, ring)
            .center()
            .cursor(rune::Cursor::Pointer)
            .role("radio")
            .label(*label)
            .checked(i == picked)
            .help(*label)
            .on_press(move |s: &mut App| {
                if let Some(u) = &mut s.usb.settings {
                    u.set_background(i64::try_from(i).unwrap_or(0));
                }
            })
            .child(el().size(13.0, 13.0).radius(6.5).fill(ink))
    });
    let mut out = col().w_full().gap(8.0).child(setting("Name on the player", name, k)).child(setting(
        "Background colour",
        row().key("usb-background").role("radiogroup").label("Background colour").w_full().justify_between().children(swatches),
        k,
    ));
    let Some(dev) = &u.dev else {
        return out.child(text("Sleeve can't read this USB's waveform and key settings, so it leaves them as they are.").font(k.ty.small).color(k.c.text_muted).w_full().wrap());
    };
    const COLOURS: [WaveformColor; 3] = [WaveformColor::Blue, WaveformColor::Rgb, WaveformColor::TriBand];
    const KEYS: [KeyDisplay; 2] = [KeyDisplay::Classic, KeyDisplay::Alphanumeric];
    const OVERVIEWS: [OverviewWaveform; 2] = [OverviewWaveform::Half, OverviewWaveform::Full];
    const POSITIONS: [WaveformPosition; 2] = [WaveformPosition::Center, WaveformPosition::Left];
    let at = |found: Option<usize>| found.unwrap_or(0);
    out = out
        .child(choice("usb-wave", "Waveform colour", &["Blue", "RGB", "3-band"], at(COLOURS.iter().position(|v| *v == dev.color)), |d, i| d.color = COLOURS[i], k))
        .child(choice("usb-key", "Key style", &["Am", "8A"], at(KEYS.iter().position(|v| *v == dev.key_display)), |d, i| d.key_display = KEYS[i], k))
        .child(choice("usb-overview", "Overview waveform", &["Half", "Full"], at(OVERVIEWS.iter().position(|v| *v == dev.overview)), |d, i| d.overview = OVERVIEWS[i], k))
        .child(choice("usb-position", "Play marker", &["Centre", "Left"], at(POSITIONS.iter().position(|v| *v == dev.position)), |d, i| d.position = POSITIONS[i], k));
    out.child(text("Some players use their own setting instead of the USB's.").font(k.ty.small).color(k.c.text_faint).w_full().wrap())
}

/// "DATE ADDED" as "Date added".
fn plain(name: &str) -> String {
    if matches!(name, "BPM") {
        return name.to_owned();
    }
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    let out: String = chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect());
    if let Some(rest) = out.strip_prefix("Dj ") { format!("DJ {rest}") } else { out }
}

fn column(u: &UsbSettings, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut options = vec![SelectOption::new("none", "None")];
    options.extend(u.library.sorts.iter().map(|s| SelectOption::new(s.menu_item.to_string(), plain(&s.name))));
    let current = u.library.sub_column.map_or_else(|| "none".to_owned(), |c| c.to_string());
    let select = Select::options("usb-column", options)
        .label("Extra column beside the title")
        .current(Some(&current))
        .open_state(&u.column, |s: &mut App| match &mut s.usb.settings {
            Some(u) => &mut u.column,
            None => &mut s.usb.spare_select,
        })
        .on_choose(|s: &mut App, id, _| {
            if let Some(u) = &mut s.usb.settings {
                u.library.sub_column = id.parse().ok();
            }
        })
        .build(k, layer);
    setting("Extra column beside the title", select, k)
}

fn slots(u: &UsbSettings, tab: Tab, about: &str, extra: Option<El>, k: &Kit) -> El {
    let list = u.slots(tab);
    let shown = list.iter().filter(|s| s.visible).count();
    let mut rows = col().w_full().gap(2.0);
    for (i, slot) in list.into_iter().enumerate() {
        let id = slot.id;
        let name = plain(&slot.name);
        let check = Checkbox::new(slot.visible)
            .label(name.clone())
            .on_toggle(move |s: &mut App| {
                if let Some(u) = &mut s.usb.settings {
                    u.toggle_slot(tab, id);
                }
            })
            .build(k);
        let mut line = row().key(format!("usb-slot-{id}")).w_full().h(30.0).px(4.0).gap(4.0).center_y().child(check).child(spacer());
        if slot.visible {
            for (up, icon, off) in [(true, &rune_kit::glyphs::CHEVRON_UP, i == 0), (false, &rune_kit::glyphs::CHEVRON_DOWN, i + 1 == shown)] {
                let label = format!("Move {name} {}", if up { "up" } else { "down" });
                line = line.child(
                    IconButton::new(icon)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .label(label.clone())
                        .help(label)
                        .disabled(off)
                        .on_press(move |s: &mut App| {
                            if let Some(u) = &mut s.usb.settings {
                                u.move_slot(tab, id, up);
                            }
                        })
                        .build(k)
                        .key(format!("usb-move-{id}-{up}")),
                );
            }
        }
        rows = rows.child(line);
    }
    col()
        .w_full()
        .gap(8.0)
        .child(text(about).font(k.ty.small).color(k.c.text_muted).w_full().wrap())
        .children(extra)
        .child(rows)
}

fn colours(u: &UsbSettings, k: &Kit) -> El {
    let rows = u.colours.iter().enumerate().map(|(i, edit)| {
        let ink = u8::try_from(i + 1).ok().and_then(track_color).unwrap_or(k.c.layer_03);
        let label = BACKGROUNDS.get(i + 1).copied().unwrap_or("Colour");
        let field = TextInput::new(edit)
            .placeholder(label)
            .width(None)
            .on_edit(move |s: &mut App| s.usb.settings.as_mut().and_then(|u| u.colours.get_mut(i)).unwrap_or(&mut s.usb.spare))
            .build(k)
            .key(format!("usb-colour-{i}"));
        row().w_full().gap(10.0).center_y().child(el().size(12.0, 12.0).radius(6.0).fill(ink).help(label)).child(field.grow(1.0))
    });
    col().w_full().gap(8.0).child(text("What each track colour means to you, such as “Warm up” for pink.").font(k.ty.small).color(k.c.text_muted).w_full().wrap()).children(rows)
}
