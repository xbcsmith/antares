// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The editors sidebar.
//!
//! The sidebar is the left-hand navigation panel of the Campaign Builder. It is
//! laid out in three parts:
//!
//! 1. A fixed "Editors" heading.
//! 2. A vertically scrollable list with one entry per [`EditorTab`], so every
//!    editor stays reachable at small window sizes.
//! 3. A footer pinned to the bottom with the version labels and the logo. The
//!    footer is registered every frame; only the logo is omitted when the
//!    sidebar is shorter than [`SIDEBAR_LOGO_MIN_HEIGHT`].

use eframe::egui;

use crate::logging::{category, Logger};
use crate::EditorTab;

/// Fixed width of the editors sidebar, in points.
///
/// # Examples
///
/// ```
/// assert!(campaign_builder::editor_sidebar::SIDEBAR_WIDTH > 0.0);
/// ```
pub const SIDEBAR_WIDTH: f32 = 150.0;

/// Minimum sidebar content height, in points, at which the logo is drawn.
///
/// The logo is square and fills the sidebar width, so together with the version
/// labels the footer is a little over 200 points tall, and the heading takes
/// roughly another 35. At 600 points the tab list therefore still receives more
/// than half of the sidebar. Below that the logo is omitted so the tab list
/// keeps the space: at the minimum window size (800 x 600) the logo is hidden,
/// and at the default window height (720) it is shown.
///
/// # Examples
///
/// ```
/// use campaign_builder::editor_sidebar::{logo_visible, SIDEBAR_LOGO_MIN_HEIGHT};
///
/// assert!(logo_visible(SIDEBAR_LOGO_MIN_HEIGHT));
/// assert!(!logo_visible(SIDEBAR_LOGO_MIN_HEIGHT - 1.0));
/// ```
pub const SIDEBAR_LOGO_MIN_HEIGHT: f32 = 600.0;

/// Every editor tab, in the order the sidebar lists them.
///
/// This is the single source of truth for the sidebar's contents.
///
/// # Examples
///
/// ```
/// use campaign_builder::editor_sidebar::SIDEBAR_TABS;
/// use campaign_builder::EditorTab;
///
/// assert_eq!(SIDEBAR_TABS.first(), Some(&EditorTab::Metadata));
/// assert!(SIDEBAR_TABS.contains(&EditorTab::Validation));
/// ```
pub const SIDEBAR_TABS: [EditorTab; 26] = [
    EditorTab::Metadata,
    EditorTab::Config,
    EditorTab::Audio,
    EditorTab::Items,
    EditorTab::Spells,
    EditorTab::Conditions,
    EditorTab::Monsters,
    EditorTab::Creatures,
    EditorTab::Furniture,
    EditorTab::Landscape,
    EditorTab::Terrain,
    EditorTab::Objects,
    EditorTab::Importer,
    EditorTab::Maps,
    EditorTab::Quests,
    EditorTab::Classes,
    EditorTab::Levels,
    EditorTab::Races,
    EditorTab::Characters,
    EditorTab::Dialogues,
    EditorTab::NPCs,
    EditorTab::Proficiencies,
    EditorTab::Skills,
    EditorTab::StockTemplates,
    EditorTab::Assets,
    EditorTab::Validation,
];

/// Layout facts about one rendered frame of the sidebar.
///
/// # Examples
///
/// ```
/// use campaign_builder::editor_sidebar::{show_editor_sidebar, SidebarOutput};
/// use campaign_builder::logging::Logger;
/// use campaign_builder::EditorTab;
/// use eframe::egui;
///
/// let ctx = egui::Context::default();
/// let mut active_tab = EditorTab::Metadata;
/// let mut logger = Logger::default();
/// let mut logo = None;
/// let mut output: Option<SidebarOutput> = None;
/// let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
///     output = Some(show_editor_sidebar(ui, &mut active_tab, &mut logger, &mut logo));
/// });
///
/// assert!(output.is_some_and(|o| o.entry_rects.len() == 26));
/// ```
#[derive(Debug, Clone)]
pub struct SidebarOutput {
    /// Height available to the sidebar's content, in points.
    pub sidebar_height: f32,
    /// Whether the logo was drawn in the footer.
    pub logo_shown: bool,
    /// Screen rectangle of the tab list's scroll viewport.
    pub tab_viewport: egui::Rect,
    /// Full height of the tab list's content, including any scrolled-off part.
    pub tab_content_height: f32,
    /// Screen rectangle of every tab entry, in [`SIDEBAR_TABS`] order.
    pub entry_rects: Vec<(EditorTab, egui::Rect)>,
}

