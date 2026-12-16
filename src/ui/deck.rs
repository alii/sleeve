//! The deck along the top of the track list: the track that's playing, wherever the selection
//! is. Its title, a full-width waveform with the playhead and hot cues, the hot cue pads, the
//! time, and a way back to the track in the list.

use rune::{Color, Drag, El, Phase, Transition, Tx, col, el, oklch, row, spacer, text};
use rune_kit::{IconButton, IconButtonVariant, Kit};

use crate::app::App;
use crate::library;
use crate::ui::icons;

const WAVE_H: f32 = 64.0;
const PAD: (f32, f32) = (34.0, 24.0);

/// The key held to stretch the grid instead of sliding it.
const STRETCH_KEY: &str = if cfg!(target_os = "macos") { "⌥" } else { "Alt" };

/// rekordbox's "colourful" hot cue defaults, near enough: A red, B sky, C green, D amber, E
/// violet, F orange, G cyan, H pink.
pub fn cue_colour(slot: usize) -> Color {
    let hue = [25.0, 235.0, 145.0, 85.0, 300.0, 55.0, 200.0, 355.0][slot % 8];
    oklch(0.72, 0.16, hue)
}

/// Memory cues are red, as in rekordbox.
pub fn memory_colour() -> Color {
    oklch(0.64, 0.21, 25.0)
}

/// Tempo changes are mint green, apart from the blue of the grid tools and the cue colours.
pub fn tempo_colour() -> Color {
    if crate::waveform::light() { oklch(0.55, 0.12, 165.0) } else { oklch(0.84, 0.13, 165.0) }
}

/// rekordbox's memory cue mark: a small triangle pointing down at the cue's line.
pub fn memory_mark() -> El {
    rune::canvas(rune::Shape::new().fill(vec![[0.0, 0.0], [10.0, 0.0], [5.0, 7.0]], memory_colour()).view_box(10.0, 7.0)).size(10.0, 7.0)
}

/// The waveforms' "screen": dark like a player's display in the dark theme, and light in the
/// light one, where a black slab looks out of place.
pub fn screen() -> Color {
    if crate::waveform::light() { Color::WHITE } else { oklch(0.11, 0.0, 0.0) }
}

/// Lines and labels drawn on the screen: white on the dark one, near black on the light one.
pub fn screen_ink() -> Color {
    if crate::waveform::light() { oklch(0.2, 0.01, 260.0) } else { Color::WHITE }
}

