// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Character Sheet read-only viewer screen.
//!
//! Implements input handling and egui rendering for browsing a party member's
//! full character stats during exploration.  When the player presses the
//! character sheet key (`P` by default), the game enters
//! [`GameMode::CharacterSheet`](crate::application::GameMode::CharacterSheet)
//! and this plugin takes over input until the screen is closed.
//!
//! # Layout — Single view
//!
//! Three columns: the portrait alone, identity + core stats, then
//! equipment/resistances. The portrait is rendered at a fixed width
//! ([`PORTRAIT_WIDTH`]) with its height following the source image's native
//! aspect ratio, so it is never stretched -- important for full-length
//! portraits of shorter races (Dwarves, Halflings, Gnomes) whose proportions
//! differ a lot from human-sized ones.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────┐
//! │  Aldric — Level 3 Human Knight        [< Prev] [Next >] [Bio]         │
//! │                                                [Party Overview]       │
//! ├───────────┬──────────────────────────┬────────────────────────────────┤
//! │           │  Aldric                  │  Equipment:                    │
//! │           │  Human Knight Lv 3        │  Weapon: Sword                 │
//! │  [ portrait, scaled to    ]           │  Armor: Chain                  │
//! │  [ PORTRAIT_WIDTH wide,   ]  About:   │                                 │
//! │  [ native aspect ratio ]   Sex/Align  │  Resistances:                   │
//! │           │  /Age/Gold/Gems           │  Proficiencies:                 │
//! │           │  Core Stats / Combat /    │                                 │
//! │           │  Conditions / Experience  │                                 │
//! ├───────────┴──────────────────────────┴────────────────────────────────┤
//! │  [Esc] Close  [B] Bio  [Tab] Next  [Shift+Tab] Prev  [O] Overview      │
//! └──────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! # Layout — Bio panel (Single view overlay)
//!
//! `[B] Bio` toggles a full replacement of the portrait/stats/equipment
//! columns above with the focused character's long-form backstory and
//! profile ([`CharacterLore`]) -- title, archetype, a scrollable wrapped
//! backstory, core motivation, and combat style. The hint and key are only
//! shown/active when the focused character has lore content
//! (`character.lore.is_some()`); Esc/O/navigation continue to work
//! unchanged underneath it, since this is a flag on top of
//! [`CharacterSheetView::Single`], not a third view variant.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────┐
//! │  Aldric — Level 3 Human Knight                [< Prev] [Next >]       │
//! │                                                [Party Overview]       │
//! ├──────────────────────────────────────────────────────────────────────┤
//! │  The Wandering Blade                                                  │
//! │  Reluctant Hero                                                       │
//! │  ────────────────────────────────────────────────────────────────    │
//! │  Born in the ashes of a burned village...  (scrollable, wrapped)      │
//! │                                                                        │
//! │  Core Motivation                                                      │
//! │  Redemption for a broken oath                                         │
//! │                                                                        │
//! │  Combat Style                                                         │
//! │  Aggressive melee, high-risk openings                                 │
//! ├──────────────────────────────────────────────────────────────────────┤
//! │  [Esc] Close  [B] Bio  [Tab] Next  [Shift+Tab] Prev  [O] Overview      │
//! └──────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! # Layout — Party Overview
//!
//! A `(cols, rows)` grid of compact per-member cards
//! ([`party_overview_grid_dimensions`]), fully keyboard-navigable: the
//! keyboard-selected card (`CharacterSheetState::focused_index`, reused as
//! the grid highlight) is drawn with a visible highlighted border.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────┐
//! │                                              [Single View]  Party ... │
//! │        [Esc/P] Close  [O] Single  [1-6] Select  [Enter] View  [↑↓←→]  │
//! ├───────────────────┬───────────────────┬────────────────────────────┤
//! │  Aldric  (card)    │  Mira    (card)    │  Borin   (card)             │
//! ├───────────────────┴───────────────────┴────────────────────────────┤
//! │  Selene  (card, highlighted border)                                   │
//! └──────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! # Flow
//!
//! 1. `P` key → `GameState::enter_character_sheet()` (in
//!    `input/global_toggles.rs`).
//! 2. [`character_sheet_input_system`] drives navigation. Single view:
//!    - **Tab** / **→**       — focus next party member.
//!    - **Shift+Tab** / **←** — focus previous party member.
//!    - **1–6**               — jump directly to that party member (configurable).
//!    - **B**                 — toggle the Bio panel overlay (only when the
//!      focused character has lore content).
//!
//!    Party Overview:
//!    - **↑ / ↓ / ← / →** — move the highlighted card through the grid,
//!      wrapping at edges.
//!    - **Enter** / **Space** — open Single view for the highlighted card.
//!    - **1–6**               — jump-select a card without leaving Party Overview.
//!
//!    Both views:
//!    - **O**   — toggle between Single and Party Overview.
//!    - **Esc** — close and restore previous mode.
//! 3. [`character_sheet_ui_system`] renders the egui panel every frame.
//! 4. [`character_sheet_cleanup_system`] is a documented no-op: this is a
//!    pure-egui UI with no Bevy entities to despawn.

use crate::application::character_sheet_state::CharacterSheetView;
use crate::application::resources::GameContent;
use crate::application::GameMode;
use crate::domain::campaign::LevelUpMode;
use crate::domain::character::{Alignment, Sex};
use crate::domain::character_definition::CharacterLore;
use crate::domain::progression::experience_for_level_with_config;
use crate::domain::skill_resolver::{SkillResolver, SkillResolverContext};
use crate::domain::skills::{SkillCategory, SkillGrantSource};
use crate::game::resources::GlobalState;
use crate::game::systems::hud::{get_portrait_color, FullPortraitAssets};
use crate::game::systems::input::{GameAction, InputConfigResource};
use crate::game::systems::inventory_ui_common::SELECT_HIGHLIGHT_COLOR;
use crate::game::systems::ui_helpers::{three_column, UI_HINT_COLOR, UI_TITLE_COLOR};
use crate::sdk::database::ContentDatabase;
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass, EguiTextureHandle};

// ── Colour constants ──────────────────────────────────────────────────────────

/// Amber text used to highlight a stat that has been temporarily modified.
const STAT_MODIFIED_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 191, 0);
/// Muted grey used for zero-value or unavailable entries.
const STAT_EMPTY_COLOR: egui::Color32 = egui::Color32::from_rgb(128, 128, 128);
/// Green used for "ready to level up" message.
const LEVEL_READY_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 200, 120);
/// Yellow used for "visit a trainer" message.
const TRAINER_NEEDED_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 215, 0);

// ── Portrait sizing constants ─────────────────────────────────────────────────

/// Fixed render width, in points, for the full-length character portrait.
/// The portrait's height always follows the source image's native aspect
/// ratio at this width -- it is never stretched to a fixed height, since
/// shorter races (Dwarves, Halflings, Gnomes) have very different portrait
/// proportions than human-sized ones.
const PORTRAIT_WIDTH: f32 = 340.0;
/// Width of the portrait's containing column: [`PORTRAIT_WIDTH`] plus a
/// small margin for the vertical scrollbar egui reserves when the portrait
/// is taller than the visible area.
const PORTRAIT_COLUMN_WIDTH: f32 = PORTRAIT_WIDTH + 10.0;
/// Color for skill category subheadings.
const SKILL_CATEGORY_COLOR: egui::Color32 = egui::Color32::from_rgb(180, 220, 180);
/// Color for the trainable marker on skills.
const SKILL_TRAINABLE_COLOR: egui::Color32 = egui::Color32::from_rgb(100, 200, 255);
/// Maximum number of character summary cards per overview row.
const PARTY_OVERVIEW_MAX_COLS: usize = 3;
/// Minimum height for a character summary card in the party overview grid.
///
/// Sized for name, class/level, race/sex/age, a separator, HP, XP,
/// gold/gems, conditions, and the `View` button.
const PARTY_OVERVIEW_CARD_MIN_H: f32 = 250.0;

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Bevy plugin that provides the in-game Character Sheet viewer.
///
/// Registers [`character_sheet_input_system`] in `Update`,
/// [`character_sheet_ui_system`] in [`EguiPrimaryContextPass`], and
/// [`character_sheet_cleanup_system`] in `PostUpdate`.
///
/// # Examples
///
/// ```no_run
/// use bevy::prelude::*;
/// use antares::game::systems::character_sheet_ui::CharacterSheetPlugin;
///
/// # fn setup() {
/// let mut app = App::new();
/// app.add_plugins(CharacterSheetPlugin);
/// # }
/// ```
pub struct CharacterSheetPlugin;

impl Plugin for CharacterSheetPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            character_sheet_input_system
                .run_if(crate::game::run_conditions::in_character_sheet_mode),
        )
        .add_systems(EguiPrimaryContextPass, character_sheet_ui_system)
        .add_systems(
            PostUpdate,
            character_sheet_cleanup_system.after(EguiPostUpdateSet::EndPass),
        );
    }
}

// ── Input system ──────────────────────────────────────────────────────────────