/// Returns whether the logo fits in a sidebar of the given content height.
///
/// # Arguments
///
/// * `sidebar_height` - Height available to the sidebar's content, in points
///
/// # Examples
///
/// ```
/// use campaign_builder::editor_sidebar::logo_visible;
///
/// assert!(logo_visible(900.0));
/// assert!(!logo_visible(300.0));
/// ```
pub fn logo_visible(sidebar_height: f32) -> bool {
    sidebar_height >= SIDEBAR_LOGO_MIN_HEIGHT
}

/// Renders the editors sidebar as a left panel of `ui`.
///
/// Clicking an entry makes it the active tab, logs the change and requests a
/// repaint.
///
/// # Arguments
///
/// * `ui` - The root UI the sidebar panel is added to
/// * `active_tab` - The currently selected editor, updated on click
/// * `logger` - Receives a debug message when the tab changes
/// * `logo_texture` - Cache for the logo texture, filled the first time the
///   logo is drawn
///
/// # Returns
///
/// Returns a [`SidebarOutput`] describing the layout of this frame.
///
/// # Examples
///
/// ```
/// use campaign_builder::editor_sidebar::show_editor_sidebar;
/// use campaign_builder::logging::Logger;
/// use campaign_builder::EditorTab;
/// use eframe::egui;
///
/// let ctx = egui::Context::default();
/// let mut active_tab = EditorTab::Metadata;
/// let mut logger = Logger::default();
/// let mut logo = None;
/// let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
///     show_editor_sidebar(ui, &mut active_tab, &mut logger, &mut logo);
/// });
///
/// assert_eq!(active_tab, EditorTab::Metadata);
/// ```
pub fn show_editor_sidebar(
    ui: &mut egui::Ui,
    active_tab: &mut EditorTab,
    logger: &mut Logger,
    logo_texture: &mut Option<egui::TextureHandle>,
) -> SidebarOutput {
    egui::Panel::left("tab_panel")
        .resizable(false)
        .exact_size(SIDEBAR_WIDTH)
        .show(ui, |ui| {
            let sidebar_height = ui.available_height();
            let logo_shown = logo_visible(sidebar_height);

            ui.heading("Editors");
            ui.separator();

            // Registered before the tab list so the list gets exactly the
            // height that remains above the footer.
            egui::Panel::bottom("editor_sidebar_footer")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| show_footer(ui, logo_shown, logo_texture));

            let mut entry_rects = Vec::with_capacity(SIDEBAR_TABS.len());
            let scroll = egui::ScrollArea::vertical()
                .id_salt("editor_sidebar_scroll")
                .auto_shrink([true, false])
                .show(ui, |ui| {
                    for tab in SIDEBAR_TABS {
                        ui.push_id(tab.name(), |ui| {
                            let response = ui.selectable_label(*active_tab == tab, tab.name());
                            entry_rects.push((tab, response.rect));
                            if response.clicked() {
                                let previous_tab = *active_tab;
                                *active_tab = tab;
                                logger.debug(
                                    category::EDITOR,
                                    &format!(
                                        "Tab changed: {} -> {}",
                                        previous_tab.name(),
                                        tab.name()
                                    ),
                                );
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });

            SidebarOutput {
                sidebar_height,
                logo_shown,
                tab_viewport: scroll.inner_rect,
                tab_content_height: scroll.content_size.y,
                entry_rects,
            }
        })
        .inner
}

/// Renders the version labels and, if `show_logo` is set, the logo.
fn show_footer(ui: &mut egui::Ui, show_logo: bool, logo_texture: &mut Option<egui::TextureHandle>) {
    ui.separator();
    ui.label("Antares RPG");
    ui.label("Campaign Builder");
    ui.label("Foundation v0.2.0");

    if !show_logo {
        return;
    }

    // Decoded and uploaded on first use, then reused every subsequent frame.
    let ctx = ui.ctx().clone();
    let texture = logo_texture.get_or_insert_with(|| load_logo_texture(&ctx));

    // Fill the sidebar width; the image is square so the aspect ratio holds.
    let available_width = ui.available_width();
    let logo_size = egui::vec2(available_width, available_width);
    ui.vertical_centered(|ui| {
        ui.add(
            egui::Image::new(egui::load::SizedTexture::new(texture.id(), logo_size))
                .maintain_aspect_ratio(true),
        );
    });
}

/// Decodes the embedded logo and uploads it as a texture.
fn load_logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let logo_bytes: &[u8] = include_bytes!("../assets/antares_logo.png");
    // The logo is embedded at compile time via include_bytes!, so it is always
    // a valid PNG and decoding cannot fail.
    #[allow(clippy::expect_used)]
    let img = image::load_from_memory(logo_bytes).expect("antares_logo.png is a valid PNG");
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let pixels: Vec<egui::Color32> = rgba
        .pixels()
        .map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
        .collect();
    ctx.load_texture(
        "antares_logo",
        egui::ColorImage::new([w as usize, h as usize], pixels),
        egui::TextureOptions::LINEAR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Headless sidebar under a top menu bar, as in the application.
    struct Harness {
        ctx: egui::Context,
        screen: egui::Rect,
        active_tab: EditorTab,
        logger: Logger,
        logo: Option<egui::TextureHandle>,
    }

    impl Harness {
        fn new(width: f32, height: f32) -> Self {
            Self {
                ctx: egui::Context::default(),
                screen: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height)),
                active_tab: EditorTab::Metadata,
                logger: Logger::default(),
                logo: None,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> SidebarOutput {
            let input = egui::RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            };
            let mut output = None;
            let _ = self.ctx.run_ui(input, |ui| {
                egui::Panel::top("menu_bar").show(ui, |ui| {
                    ui.label("File");
                });
                output = Some(show_editor_sidebar(
                    ui,
                    &mut self.active_tab,
                    &mut self.logger,
                    &mut self.logo,
                ));
            });
            output.expect("sidebar is rendered every frame")
        }

        /// Runs enough idle frames for panel sizes and scrolling to settle.
        fn settle(&mut self) -> SidebarOutput {
            for _ in 0..60 {
                self.frame(Vec::new());
            }
            self.frame(Vec::new())
        }

        fn click(&mut self, pos: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
        }

        fn scroll_to_bottom(&mut self, over: egui::Pos2) -> SidebarOutput {
            self.frame(vec![egui::Event::PointerMoved(over)]);
            self.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -10_000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.settle()
        }

        /// Clicks every entry lying wholly inside the viewport and records the
        /// tabs that became active.
        fn click_visible_entries(
            &mut self,
            layout: &SidebarOutput,
            reached: &mut HashSet<&'static str>,
        ) {
            for (index, (tab, rect)) in layout.entry_rects.iter().enumerate() {
                if !layout.tab_viewport.contains_rect(*rect) {
                    continue;
                }
                self.active_tab = SIDEBAR_TABS[(index + 1) % SIDEBAR_TABS.len()];
                self.click(rect.center());
                if self.active_tab == *tab {
                    reached.insert(SIDEBAR_NAMES[index]);
                }
            }
        }
    }

    const SIDEBAR_NAMES: [&str; SIDEBAR_TABS.len()] = [
        "Metadata",
        "Config",
        "Audio",
        "Items",
        "Spells",
        "Conditions",
        "Monsters",
        "Creatures",
        "Furniture",
        "Landscape",
        "Terrain",
        "Objects",
        "Importer",
        "Maps",
        "Quests",
        "Classes",
        "Levels",
        "Races",
        "Characters",
        "Dialogues",
        "NPCs",
        "Proficiencies",
        "Skills",
        "Stock Templates",
        "Assets",
        "Validation",
    ];

    #[test]
    fn test_sidebar_tabs_list_every_editor_once_in_order() {
        let names: Vec<&str> = SIDEBAR_TABS.iter().map(|tab| tab.name()).collect();
        assert_eq!(names, SIDEBAR_NAMES);
        for (index, tab) in SIDEBAR_TABS.iter().enumerate() {
            assert_eq!(*tab as usize, index);
        }
    }

    #[test]
    fn test_sidebar_at_800_by_600_scrolls_to_every_editor() {
        let mut harness = Harness::new(800.0, 600.0);
        let top = harness.settle();

        assert!(
            harness.screen.contains_rect(top.tab_viewport),
            "viewport {:?} must stay on screen",
            top.tab_viewport
        );
        assert!(
            top.tab_content_height > top.tab_viewport.height(),
            "content {} must exceed viewport {}",
            top.tab_content_height,
            top.tab_viewport.height()
        );
        let last = top.entry_rects[SIDEBAR_TABS.len() - 1].1;
        assert!(
            !top.tab_viewport.contains_rect(last),
            "the last entry starts scrolled out of view"
        );

        let mut reached = HashSet::new();
        harness.click_visible_entries(&top, &mut reached);
        let bottom = harness.scroll_to_bottom(top.tab_viewport.center());
        assert!(harness.screen.contains_rect(bottom.tab_viewport));
        harness.click_visible_entries(&bottom, &mut reached);

        let unreached: Vec<&str> = SIDEBAR_NAMES
            .iter()
            .copied()
            .filter(|name| !reached.contains(name))
            .collect();
        assert!(unreached.is_empty(), "unreachable editors: {unreached:?}");
    }

    #[test]
    fn test_sidebar_logo_hidden_below_min_height_and_shown_above() {
        assert!(!logo_visible(SIDEBAR_LOGO_MIN_HEIGHT - 1.0));
        assert!(logo_visible(SIDEBAR_LOGO_MIN_HEIGHT));
        assert!(logo_visible(SIDEBAR_LOGO_MIN_HEIGHT + 1.0));

        let mut short = Harness::new(800.0, SIDEBAR_LOGO_MIN_HEIGHT - 20.0);
        let layout = short.settle();
        assert!(layout.sidebar_height < SIDEBAR_LOGO_MIN_HEIGHT);
        assert!(!layout.logo_shown);
        assert!(short.logo.is_none(), "a hidden logo is never uploaded");

        let mut tall = Harness::new(800.0, SIDEBAR_LOGO_MIN_HEIGHT + 100.0);
        let with_logo = tall.settle();
        assert!(with_logo.sidebar_height >= SIDEBAR_LOGO_MIN_HEIGHT);
        assert!(with_logo.logo_shown);
        assert!(tall.logo.is_some());
        assert!(tall.screen.contains_rect(with_logo.tab_viewport));
        assert!(
            with_logo.tab_viewport.height() > with_logo.sidebar_height / 2.0,
            "the tab list keeps most of the sidebar beside the logo"
        );

        // Shrinking the window drops the logo and hands its space to the list.
        tall.screen.max.y = SIDEBAR_LOGO_MIN_HEIGHT - 20.0;
        let shrunk = tall.settle();
        assert!(!shrunk.logo_shown);
        let footer_with_logo = with_logo.sidebar_height - with_logo.tab_viewport.height();
        let footer_without_logo = shrunk.sidebar_height - shrunk.tab_viewport.height();
        assert!(
            footer_without_logo < footer_with_logo - SIDEBAR_WIDTH / 2.0,
            "space outside the list must shrink: {footer_with_logo} -> {footer_without_logo}"
        );
    }
}