/// The deck's moving parts for the player's current anchor. Each glides from the anchor at
/// playing speed, stepped by the renderer every frame, so a playing track needs no view
/// rebuilds and nothing it shows can lag a frame behind another. Made the first time the view
/// asks for one, and dropped when the anchor changes.
#[derive(Default)]
pub struct Glides {
    anchor: (u64, u64),
    /// The zoomed waveform's slide, by zoom and width.
    slides: std::collections::HashMap<(u64, u32), rune::Tween<[f32; 2]>>,
    /// A playhead and its "played" veil across a strip, by strip and size.
    heads: std::collections::HashMap<(&'static str, u32, u32), Head>,
}

/// A strip's playhead and the veil over what's been played, as rects for `live_rect`.
#[derive(Clone)]
pub struct Head {
    pub line: rune::Tween<[f32; 4]>,
    pub played: rune::Tween<[f32; 4]>,
}

/// How far the anchor glides, in seconds: to the end of its run or of the track.
fn glide_secs(s: &App, total_ms: f64) -> f64 {
    let a = s.player.anchor;
    if !a.moving || total_ms <= 0.0 {
        return 0.0;
    }
    crate::player::GLIDE_SECS.min(((1.0 - a.pos) * total_ms / 1000.0).max(0.0))
}

fn with_glides<T>(s: &App, total_ms: f64, f: impl FnOnce(&mut Glides) -> T) -> T {
    let mut cell = s.glides.borrow_mut();
    let g = cell.get_or_insert_with(Glides::default);
    let anchor = (s.player.anchor.seq, total_ms.to_bits());
    if g.anchor != anchor {
        *g = Glides { anchor, ..Glides::default() };
    }
    f(g)
}

/// The zoomed waveform's slide: left at `pps` points a second while the track plays.
fn slide(s: &App, total_ms: f64, view_w: f32) -> rune::Tween<[f32; 2]> {
    let secs = glide_secs(s, total_ms);
    let gone = glided(s, secs);
    let pps = view_w / s.zoom_secs as f32;
    with_glides(s, total_ms, |g| {
        g.slides
            .entry((s.zoom_secs.to_bits(), view_w.to_bits()))
            .or_insert_with(|| rune::Tween::linear([-pps * gone as f32, 0.0], [-pps * secs as f32, 0.0], std::time::Duration::from_secs_f64(secs - gone)))
            .clone()
    })
}

/// How far into the anchor's glide the playhead already is, in seconds. A glide made partway
/// through an anchor (the zoom changed, the window was resized) starts from here, not from the
/// anchor itself, or it would trail the music until the next anchor.
fn glided(s: &App, secs: f64) -> f64 {
    let a = s.player.anchor;
    if a.moving { a.at.elapsed().as_secs_f64().min(secs) } else { 0.0 }
}

/// The playhead, `line` points wide, and its veil across a strip `w` by `h`.
pub fn head(s: &App, strip: &'static str, total_ms: f64, w: f32, h: f32, line: f32) -> Head {
    let secs = glide_secs(s, total_ms);
    let gone = glided(s, secs);
    let a = s.player.anchor;
    with_glides(s, total_ms, |g| {
        g.heads
            .entry((strip, w.to_bits(), h.to_bits()))
            .or_insert_with(|| {
                let at = |t: f64| if total_ms > 0.0 { (a.pos + t * 1000.0 / total_ms).min(1.0) as f32 * w } else { a.pos as f32 * w };
                let (x0, x1) = (at(gone), at(secs));
                let d = std::time::Duration::from_secs_f64(secs - gone);
                Head { line: rune::Tween::linear([x0 - line / 2.0, 0.0, line, h], [x1 - line / 2.0, 0.0, line, h], d), played: rune::Tween::linear([0.0, 0.0, x0, h], [0.0, 0.0, x1, h], d) }
            })
            .clone()
    })
}

/// Below this panel width the pads move to their own row under the title.
const ONE_ROW_W: f32 = 860.0;
/// Below this one the readouts get their own row too, or they'd run over the title and artwork.
const TWO_ROW_W: f32 = 560.0;
/// And below this, about what the smallest window leaves, the volume slider goes, leaving the
/// mute button, and the grid tools lose the words between them.
const SMALLEST_W: f32 = 340.0;

pub fn build(s: &App, width: f32, k: &Kit) -> Option<El> {
    let (l, track) = (s.loaded()?, s.deck_row()?);
    let c = &k.c;
    let f = library::fields(&l.index, track);
    let total_ms = s.deck_duration_ms().unwrap_or(0.0);
    // The readouts show the playhead now; the waveforms glide from the anchor on their own.
    let pos = s.player.now();
    let cues = s.deck_hot_cues();
    let memory = s.deck_memory_cues();

    let art = match s.deck_wave.as_ref().and_then(|w| w.art.as_ref()) {
        Some(img) => el().size(48.0, 48.0).radius(2.0).fill(c.layer_02).pixels(img.pixels()),
        None => el().size(48.0, 48.0).radius(2.0).fill(c.layer_02).center().child(rune::icon(&icons::COLLECTION, 18.0).color(c.icon_faint)),
    };
    let names = col()
        .min_w(0.0)
        .shrink()
        .gap(2.0)
        .child(text(f.title.to_owned()).key("deck-title").font(k.ty.body_medium).color(c.text_base).truncate())
        .child(text(f.artist.to_owned()).key("deck-artist").font(k.ty.small).color(c.text_muted).truncate());

    // In the smallest window the pads narrow a little, so all eight fit after CUE.
    // With the readouts on a row of their own, they and Quantise shrink so GRID still fits.
    let (big, q_w) = if width < TWO_ROW_W { (20.0, 26.0) } else { (25.0, PAD.0) };
    let pad_w = ((width - 2.0 * crate::ui::tracks::INSET - 76.0) / 8.0).clamp(18.0, PAD.0);
    let pads = (0..8).fold(row().key("deck-pads").gap(4.0), |r, slot| r.child(pad(slot, cues[slot], total_ms, pad_w, k)));
    let has_grid = !s.deck_beats().is_empty();
    let q = row()
        .key("deck-quantize")
        .size(q_w, PAD.1)
        .radius(2.0)
        .center()
        .role("switch")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .label(if s.quantize { "Quantise on" } else { "Quantise off" })
        .help(match (s.quantize, has_grid) {
            (_, false) => "Quantise needs a beat grid. Analyse this track to get one.",
            (true, true) => "Quantise is on: new hot cues and clicks on the waveform snap to the nearest beat",
            (false, true) => "Quantise is off: cues go exactly where the playhead is",
        });
    let q = if s.quantize && has_grid {
        q.fill(c.text_base).child(text("Q").font(k.ty.small_medium).color(c.bg_base))
    } else {
        q.border(1.0, c.border_base).child(text("Q").font(k.ty.small_medium).color(c.text_faint))
    };
    let q = k.interactive(q).on_press(|s: &mut App| s.quantize ^= true);
    let editing = s.grid_editing();
    let g = row()
        .key("deck-grid-edit")
        .h(PAD.1)
        .px(7.0)
        .radius(2.0)
        .center()
        .role("switch")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .label(if editing { "Save and exit beat grid edit mode" } else { "Enter beat grid edit mode" })
        .help(match (editing, has_grid) {
            (_, false) => "Editing the grid needs one. Analyse this track to get one.",
            (false, true) => "Enter beat grid edit mode",
            (true, true) => "Save and exit beat grid edit mode",
        });
    let g = if editing {
        g.fill(c.text_base).child(text("SAVE").font(k.ty.small_medium).color(c.bg_base))
    } else {
        g.border(1.0, c.border_base).child(text("GRID").font(k.ty.small_medium).color(c.text_faint))
    };
    let g = k.interactive(g).on_press(|s: &mut App| s.toggle_grid_edit());
    let grid_at = crate::deck::grid_pos(s.deck_beats(), pos * total_ms);
    let counter = col()
        .key("deck-grid-pos")
        .w(68.0)
        .gap(1.0)
        .child(text(grid_at.map_or_else(|| "–".to_owned(), |g| format!("{}.{}", g.bar, g.beat))).font(crate::ui::theme::digits(big)).color(c.text_base))
        .child(text(grid_at.map_or_else(|| "no grid".to_owned(), |g| format!("{:.2} BPM", g.bpm))).font(crate::ui::theme::digits(11.0)).color(c.text_faint));

    // On a row of their own the readouts line up with the artwork's left edge.
    let counter = if width < TWO_ROW_W { counter.items_start() } else { counter.w(84.0).items_end() };

    let elapsed = (pos * total_ms / 1000.0).max(0.0) as u32;
    let left = ((1.0 - pos) * total_ms / 1000.0).max(0.0) as u32;
    let clock = col()
        .items_end()
        .gap(1.0)
        .child(text(library::duration(elapsed)).key("deck-elapsed").font(crate::ui::theme::digits(big)).color(c.text_base))
        .child(text(format!("−{}", library::duration(left))).key("deck-left").font(crate::ui::theme::digits(11.0)).color(c.text_faint));

    let clock = if s.player.fetching {
        row().gap(6.0).center_y().child(rune_kit::Spinner::new().size(12.0).build(k)).child(text(if width < TWO_ROW_W { "Downloading…" } else { "Downloading from iCloud…" }).key("deck-fetching").font(k.ty.small).color(c.text_muted))
    } else if let Some(e) = &s.player.error {
        // Two lines, as the clock it stands in for: what happened, then the system's reason,
        // which can be long. The whole message is in the tooltip.
        let (what, why) = e.split_once(": ").unwrap_or((e.as_str(), ""));
        let why = why.split(". ").next().unwrap_or(why);
        let message = col()
            .items_end()
            .gap(1.0)
            .max_w(260.0)
            .help(e.clone())
            .child(text(what.to_owned()).font(k.ty.small_medium).color(c.danger.fg).truncate())
            .child(text(why.to_owned()).font(k.ty.small).color(c.text_faint).truncate());
        // Most failures, like a dropped iCloud download, work on a second go.
        let retry = rune_kit::Button::new("Try again")
            .variant(rune_kit::ButtonVariant::Neutral)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(|s: &mut App, tx: &mut Tx| s.toggle_deck(tx))
            .build(k)
            .key("deck-retry");
        // Narrow, the title and readouts share one row with no room for the message, so only
        // the button shows, with the message in its tooltip. The status bar has it too.
        let retry = retry.help(e.clone());
        if width >= ONE_ROW_W { row().key("deck-error").gap(8.0).center_y().child(message).child(retry) } else { row().key("deck-error").child(retry) }
    } else {
        clock
    };
    let play = IconButton::new(if s.player.playing { &icons::PAUSE } else { &icons::PLAY })
        .variant(IconButtonVariant::Contrast)
        .label(if s.player.playing { "Pause" } else { "Play" })
        .shortcut("Space")
        .on_press(|s: &mut App, tx: &mut Tx| s.toggle_deck(tx))
        .build(k)
        .key("deck-play");
    let locate = IconButton::new(&icons::LOCATE)
        .variant(IconButtonVariant::GhostMuted)
        .label("Show in list")
        .help("Show in list")
        .on_press(|s: &mut App, tx: &mut Tx| s.locate_deck(tx))
        .build(k)
        .key("deck-locate");
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .label("Stop and close the deck")
        .help("Stop")
        .on_press(|s: &mut App| s.close_deck())
        .build(k)
        .key("deck-close");

    let red = memory_colour();
    let mem = row()
        .key("deck-memory")
        .h(PAD.1)
        .px(6.0)
        .radius(2.0)
        .center()
        .role("button")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .border(1.0, red.alpha(0.7))
        .label("Save a memory cue")
        .help("Save a memory cue at the playhead · C")
        .child(text("CUE").font(k.ty.small_medium).color(red));
    let mem = k.interactive(mem).on_press(|s: &mut App| s.memory_cue());
    // Editing the grid, its tools take the place of the cue buttons.
    let controls = row().key("deck-controls").gap(12.0).center_y();
    let controls = if editing { controls.child(grid_tools(s, width, k)) } else { controls.child(mem).child(pads) };
    // Narrow, an error's Try again button takes the grid counter's place. Narrower still, so does
    // the note that the song is downloading.
    let stands_in = s.player.fetching && width < TWO_ROW_W || s.player.error.is_some() && !s.player.fetching && width < ONE_ROW_W;
    let counter = (!stands_in).then_some(counter);
    let buttons = row().gap(0.0).child(locate).child(close);
    let lead = row().gap(12.0).center_y().min_w(0.0).shrink().child(art.key("deck-art")).child(names);
    let top = if width < TWO_ROW_W {
        col()
            .w_full()
            .gap(10.0)
            .child(row().w_full().gap(12.0).center_y().child(lead).child(spacer()).child(play).child(buttons))
            .child(row().w_full().gap(12.0).center_y().children(counter).child(clock).child(spacer()).child(volume(s, width, k)).child(row().gap(4.0).child(q).child(g)))
            .child(controls)
    } else if width >= ONE_ROW_W {
        let controls = controls.child(q).child(g);
        let readouts = row().gap(12.0).center_y().children(counter).child(clock).child(volume(s, width, k)).child(play).child(buttons);
        col().w_full().child(
            row().w_full().gap(12.0).center_y().child(lead).child(spacer()).child(controls).child(el().w(1.0).h(28.0).fill(c.border_muted)).child(readouts),
        )
    } else {
        let controls = controls.child(q).child(g);
        let readouts = row().gap(12.0).center_y().children(counter).child(clock).child(volume(s, width, k)).child(play).child(buttons);
        col().w_full().gap(10.0).child(row().w_full().gap(12.0).center_y().child(lead).child(spacer()).child(readouts)).child(controls)
    };

    let strip_w = width - 2.0 * crate::ui::tracks::INSET;
    let wave = wave(s, &cues, &memory, total_ms, strip_w, k);
    let zoomed = zoomed(s, &cues, &memory, total_ms, strip_w, k);

    Some(
        col()
            .key("deck")
            .w_full()
            .px(crate::ui::tracks::INSET)
            .py(12.0)
            .gap(8.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_muted)
            .transition(Transition::offset(0.0, -8.0))
            // A clicked button (mute, a pad, CUE) keeps focus, and Rune would take Space as a
            // press on it. Keys come up here first, so Space still plays and pauses.
            .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| crate::ui::on_key(s, ev, tx))
            // Ctrl (⌘ on a Mac) and the scroll wheel zoom the waveform, up to zoom in; so does a
            // trackpad pinch. A plain scroll is left alone.
            .on_wheel(|s: &mut App, w: rune::WheelEvent, _: &mut Tx| {
                if !(w.mods.ctrl || w.mods.cmd) {
                    return false;
                }
                s.zoom_by(if w.precise { w.dy / 60.0 } else { w.dy.signum() });
                true
            })
            .on_magnify(|s: &mut App, m: rune::MagnifyEvent, _: &mut Tx| {
                s.zoom_by(m.delta / 0.25);
                true
            })
            .child(top)
            .child(zoomed)
            .child(wave),
    )
}