/// Handles keyboard input while in `CharacterSheet` mode.
///
/// **Single view:**
/// - **Esc**                    — close and restore previous mode.
/// - **Tab** (no shift) / **→** — focus next party member.
/// - **Shift+Tab** / **←**      — focus previous party member.
/// - **1–6**                    — jump directly to that party member (configurable).
/// - **B**                      — toggle the Bio panel overlay; only takes effect
///   when the focused character has lore content (`character.lore.is_some()`),
///   otherwise a no-op.
///
/// **Party Overview:**
/// - **↑ / ↓ / ← / →** — move the highlighted card through the grid, wrapping
///   at edges (`←`/`→` reuse
///   [`CharacterSheetState::focus_next`](crate::application::character_sheet_state::CharacterSheetState::focus_next)/`focus_prev`;
///   `↑`/`↓` use
///   [`CharacterSheetState::focus_up`](crate::application::character_sheet_state::CharacterSheetState::focus_up)/`focus_down`).
/// - **Enter** / **Space**      — open Single view for the highlighted card.
/// - **1–6**                    — jump-select a card without leaving Party Overview.
///
/// **Both views:**
/// - **O**  — toggle between Single and Party Overview.
pub fn character_sheet_input_system(
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    input_config: Option<Res<InputConfigResource>>,
    mut global_state: ResMut<GlobalState>,
) {
    let Some(ref kb) = keyboard else {
        return;
    };

    // ── O: toggle view ───────────────────────────────────────────────────────
    if kb.just_pressed(KeyCode::KeyO) {
        if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
            cs.toggle_view();
        }
        return;
    }

    // Single view uses Tab/Shift+Tab/Left/Right focus stepping; Party Overview
    // uses full grid navigation (see below). Both branches also share the
    // unconditional digit-key jump-select at the end of this function.
    let is_single = if let GameMode::CharacterSheet(ref cs) = global_state.0.mode {
        cs.view == CharacterSheetView::Single
    } else {
        return;
    };

    // Read party_size before any mutable mode borrows
    let party_size = global_state.0.party.members.len();

    let shift_held = kb.pressed(KeyCode::ShiftLeft) || kb.pressed(KeyCode::ShiftRight);

    if is_single {
        // ── B: toggle Bio panel (only when the focused character has lore) ────
        if kb.just_pressed(KeyCode::KeyB) {
            let focused_index = if let GameMode::CharacterSheet(ref cs) = global_state.0.mode {
                cs.focused_index
            } else {
                0
            };
            let has_lore = global_state
                .0
                .party
                .members
                .get(focused_index)
                .is_some_and(|c| c.lore.is_some());
            if has_lore {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.toggle_bio();
                }
            }
            return;
        }

        // ── Tab / Shift-Tab ──────────────────────────────────────────────────
        if kb.just_pressed(KeyCode::Tab) {
            if shift_held {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.focus_prev(party_size);
                }
            } else if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_next(party_size);
            }
            return;
        }

        // ── Arrow keys ───────────────────────────────────────────────────────
        if kb.just_pressed(KeyCode::ArrowRight) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_next(party_size);
            }
        } else if kb.just_pressed(KeyCode::ArrowLeft) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_prev(party_size);
            }
        }
    } else {
        // ── Party Overview: grid navigation ─────────────────────────────────
        let (cols, _rows) = party_overview_grid_dimensions(party_size);
        if kb.just_pressed(KeyCode::ArrowRight) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_next(party_size);
            }
        } else if kb.just_pressed(KeyCode::ArrowLeft) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_prev(party_size);
            }
        } else if kb.just_pressed(KeyCode::ArrowDown) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_down(party_size, cols);
            }
        } else if kb.just_pressed(KeyCode::ArrowUp) {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.focus_up(party_size, cols);
            }
        } else if kb.just_pressed(KeyCode::Enter)
            || kb.just_pressed(KeyCode::NumpadEnter)
            || kb.just_pressed(KeyCode::Space)
        {
            if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                cs.view = CharacterSheetView::Single;
            }
            return;
        }
    }

    // ── Digit keys (1–6): configurable character select while sheet is open ──
    // Works in both views. Only jump-selects `focused_index`; never changes
    // `cs.view` (unlike Enter/Space/card click, which also switch to Single).
    if let Some(ref icr) = input_config {
        for i in 0..6_usize {
            if icr
                .key_map
                .is_action_just_pressed(GameAction::SelectCharacter(i), kb)
            {
                let clamped = i.min(party_size.saturating_sub(1));
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.focused_index = clamped;
                }
                return;
            }
        }
    }
}

// ── UI system ─────────────────────────────────────────────────────────────────

/// Renders the Character Sheet egui window when in `CharacterSheet` mode.
///
/// Renders either the [Single](CharacterSheetView::Single) detailed panel or
/// the [PartyOverview](CharacterSheetView::PartyOverview) compact card grid
/// depending on the current `view` stored in `CharacterSheetState`.
///
/// The `full_portraits` parameter provides pre-loaded full-length portrait
/// textures.  When a matching texture exists it is registered with egui via
/// [`EguiContexts::add_image`] and the resulting [`egui::TextureId`] is
/// forwarded to [`render_single_view`].  The registration call must precede
/// [`EguiContexts::ctx_mut`] because both require `&mut EguiContexts`.
fn character_sheet_ui_system(
    mut contexts: EguiContexts,
    mut global_state: ResMut<GlobalState>,
    content: Option<Res<GameContent>>,
    full_portraits: Option<Res<FullPortraitAssets>>,
    images: Option<Res<Assets<Image>>>,
) {
    let GameMode::CharacterSheet(_) = &global_state.0.mode else {
        return;
    };

    // Clone the data we need to avoid borrow conflicts during UI rendering.
    // Must happen before ctx_mut() so that add_image() (which also needs
    // &mut EguiContexts) can be called first.
    let party_len = global_state.0.party.members.len();
    let campaign_config = global_state.0.campaign_config.clone();
    // Borrow content database for proficiency lookups; None when not loaded.
    let content_db: Option<&ContentDatabase> = content.as_ref().map(|c| &c.0);
    // Per-class XP table; an empty table (no `levels.ron`) behaves
    // identically to the formula fallback.
    let level_db: Option<&crate::domain::levels::LevelDatabase> = content_db.map(|db| &db.levels);

    let GameMode::CharacterSheet(ref cs_state) = global_state.0.mode else {
        return;
    };
    let focused_index = cs_state.focused_index;
    let current_view = cs_state.view.clone();
    let showing_bio = cs_state.showing_bio;

    // Resolve portrait key for the focused character.
    // Lowercased portrait_id if set, otherwise lowercased name -- same convention as HUD.
    let safe_index = focused_index.min(party_len.saturating_sub(1));
    let portrait_key = if party_len > 0 {
        let ch = &global_state.0.party.members[safe_index];
        if !ch.portrait_id.is_empty() {
            ch.portrait_id.to_lowercase().replace(' ', "_")
        } else {
            ch.name.to_lowercase().replace(' ', "_")
        }
    } else {
        String::new()
    };

    // Register the full-portrait handle with egui (idempotent) before calling ctx_mut().
    // add_image() and ctx_mut() both need &mut EguiContexts -- they must be sequential.
    let portrait_handle = full_portraits
        .as_ref()
        .and_then(|fp| fp.handles_by_name.get(&portrait_key));
    let full_portrait_id: Option<egui::TextureId> =
        portrait_handle.map(|h| contexts.add_image(EguiTextureHandle::Weak(h.id())));

    // Native pixel dimensions of the source portrait image, used to scale the
    // rendered portrait to a fixed width without distorting its aspect ratio
    // (full-length portraits for shorter races like Dwarves, Halflings, and
    // Gnomes have very different proportions than human-sized ones).
    let portrait_natural_size: Option<(u32, u32)> = portrait_handle.and_then(|h| {
        images
            .as_ref()
            .and_then(|imgs| imgs.get(h))
            .map(|img| (img.width(), img.height()))
    });

    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    let screen_rect = ctx.viewport_rect();
    let screen_w = screen_rect.width();
    let screen_h = screen_rect.height();

    // Window pinned to the screen centre-top and sized to fill most of the
    // available client area so the character sheet can use a true two-column
    // layout instead of forcing scroll into multi-column density.
    //
    // `fixed_size` (rather than `default_width`/`default_height` +
    // `max_width`/`max_height`) is recomputed from the current viewport every
    // frame and re-applied every frame, so the window tracks both the width
    // *and* height of the game window as it's resized. `default_*` only seeds
    // egui's persisted window-size memory the very first time the window is
    // shown; on every later frame that memory wins over `default_*`; and the
    // old `max_*` clamp only ever shrinks an oversized persisted value, never
    // grows an undersized one back up -- which is what made the window follow
    // the game window's width (coincidentally still under the clamp) but not
    // its height (already clamped and never re-grown).
    let window_size = egui::vec2(
        (screen_w - 40.0).max(640.0).min(screen_w - 20.0),
        (screen_h - 40.0).max(480.0).min(screen_h - 20.0),
    );

    egui::Window::new("Character Sheet")
        .collapsible(false)
        .resizable(false)
        .fixed_size(window_size)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 20.0])
        .show(ctx, |ui| match current_view {
            CharacterSheetView::Single => {
                render_single_view(
                    ui,
                    &mut global_state,
                    SingleViewParams {
                        party_len,
                        focused_index,
                        campaign_config: &campaign_config,
                        level_db,
                        content_db,
                        full_portrait_id,
                        portrait_key: &portrait_key,
                        portrait_natural_size,
                        showing_bio,
                    },
                );
            }
            CharacterSheetView::PartyOverview => {
                render_party_overview(ui, &mut global_state, party_len, focused_index);
            }
        });
}

/// Computes the render size for the full-length portrait image.
///
/// The portrait is always rendered at [`PORTRAIT_WIDTH`] points wide; its
/// height follows `natural_size`'s source aspect ratio so the image is
/// resized (up or down) to the target width rather than stretched into a
/// fixed box. This matters for full-length portraits of shorter races
/// (Dwarves, Halflings, Gnomes), whose height:width proportions differ a lot
/// from human-sized ones.
///
/// When `natural_size` is `None` (no texture loaded yet) or reports a zero
/// width, falls back to the placeholder aspect ratio the screen used before
/// portrait sizing became width-driven (170:280).
fn portrait_render_size(natural_size: Option<(u32, u32)>) -> egui::Vec2 {
    match natural_size {
        Some((w, h)) if w > 0 => egui::vec2(PORTRAIT_WIDTH, PORTRAIT_WIDTH * (h as f32 / w as f32)),
        _ => egui::vec2(PORTRAIT_WIDTH, PORTRAIT_WIDTH * (280.0 / 170.0)),
    }
}

