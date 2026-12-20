// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Shared constants and types for inventory UI systems.
//!
//! This module extracts layout constants and navigation types that are common
//! across the three inventory overlay systems:
//!
//! - [`super::inventory_ui`] — character inventory management
//! - [`super::merchant_inventory_ui`] — merchant buy/sell interface
//! - [`super::container_inventory_ui`] — container take/stash interface
//!
//! Centralising these definitions eliminates duplication and ensures visual
//! consistency across all inventory-related screens.

use bevy_egui::egui;

// ===== Colour constants =====

/// Panel body background colour.
pub(crate) const PANEL_BG_COLOR: egui::Color32 =
    egui::Color32::from_rgba_premultiplied(18, 18, 18, 255);

/// Header background colour.
pub(crate) const HEADER_BG_COLOR: egui::Color32 =
    egui::Color32::from_rgba_premultiplied(35, 35, 35, 255);

/// Slot / row selection highlight colour.
pub(crate) const SELECT_HIGHLIGHT_COLOR: egui::Color32 = egui::Color32::YELLOW;

/// Focused panel border colour.
pub(crate) const FOCUSED_BORDER_COLOR: egui::Color32 = egui::Color32::YELLOW;

/// Unfocused panel border colour.
pub(crate) const UNFOCUSED_BORDER_COLOR: egui::Color32 =
    egui::Color32::from_rgba_premultiplied(80, 80, 80, 255);

/// Action button highlight colour when keyboard focus is on it.
pub(crate) const ACTION_FOCUSED_COLOR: egui::Color32 = egui::Color32::YELLOW;

// ===== Navigation Phase =====

/// The two phases of keyboard inventory navigation.
///
/// The player starts in [`SlotNavigation`](NavigationPhase::SlotNavigation).
/// Pressing Enter while a slot with an item is highlighted advances to
/// [`ActionNavigation`](NavigationPhase::ActionNavigation). Pressing Enter
/// executes the focused action and returns to `SlotNavigation` at slot 0.
/// Pressing Esc cancels and returns to `SlotNavigation` at the previously
/// highlighted slot.
///
/// This enum is shared by all three inventory overlay systems so that each
/// nav-state struct uses the same phase type.
///
/// # Examples
///
/// ```
/// use antares::game::systems::inventory_ui_common::NavigationPhase;
///
/// let phase = NavigationPhase::default();
/// assert!(matches!(phase, NavigationPhase::SlotNavigation));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NavigationPhase {
    /// Arrows navigate the slot grid; Enter enters action mode.
    #[default]
    SlotNavigation,
    /// Left/Right arrows cycle action buttons; Enter executes; Esc cancels.
    ActionNavigation,
}

// ===== Shared hint text =====

/// Keyboard hint shown during [`NavigationPhase::SlotNavigation`] on every
/// split inventory overlay (merchant and container).
///
/// Both the merchant and container screens display exactly this string while
/// the player is navigating slots, so it is centralised here to guarantee the
/// two stay in sync. Each screen keeps its own distinct `ActionNavigation`
/// hint because the available actions differ (Sell/Buy vs. Take/Stash).
pub(crate) const SLOT_NAV_HINT: &str =
    "Tab: switch panel   1-6: change character   ←→↑↓: navigate   Enter: select   Esc: close";

// ===== Shared layout scaffolding =====

/// Render the active-character selector strip shared by the split inventory
/// overlays (merchant and container).
///
/// Draws a `Character:` label followed by one `[n] Name` button per party
/// member, highlighting the active character in yellow. Returns `Some(index)`
/// when the player clicks a party member's button so the caller can switch
/// the active character with the mouse as well as via number keys `1`-`6`.
///
/// # Arguments
///
/// * `ui` - The egui UI to draw into.
/// * `party` - The active party whose members become buttons.
/// * `active_char_idx` - Index of the currently active character (highlighted).
/// * `id_prefix` - Widget-id salt prefix. Each button uses
///   `format!("{id_prefix}_{i}")` so callers must pass a stable, unique prefix
///   (`"merch_char_btn"` for the merchant screen, `"cont_char_btn"` for the
///   container screen) to preserve egui widget identity and keyboard focus.
pub(crate) fn render_character_strip(
    ui: &mut egui::Ui,
    party: &crate::domain::character::Party,
    active_char_idx: usize,
    id_prefix: &str,
) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Character:").strong());
        for (i, member) in party.members.iter().enumerate() {
            ui.push_id(format!("{}_{}", id_prefix, i), |ui| {
                let is_active = i == active_char_idx;
                let label = egui::RichText::new(format!("[{}] {}", i + 1, member.name))
                    .color(if is_active {
                        egui::Color32::YELLOW
                    } else {
                        egui::Color32::LIGHT_GRAY
                    })
                    .small();
                if ui.button(label).clicked() {
                    clicked = Some(i);
                }
            });
        }
    });
    clicked
}