/// A small outlined button for the grid tools. The caller says what a press does.
fn grid_button(key: &'static str, label: &'static str, help: &'static str, k: &Kit) -> El {
    let c = &k.c;
    let b = row()
        .key(key)
        .h(PAD.1)
        .px(7.0)
        .radius(2.0)
        .center()
        .role("button")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .border(1.0, c.border_base)
        .label(help)
        .help(help)
        .child(text(label).font(k.ty.small_medium).color(c.text_base));
    k.interactive(b)
}

/// The buttons shown in place of the cue pads while editing the grid.
fn grid_tools(s: &App, width: f32, k: &Kit) -> El {
    use crate::grid_edit::GridTool;
    if let Some(g) = s.grid_edit.as_ref().filter(|g| g.ramp.is_some()) {
        return ramp_tools(s, g.ramp_change(), width, k);
    }
    let c = &k.c;
    let tool = |key, label, help, t: GridTool| grid_button(key, label, help, k).on_press(move |s: &mut App| s.grid_tool(t));
    // The tempo, typed in: Return spaces the beats for it around the pinned beat.
    let bpm = rune_kit::TextInput::new(&s.grid_bpm)
        .label("Grid tempo in BPM")
        .placeholder("BPM")
        .text_style(k.ty.small_medium.features("'tnum' 1"))
        .height(PAD.1)
        // Snug around "128.00": the box keeps 8 points of padding each side.
        .width(Some(54.0))
        .on_edit(|s: &mut App| &mut s.grid_bpm)
        .on_submit(|s: &mut App, _| s.set_grid_tempo())
        .build(k)
        .key("deck-grid-bpm")
        .help("Type a tempo and press Return: the beats are spaced for it, holding the pinned beat still");
    row()
        .key("deck-grid-tools")
        .gap(4.0)
        .center_y()
        .child(bpm)
        .children((width >= SMALLEST_W).then(|| text("BPM").font(k.ty.small).color(c.text_faint)))
        .children((width >= SMALLEST_W).then(|| el().w(4.0)))
        .child(tool("deck-grid-snap", "SNAP", "Snap the nearest beat to the playhead, and pin it", GridTool::SnapToPlayhead))
        .child(tool("deck-grid-halve", "÷2", "Halve the grid: half the beats, half the BPM", GridTool::Halve))
        .child(tool("deck-grid-double", "×2", "Double the grid: twice the beats, twice the BPM", GridTool::Double))
        .child(grid_button("deck-grid-tempo", "TEMPO", "Add a tempo change at the playhead, or edit the one it's in", k).on_press(|s: &mut App| s.start_ramp()))
}