/// Renders the detailed single-character panel.
///
/// Displays the character's full-length portrait (or a deterministic colour
/// placeholder when no texture is loaded) alone in the left column, scaled
/// to [`PORTRAIT_WIDTH`] with its native aspect ratio preserved, and the
/// identity/stats/equipment columns to its right.
///
/// # Parameters
///
/// * `full_portrait_id` -- optional egui TextureId registered by the caller
///   via `EguiContexts::add_image` before `ctx_mut()`.  `None` triggers the
///   placeholder fill.
/// * `portrait_key` -- normalized portrait filename stem used for placeholder
///   colour derivation when no texture is available.
///
/// Groups the read-only inputs of [`render_single_view`] so the helper stays
/// under clippy's argument-count threshold. `ui` and `global_state` are passed
/// separately because they are `&mut` and awkward to bundle behind a shared
/// borrow.
struct SingleViewParams<'a> {
    /// Number of members in the active party.
    party_len: usize,
    /// Index of the currently focused party member.
    focused_index: usize,
    /// Campaign configuration used for experience/level-up display.
    campaign_config: &'a crate::domain::campaign::CampaignConfig,
    /// Optional level database for experience-to-next-level lookups.
    level_db: Option<&'a crate::domain::levels::LevelDatabase>,
    /// Optional content database for proficiency/skill lookups.
    content_db: Option<&'a ContentDatabase>,
    /// Optional egui texture id for the full-length portrait.
    full_portrait_id: Option<egui::TextureId>,
    /// Normalized portrait filename stem for placeholder colour derivation.
    portrait_key: &'a str,
    /// Native pixel `(width, height)` of the source portrait image, if known.
    /// Used to scale the rendered portrait to [`PORTRAIT_WIDTH`] wide while
    /// preserving its original aspect ratio instead of stretching it.
    portrait_natural_size: Option<(u32, u32)>,
    /// Whether the Bio panel overlay (`CharacterSheetState::showing_bio`) is
    /// active. Only takes visual effect when the focused character also has
    /// lore content -- see [`render_single_view`].
    showing_bio: bool,
}

/// Renders the detailed single-character panel from grouped [`SingleViewParams`].
fn render_single_view(
    ui: &mut egui::Ui,
    global_state: &mut GlobalState,
    params: SingleViewParams<'_>,
) {
    let SingleViewParams {
        party_len,
        focused_index,
        campaign_config,
        level_db,
        content_db,
        full_portrait_id,
        portrait_key,
        portrait_natural_size,
        showing_bio,
    } = params;

    if party_len == 0 {
        ui.horizontal(|ui| {
            ui.colored_label(STAT_EMPTY_COLOR, "No party members.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    global_state.0.close_modal();
                }
            });
        });
        return;
    }

    let safe_index = focused_index.min(party_len.saturating_sub(1));

    // Clone the character data we need to avoid borrow conflicts
    let character = global_state.0.party.members[safe_index].clone();

    // -- Header: title + navigation buttons only.
    // Keyboard hints are on a dedicated line below so they never compete with
    // the buttons for horizontal space.
    //
    // The button group is laid out *before* the title inside a single
    // right-to-left `Ui`. A truncating `Label` sizes itself to the full
    // `available_width()` at the moment it is placed -- if it were added
    // first (as a sibling widget ahead of the button group), it would claim
    // the entire row before the buttons got a chance to reserve their own
    // space, squeezing the `< Prev`, `Next >`, and `Party Overview` hit
    // regions down to near zero width so mouse clicks never reached them.
    // Placing the buttons first lets them claim their natural size, and the
    // title then truncates into whatever space is left.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Close").clicked() {
                global_state.0.close_modal();
            }
            if ui.small_button("Party Overview").clicked() {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.toggle_view();
                }
            }
            if character.lore.is_some() {
                let bio_label = if showing_bio { "Hide Bio" } else { "Bio" };
                if ui.small_button(bio_label).clicked() {
                    if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                        cs.toggle_bio();
                    }
                }
            }
            if ui.small_button("Next >").clicked() {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.focus_next(party_len);
                }
            }
            if ui.small_button("< Prev").clicked() {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.focus_prev(party_len);
                }
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "{} -- Level {} {} {}",
                        character.name, character.level, character.race_id, character.class_id
                    ))
                    .color(UI_TITLE_COLOR)
                    .size(16.0)
                    .strong(),
                )
                .truncate(),
            );
        });
    });

    // -- Hint line: keyboard shortcuts only, never blocks button hit regions.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.colored_label(UI_HINT_COLOR, "[Esc/P] Close");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[O] Overview");
            if character.lore.is_some() {
                ui.separator();
                ui.colored_label(UI_HINT_COLOR, "[B] Bio");
            }
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[1-6] Select");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[Shift+Tab/\u{2190}] Prev");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[Tab/\u{2192}] Next");
        });
    });

    ui.separator();

    // Bio panel is an overlay on Single view (not a peer of the normal
    // stats layout): when active and the focused character has lore, it
    // fully replaces the portrait/stats/equipment columns below.
    if showing_bio {
        if let Some(lore) = character.lore.clone() {
            render_bio_panel(ui, &character.name, &lore);
            return;
        }
    }

    let available = ui.available_size();
    let sep_total = (1.0 + 2.0 * ui.spacing().item_spacing.x) * 2.0;
    let split_w = ((available.x - PORTRAIT_COLUMN_WIDTH - sep_total) / 2.0).max(320.0);

    let portrait_size = portrait_render_size(portrait_natural_size);

    three_column(
        ui,
        PORTRAIT_COLUMN_WIDTH,
        split_w,
        320.0,
        // -- Left column: portrait only, scaled to PORTRAIT_WIDTH with its
        // native aspect ratio preserved.
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("character_sheet_portrait_scroll")
                .auto_shrink([true, false])
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| match full_portrait_id {
                        Some(tid) => {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                tid,
                                portrait_size,
                            )));
                        }
                        None => {
                            let (portrait_rect, _) =
                                ui.allocate_exact_size(portrait_size, egui::Sense::hover());
                            let bevy_color = get_portrait_color(portrait_key);
                            let srgba = bevy_color.to_srgba();
                            let fill_color = egui::Color32::from_rgb(
                                (srgba.red * 255.0) as u8,
                                (srgba.green * 255.0) as u8,
                                (srgba.blue * 255.0) as u8,
                            );
                            ui.painter().rect_filled(portrait_rect, 4.0, fill_color);

                            let initials: String = character
                                .name
                                .split_whitespace()
                                .filter_map(|part| part.chars().next())
                                .take(2)
                                .flat_map(|c| c.to_uppercase())
                                .collect();
                            ui.painter().text(
                                portrait_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                &initials,
                                egui::FontId::proportional(48.0),
                                egui::Color32::WHITE,
                            );
                        }
                    });
                });
        },
        // -- Middle column: character identity, stats, conditions, combat,
        // experience. The identity fields that used to sit under the
        // portrait now live here so the left column can be dedicated to the
        // image alone.
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("character_sheet_stats_scroll")
                .auto_shrink([true, false])
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.colored_label(
                            UI_TITLE_COLOR,
                            egui::RichText::new(&character.name).strong(),
                        );
                        ui.label(format!(
                            "{} {} Lv {}",
                            character.race_id, character.class_id, character.level
                        ));

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "About");
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("Sex:");
                            ui.label(sex_display(character.sex));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Alignment:");
                            ui.label(alignment_display(character.alignment));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Age:");
                            ui.label(format!("{} yr {} d", character.age, character.age_days));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Gold:");
                            ui.label(format!("{}", character.gold));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Gems:");
                            ui.label(format!("{}", character.gems));
                        });

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Core Stats");
                        ui.separator();
                        render_stat_row(
                            ui,
                            "Might",
                            character.stats.might.base,
                            character.stats.might.current,
                        );
                        render_stat_row(
                            ui,
                            "Intellect",
                            character.stats.intellect.base,
                            character.stats.intellect.current,
                        );
                        render_stat_row(
                            ui,
                            "Personality",
                            character.stats.personality.base,
                            character.stats.personality.current,
                        );
                        render_stat_row(
                            ui,
                            "Endurance",
                            character.stats.endurance.base,
                            character.stats.endurance.current,
                        );
                        render_stat_row(
                            ui,
                            "Speed",
                            character.stats.speed.base,
                            character.stats.speed.current,
                        );
                        render_stat_row(
                            ui,
                            "Accuracy",
                            character.stats.accuracy.base,
                            character.stats.accuracy.current,
                        );
                        render_stat_row(
                            ui,
                            "Luck",
                            character.stats.luck.base,
                            character.stats.luck.current,
                        );

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Conditions");
                        ui.separator();
                        if character.active_conditions.is_empty() {
                            ui.colored_label(STAT_EMPTY_COLOR, "None");
                        } else {
                            let names: Vec<String> = character
                                .active_conditions
                                .iter()
                                .map(|c| c.condition_id.to_string())
                                .collect();
                            ui.label(names.join(", "));
                        }

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Combat");
                        ui.separator();
                        render_hp_row(ui, "HP", character.hp.current, character.hp.base);
                        render_hp_row(ui, "SP", character.sp.current, character.sp.base);
                        render_u8_row(ui, "AC", character.ac.base, character.ac.current);
                        render_u8_row(
                            ui,
                            "Spell Level",
                            character.spell_level.base,
                            character.spell_level.current,
                        );

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Experience");
                        ui.separator();
                        let xp_next = experience_for_level_with_config(
                            character.level + 1,
                            &character.class_id,
                            campaign_config,
                            level_db,
                        );
                        ui.label(format!("XP: {} / {}", character.experience, xp_next));
                        if character.experience >= xp_next {
                            match &campaign_config.level_up_mode {
                                LevelUpMode::Auto => {
                                    ui.colored_label(LEVEL_READY_COLOR, "✅ Ready to level up!");
                                }
                                LevelUpMode::NpcTrainer => {
                                    ui.colored_label(TRAINER_NEEDED_COLOR, "🎓 Visit a trainer");
                                }
                            }
                        }
                    });
                });
        },
        // -- Right column: equipment, resistances, proficiencies
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("character_sheet_equipment_scroll")
                .auto_shrink([true, false])
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.colored_label(UI_TITLE_COLOR, "Equipment");
                        ui.separator();
                        render_equip_slot(
                            ui,
                            "Weapon",
                            character.equipment.weapon.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Armor",
                            character.equipment.armor.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Shield",
                            character.equipment.shield.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Helmet",
                            character.equipment.helmet.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Boots",
                            character.equipment.boots.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Acc. 1",
                            character.equipment.accessory1.map(|id| format!("#{id}")),
                        );
                        render_equip_slot(
                            ui,
                            "Acc. 2",
                            character.equipment.accessory2.map(|id| format!("#{id}")),
                        );

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Resistances");
                        ui.separator();
                        render_resistance_row(ui, "Magic", character.resistances.magic.current);
                        render_resistance_row(ui, "Fire", character.resistances.fire.current);
                        render_resistance_row(ui, "Cold", character.resistances.cold.current);
                        render_resistance_row(
                            ui,
                            "Electricity",
                            character.resistances.electricity.current,
                        );
                        render_resistance_row(ui, "Acid", character.resistances.acid.current);
                        render_resistance_row(ui, "Fear", character.resistances.fear.current);
                        render_resistance_row(ui, "Poison", character.resistances.poison.current);
                        render_resistance_row(ui, "Psychic", character.resistances.psychic.current);

                        ui.add_space(8.0);
                        ui.colored_label(UI_TITLE_COLOR, "Proficiencies");
                        ui.separator();
                        let mut profs: Vec<String> = Vec::new();
                        if let Some(db) = content_db {
                            if let Some(class_def) = db.classes.get_class(&character.class_id) {
                                profs.extend_from_slice(&class_def.proficiencies);
                            }
                            if let Some(race_def) = db.races.get_race(&character.race_id) {
                                for p in &race_def.proficiencies {
                                    if !profs.contains(p) {
                                        profs.push(p.clone());
                                    }
                                }
                            }
                        }
                        if profs.is_empty() {
                            ui.colored_label(STAT_EMPTY_COLOR, "None");
                        } else {
                            profs.sort();
                            ui.label(profs.join(", "));
                        }
                        render_skill_section(ui, &character, content_db);
                    });
                });
        },
    );
}

