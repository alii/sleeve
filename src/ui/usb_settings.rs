//! The USB settings dialog: what a stick tells the player to show.

use rbl_devices::settings::{KeyDisplay, OverviewWaveform, WaveformColor, WaveformPosition};
use rune::{El, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, SegmentedControl, Select, SelectOption, TextInput, popover};

use crate::app::App;
use crate::ui::tracks::track_color;
use crate::usb_settings::{Tab, UsbSettings};

const BACKGROUNDS: [&str; 9] = ["Default", "Pink", "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple"];

pub fn dialog(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(u) = &s.usb_settings else { return };
    let on_tab = Tab::ALL.iter().position(|t| t.0 == u.tab);
    let tabs = SegmentedControl::new(&Tab::ALL.map(|t| t.1), on_tab)
        .label("USB settings")
        .width(None)
        .on_pick(|s: &mut App, i, _| {
            if let (Some(u), Some(t)) = (&mut s.usb_settings, Tab::ALL.get(i)) {
                u.tab = t.0;
            }
        })
        .build(k)
        .key("usb-tabs");
    let mut selects = Vec::new();
    let body = match u.tab {
        Tab::Display => display(u, k),
        Tab::Browse => slots(u, Tab::Browse, "What you can browse by on the player, in this order.", None, k),
        Tab::Sort => {
            let column = column(u, k, &mut selects);
            slots(u, Tab::Sort, "How you can sort songs on the player, in this order.", Some(column), k)
        }
        Tab::Colours => colours(u, k),
    };
    let busy = s.exporting_to(&u.mount);
    let note = if busy {
        "Wait for the export to finish."
    } else if u.can_save() {
        ""
    } else {
        "Give the USB a name. Some players may not show one without."
    };
    let buttons = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(note).font(k.ty.small).color(k.c.text_muted))
        .child(spacer())
        .child(Button::new("Cancel").variant(ButtonVariant::Outline).on_press(|s: &mut App| s.usb_settings = None).build(k).key("usb-cancel"))
        .child(Button::new("Save").variant(ButtonVariant::Contrast).disabled(busy || !u.can_save()).on_press(|s: &mut App| s.save_usb_settings()).build(k).key("usb-save"));
    let content = col().w_full().px(16.0).pb(16.0).gap(16.0).child(tabs).child(col().w_full().h(336.0).min_h(0.0).child(body)).child(buttons);
    let title = u.mount.file_name().map_or_else(|| "USB settings".to_owned(), |n| format!("Settings for {}", n.to_string_lossy()));
    Dialog::new("usb-settings", title).width(540.0).fit().open(true).on_close(|s: &mut App| s.usb_settings = None).child(content).build(k, layer);
    layer.extend(selects);
}

/// A setting's name on the left and its control on the right.
fn setting(label: &str, control: El, k: &Kit) -> El {
    row().w_full().min_h(32.0).gap(16.0).center_y().child(text(label).font(k.ty.ui).color(k.c.text_base)).child(spacer()).child(control)
}

/// A choice that changes one display setting.
fn choice(key: &str, label: &str, options: &[&str], on: usize, set: impl Fn(&mut rbl_devices::settings::DevSetting, usize) + Clone + 'static, k: &Kit) -> El {
    let control = SegmentedControl::new(options, Some(on))
        .label(label)
        .fit()
        .on_pick(move |s: &mut App, i, _| {
            if let Some(dev) = s.usb_settings.as_mut().and_then(|u| u.dev.as_mut()) {
                set(dev, i);
            }
        })
        .build(k)
        .key(key.to_owned());
    setting(label, control, k)
}

fn display(u: &UsbSettings, k: &Kit) -> El {
    let name = TextInput::new(&u.name)
        .placeholder("Name")
        .width(Some(240.0))
        .on_edit(|s: &mut App| s.usb_settings.as_mut().map_or(&mut s.rename, |u| &mut u.name))
        .build(k)
        .key("usb-name");
    let picked = usize::try_from(u.background()).unwrap_or(0);
    let swatches = BACKGROUNDS.iter().enumerate().map(|(i, label)| {
        let ink = u8::try_from(i).ok().and_then(track_color).unwrap_or(k.c.layer_03);
        let ring = if i == picked { k.c.text_base } else { rune::Color::TRANSPARENT };
        el().key(format!("usb-background-{i}"))
            .size(24.0, 24.0)
            .radius(12.0)
            .border(1.5, ring)
            .center()
            .cursor(rune::Cursor::Pointer)
            .role("radio")
            .label(*label)
            .checked(i == picked)
            .help(*label)
            .on_press(move |s: &mut App| {
                if let Some(u) = &mut s.usb_settings {
                    u.set_background(i64::try_from(i).unwrap_or(0));
                }
            })
            .child(el().size(16.0, 16.0).radius(8.0).fill(ink))
    });
    let mut out = col().w_full().gap(8.0).child(setting("Name on the player", name, k)).child(setting(
        "Background colour",
        row().key("usb-background").role("radiogroup").label("Background colour").gap(2.0).children(swatches),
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
        .child(choice("usb-key", "Key style", &["Classic (Am)", "Alphanumeric (8A)"], at(KEYS.iter().position(|v| *v == dev.key_display)), |d, i| d.key_display = KEYS[i], k))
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
        .open_state(&u.column, |s: &mut App| s.usb_settings.as_mut().map_or(&mut s.usb_column_spare, |u| &mut u.column))
        .on_choose(|s: &mut App, id, _| {
            if let Some(u) = &mut s.usb_settings {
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
                if let Some(u) = &mut s.usb_settings {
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
                            if let Some(u) = &mut s.usb_settings {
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
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .child(text(about).font(k.ty.small).color(k.c.text_muted).w_full().wrap())
        .children(extra)
        .child(popover::fit_scroll(rows))
}

fn colours(u: &UsbSettings, k: &Kit) -> El {
    let rows = u.colours.iter().enumerate().map(|(i, edit)| {
        let ink = u8::try_from(i + 1).ok().and_then(track_color).unwrap_or(k.c.layer_03);
        let label = BACKGROUNDS.get(i + 1).copied().unwrap_or("Colour");
        let field = TextInput::new(edit)
            .placeholder(label)
            .width(Some(300.0))
            .on_edit(move |s: &mut App| s.usb_settings.as_mut().and_then(|u| u.colours.get_mut(i)).map_or(&mut s.rename, |e| e))
            .build(k)
            .key(format!("usb-colour-{i}"));
        let name = row().gap(10.0).center_y().child(el().size(12.0, 12.0).radius(6.0).fill(ink)).child(text(label).font(k.ty.ui).color(k.c.text_base));
        row().w_full().gap(16.0).center_y().child(name).child(spacer()).child(field)
    });
    col().w_full().gap(8.0).child(text("What each track colour means to you, such as “Warm up” for pink.").font(k.ty.small).color(k.c.text_muted).w_full().wrap()).children(rows)
}