/// What takes the grid tools' place while a tempo change is open: the tempo it goes from and
/// to, its bars, and Remove and Done. `change` is None for a new one with no tempo yet.
fn ramp_tools(s: &App, change: Option<crate::grid_map::Change>, width: f32, k: &Kit) -> El {
    let c = &k.c;
    let faint = |t: String| text(t).font(k.ty.small.features("'tnum' 1")).color(c.text_faint);
    let field = |edit: &rune::TextEdit, label: &'static str, placeholder: &'static str, width: f32| {
        rune_kit::TextInput::new(edit).label(label).placeholder(placeholder).text_style(k.ty.small_medium.features("'tnum' 1")).height(PAD.1).width(Some(width))
    };
    let from = change.map(|c| c.from).or_else(|| {
        let g = s.grid_edit.as_ref()?;
        let i = crate::grid_map::nearest(&g.beats, g.ramp.as_ref()?.start_ms)?;
        Some(f64::from(g.beats[i.checked_sub(1)?].tempo_x100) / 100.0)
    });
    let to = field(&s.grid_bpm, "The tempo it changes to, in BPM", "BPM", 54.0)
        .on_edit(|s: &mut App| &mut s.grid_bpm)
        .on_submit(|s: &mut App, _| s.set_ramp_tempo())
        .build(k)
        .key("deck-ramp-to")
        .help("Type the tempo it changes to and press Return. The bars stay and the end moves to fit");
    // A new change waits on its tempo, so the empty box is ringed in the tempo colour until
    // it's typed in. Clicking in shows the focus ring instead.
    let to = if s.grid_bpm.text.trim().is_empty() && !s.grid_bpm.focused { to.outline(1.5, -1.0, tempo_colour()) } else { to };
    let bars = field(&s.ramp_bars, "How many bars the change takes", "bars", 38.0)
        .on_edit(|s: &mut App| &mut s.ramp_bars)
        .on_submit(|s: &mut App, _| s.set_ramp_bars())
        .build(k)
        .key("deck-ramp-bars")
        .help("Type how many bars the change takes and press Return. The end stays where it is. 0 makes it instant");
    let remove = match change {
        Some(_) => grid_button("deck-ramp-remove", "Remove", "Take the tempo change out: the grid carries on at the tempo before it", k).on_press(|s: &mut App| s.remove_ramp()),
        None => grid_button("deck-ramp-remove", "Cancel", "Stop adding the tempo change · Esc", k).on_press(|s: &mut App| s.close_ramp()),
    };
    row()
        .key("deck-ramp-tools")
        .gap(4.0)
        .center_y()
        .children((width >= SMALLEST_W).then(|| faint(from.map_or_else(String::new, |f| format!("{f:.2} →")))))
        .child(to)
        .child(faint(if width < TWO_ROW_W { "over" } else { "BPM over" }.to_owned()))
        .child(bars)
        .child(faint("bars".to_owned()))
        .children(set_button(s, change, k))
        .children((width >= TWO_ROW_W).then(|| el().w(4.0)))
        .child(remove)
        .children(change.map(|_| grid_button("deck-ramp-done", "Done", "Keep the tempo change and go back to the grid tools · Esc", k).on_press(|s: &mut App| s.close_ramp())))
}

/// Which of the tempo change's boxes hold something typed but not sent yet: the tempo, and the
/// bars. A new change with no tempo yet has nothing to compare with, so both count.
fn unsent(s: &App, change: Option<crate::grid_map::Change>) -> (bool, bool) {
    let Some(c) = change else { return (true, true) };
    let tempo = s.grid_bpm.text.trim() != format!("{:.2}", c.to);
    let bars = s.ramp_bars.text.trim() != format!("{}", (c.end - c.start) as f64 / 4.0);
    (tempo, bars)
}