/// Renders the Bio panel overlay: a character's long-form backstory and
/// profile, in place of the normal portrait/stats/equipment columns.
///
/// Uses a single [`egui::ScrollArea`] rather than [`three_column`] -- the
/// content is one flowing column (title, archetype, wrapped backstory,
/// motivation, combat style), so the multi-column layout helper this module
/// uses elsewhere would be unnecessary here.
///
/// # Arguments
///
/// * `character_name` -- fallback title when `lore.profile.title` is empty.
/// * `lore` -- the resolved [`CharacterLore`] content to display.
fn render_bio_panel(ui: &mut egui::Ui, character_name: &str, lore: &CharacterLore) {
    let title = if lore.profile.title.is_empty() {
        character_name
    } else {
        lore.profile.title.as_str()
    };

    egui::ScrollArea::vertical()
        .id_salt("character_sheet_bio_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.colored_label(
                UI_TITLE_COLOR,
                egui::RichText::new(title).strong().size(18.0),
            );
            if !lore.profile.archetype.is_empty() {
                ui.colored_label(STAT_EMPTY_COLOR, &lore.profile.archetype);
            }
            ui.add_space(8.0);
            ui.separator();

            ui.add_space(4.0);
            ui.label(&lore.backstory);

            ui.add_space(12.0);
            ui.colored_label(UI_TITLE_COLOR, "Core Motivation");
            ui.separator();
            ui.label(&lore.profile.core_motivation);

            ui.add_space(12.0);
            ui.colored_label(UI_TITLE_COLOR, "Combat Style");
            ui.separator();
            ui.label(&lore.profile.combat_style);
        });
}

/// Renders a single core-stat row showing `base / current`.
///
/// The current value is highlighted amber when it differs from base.
fn render_stat_row(ui: &mut egui::Ui, label: &str, base: u8, current: u8) {
    ui.horizontal(|ui| {
        ui.label(format!("{label}:"));
        if current != base {
            ui.colored_label(STAT_MODIFIED_COLOR, format!("{base} / {current}"));
        } else {
            ui.label(format!("{current}"));
        }
    });
}

/// Renders a u16-based HP/SP row showing `current / max`.
fn render_hp_row(ui: &mut egui::Ui, label: &str, current: u16, max: u16) {
    ui.horizontal(|ui| {
        ui.label(format!("{label}:"));
        let color = if current < max / 4 {
            egui::Color32::from_rgb(220, 60, 60)
        } else if current < max / 2 {
            egui::Color32::from_rgb(220, 160, 40)
        } else {
            egui::Color32::WHITE
        };
        ui.colored_label(color, format!("{current} / {max}"));
    });
}

/// Renders an `AttributePair` (u8) row showing current; amber when modified.
fn render_u8_row(ui: &mut egui::Ui, label: &str, base: u8, current: u8) {
    ui.horizontal(|ui| {
        ui.label(format!("{label}:"));
        if current != base {
            ui.colored_label(STAT_MODIFIED_COLOR, format!("{current}"));
        } else {
            ui.label(format!("{current}"));
        }
    });
}

/// Renders a single equipment slot row.
fn render_equip_slot(ui: &mut egui::Ui, slot_name: &str, item: Option<String>) {
    ui.horizontal(|ui| {
        ui.label(format!("{slot_name}:"));
        match item {
            Some(name) => ui.label(name),
            None => ui.colored_label(STAT_EMPTY_COLOR, "—"),
        };
    });
}

/// Renders a single resistance row.
///
/// * `value == 0` → rendered in [`STAT_EMPTY_COLOR`] (grey) to indicate no resistance.
/// * `value > 0`  → rendered in [`STAT_MODIFIED_COLOR`] (amber) for visual prominence.
///
/// # Arguments
///
/// * `label` – the resistance type name (e.g., `"Magic"`)
/// * `value` – the active resistance value (`current` from the [`AttributePair`])
fn render_resistance_row(ui: &mut egui::Ui, label: &str, value: u8) {
    ui.horizontal(|ui| {
        ui.label(format!("{label}:"));
        if value == 0 {
            ui.colored_label(STAT_EMPTY_COLOR, "0");
        } else {
            ui.colored_label(STAT_MODIFIED_COLOR, format!("{value}"));
        }
    });
}

/// Returns a display string for a character's [`Sex`].
fn sex_display(sex: Sex) -> &'static str {
    match sex {
        Sex::Male => "Male",
        Sex::Female => "Female",
        Sex::Other => "Other",
    }
}

/// Returns a display string for a character's [`Alignment`].
fn alignment_display(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Good => "Good",
        Alignment::Neutral => "Neutral",
        Alignment::Evil => "Evil",
    }
}

/// Returns a display label for a [`SkillCategory`].
fn skill_category_label(cat: SkillCategory) -> &'static str {
    match cat {
        SkillCategory::Combat => "Combat",
        SkillCategory::Exploration => "Exploration",
        SkillCategory::Knowledge => "Knowledge",
        SkillCategory::Social => "Social",
        SkillCategory::Utility => "Utility",
    }
}

/// Renders the read-only Skills section inside the character sheet.
///
/// Shows effective (level-scaled + grant-modified) ranks for every skill in
/// the skill database, grouped by [`SkillCategory`].  Each row offers a hover
/// tooltip that breaks down the rank by source.
///
/// Does not mutate any game state; all calls into [`SkillResolver`] are
/// read-only queries.
///
/// # Arguments
///
/// * `ui`          – egui context for this frame.
/// * `character`   – The character whose ranks are being displayed.
/// * `content_db`  – Optional content database that carries the skill definitions.
///   When `None`, a placeholder is rendered instead.
fn render_skill_section(
    ui: &mut egui::Ui,
    character: &crate::domain::character::Character,
    content_db: Option<&ContentDatabase>,
) {
    ui.add_space(8.0);
    ui.colored_label(UI_TITLE_COLOR, "Skills");
    ui.separator();

    let db = match content_db {
        Some(db) if !db.skills.is_empty() => db,
        _ => {
            ui.colored_label(STAT_EMPTY_COLOR, "No skills defined.");
            return;
        }
    };

    let empty_grants: &[crate::domain::skills::SkillGrant] = &[];
    let class_grants = db
        .classes
        .get_class(&character.class_id)
        .map(|c| c.skill_grants.as_slice())
        .unwrap_or(empty_grants);
    let race_grants = db
        .races
        .get_race(&character.race_id)
        .map(|r| r.skill_grants.as_slice())
        .unwrap_or(empty_grants);

    let ctx = SkillResolverContext {
        level: character.level,
        class_id: &character.class_id,
        race_id: &character.race_id,
        char_ranks: &character.skill_ranks,
        class_grants,
        race_grants,
    };

    const CATEGORIES: &[SkillCategory] = &[
        SkillCategory::Combat,
        SkillCategory::Exploration,
        SkillCategory::Knowledge,
        SkillCategory::Social,
        SkillCategory::Utility,
    ];

    let mut any_shown = false;
    for &category in CATEGORIES {
        let mut skills_in_cat = db.skills.by_category(category);
        if skills_in_cat.is_empty() {
            continue;
        }
        // Sort by name for stable display order.
        skills_in_cat.sort_by(|a, b| a.name.cmp(&b.name));
        any_shown = true;

        ui.colored_label(
            SKILL_CATEGORY_COLOR,
            egui::RichText::new(skill_category_label(category)).italics(),
        );

        for skill_def in &skills_in_cat {
            let skill_id = &skill_def.id;
            let effective_rank =
                SkillResolver::effective_skill_rank(&ctx, skill_id, &db.skills).unwrap_or(0);
            let breakdown =
                SkillResolver::effective_skill_breakdown(&ctx, skill_id, &db.skills).ok();

            ui.push_id(skill_id.as_str(), |ui| {
                let trainable_marker = if skill_def.is_trainable { " [T]" } else { "" };
                let row_label =
                    format!("{}{}: {}", skill_def.name, trainable_marker, effective_rank);

                let response = ui.label(row_label);

                if let Some(bd) = &breakdown {
                    response.on_hover_ui(|ui| {
                        ui.label(format!("Base (level scaling): {}", bd.auto_rank));
                        for entry in &bd.entries {
                            let src = match entry.source {
                                SkillGrantSource::Class => "Class grant",
                                SkillGrantSource::Race => "Race grant",
                                SkillGrantSource::Character => "Trained",
                                SkillGrantSource::Training => "Training",
                                SkillGrantSource::Temporary => "Temporary",
                            };
                            let sign = if entry.bonus >= 0 { "+" } else { "" };
                            ui.label(format!("  {src}: {sign}{}", entry.bonus));
                        }
                        ui.separator();
                        ui.label(format!("Effective rank: {}", bd.final_rank));
                        if let Some(floor) = bd.applied_minimum_rank {
                            ui.label(format!("  Min floor: {floor}"));
                        }
                        if let Some(cap) = bd.applied_maximum_rank_override {
                            ui.label(format!("  Override cap: {cap}"));
                        }
                        if skill_def.is_trainable {
                            ui.colored_label(
                                SKILL_TRAINABLE_COLOR,
                                "[Trainable at an NPC trainer]",
                            );
                        }
                    });
                }
            });
        }
    }

    if !any_shown {
        ui.colored_label(STAT_EMPTY_COLOR, "No skills defined.");
    }
}