/// Run the two inventory panels side-by-side with 8 px spacing, passing each
/// closure the computed half-width so panels size themselves consistently.
///
/// This reproduces the split-panel scaffold shared by the merchant and
/// container overlays: it reads `ui.available_size()` **before** entering the
/// horizontal layout, derives `half_w = (available.x - 8.0) / 2.0`, sets the
/// inter-panel spacing to 8 px, then invokes `left` and then `right` in that
/// order.
///
/// The panel height is intentionally **not** passed: callers that need it read
/// `ui.available_size().y` immediately before calling `split_panel` (the same
/// UI state this function samples) and capture it in each closure.
///
/// # Arguments
///
/// * `ui` - The egui UI to lay the two panels out in.
/// * `left` - Closure rendering the left panel; receives the child UI and
///   `half_w`.
/// * `right` - Closure rendering the right panel; receives the child UI and
///   `half_w`.
pub(crate) fn split_panel(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui, f32),
    right: impl FnOnce(&mut egui::Ui, f32),
) {
    let available = ui.available_size();
    let half_w = (available.x - 8.0) / 2.0;

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        left(ui, half_w);
        right(ui, half_w);
    });
}

/// Renders a single-line inventory row body with right-aligned action buttons
/// placed before a left-aligned, truncating item label.
///
/// Laying out the right-aligned actions first reserves their exact width so
/// inline buttons (`Equip`, `Use`, `Drop`, `Give`, `Buy`, `Sell`, `Take`,
/// `Stash`) can never overlap item names even in narrow multi-column panels.
///
/// # Arguments
///
/// * `ui` - Parent `Ui` inside a [`crate::game::systems::ui_helpers::selectable_row`].
/// * `prefix` - Optional leading slot/row number (e.g. `" 1."`), rendered dim and small.
/// * `title` - Primary item text (name plus optional count/charge suffix).
/// * `title_color` - Foreground colour for `title`.
/// * `tag` - Optional trailing item-type tag (e.g. `"[Weapon]"`), rendered dim and small.
/// * `add_actions_rtl` - Closure rendering the action controls in right-to-left order.
pub(crate) fn item_row_with_actions(
    ui: &mut egui::Ui,
    prefix: Option<&str>,
    title: &str,
    title_color: egui::Color32,
    tag: Option<&str>,
    add_actions_rtl: impl FnOnce(&mut egui::Ui),
) {
    let row_h = ui.spacing().interact_size.y;
    let total_w = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(total_w, row_h),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            add_actions_rtl(ui);

            let rem_w = ui.available_width().max(24.0);
            ui.allocate_ui_with_layout(
                egui::vec2(rem_w, row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let mut job = egui::text::LayoutJob::default();
                    let small_font = egui::TextStyle::Small.resolve(ui.style());
                    let body_font = egui::TextStyle::Body.resolve(ui.style());
                    let weak_color = ui.visuals().weak_text_color();

                    if let Some(p) = prefix {
                        job.append(
                            p,
                            0.0,
                            egui::TextFormat::simple(small_font.clone(), weak_color),
                        );
                        job.append(
                            " ",
                            0.0,
                            egui::TextFormat::simple(small_font.clone(), weak_color),
                        );
                    }
                    job.append(title, 0.0, egui::TextFormat::simple(body_font, title_color));
                    if let Some(t) = tag.filter(|t| !t.is_empty()) {
                        job.append(
                            " ",
                            0.0,
                            egui::TextFormat::simple(small_font.clone(), weak_color),
                        );
                        job.append(t, 0.0, egui::TextFormat::simple(small_font, weak_color));
                    }
                    ui.add(egui::Label::new(job).truncate());
                },
            );
        },
    );
}

#[cfg(test)]
pub(crate) fn find_text_pos(
    shapes: &[egui::epaint::ClippedShape],
    needle: &str,
) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) => {
                if t.galley.text().contains(needle) {
                    Some(t.pos)
                } else {
                    None
                }
            }
            egui::Shape::Vec(list) => list.iter().find_map(|s| walk(s, needle)),
            _ => None,
        }
    }
    shapes.iter().find_map(|cs| walk(&cs.shape, needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::systems::ui_helpers::{RowHighlight, root_ui, selectable_row};

    #[test]
    fn test_item_row_with_actions_reserves_button_space_without_overlap() {
        let ctx = egui::Context::default();
        // Narrow 260 px viewport mimics a cramped 3-column Multi View panel.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 120.0));
        let mut row_rect = egui::Rect::NOTHING;
        let mut give_rect = egui::Rect::NOTHING;
        let mut drop_rect = egui::Rect::NOTHING;
        let mut use_rect = egui::Rect::NOTHING;

        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = root_ui(ctx, "test_item_row_overlap");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    row_rect = selectable_row(ui, RowHighlight::None, false, |ui| {
                        item_row_with_actions(
                            ui,
                            Some(" 1."),
                            "Very Long Healing Potion Of Restoration (x5)",
                            egui::Color32::WHITE,
                            Some("[Potion]"),
                            |ui| {
                                give_rect = ui.small_button("Give").rect;
                                drop_rect = ui.small_button("Drop").rect;
                                use_rect = ui.small_button("Use").rect;
                            },
                        );
                    })
                    .rect;
                });
            },
        );

        assert!(row_rect.width() > 0.0);
        assert!(
            give_rect.right() <= row_rect.right(),
            "Give button must stay inside row: give={give_rect:?}, row={row_rect:?}"
        );
        assert!(
            drop_rect.right() <= give_rect.left(),
            "Drop must sit to the left of Give: drop={drop_rect:?}, give={give_rect:?}"
        );
        assert!(
            use_rect.right() <= drop_rect.left(),
            "Use must sit to the left of Drop: use={use_rect:?}, drop={drop_rect:?}"
        );
        assert!(
            use_rect.left() > row_rect.left() + 20.0,
            "Left side must retain room for the truncated item label: use={use_rect:?}, row={row_rect:?}"
        );
    }
}