/// SET, beside the tempo change's boxes while either holds something not sent yet, so it's
/// plain that typing alone doesn't change anything. It does what Return in that box does.
fn set_button(s: &App, change: Option<crate::grid_map::Change>, k: &Kit) -> Option<El> {
    let (tempo, bars) = unsent(s, change);
    if !tempo && !bars {
        return None;
    }
    let ink = if crate::waveform::light() { Color::WHITE } else { oklch(0.2, 0.02, 165.0) };
    let b = row()
        .key("deck-ramp-set")
        .h(PAD.1)
        .px(7.0)
        .radius(5.0)
        .center()
        .role("button")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .fill(tempo_colour())
        .label("Set the tempo change to what's typed")
        .help("Set the tempo change to what's typed · Return")
        .child(text("SET").font(k.ty.small_medium).color(ink));
    Some(k.interactive(b).on_press(move |s: &mut App| {
        // A new change takes its bars along with its tempo; an existing one sends each box that
        // changed, the tempo first.
        let change = s.grid_edit.as_ref().and_then(crate::grid_edit::GridEdit::ramp_change);
        let (tempo, bars) = unsent(s, change);
        // Setting the tempo fills both boxes from the grid again, so the bars typed are kept.
        let typed_bars = s.ramp_bars.clone();
        if tempo {
            s.set_ramp_tempo();
        }
        if bars && change.is_some() {
            s.ramp_bars = typed_bars;
            s.set_ramp_bars();
        }
    }))
}

const VOLUME_W: f32 = 72.0;

/// The volume: a speaker button that mutes, and a slider you can click or drag anywhere along.
fn volume(s: &App, width: f32, k: &Kit) -> El {
    let c = &k.c;
    let (v, muted) = (s.player.volume.0, s.player.muted);
    let speaker = IconButton::new(if muted || v == 0.0 { &icons::SPEAKER_MUTED } else { &icons::SPEAKER })
        .variant(IconButtonVariant::GhostMuted)
        .label(if muted { "Unmute" } else { "Mute" })
        .help(if muted { "Unmute" } else { "Mute" })
        .on_press(|s: &mut App| s.player.toggle_mute())
        .build(k)
        .key("deck-mute");
    // A thin track, filled up to the knob. Muted, it shows empty but keeps its place.
    let x = if muted { 0.0 } else { v * VOLUME_W };
    let percent = (v * 100.0).round();
    let slider = el()
        .key("deck-volume")
        .size(VOLUME_W, 16.0)
        .cursor(rune::Cursor::Pointer)
        .role("slider")
        .label(format!("Volume {percent}%"))
        .help(format!("Volume {percent}%"))
        .child(el().absolute(0.0, 7.0).size(VOLUME_W, 2.0).radius(1.0).fill(c.border_base).inert())
        .child(el().absolute(0.0, 7.0).size(x, 2.0).radius(1.0).fill(c.text_muted).inert())
        .child(el().absolute(x - 5.0, 3.0).size(6.0, 12.0).offset(2.0, -1.0).radius(1.0).fill(c.text_base).inert())
        .on_drag(|s: &mut App, d: &mut Drag, _tx: &mut Tx| {
            if d.w > 0.0 {
                s.player.set_volume(d.x / d.w);
            }
        });
    row().gap(2.0).center_y().child(speaker).children((width >= SMALLEST_W).then_some(slider))
}

fn pad(slot: usize, cue: Option<rbl_index::Cue>, total_ms: f64, w: f32, k: &Kit) -> El {
    let c = &k.c;
    let letter = char::from(b'A' + slot as u8).to_string();
    let ink = cue_colour(slot);
    let slot8 = slot as u8;
    let base = row().key(format!("deck-pad-{letter}")).size(w, PAD.1).radius(2.0).center().cursor(rune::Cursor::Pointer).focusable(true).role("button");
    let at = |ms: u32| library::duration(ms / 1000);
    let pad = match cue {
        Some(cue) => base
            .fill(c.layer_03)
            .border_sides([2.0, 0.0, 0.0, 0.0], ink)
            .label(format!("Hot cue {letter} at {}", at(cue.position_ms)))
            .help(format!("Jump to hot cue {letter} · {} · press {} · Shift-click to delete", at(cue.position_ms), slot + 1))
            .child(text(letter).font(k.ty.small_medium).color(c.text_base)),
        None => base
            .border(1.0, c.border_muted)
            .label(format!("Set hot cue {letter}"))
            .help(format!("Set hot cue {letter} at the playhead · press {}", slot + 1))
            .child(text(letter).font(k.ty.small_medium).color(c.text_faint)),
    };
    let _ = total_ms;
    k.interactive(pad)
        // Shift is the delete modifier, as on a controller's pads. On an empty pad it does nothing.
        .on_press(move |s: &mut App, tx: &mut Tx| if tx.mods().shift { s.delete_hot_cue(slot8) } else { s.hot_cue(slot8, tx) })
        .on_secondary_press(move |s: &mut App, press, _: &mut Tx| crate::ui::menus::cue_menu(s, slot8, press))
}