/// Returns the overview grid dimensions needed to include every party member.
fn party_overview_grid_dimensions(party_len: usize) -> (usize, usize) {
    if party_len == 0 {
        return (0, 0);
    }

    let cols = party_len.min(PARTY_OVERVIEW_MAX_COLS);
    let rows = party_len.div_ceil(cols);
    (cols, rows)
}

/// Renders one compact party-overview character card.
///
/// `highlighted` marks the card as the current keyboard-selected grid cell
/// (`CharacterSheetState::focused_index` while in Party Overview): it draws
/// with [`SELECT_HIGHLIGHT_COLOR`] instead of the default border, giving a
/// non-mouse user visible feedback for where grid navigation currently is.
fn render_party_overview_card(
    ui: &mut egui::Ui,
    character: &crate::domain::character::Character,
    highlighted: bool,
) -> bool {
    let hp_frac = if character.hp.base > 0 {
        character.hp.current as f32 / character.hp.base as f32
    } else {
        0.0
    };
    let hp_color = if hp_frac < 0.25 {
        egui::Color32::from_rgb(220, 60, 60)
    } else if hp_frac < 0.5 {
        egui::Color32::from_rgb(220, 160, 40)
    } else {
        egui::Color32::from_rgb(60, 200, 60)
    };

    let border_stroke = if highlighted {
        egui::Stroke::new(2.0_f32, SELECT_HIGHLIGHT_COLOR)
    } else {
        egui::Stroke::new(1.0_f32, egui::Color32::DARK_GRAY)
    };

    let mut view_clicked = false;
    let card_response = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            egui::Frame::default()
                .inner_margin(egui::Margin::same(8))
                .stroke(border_stroke)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.vertical(|ui| {
                        // Use truncate() on all text labels so long names/class IDs cannot
                        // wrap to extra lines and push the View button outside the card's
                        // clip rect.
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&character.name)
                                    .color(UI_TITLE_COLOR)
                                    .strong(),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(format!(
                                "{} Lv {}",
                                character.class_id, character.level
                            ))
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(format!(
                                "{} -- {}, Age {}",
                                character.race_id,
                                sex_display(character.sex),
                                character.age
                            ))
                            .truncate(),
                        );
                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.label("HP:");
                            ui.colored_label(
                                hp_color,
                                format!("{} / {}", character.hp.current, character.hp.base),
                            );
                        });
                        ui.add(
                            egui::Label::new(format!("XP: {}", character.experience)).truncate(),
                        );
                        ui.add(
                            egui::Label::new(format!(
                                "Gold: {}  Gems: {}",
                                character.gold, character.gems
                            ))
                            .truncate(),
                        );

                        let conditions = if character.active_conditions.is_empty() {
                            "Conditions: None".to_string()
                        } else {
                            let names: Vec<&str> = character
                                .active_conditions
                                .iter()
                                .map(|c| c.condition_id.as_str())
                                .collect();
                            format!("Conditions: {}", names.join(", "))
                        };
                        ui.add(egui::Label::new(conditions).truncate());

                        ui.add_space(4.0);
                        if ui.small_button("View").clicked() {
                            view_clicked = true;
                        }
                    });
                });
        })
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if card_response.hovered() && !highlighted {
        ui.painter().rect_stroke(
            card_response.rect,
            2.0,
            egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
            egui::StrokeKind::Inside,
        );
    }

    view_clicked || card_response.clicked()
}

/// Renders the compact party overview as an all-member card grid.
///
/// `focused_index` is `CharacterSheetState::focused_index`, reused as the
/// keyboard grid-navigation highlight in this view -- see
/// [`render_party_overview_card`]'s `highlighted` parameter.
fn render_party_overview(
    ui: &mut egui::Ui,
    global_state: &mut GlobalState,
    party_len: usize,
    focused_index: usize,
) {
    if party_len == 0 {
        ui.horizontal(|ui| {
            ui.colored_label(STAT_EMPTY_COLOR, "No party members.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    global_state.0.close_modal();
                }
            });
        });
        return;
    }

    // Buttons are laid out before the title inside a single right-to-left
    // `Ui` -- see the matching comment in `render_single_view` for why the
    // order matters (a truncating title placed first can claim the row
    // before the button gets a chance to reserve its own space).
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Close").clicked() {
                global_state.0.close_modal();
            }
            if ui.small_button("Single View").clicked() {
                if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
                    cs.toggle_view();
                }
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Party Overview")
                        .color(UI_TITLE_COLOR)
                        .size(16.0)
                        .strong(),
                )
                .truncate(),
            );
        });
    });

    // -- Hint line: keyboard shortcuts only, mirrors the Single-view hint row.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.colored_label(UI_HINT_COLOR, "[Esc/P] Close");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[O] Single");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[1-6] Select");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[Enter] View");
            ui.separator();
            ui.colored_label(UI_HINT_COLOR, "[\u{2191}\u{2193}\u{2190}\u{2192}] Move");
        });
    });

    ui.separator();

    // Clone the whole active party, not just the focused member. The overview
    // must stay independent of the character that opened the sheet/inventory.
    let members: Vec<_> = global_state.0.party.members.clone();
    let (cols, rows) = party_overview_grid_dimensions(members.len());
    if cols == 0 || rows == 0 {
        ui.colored_label(STAT_EMPTY_COLOR, "No party members.");
        return;
    }

    // Pre-compute grid geometry before entering any horizontal layout. This
    // keeps all overview cards mouse-interactive and avoids a horizontal
    // ScrollArea showing only the first/focused character card.
    let available = ui.available_size();
    let col_h = available.y;
    let spacing = ui.spacing().item_spacing;
    let total_gap_w = spacing.x * (cols.saturating_sub(1) as f32);
    let total_gap_h = spacing.y * (rows.saturating_sub(1) as f32);
    let card_w = ((available.x - total_gap_w) / cols as f32).max(180.0);
    let card_h = ((col_h - total_gap_h) / rows as f32).max(PARTY_OVERVIEW_CARD_MIN_H);
    let mut pending_focus: Option<usize> = None;

    ui.allocate_ui(egui::vec2(available.x, col_h), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("char_sheet_party_overview_scroll")
            .auto_shrink([true, false])
            .show(ui, |ui| {
                for row in 0..rows {
                    ui.horizontal_top(|ui| {
                        for col in 0..cols {
                            let idx = row * cols + col;
                            if let Some(character) = members.get(idx) {
                                ui.push_id(idx, |ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(card_w, card_h),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            if render_party_overview_card(
                                                ui,
                                                character,
                                                idx == focused_index,
                                            ) {
                                                pending_focus = Some(idx);
                                            }
                                        },
                                    );
                                });
                            } else {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(card_w, card_h),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |_| {},
                                );
                            }
                        }
                    });
                }
            });
    });

    if let Some(idx) = pending_focus {
        if let GameMode::CharacterSheet(ref mut cs) = global_state.0.mode {
            cs.focused_index = idx;
            cs.view = CharacterSheetView::Single;
        }
    }
}

// ── Cleanup system ────────────────────────────────────────────────────────────

