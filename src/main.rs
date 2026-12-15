mod analysis;
mod app;
mod autocue;
mod deck;
mod edits;
mod demo;
mod icloud;
mod import;
mod export;
mod filters;
mod grid_edit;
mod grid_map;
mod scenes;
mod store;
mod structure;
mod jobs;
mod library;
mod metadata;
mod player;
mod ui;
mod update;
mod usb_copy;
mod usb_library;
mod usb_settings;
mod waveform;

use rune::{AppSpec, Chrome};

use app::App;

/// The theme's fonts, plus system faces for scripts Rune's own fallback doesn't reach yet
/// (Tibetan, Yi), which DJ libraries are fond of in decorative titles.
fn fonts() -> &'static [&'static [u8]] {
    let mut all: Vec<&'static [u8]> = rune_theme_opencode::FONTS.to_vec();
    for path in ["/System/Library/Fonts/Supplemental/Kailasa.ttc", "/System/Library/Fonts/Supplemental/NotoSansYi-Regular.ttf"] {
        if let Ok(bytes) = std::fs::read(path) {
            all.push(Box::leak(bytes.into_boxed_slice()));
        }
    }
    Box::leak(all.into_boxed_slice())
}

fn main() {
    // Without this, reading an iCloud-only song from a Terminal launch fails with EDEADLK.
    if let Err(e) = icloud::allow_downloads() {
        eprintln!("sleeve: couldn't turn on iCloud downloads: {e}");
    }
    rune::prewarm_gpu();
    let spec = AppSpec {
        fonts: fonts(),
        families: rune_theme_opencode::FAMILIES,
        setup: Some(|s: &mut App, w| s.setup(w)),
        poll: Some(|s: &mut App, clock, tx| s.poll(clock, tx)),
        on_key: Some(ui::on_key),
        min_size: Some((820.0, 520.0)),
        scenes: &[("selected", scenes::selected), ("busy", scenes::busy), ("playing", scenes::playing), ("failed", scenes::failed), ("glyphs", scenes::glyphs), ("activity", scenes::activity), ("collapsed", scenes::collapsed), ("log", scenes::log), ("renaming", scenes::renaming), ("confirm", scenes::confirm), ("analyse-menu", scenes::analyse_menu), ("track-menu", scenes::track_menu), ("usb", scenes::usb), ("usb-changed", scenes::usb_changed), ("usb-songs", scenes::usb_songs), ("usb-playlist", scenes::usb_playlist), ("usb-menu", scenes::usb_menu), ("empty", scenes::empty), ("update-downloading", scenes::update_downloading), ("update-preparing", scenes::update_preparing), ("update-ready", scenes::update_ready), ("update-failed", scenes::update_failed), ("update-manual", scenes::update_manual), ("update-current", scenes::update_current), ("update-collapsed", scenes::update_collapsed), ("update-check-failed", scenes::update_check_failed), ("windows-titlebar", scenes::windows_titlebar), ("windows-menu", scenes::windows_menu), ("windows-collapsed", scenes::windows_collapsed), ("windows-no-inspector", scenes::windows_no_inspector), ("tempo-change", scenes::tempo_change), ("tempo-new", scenes::tempo_new), ("tempo-edit", scenes::tempo_edit)],
        ..AppSpec::new("Sleeve", (1280.0, 800.0), App::new, ui::view)
    };
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((18.0, 17.0)), drag_regions: true };
    // In the Sleeve menu on a Mac. On Windows it's in the menu in Sleeve's own title bar.
    let check = rune::MenuItem::new("Check for Updates…", |s: &mut App, _| s.update.check_now()).id("check-updates");
    let app = rune::App::new(spec).chrome(chrome).menu_item(check).on_focus(|s: &mut App, focused, _| {
        if focused {
            s.look_again();
        }
    });
    // Windows: no system title bar. Rune draws the caption buttons over the top-right corner, and
    // ui::titlebar places the Sleeve menu where the traffic lights are on a Mac.
    #[cfg(windows)]
    let app = app.titlebar(rune::Titlebar::new(ui::titlebar::HEIGHT));
    app.run();
}