fn wave(s: &App, cues: &[Option<rbl_index::Cue>; 8], memory: &[rbl_index::Cue], total_ms: f64, view_w: f32, k: &Kit) -> El {
    let Head { line: head, played } = head(s, "deck-wave", total_ms, view_w, WAVE_H, 2.0);
    let mut strip = el().key("deck-wave").instant_changes().w_full().h(WAVE_H).radius(k.radius.md).fill(screen()).clip_rounded(k.radius.md).cursor(rune::Cursor::Pointer);
    if let Some(w) = &s.deck_wave {
        strip = strip.child(el().w_full().h_full().pixels(&w.pixels));
    }
    if total_ms > 0.0 {
        // Built again only when the grid changes: a new track, or an edit, which always moves
        // the first or last beat.
        let beats = s.deck_beats();
        let id = s.player.track.clone().unwrap_or_default();
        let ends = (beats.first().map(|b| b.time_ms), beats.last().map(|b| b.time_ms));
        strip = strip.child(rune::memo("deck-grid", (id, beats.len(), ends, total_ms.to_bits()), || grid(beats, total_ms).w_full().h_full().absolute(0.0, 0.0).inert()));
    }
    strip = strip.child(el().key("deck-played").absolute(0.0, 0.0).h_full().w(0.0).fill(screen().alpha(0.55)).live_rect(&played).inert());
    // Hot cue markers: a hairline and a lettered flag in the cue's colour.
    if total_ms > 0.0 {
        for (slot, cue) in cues.iter().enumerate() {
            let Some(cue) = cue else { continue };
            let x = (f64::from(cue.position_ms) / total_ms).clamp(0.0, 1.0) as f32;
            let ink = cue_colour(slot);
            let letter = char::from(b'A' + slot as u8).to_string();
            let flag = row().size(12.0, 12.0).radius(2.0).fill(ink).center().child(text(letter).font(rune::TextStyle { size: 9.0, ..k.ty.small_medium }).color(oklch(0.2, 0.02, 0.0)));
            strip = strip.child(
                el().key(format!("deck-cue-{slot}"))
                    .absolute(0.0, 0.0)
                    .h_full()
                    .w_frac(x)
                    .inert()
                    .child(el().pin(None, Some(0.0), Some(-0.5), Some(0.0)).w(1.0).fill(ink.alpha(0.85)))
                    .child(el().pin(None, Some(3.0), Some(-6.0), None).child(flag)),
            );
        }
        // Memory cues: a red line and a triangle at the top. The triangle can be clicked to
        // jump there, or right-clicked to delete it; the line lets clicks through to the waveform.
        for (i, &cue) in memory.iter().enumerate() {
            let x = (f64::from(cue.position_ms) / total_ms).clamp(0.0, 1.0) as f32 * view_w;
            strip = strip
                .child(el().key(format!("deck-mem-line-{i}")).absolute(x - 0.5, 0.0).size(1.0, WAVE_H).fill(memory_colour().alpha(0.7)).inert())
                .child(
                    el().key(format!("deck-mem-{i}"))
                        .absolute(x - 5.0, 0.0)
                        .child(memory_mark())
                        .role("button")
                        .label(format!("Memory cue at {}", library::duration(cue.position_ms / 1000)))
                        .help(format!("Memory cue at {} · right-click to delete", library::duration(cue.position_ms / 1000)))
                        .on_press(move |s: &mut App| s.jump_to(cue.position_ms))
                        .on_secondary_press(move |s: &mut App, press, _: &mut Tx| {
                            if let Some(row) = s.deck_row() {
                                crate::ui::menus::memory_cue_menu(s, row, cue, press);
                            }
                        }),
                );
        }
    }
    strip = strip.child(el().key("deck-head").absolute(0.0, 0.0).size(2.0, WAVE_H).fill(screen_ink()).live_rect(&head).inert());
    strip.on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| {
        if d.w <= 0.0 {
            return;
        }
        let at = s.snap_frac(f64::from((d.x / d.w).clamp(0.0, 1.0)));
        match (d.phase, s.player.track.clone()) {
            (Phase::Down, Some(id)) if !s.player.playing => s.play_track(&id, Some(at), tx),
            _ => s.player.seek(at),
        }
    })
}

/// The beat grid over the whole track: a faint line at every bar and a brighter one every four
/// bars, where phrases usually turn. Drawn as one shape, so a long track costs one element.
fn grid(beats: &[rbl_anlz::Beat], total_ms: f64) -> El {
    const W: f32 = 2000.0;
    const H: f32 = 64.0;
    let mut shape = rune::Shape::new();
    let mut bar = 0;
    for b in beats.iter().filter(|b| b.beat_number == 1) {
        bar += 1;
        let x = (f64::from(b.time_ms) / total_ms) as f32 * W;
        let phrase = bar % 4 == 1;
        let ink = screen_ink().alpha(if phrase { 0.32 } else { 0.12 });
        shape = shape.line([x, 0.0], [x, H], if phrase { 1.4 } else { 1.0 }, rune::LineCap::Butt, ink);
    }
    rune::canvas(shape.view_box(W, H))
}

const ZOOM_H: f32 = 124.0;