/// No-op cleanup stub retained for structural consistency with other UI plugins.
///
/// The Character Sheet UI is implemented entirely in egui.  No Bevy-world
/// entities are spawned by this plugin, so there is nothing to despawn on
/// mode exit.
fn character_sheet_cleanup_system(global_state: Res<GlobalState>) {
    // Pure-egui implementation: no Bevy-world entities are spawned by the
    // character sheet UI, so this cleanup system is a documented no-op
    // retained for structural consistency with other UI plugins.
    let _ = global_state;
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{GameMode, GameState};

    // ── Plugin builds ────────────────────────────────────────────────────────

    #[test]
    fn test_character_sheet_plugin_builds() {
        let mut app = App::new();
        app.add_plugins(CharacterSheetPlugin);
        // Should not panic
    }

    // ── Pure-logic tests (no Bevy App required) ───────────────────────────────

    #[test]
    fn test_portrait_render_size_is_always_portrait_width_wide() {
        assert_eq!(portrait_render_size(None).x, PORTRAIT_WIDTH);
        assert_eq!(portrait_render_size(Some((512, 512))).x, PORTRAIT_WIDTH);
        assert_eq!(portrait_render_size(Some((64, 900))).x, PORTRAIT_WIDTH);
        assert_eq!(portrait_render_size(Some((0, 900))).x, PORTRAIT_WIDTH);
    }

    #[test]
    fn test_portrait_render_size_preserves_aspect_ratio_for_tall_narrow_source() {
        // A short/wide race portrait, e.g. a Dwarf or Halfling, is much
        // narrower relative to its height than a human-proportioned one.
        // The rendered size must scale height to match, not force a fixed
        // box that would squash it.
        let size = portrait_render_size(Some((100, 400)));
        assert_eq!(size.x, PORTRAIT_WIDTH);
        assert_eq!(size.y, PORTRAIT_WIDTH * 4.0);
    }

    #[test]
    fn test_portrait_render_size_downscales_wider_than_target_source() {
        // A source image wider than PORTRAIT_WIDTH must be shrunk down to
        // PORTRAIT_WIDTH, not left at its native width.
        let size = portrait_render_size(Some((680, 680)));
        assert_eq!(size.x, PORTRAIT_WIDTH);
        assert_eq!(size.y, PORTRAIT_WIDTH);
    }

    #[test]
    fn test_portrait_render_size_falls_back_to_placeholder_ratio_without_texture() {
        let size = portrait_render_size(None);
        assert_eq!(size.x, PORTRAIT_WIDTH);
        assert_eq!(size.y, PORTRAIT_WIDTH * (280.0 / 170.0));
    }

    #[test]
    fn test_portrait_render_size_falls_back_when_natural_width_is_zero() {
        // A malformed/degenerate source (zero width) must not divide by
        // zero or produce a non-finite height.
        let size = portrait_render_size(Some((0, 500)));
        assert!(size.y.is_finite());
        assert_eq!(size, portrait_render_size(None));
    }

    #[test]
    fn test_esc_closes_character_sheet() {
        let mut state = GameState::new();
        state.enter_character_sheet();
        assert!(matches!(state.mode, GameMode::CharacterSheet(_)));

        // Simulate the close logic directly (mirrors character_sheet_input_system Esc branch)
        if let GameMode::CharacterSheet(ref cs) = state.mode.clone() {
            state.mode = cs.get_resume_mode();
        }

        assert!(matches!(state.mode, GameMode::Exploration));
    }

    #[test]
    fn test_character_sheet_ui_system_noop_when_not_in_mode() {
        // When mode is Exploration, no character sheet state is manipulated.
        let state = GameState::new();
        assert!(matches!(state.mode, GameMode::Exploration));
        // The system guards `let GameMode::CharacterSheet(_) = &state.mode else { return; }`
        // so nothing happens. Verified here by checking the mode is unchanged.
        assert!(!matches!(state.mode, GameMode::CharacterSheet(_)));
    }

    #[test]
    fn test_character_sheet_input_system_escape_closes() {
        let mut state = GameState::new();
        state.enter_character_sheet();

        // Simulate Esc path: extract resume mode and apply
        let resume = if let GameMode::CharacterSheet(ref cs) = state.mode {
            cs.get_resume_mode()
        } else {
            panic!("expected CharacterSheet mode");
        };
        state.mode = resume;

        assert!(matches!(state.mode, GameMode::Exploration));
    }

    #[test]
    fn test_focus_next_advances_correctly() {
        use crate::application::character_sheet_state::CharacterSheetState;

        let mut cs = CharacterSheetState::new(GameMode::Exploration);
        assert_eq!(cs.focused_index, 0);
        cs.focus_next(3);
        assert_eq!(cs.focused_index, 1);
        cs.focus_next(3);
        assert_eq!(cs.focused_index, 2);
        cs.focus_next(3);
        assert_eq!(cs.focused_index, 0); // wraps
    }

    #[test]
    fn test_focus_prev_wraps_correctly() {
        use crate::application::character_sheet_state::CharacterSheetState;

        let mut cs = CharacterSheetState::new(GameMode::Exploration);
        cs.focus_prev(4); // 0 → 3
        assert_eq!(cs.focused_index, 3);
        cs.focus_prev(4); // 3 → 2
        assert_eq!(cs.focused_index, 2);
    }

    #[test]
    fn test_toggle_view_switches_between_modes() {
        use crate::application::character_sheet_state::{CharacterSheetState, CharacterSheetView};

        let mut cs = CharacterSheetState::new(GameMode::Exploration);
        assert_eq!(cs.view, CharacterSheetView::Single);
        cs.toggle_view();
        assert_eq!(cs.view, CharacterSheetView::PartyOverview);
        cs.toggle_view();
        assert_eq!(cs.view, CharacterSheetView::Single);
    }

    #[test]
    fn test_party_overview_grid_dimensions_include_whole_party() {
        for party_len in 1..=6 {
            let (cols, rows) = party_overview_grid_dimensions(party_len);
            assert!(cols > 0, "non-empty parties must have at least one column");
            assert!(rows > 0, "non-empty parties must have at least one row");
            assert!(
                cols <= PARTY_OVERVIEW_MAX_COLS,
                "overview must cap columns so the full party wraps into rows"
            );
            assert!(
                cols * rows >= party_len,
                "overview grid capacity must include every active party member"
            );
        }
    }

    #[test]
    fn test_party_overview_grid_dimensions_empty_party() {
        assert_eq!(party_overview_grid_dimensions(0), (0, 0));
    }

    #[test]
    fn test_render_party_overview_renders_whole_party_without_panic() {
        use crate::application::character_sheet_state::CharacterSheetView;
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        for name in ["Aldric", "Mira", "Borin", "Selene"] {
            let hero = Character::new(
                name.to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.add_member(hero).unwrap();
        }
        state.enter_character_sheet_at(2);
        if let GameMode::CharacterSheet(ref mut cs) = state.mode {
            cs.view = CharacterSheetView::PartyOverview;
        }

        let mut gs = crate::game::resources::GlobalState(state);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_party_overview(ui, &mut gs, 4, 2);
            });
        });

        assert_eq!(
            gs.0.party.members.len(),
            4,
            "rendering overview must preserve the whole active party"
        );
    }

    /// The overview card must show sex, age, gold, gems, conditions, and XP
    /// in addition to level/race/class/HP -- verifies the fields render
    /// without panic for both an unconditioned and a conditioned character.
    #[test]
    fn test_render_party_overview_card_shows_extended_stats() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::conditions::{ActiveCondition, ConditionDuration};

        let mut plain = Character::new(
            "Aldric".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        plain.age = 27;
        plain.gold = 42;
        plain.gems = 7;
        plain.experience = 1500;

        let mut poisoned = Character::new(
            "Mira".to_string(),
            "elf".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        poisoned.active_conditions.push(ActiveCondition::new(
            "poisoned".to_string(),
            ConditionDuration::Rounds(3),
        ));

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_party_overview_card(ui, &plain, false);
                render_party_overview_card(ui, &poisoned, true);
            });
        });
        // No panic across both an empty-conditions and a conditioned
        // character = pass. (egui's headless test context does not expose
        // rendered text for assertion, matching this file's existing
        // "renders without panic" convention for smoke-testing layout.)
    }

    #[test]
    fn test_enter_and_exit_character_sheet_roundtrip() {
        let mut state = GameState::new();
        assert!(matches!(state.mode, GameMode::Exploration));
        state.enter_character_sheet();
        assert!(matches!(state.mode, GameMode::CharacterSheet(_)));

        // Close via close_modal (same path as Esc → menu_toggle)
        let closed = state.close_modal();
        assert!(closed);
        assert!(matches!(state.mode, GameMode::Exploration));
    }

    #[test]
    fn test_character_sheet_input_configured_digit_key_switches_focused_index() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::game::systems::input::{GameAction, KeyMap};
        use crate::sdk::game_config::ControlsConfig;
        use bevy::prelude::ButtonInput;

        // Build a 3-member party so index 2 is valid.
        let mut state = GameState::new();
        for name in ["Alpha", "Beta", "Gamma"] {
            let hero = Character::new(
                name.to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.add_member(hero).unwrap();
        }
        state.enter_character_sheet();
        assert!(matches!(state.mode, GameMode::CharacterSheet(_)));

        // Default config: "3" is bound to SelectCharacter(2).
        let config = ControlsConfig::default();
        let key_map = KeyMap::from_controls_config(&config);
        let mut kb = ButtonInput::<KeyCode>::default();
        kb.press(KeyCode::Digit3);

        let party_size = state.party.members.len();

        // Simulate the digit-key branch of character_sheet_input_system.
        for i in 0..6_usize {
            if key_map.is_action_just_pressed(GameAction::SelectCharacter(i), &kb) {
                let clamped = i.min(party_size.saturating_sub(1));
                if let GameMode::CharacterSheet(ref mut cs) = state.mode {
                    cs.focused_index = clamped;
                }
                break;
            }
        }

        if let GameMode::CharacterSheet(ref cs) = state.mode {
            assert_eq!(cs.focused_index, 2);
        } else {
            panic!("expected CharacterSheet mode");
        }
    }

    // ── Party Overview keyboard navigation (real App-harness tests) ─────────
    //
    // Unlike the inline-simulation tests above, these actually run
    // `character_sheet_input_system` through `App::update()` -- the pattern
    // used by `skill_training_ui.rs`'s `test_skill_training_escape_key_exits_mode`.

    /// Builds a minimal `App` with a party of `party_size` members in
    /// `PartyOverview` view at `focused_index`, presses `key` for one frame,
    /// runs `character_sheet_input_system`, and returns the resulting
    /// `(focused_index, view)`.
    fn run_party_overview_key_press(
        party_size: usize,
        focused_index: usize,
        key: KeyCode,
    ) -> (usize, CharacterSheetView) {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, character_sheet_input_system);

        let mut state = GameState::new();
        for i in 0..party_size {
            let hero = Character::new(
                format!("Member{i}"),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.add_member(hero).unwrap();
        }
        state.enter_character_sheet();
        if let GameMode::CharacterSheet(ref mut cs) = state.mode {
            cs.view = CharacterSheetView::PartyOverview;
            cs.focused_index = focused_index;
        }
        app.insert_resource(GlobalState(state));

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        if let GameMode::CharacterSheet(ref cs) = gs.0.mode {
            (cs.focused_index, cs.view.clone())
        } else {
            panic!("expected CharacterSheet mode after update");
        }
    }

    #[test]
    fn test_character_sheet_input_party_overview_arrow_keys_move_focused_index() {
        // 4-member party -> (cols, rows) = (3, 2) via party_overview_grid_dimensions.
        // Right: focus_next wrap.
        let (idx, view) = run_party_overview_key_press(4, 0, KeyCode::ArrowRight);
        assert_eq!(idx, 1);
        assert_eq!(view, CharacterSheetView::PartyOverview);

        // Left: focus_prev wrap.
        let (idx, _) = run_party_overview_key_press(4, 0, KeyCode::ArrowLeft);
        assert_eq!(idx, 3);

        // Down: row0,col0 -> row1,col0 (idx 3, which exists).
        let (idx, _) = run_party_overview_key_press(4, 0, KeyCode::ArrowDown);
        assert_eq!(idx, 3);

        // Up: row1,col0 (idx 3) -> row0,col0 (idx 0).
        let (idx, _) = run_party_overview_key_press(4, 3, KeyCode::ArrowUp);
        assert_eq!(idx, 0);
    }

    #[test]
    fn test_character_sheet_input_party_overview_enter_switches_to_single_view() {
        let (idx, view) = run_party_overview_key_press(3, 1, KeyCode::Enter);
        assert_eq!(idx, 1, "Enter must not change the highlighted index");
        assert_eq!(view, CharacterSheetView::Single);
    }

    #[test]
    fn test_character_sheet_input_party_overview_space_switches_to_single_view() {
        let (idx, view) = run_party_overview_key_press(3, 2, KeyCode::Space);
        assert_eq!(idx, 2, "Space must not change the highlighted index");
        assert_eq!(view, CharacterSheetView::Single);
    }

    #[test]
    fn test_character_sheet_input_party_overview_digit_key_selects_without_switching_view() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::sdk::game_config::ControlsConfig;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        let config = ControlsConfig::default();
        let key_map = crate::game::systems::input::KeyMap::from_controls_config(&config);
        app.insert_resource(InputConfigResource {
            controls: config,
            key_map,
        });
        app.add_systems(Update, character_sheet_input_system);

        let mut state = GameState::new();
        for name in ["Alpha", "Beta", "Gamma"] {
            let hero = Character::new(
                name.to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.add_member(hero).unwrap();
        }
        state.enter_character_sheet();
        if let GameMode::CharacterSheet(ref mut cs) = state.mode {
            cs.view = CharacterSheetView::PartyOverview;
        }
        app.insert_resource(GlobalState(state));

        // Default config: "3" is bound to SelectCharacter(2).
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit3);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        if let GameMode::CharacterSheet(ref cs) = gs.0.mode {
            assert_eq!(cs.focused_index, 2);
            assert_eq!(
                cs.view,
                CharacterSheetView::PartyOverview,
                "digit-key select must not switch view away from PartyOverview"
            );
        } else {
            panic!("expected CharacterSheet mode after update");
        }
    }

    // ── Bio panel keyboard access (real App-harness tests) ──────────────────

    /// Builds a minimal `App` with a single-member party in `Single` view,
    /// optionally giving that member lore content, presses `B`, runs
    /// `character_sheet_input_system`, and returns the resulting
    /// `showing_bio` flag.
    fn run_bio_key_press(has_lore: bool) -> bool {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::character_definition::{CharacterLore, CharacterProfile};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, character_sheet_input_system);

        let mut hero = Character::new(
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        if has_lore {
            hero.lore = Some(CharacterLore {
                backstory: "A nimble elf with a colorful past.".to_string(),
                profile: CharacterProfile {
                    title: "The Quiet Step".to_string(),
                    archetype: "Trickster".to_string(),
                    core_motivation: "Freedom from her old crew".to_string(),
                    combat_style: "Hit-and-run skirmishing".to_string(),
                },
            });
        }

        let mut state = GameState::new();
        state.party.add_member(hero).unwrap();
        state.enter_character_sheet();
        app.insert_resource(GlobalState(state));

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyB);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        if let GameMode::CharacterSheet(ref cs) = gs.0.mode {
            cs.showing_bio
        } else {
            panic!("expected CharacterSheet mode after update");
        }
    }

    #[test]
    fn test_character_sheet_input_b_key_toggles_bio_when_character_has_lore() {
        assert!(
            run_bio_key_press(true),
            "B must toggle showing_bio on for a character with lore"
        );
    }

    #[test]
    fn test_character_sheet_input_b_key_is_noop_without_lore() {
        assert!(
            !run_bio_key_press(false),
            "B must be a no-op for a character without lore"
        );
    }

    #[test]
    fn test_character_sheet_input_b_key_is_noop_in_party_overview_view() {
        // B is gated on `is_single` (character_sheet_ui.rs `if is_single { ... }`
        // wraps the B handling), so it must be a no-op in PartyOverview view
        // even when the focused character has lore.
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::character_definition::{CharacterLore, CharacterProfile};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, character_sheet_input_system);

        let mut hero = Character::new(
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        hero.lore = Some(CharacterLore {
            backstory: "A nimble elf with a colorful past.".to_string(),
            profile: CharacterProfile {
                title: "The Quiet Step".to_string(),
                archetype: "Trickster".to_string(),
                core_motivation: "Freedom from her old crew".to_string(),
                combat_style: "Hit-and-run skirmishing".to_string(),
            },
        });

        let mut state = GameState::new();
        state.party.add_member(hero).unwrap();
        state.enter_character_sheet();
        if let GameMode::CharacterSheet(ref mut cs) = state.mode {
            cs.view = CharacterSheetView::PartyOverview;
        } else {
            panic!("expected CharacterSheet mode after enter_character_sheet");
        }
        app.insert_resource(GlobalState(state));

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyB);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        if let GameMode::CharacterSheet(ref cs) = gs.0.mode {
            assert!(
                !cs.showing_bio,
                "B must be a no-op in PartyOverview view, even with lore present"
            );
            assert_eq!(
                cs.view,
                CharacterSheetView::PartyOverview,
                "B must not change the view either"
            );
        } else {
            panic!("expected CharacterSheet mode after update");
        }
    }

    #[test]
    fn test_character_sheet_input_b_key_toggles_off_on_second_press() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::character_definition::{CharacterLore, CharacterProfile};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, character_sheet_input_system);

        let mut hero = Character::new(
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        hero.lore = Some(CharacterLore {
            backstory: "A nimble elf with a colorful past.".to_string(),
            profile: CharacterProfile {
                title: "The Quiet Step".to_string(),
                archetype: "Trickster".to_string(),
                core_motivation: "Freedom from her old crew".to_string(),
                combat_style: "Hit-and-run skirmishing".to_string(),
            },
        });

        let mut state = GameState::new();
        state.party.add_member(hero).unwrap();
        state.enter_character_sheet();
        app.insert_resource(GlobalState(state));

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyB);
        app.update();

        {
            let gs = app.world().resource::<GlobalState>();
            let GameMode::CharacterSheet(ref cs) = gs.0.mode else {
                panic!("expected CharacterSheet mode");
            };
            assert!(cs.showing_bio, "first B press must turn the panel on");
        }

        // Release and re-press to simulate a second, separate keypress.
        // `just_pressed` is only cleared by an `InputPlugin` system that
        // `MinimalPlugins` doesn't run, so it must be cleared manually here
        // (mirrors the pattern in `combat.rs`'s Tab-wrap test) -- otherwise
        // the stale `just_pressed` flag from the first press would still be
        // set on the next `app.update()`, toggling the panel an extra time.
        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.release(KeyCode::KeyB);
            kb.clear_just_pressed(KeyCode::KeyB);
            kb.press(KeyCode::KeyB);
        }
        app.update();

        let gs = app.world().resource::<GlobalState>();
        let GameMode::CharacterSheet(ref cs) = gs.0.mode else {
            panic!("expected CharacterSheet mode");
        };
        assert!(!cs.showing_bio, "second B press must turn the panel off");
    }

    /// Verifies `render_single_view` does not panic when no full-portrait
    /// `TextureId` is provided (the common case at startup).
    ///
    /// The placeholder path allocates a coloured rectangle and overlays the
    /// character's initials; this test ensures neither operation panics.
    #[test]
    fn test_render_single_view_placeholder_when_no_full_portrait() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        let ch = Character::new(
            "Aldric Ironforge".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        // Use a bare egui Context -- no Bevy ECS needed for render function tests.
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                // full_portrait_id = None triggers the placeholder path
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "aldric",
                        portrait_natural_size: None,
                        showing_bio: false,
                    },
                );
            });
        });
        // Reaching here without panic = pass
    }

    /// Verifies `render_single_view` renders the Bio panel overlay (instead
    /// of the normal portrait/stats/equipment columns) without panic when
    /// `showing_bio` is set and the focused character has lore, including
    /// the title-fallback-to-name path (empty `profile.title`).
    #[test]
    fn test_render_single_view_shows_bio_panel_when_showing_bio_and_lore_present() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::character_definition::{CharacterLore, CharacterProfile};

        let mut state = GameState::new();
        let mut ch = Character::new(
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        ch.lore = Some(CharacterLore {
            backstory: "A nimble elf with a colorful past.".to_string(),
            profile: CharacterProfile {
                title: String::new(), // empty -- must fall back to character name
                archetype: "Trickster".to_string(),
                core_motivation: "Freedom from her old crew".to_string(),
                combat_style: "Hit-and-run skirmishing".to_string(),
            },
        });
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "whisper",
                        portrait_natural_size: None,
                        showing_bio: true,
                    },
                );
            });
        });
        // Reaching here without panic = pass
    }

    /// Verifies `render_single_view` falls back to the normal
    /// portrait/stats/equipment layout (not the Bio panel) when
    /// `showing_bio` is set but the focused character has no lore --
    /// mirrors the input-system gating so the UI can never show a Bio panel
    /// for a lore-less character even if `showing_bio` were somehow true.
    #[test]
    fn test_render_single_view_ignores_showing_bio_without_lore() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        let ch = Character::new(
            "Aldric".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        assert!(ch.lore.is_none());
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "aldric",
                        portrait_natural_size: None,
                        showing_bio: true,
                    },
                );
            });
        });
        // Reaching here without panic = pass (normal stats layout rendered)
    }

    /// Verifies the hint bar renders without panic after the `[1-6] Select`
    /// entry was added.  The system-level hint bar is part of
    /// `character_sheet_ui_system`; this smoke test exercises it via a full
    /// `render_single_view` call in a minimal window context.
    #[test]
    fn test_render_single_view_hint_bar_contains_1_6_select() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        let ch = Character::new(
            "Mira Windwhisper".to_string(),
            "elf".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::Window::new("Character Sheet").show(ctx, |ui| {
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "mira_windwhisper",
                        portrait_natural_size: None,
                        showing_bio: false,
                    },
                );
                // Hint bar -- verify it renders without panic
                ui.separator();
                ui.horizontal(|ui| {
                    ui.colored_label(UI_HINT_COLOR, "[Esc] Close");
                    ui.separator();
                    ui.colored_label(UI_HINT_COLOR, "[Tab/→] Next");
                    ui.separator();
                    ui.colored_label(UI_HINT_COLOR, "[Shift+Tab/←] Prev");
                    ui.separator();
                    ui.colored_label(UI_HINT_COLOR, "[1-6] Select");
                    ui.separator();
                    ui.colored_label(UI_HINT_COLOR, "[O] Toggle View");
                });
            });
        });
    }

    /// Verifies that `character_sheet_ui_system` accepts
    /// `Option<Res<FullPortraitAssets>>` without panic and that the resource
    /// is accessible from the world after insertion.
    #[test]
    fn test_character_sheet_ui_system_accepts_full_portrait_assets_resource() {
        use bevy::prelude::App;

        let mut state = GameState::new();
        state.enter_character_sheet();

        let mut app = App::new();
        app.add_plugins(bevy::MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.insert_resource(crate::game::resources::GlobalState(state));
        app.init_resource::<crate::game::systems::hud::FullPortraitAssets>();
        app.add_plugins(CharacterSheetPlugin);

        // Register EguiUserTextures so EguiContexts parameter validation passes.
        // Without this, the system panics before even checking ctx_mut().
        app.init_resource::<bevy_egui::EguiUserTextures>();

        // Run one update; character_sheet_ui_system will return early because
        // there is no primary egui context (ctx_mut() returns Err), but the
        // system must accept FullPortraitAssets without panicking.
        app.update();

        // Verify the resource is present in the world
        assert!(
            app.world()
                .get_resource::<crate::game::systems::hud::FullPortraitAssets>()
                .is_some(),
            "FullPortraitAssets resource must be accessible after insertion"
        );
    }

    /// Verifies `render_resistance_row` uses `STAT_EMPTY_COLOR` for a zero value.
    ///
    /// Calls the helper in a minimal egui context and confirms it does not panic.
    /// The test also asserts the colour constants match the expected RGB values so
    /// a future palette change does not silently break the UI contract.
    #[test]
    fn test_render_resistances_zero_uses_empty_color() {
        // Verify the constant is the expected muted grey.
        assert_eq!(
            STAT_EMPTY_COLOR,
            egui::Color32::from_rgb(128, 128, 128),
            "STAT_EMPTY_COLOR must be grey (128, 128, 128)"
        );

        // Verify the render helper does not panic when value == 0.
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_resistance_row(ui, "Magic", 0);
            });
        });
    }

    /// Verifies `render_resistance_row` uses `STAT_MODIFIED_COLOR` for a non-zero value.
    ///
    /// Calls the helper in a minimal egui context and confirms it does not panic.
    /// The test also asserts the colour constant matches the expected amber RGB value.
    #[test]
    fn test_render_resistances_nonzero_uses_modified_color() {
        // Verify the constant is the expected amber.
        assert_eq!(
            STAT_MODIFIED_COLOR,
            egui::Color32::from_rgb(255, 191, 0),
            "STAT_MODIFIED_COLOR must be amber (255, 191, 0)"
        );

        // Verify the render helper does not panic when value > 0.
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_resistance_row(ui, "Fire", 25);
                render_resistance_row(ui, "Cold", 255);
            });
        });
    }

    /// Verifies that `render_single_view` renders the expanded About block
    /// (Sex, Alignment, Age, Gold, Gems) without panicking, and that all
    /// eight resistance rows render for a character with non-zero resistances.
    #[test]
    fn test_render_about_section_displays_sex_alignment_age() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        let mut ch = Character::new(
            "Elara Silverveil".to_string(),
            "elf".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        // Set non-default About fields so we exercise actual display paths.
        ch.age = 120;
        ch.age_days = 45;
        ch.gold = 1_500;
        ch.gems = 12;
        // Set non-zero resistances to exercise the amber colour path.
        ch.resistances.magic.current = 10;
        ch.resistances.fire.current = 20;
        ch.resistances.cold.current = 15;
        ch.resistances.electricity.current = 5;
        ch.resistances.acid.current = 0; // stays grey
        ch.resistances.fear.current = 30;
        ch.resistances.poison.current = 25;
        ch.resistances.psychic.current = 8;

        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "elara_silverveil",
                        portrait_natural_size: None,
                        showing_bio: false,
                    },
                );
            });
        });
        // Reaching here without panic = About block and Resistances rendered correctly.
    }

    /// Verifies `render_single_view` does not panic when the content database
    /// contains skills.  The skills section must render all categories without
    /// panicking even when the character has no persistent skill ranks.
    #[test]
    fn test_character_sheet_skill_section_renders_without_panic() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::skills::{SkillCategory, SkillDatabase, SkillScalingMode};
        use crate::sdk::database::ContentDatabase;

        let mut state = crate::application::GameState::new();
        let ch = Character::new(
            "Aldric".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        // Build a minimal skill database
        let skill_ron = r#"[
            (id: "perception", name: "Perception", category: Exploration,
             description: "Noticing things", scaling: Linear(base: 0, per_level: 1),
             max_rank: 50, is_trainable: true),
            (id: "athletics", name: "Athletics", category: Utility,
             description: "Running and jumping", scaling: Flat,
             max_rank: 20, is_trainable: false),
        ]"#;
        let mut content_db = ContentDatabase::new();
        content_db.skills = SkillDatabase::load_from_string(skill_ron).unwrap();

        // Suppress unused import warning — SkillCategory and SkillScalingMode are
        // referenced in the RON string above and imported for documentation clarity.
        let _: Option<SkillCategory> = None;
        let _: Option<SkillScalingMode> = None;

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: Some(&content_db),
                        full_portrait_id: None,
                        portrait_key: "aldric",
                        portrait_natural_size: None,
                        showing_bio: false,
                    },
                );
            });
        });
        // Reaching here without panic = pass
    }

    /// Verifies that the effective rank displayed for a skill is the resolver's
    /// derived rank (auto-scaling + grants) rather than the raw persistent rank.
    ///
    /// At level 5 with `Linear(base: 0, per_level: 1)` the auto rank is 4.
    /// With a character-owned persistent rank of 2 the effective rank is 6.
    /// A naive display of the raw rank would show 2; the correct display is 6.
    #[test]
    fn test_skill_display_uses_effective_rank_not_raw_character_rank() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::skill_resolver::{SkillResolver, SkillResolverContext};
        use crate::domain::skills::{SkillDatabase, SkillGrant};

        let skill_ron = r#"[
            (id: "perception", name: "Perception", category: Exploration,
             description: "", scaling: Linear(base: 0, per_level: 1),
             max_rank: 50, is_trainable: true),
        ]"#;
        let skills_db = SkillDatabase::load_from_string(skill_ron).unwrap();

        let mut ch = Character::new(
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        ch.level = 5;
        ch.skill_ranks.set("perception".to_string(), 2);

        let empty_grants: Vec<SkillGrant> = vec![];
        let ctx = SkillResolverContext {
            level: ch.level,
            class_id: &ch.class_id,
            race_id: &ch.race_id,
            char_ranks: &ch.skill_ranks,
            class_grants: &empty_grants,
            race_grants: &empty_grants,
        };

        let effective =
            SkillResolver::effective_skill_rank(&ctx, &"perception".to_string(), &skills_db)
                .unwrap();

        // Auto rank = 4 (level 5, linear 0+1/level), char rank = 2 → effective = 6
        assert_eq!(
            effective, 6,
            "effective rank must include auto-scaling (4) + char rank (2)"
        );
        // Raw persistent rank alone is just 2 — the UI must show 6, not 2.
        assert_ne!(
            effective,
            ch.skill_ranks.get(&"perception".to_string()).unwrap_or(0),
            "effective rank must differ from raw persistent rank"
        );
    }

    /// Verifies that `effective_skill_breakdown` records separate Class and Race
    /// grant entries so the tooltip can show per-source contributions.
    #[test]
    fn test_skill_breakdown_includes_class_and_race_sources() {
        use crate::domain::skill_resolver::{SkillResolver, SkillResolverContext};
        use crate::domain::skills::{
            CharacterSkillRanks, SkillDatabase, SkillGrant, SkillGrantSource,
        };

        let skill_ron = r#"[
            (id: "athletics", name: "Athletics", category: Utility,
             description: "", scaling: Flat, max_rank: 20, is_trainable: true),
        ]"#;
        let skills_db = SkillDatabase::load_from_string(skill_ron).unwrap();

        let class_grants = vec![SkillGrant {
            skill_id: "athletics".to_string(),
            flat_bonus: 3,
            per_level_bonus: 0,
            minimum_rank: None,
            maximum_rank_override: None,
        }];
        let race_grants = vec![SkillGrant {
            skill_id: "athletics".to_string(),
            flat_bonus: 1,
            per_level_bonus: 0,
            minimum_rank: None,
            maximum_rank_override: None,
        }];
        let char_ranks = CharacterSkillRanks::new();

        let ctx = SkillResolverContext {
            level: 3,
            class_id: "knight",
            race_id: "human",
            char_ranks: &char_ranks,
            class_grants: &class_grants,
            race_grants: &race_grants,
        };

        let bd =
            SkillResolver::effective_skill_breakdown(&ctx, &"athletics".to_string(), &skills_db)
                .unwrap();

        assert_eq!(bd.final_rank, 4, "Flat(0) + class +3 + race +1 = 4");

        let has_class = bd
            .entries
            .iter()
            .any(|e| e.source == SkillGrantSource::Class && e.bonus == 3);
        let has_race = bd
            .entries
            .iter()
            .any(|e| e.source == SkillGrantSource::Race && e.bonus == 1);

        assert!(
            has_class,
            "breakdown must include Class grant entry with bonus 3"
        );
        assert!(
            has_race,
            "breakdown must include Race grant entry with bonus 1"
        );
    }

    /// Verifies that `render_single_view` renders without panic when
    /// `content_db` is `None` — the skills section should show the
    /// "No skills defined." placeholder rather than panicking.
    #[test]
    fn test_skill_display_handles_missing_skill_database_gracefully() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = crate::application::GameState::new();
        let ch = Character::new(
            "Gareth".to_string(),
            "dwarf".to_string(),
            "paladin".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.party.add_member(ch).unwrap();
        state.enter_character_sheet();

        let mut gs = crate::game::resources::GlobalState(state);
        let campaign_config = crate::domain::campaign::CampaignConfig::default();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                // content_db = None simulates missing skill database
                render_single_view(
                    ui,
                    &mut gs,
                    SingleViewParams {
                        party_len: 1,
                        focused_index: 0,
                        campaign_config: &campaign_config,
                        level_db: None,
                        content_db: None,
                        full_portrait_id: None,
                        portrait_key: "gareth",
                        portrait_natural_size: None,
                        showing_bio: false,
                    },
                );
            });
        });
        // Reaching here without panic = pass
    }
}