/// The zoomed waveform: a few seconds either side of the playhead, which stays in the middle
/// while the track moves under it. Every beat has a line, every bar its number, so a cue can
/// be put exactly on a beat. Dragging moves the track; with quantise on, it lands on a beat.
fn zoomed(s: &App, cues: &[Option<rbl_index::Cue>; 8], memory: &[rbl_index::Cue], total_ms: f64, view_w: f32, k: &Kit) -> El {
    let c = &k.c;
    let mut strip = el().key("deck-zoom").instant_changes().w_full().h(ZOOM_H).radius(k.radius.md).fill(screen()).clip_rounded(k.radius.md).cursor(rune::Cursor::Grab);
    let pps = view_w / s.zoom_secs as f32;
    // Everything that moves sits on one layer, laid out around the anchor and slid left by the
    // renderer as the track plays. It covers the view plus the whole glide.
    let pos_s = (s.player.anchor.pos * total_ms / 1000.0) as f32;
    let ahead = glide_secs(s, total_ms) as f32;
    let centre = view_w / 2.0;
    let x_of = |secs: f32| centre + (secs - pos_s) * pps;
    let reach = view_w + ahead * pps;
    let mut world = el().key("deck-zoom-world").absolute(0.0, 0.0).size(view_w, ZOOM_H).live_offset(&slide(s, total_ms, view_w)).inert();
    let detail = s.deck_wave.as_ref().filter(|w| s.player.is_on(&w.id)).and_then(|w| w.detail.as_ref());
    if let Some(d) = detail {
        let per = crate::waveform::DETAIL_PER_SEC as f32;
        for (i, tile) in d.tiles.iter().enumerate() {
            let first = i * crate::waveform::TILE;
            let n = crate::waveform::TILE.min(d.cols - first);
            let left = x_of(first as f32 / per);
            let w = n as f32 / per * pps;
            if left + w < 0.0 || left > reach {
                continue;
            }
            world = world.child(el().key(format!("deck-zoom-tile-{i}")).absolute(left, 0.0).w(w).h_full().pixels(tile));
        }
    } else {
        strip = strip.child(
            row().w_full().h_full().center().inert().child(text(if total_ms > 0.0 { "Analyse this track to zoom in on it" } else { "" }).font(k.ty.small).color(screen_ink().alpha(0.5))),
        );
    }
    // The grid: a line per beat, brighter on the bar, with bar numbers along the top.
    let half = s.zoom_secs as f32 / 2.0 + 0.5;
    let beats = s.deck_beats();
    let from = beats.partition_point(|b| (b.time_ms as f32) / 1000.0 < pos_s - half);
    let mut bar = beats[..from].iter().filter(|b| b.beat_number == 1).count();
    let every = if pps * 2.0 < 40.0 { 4 } else { 1 };
    for (i, b) in beats[from..].iter().enumerate() {
        let t = b.time_ms as f32 / 1000.0;
        if t > pos_s + half + ahead {
            break;
        }
        let x = x_of(t);
        let key = format!("deck-zoom-beat-{}", from + i);
        if b.beat_number == 1 {
            bar += 1;
            world = world.child(el().key(key).absolute(x - 0.75, 0.0).size(1.5, ZOOM_H).fill(screen_ink().alpha(0.55)));
            if (bar - 1) % every == 0 {
                world = world.child(text(bar.to_string()).key(format!("deck-zoom-bar-{bar}")).font(rune::TextStyle { size: 10.0, ..k.ty.small_medium.features("'tnum' 1") }).color(screen_ink().alpha(0.7)).absolute(x + 4.0, 3.0));
            }
        } else if pps * 0.25 > 6.0 {
            // Beats only once they're far enough apart to read.
            world = world.child(el().key(key).absolute(x - 0.5, 0.0).size(1.0, ZOOM_H).fill(screen_ink().alpha(0.2)));
        }
    }
    world = tempo_changes(world, beats, s.deck_runs(), &x_of, reach, k);
    // Hot cues: a full-height line and a lettered flag.
    for (slot, cue) in cues.iter().enumerate() {
        let Some(cue) = cue else { continue };
        let x = x_of(cue.position_ms as f32 / 1000.0);
        if !(-20.0..reach + 20.0).contains(&x) {
            continue;
        }
        let ink = cue_colour(slot);
        let letter = char::from(b'A' + slot as u8).to_string();
        world = world
            .child(el().key(format!("deck-zoom-cue-{slot}")).absolute(x - 1.0, 0.0).w(2.0).h_full().fill(ink))
            .child(row().key(format!("deck-zoom-flag-{slot}")).absolute(x + 1.0, ZOOM_H - 18.0).size(14.0, 14.0).radius(2.0).fill(ink).center().child(text(letter).font(rune::TextStyle { size: 10.0, ..k.ty.small_medium }).color(oklch(0.2, 0.02, 0.0))));
    }
    // Memory cues: a red line and a triangle at the top, as in rekordbox.
    for (i, cue) in memory.iter().enumerate() {
        let x = x_of(cue.position_ms as f32 / 1000.0);
        if !(-20.0..reach + 20.0).contains(&x) {
            continue;
        }
        world = world
            .child(el().key(format!("deck-zoom-mem-{i}")).absolute(x - 0.75, 0.0).w(1.5).h_full().fill(memory_colour().alpha(0.85)))
            .child(memory_mark().key(format!("deck-zoom-mem-mark-{i}")).absolute(x - 5.0, 0.0));
    }
    // The pinned beat, which stretching holds still: a dot at the foot of its line.
    let edit = s.grid_edit.as_ref().filter(|_| s.grid_editing());
    if let Some(pin) = edit.and_then(|g| g.pivot_ms) {
        let x = x_of(pin as f32 / 1000.0);
        world = world.child(el().key("deck-zoom-pin").absolute(x - 4.0, ZOOM_H - 10.0).size(8.0, 8.0).radius(4.0).fill(c.icon_accent));
    }
    if let Some(g) = edit.filter(|g| g.ramp.is_some()) {
        world = open_change(world, g, &x_of, c.icon_accent);
    }
    strip = strip.child(world);
    if let Some(g) = edit {
        let mut bar = row()
            .key("deck-zoom-grid-bar")
            .absolute(4.0, ZOOM_H - 26.0)
            // A fixed height, so the text doesn't move when Revert appears beside it.
            .h(22.0)
            .gap(6.0)
            .px(6.0)
            .py(2.0)
            .radius(2.0)
            .center_y()
            .fill(screen())
            .child(
                text(match g.ramp.as_ref().map(|_| g.ramp_change()) {
                    None => format!("Drag to slide · {STRETCH_KEY}-drag to stretch"),
                    Some(None) => "Type the tempo it changes to, and the bars it takes".to_owned(),
                    Some(Some(_)) => "Drag the end to where the new tempo settles".to_owned(),
                })
                .font(k.ty.small)
                .color(screen_ink().alpha(0.7)),
            );
        if g.changed() {
            bar = bar.child(
                row()
                    .key("deck-zoom-revert")
                    .h(18.0)
                    .px(6.0)
                    .radius(2.0)
                    .center()
                    .fill(screen_ink().alpha(0.08))
                    .hover(screen_ink().alpha(0.16))
                    .cursor(rune::Cursor::Pointer)
                    .role("button")
                    .label("Revert to the saved grid")
                    .help("Revert to the saved grid")
                    .child(text("Revert").font(k.ty.small_medium).color(screen_ink().alpha(0.85)))
                    .on_press(|s: &mut App| s.revert_grid()),
            );
        }
        strip = strip.child(bar);
    }
    // The playhead, fixed in the middle.
    strip = strip
        .child(el().key("deck-zoom-head").absolute(centre - 1.0, 0.0).w(2.0).h_full().fill(c.danger.icon).inert())
        .child(el().key("deck-zoom-head-cap").absolute(centre - 5.0, 0.0).size(10.0, 4.0).radius(1.0).fill(c.danger.icon).inert());
    // Zoom buttons, top right.
    let zoom_btn = |label: &'static str, step: i32, key: &'static str, help: &'static str| {
        row()
            .key(key)
            .size(22.0, 18.0)
            .radius(2.0)
            .center()
            .fill(screen_ink().alpha(0.08))
            .hover(screen_ink().alpha(0.16))
            .cursor(rune::Cursor::Pointer)
            .role("button")
            .label(help)
            .help(help)
            .child(text(label).font(k.ty.small_medium).color(screen_ink().alpha(0.85)))
            .on_press(move |s: &mut App| s.zoom(step))
    };
    strip = strip.child(
        row()
            .key("deck-zoom-buttons")
            .absolute(view_w - 60.0, 2.0)
            .gap(4.0)
            .px(2.0)
            .py(2.0)
            .radius(2.0)
            // Solid, so bar numbers scrolling past don't show through.
            .fill(screen())
            .child(zoom_btn("−", 1, "deck-zoom-out", "Zoom out · - (Shift = resets)"))
            .child(zoom_btn("+", -1, "deck-zoom-in", "Zoom in · = (Shift = resets)")),
    );
    strip.on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
        let Some(total) = s.deck_duration_ms().filter(|t| *t > 0.0) else { return };
        let pps = d.w / s.zoom_secs as f32;
        // With Grid on, the drag moves the grid, not the track. The time under the pointer is
        // worked out afresh each step, so it holds while the track plays.
        if s.grid_editing() {
            let at_ms = s.player.now() * total + f64::from((d.x - d.w / 2.0) / pps.max(1.0)) * 1000.0;
            s.grid_drag(d.phase, at_ms, f64::from(1000.0 / pps.max(1.0)), tx.mods().alt, d.cancelled());
            return;
        }
        match d.phase {
            Phase::Down => d.data = (s.player.now() * total / 1000.0) as f32,
            _ => {
                let secs = f64::from(d.data - d.dx / pps.max(1.0));
                let mut at = (secs * 1000.0 / total).clamp(0.0, 1.0);
                if matches!(d.phase, Phase::Up) {
                    at = s.snap_frac(at);
                }
                s.player.seek(at);
            }
        }
    })
}

/// The tempo change open for editing, on the zoomed waveform's moving layer: its start, and its
/// end with a grip to drag. A new one with no tempo yet has only its start.
fn open_change(world: El, g: &crate::grid_edit::GridEdit, x_of: &dyn Fn(f32) -> f32, ink: Color) -> El {
    let x = |ms: f64| x_of(ms as f32 / 1000.0);
    let line = |key: &'static str, x: f32| el().key(key).absolute(x - 1.0, 0.0).size(2.0, ZOOM_H).fill(ink);
    let Some(change) = g.ramp_change() else {
        return world.child(line("deck-ramp-start", x(g.ramp.as_ref().map_or(0.0, |r| r.start_ms))));
    };
    let (x0, x1) = (x(f64::from(g.beats[change.start].time_ms)), x(f64::from(g.beats[change.end].time_ms)));
    let grip = el().key("deck-ramp-grip").absolute(x1 - 4.0, ZOOM_H / 2.0 - 14.0).size(8.0, 28.0).radius(2.0).border(1.5, ink).fill(screen());
    world.child(line("deck-ramp-start", x0)).child(line("deck-ramp-end", x1)).child(grip)
}

/// Marks the grid's tempo changes on the zoomed waveform's moving layer: a tint across one that
/// takes a few beats, a line at one that's instant, and the tempos either side, like "120.00 →
/// 128.00". `reach` is how far right the layer is drawn.
fn tempo_changes(mut world: El, beats: &[rbl_anlz::Beat], runs: &[crate::grid_map::Run], x_of: &dyn Fn(f32) -> f32, reach: f32, k: &Kit) -> El {
    let ink = tempo_colour();
    let x_at = |i: usize| x_of(beats[i.min(beats.len() - 1)].time_ms as f32 / 1000.0);
    let style = rune::TextStyle { size: 10.0, ..k.ty.small_medium.features("'tnum' 1") };
    for (i, run) in runs.iter().enumerate() {
        let key = format!("deck-zoom-tempo-{i}");
        let (x0, x1, (from, to)) = if !run.steady {
            // It runs from the first beat whose gap is off the old tempo to the first at the new one.
            (x_at(run.beats.start), x_at(run.beats.end), run.tempos(beats))
        } else if i > 0 && runs[i - 1].steady {
            let x = x_at(run.beats.start);
            (x, x, (runs[i - 1].tempos(beats).0, run.tempos(beats).0))
        } else {
            continue;
        };
        if x1 < -120.0 || x0 > reach {
            continue;
        }
        if x1 > x0 {
            world = world
                .child(el().key(format!("{key}-tint")).absolute(x0, 0.0).size(x1 - x0, ZOOM_H).fill(ink.alpha(0.14)))
                .child(el().key(format!("{key}-start")).absolute(x0 - 0.5, 0.0).size(1.0, ZOOM_H).fill(ink.alpha(0.6)))
                .child(el().key(format!("{key}-end")).absolute(x1 - 0.5, 0.0).size(1.0, ZOOM_H).fill(ink.alpha(0.6)));
        } else {
            world = world.child(el().key(format!("{key}-line")).absolute(x0 - 1.0, 0.0).size(2.0, ZOOM_H).fill(ink.alpha(0.9)));
        }
        let label = row()
            .key(format!("{key}-label"))
            .absolute(x0 + 5.0, 16.0)
            .px(3.0)
            .radius(2.0)
            .fill(screen().alpha(0.75))
            .child(text(format!("{from:.2} → {to:.2}")).font(style).color(ink));
        world = world.child(label);
    }
    world
}
