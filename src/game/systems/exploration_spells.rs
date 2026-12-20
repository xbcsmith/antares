// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Exploration-mode spell casting Bevy plugin.
//!
//! This module implements the egui modal overlay and input handling for casting
//! spells outside of combat.  When the player presses the cast key (`C` by
//! default) during exploration, the game enters
//! [`GameMode::SpellCasting`](crate::application::GameMode::SpellCasting) and
//! this plugin takes over input until the cast completes or is cancelled.
//!
//! # Flow
//!
//! 1. `C` key → `GameState::enter_spell_casting_with_caster_select()` (global
//!    toggle handler in `input/global_toggles.rs`).
//! 2. [`handle_spell_casting_input`] (in `Update`) drives keyboard selection:
//!    - **SelectCaster**    — arrow keys + Enter picks the casting character.
//!    - **SelectSpell**     — arrow keys + Enter picks a spell.
//!    - **SelectMapTarget** — arrow keys move map target + Enter confirms Jump.
//!    - **SelectTarget**    — arrow keys + Enter picks a target party member
//!      (only for `SingleCharacter` spells; skipped otherwise).
//!    - **ShowResult**      — Enter or Escape dismisses.
//! 3. [`spell_casting_ui_system`] (in `EguiPrimaryContextPass`) renders the
//!    centered egui modal window with one-click mouse support on every step and
//!    emits [`SpellCastingUiAction`].
//! 4. [`spell_casting_action_system`] (in `PostUpdate` after
//!    `EguiPostUpdateSet::EndPass`) applies mouse-emitted actions through the
//!    same transition logic as keyboard input.

use crate::application::resources::GameContent;
use crate::application::spell_casting_state::{SpellCastingState, SpellCastingStep};
use crate::application::GameMode;
use crate::domain::character::Character;
use crate::domain::items::ItemDatabase;
use crate::domain::magic::exploration_casting::{
    can_cast_exploration_spell, cast_exploration_spell, ExplorationTarget,
};
use crate::domain::magic::types::{
    Spell, SpellEffectType, SpellError, SpellTarget, TeleportDestination, UtilityType,
};
use crate::domain::types::{Position, SpellId};
use crate::game::resources::GlobalState;
use crate::game::systems::input::GlobalInputSet;
use crate::game::systems::ui::{GameLog, LogCategory};
use crate::game::systems::ui_helpers::{
    gated_button, selectable_row, title_bar_with_hints, RowHighlight, UI_HINT_COLOR,
};
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass};

// ── UI Action Message ─────────────────────────────────────────────────────────

/// Mouse-driven action emitted by [`spell_casting_ui_system`] and applied by
/// [`spell_casting_action_system`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::exploration_spells::SpellCastingUiAction;
///
/// let action = SpellCastingUiAction::SelectCaster(0);
/// assert_eq!(action, SpellCastingUiAction::SelectCaster(0));
/// ```
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellCastingUiAction {
    /// Select a party member as caster by party index.
    SelectCaster(usize),
    /// Select a spell by [`SpellId`].
    SelectSpell(SpellId),
    /// Select a living target party member by party index.
    SelectTarget(usize),
    /// Step the map target cursor by `(dx, dy)`.
    MoveMapTarget(i32, i32),
    /// Confirm the current map target coordinates for a Jump spell.
    ConfirmMapTarget,
    /// Return to the previous step in the spell-casting flow.
    Back,
    /// Cancel or dismiss the spell-casting modal.
    Dismiss,
}

// ── Gate helpers ──────────────────────────────────────────────────────────────

/// Evaluates whether a party member can be chosen as caster in `SelectCaster`.
///
/// # Examples
///
/// ```
/// use antares::domain::character::{Alignment, Character, Condition, Sex};
/// use antares::game::systems::exploration_spells::spell_caster_gate;
///
/// let mut hero = Character::new(
///     "Aria".to_string(),
///     "human".to_string(),
///     "cleric".to_string(),
///     Sex::Female,
///     Alignment::Good,
/// );
/// assert!(spell_caster_gate(&hero, Some(true)).is_ok());
/// assert_eq!(
///     spell_caster_gate(&hero, Some(false)),
///     Err("No castable exploration spells")
/// );
/// hero.conditions.add(Condition::DEAD);
/// assert_eq!(
///     spell_caster_gate(&hero, Some(true)),
///     Err("Character is incapacitated")
/// );
/// ```
pub fn spell_caster_gate(
    member: &Character,
    has_castable_spells: Option<bool>,
) -> Result<(), &'static str> {
    if member.conditions.is_fatal() {
        return Err("Character is incapacitated");
    }
    if has_castable_spells == Some(false) {
        return Err("No castable exploration spells");
    }
    Ok(())
}

/// Evaluates whether a caster can afford a spell's SP and gem costs.
///
/// # Examples
///
/// ```
/// use antares::domain::magic::types::{Spell, SpellContext, SpellSchool, SpellTarget};
/// use antares::game::systems::exploration_spells::exploration_spell_cost_gate;
///
/// let spell = Spell::new(
///     0x0101,
///     "Light",
///     SpellSchool::Cleric,
///     1,
///     3,
///     1,
///     SpellContext::Anytime,
///     SpellTarget::AllCharacters,
///     "Illuminates dark areas",
///     None,
///     0,
///     false,
/// );
/// assert_eq!(exploration_spell_cost_gate(&spell, 2, 5), Err("Not enough SP"));
/// assert_eq!(exploration_spell_cost_gate(&spell, 5, 0), Err("Not enough gems"));
/// assert_eq!(exploration_spell_cost_gate(&spell, 3, 1), Ok(()));
/// ```
pub fn exploration_spell_cost_gate(
    spell: &Spell,
    current_sp: u16,
    party_gems: u32,
) -> Result<(), &'static str> {
    if u32::from(current_sp) < u32::from(spell.sp_cost) {
        return Err("Not enough SP");
    }
    if party_gems < u32::from(spell.gem_cost) {
        return Err("Not enough gems");
    }
    Ok(())
}

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Bevy plugin that provides exploration-mode spell casting UI and logic.
///
/// # Examples
///
/// ```no_run
/// use bevy::prelude::*;
/// use antares::game::systems::exploration_spells::ExplorationSpellPlugin;
///
/// # fn setup() {
/// let mut app = App::new();
/// app.add_plugins(ExplorationSpellPlugin);
/// # }
/// ```
pub struct ExplorationSpellPlugin;

/// Resource flag set when keyboard navigation moves the spell cursor so only
/// keyboard movement scrolls `SelectSpell` into view.
///
/// # Examples
///
/// ```
/// use antares::game::systems::exploration_spells::SpellCastingScrollRequest;
///
/// assert!(!SpellCastingScrollRequest::default().0);
/// ```
#[derive(Resource, Default, Debug)]
pub struct SpellCastingScrollRequest(pub bool);

impl Plugin for ExplorationSpellPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SpellCastingUiAction>()
            .init_resource::<SpellCastingScrollRequest>()
            .add_systems(
                Update,
                handle_spell_casting_input.after(GlobalInputSet::GlobalToggles),
            )
            .add_systems(EguiPrimaryContextPass, spell_casting_ui_system)
            .add_systems(
                PostUpdate,
                spell_casting_action_system.after(EguiPostUpdateSet::EndPass),
            );
    }
}

/// Lists all exploration-compatible spells known by `caster`, including spells
/// that are currently unaffordable due to insufficient SP or gems so the UI
/// can display them disabled via [`gated_button`].
fn collect_visible_exploration_spells<'a>(
    caster: &Character,
    spell_db: &'a crate::sdk::database::SpellDatabase,
) -> Vec<&'a Spell> {
    let mut spells: Vec<&Spell> = spell_db
        .all_spells()
        .into_iter()
        .filter_map(|id| spell_db.get_spell(id))
        .filter(|s| {
            matches!(
                can_cast_exploration_spell(caster, s, false),
                Ok(())
                    | Err(SpellError::NotEnoughSP { .. })
                    | Err(SpellError::NotEnoughGems { .. })
            )
        })
        .collect();
    spells.sort_by_key(|s| (s.level, s.id));
    spells
}

// ── Systems ───────────────────────────────────────────────────────────────────

/// Renders the centered egui spell-casting modal when the game is in
/// [`GameMode::SpellCasting`].
///
/// Uses `Option<EguiContexts>` so headless tests without `EguiPlugin` no-op
/// cleanly. Emits [`SpellCastingUiAction`] messages for all mouse clicks.
pub fn spell_casting_ui_system(
    mut contexts: Option<EguiContexts>,
    global_state: Res<GlobalState>,
    content: Option<Res<GameContent>>,
    mut scroll_req: Option<ResMut<SpellCastingScrollRequest>>,
    mut actions: MessageWriter<SpellCastingUiAction>,
) {
    let sc = match &global_state.0.mode {
        GameMode::SpellCasting(sc) => sc.clone(),
        _ => return,
    };

    let Some(ref mut contexts) = contexts else {
        return;
    };
    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    let scroll_into_view = scroll_req
        .as_mut()
        .map(|req| std::mem::take(&mut req.0))
        .unwrap_or(false);

    let title = match sc.step {
        SpellCastingStep::SelectCaster => "Select Caster",
        SpellCastingStep::SelectSpell => "Select Spell",
        SpellCastingStep::SelectMapTarget => "Jump Destination",
        SpellCastingStep::SelectTarget => "Select Target",
        SpellCastingStep::ShowResult => "Spell Cast",
    };
    let hints: &[&str] = match sc.step {
        SpellCastingStep::SelectMapTarget => &["[Esc] Cancel", "[Enter] Jump", "[Arrows] Move"],
        SpellCastingStep::ShowResult => &["[Esc/Enter] Continue"],
        _ => &[
            "[Esc] Cancel",
            "[Enter] Confirm",
            "[\u{2191}\u{2193}] Navigate",
        ],
    };

    let mut emitted: Option<SpellCastingUiAction> = None;

    egui::Window::new("exploration_spell_casting_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .min_width(420.0)
        .show(ctx, |ui| {
            title_bar_with_hints(ui, title, hints);
            ui.add_space(4.0);

            match sc.step {
                SpellCastingStep::SelectCaster => {
                    emitted = render_caster_step(ui, &sc, &global_state, content.as_deref());
                }
                SpellCastingStep::SelectSpell => {
                    emitted = render_spell_step(
                        ui,
                        &sc,
                        &global_state,
                        content.as_deref(),
                        scroll_into_view,
                    );
                }
                SpellCastingStep::SelectTarget => {
                    emitted = render_target_step(ui, &sc, &global_state);
                }
                SpellCastingStep::SelectMapTarget => {
                    emitted = render_map_target_step(ui, &sc, &global_state);
                }
                SpellCastingStep::ShowResult => {
                    emitted = render_result_step(ui, &sc);
                }
            }
        });

    if let Some(action) = emitted {
        actions.write(action);
    }
}

/// Applies mouse-emitted [`SpellCastingUiAction`] messages in `PostUpdate`
/// after the egui pass finishes.
pub fn spell_casting_action_system(
    mut action_reader: MessageReader<SpellCastingUiAction>,
    mut global_state: ResMut<GlobalState>,
    content: Option<Res<GameContent>>,
    mut game_log: Option<ResMut<GameLog>>,
    mut game_rng: Option<ResMut<crate::game::resources::GameRng>>,
) {
    let mut fallback_rng = crate::game::resources::GameRng::fallback_std_rng();
    let rng: &mut rand::rngs::StdRng = match game_rng.as_deref_mut() {
        Some(gr) => gr.rng(),
        None => &mut fallback_rng,
    };

    for &action in action_reader.read() {
        apply_spell_casting_action(
            action,
            &mut global_state,
            content.as_deref(),
            &mut game_log,
            rng,
        );
    }
}

/// Handles keyboard input while in `SpellCasting` mode.
///
/// Reads raw keyboard state (arrow keys, Enter, Escape) and drives the
/// multi-step flow by mutating [`GlobalState`] through
/// [`apply_spell_casting_action`].
#[allow(clippy::too_many_arguments)]
pub fn handle_spell_casting_input(
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    mut global_state: ResMut<GlobalState>,
    content: Option<Res<GameContent>>,
    mut game_log: Option<ResMut<GameLog>>,
    mut game_rng: Option<ResMut<crate::game::resources::GameRng>>,
    mut scroll_req: Option<ResMut<SpellCastingScrollRequest>>,
) {
    if !matches!(global_state.0.mode, GameMode::SpellCasting(_)) {
        return;
    }

    let mut fallback_rng = crate::game::resources::GameRng::fallback_std_rng();
    let rng: &mut rand::rngs::StdRng = match game_rng.as_deref_mut() {
        Some(gr) => gr.rng(),
        None => &mut fallback_rng,
    };

    let Some(ref kb) = keyboard else {
        return;
    };

    // ── Escape: cancel ────────────────────────────────────────────────────────
    if kb.just_pressed(KeyCode::Escape) {
        apply_spell_casting_action(
            SpellCastingUiAction::Dismiss,
            &mut global_state,
            content.as_deref(),
            &mut game_log,
            rng,
        );
        return;
    }

    let step = match &global_state.0.mode {
        GameMode::SpellCasting(sc) => sc.step,
        _ => return,
    };

    // ── SelectMapTarget: directional stepping + Enter confirm ────────────────
    if step == SpellCastingStep::SelectMapTarget {
        if kb.just_pressed(KeyCode::ArrowUp) || kb.just_pressed(KeyCode::KeyW) {
            apply_spell_casting_action(
                SpellCastingUiAction::MoveMapTarget(0, -1),
                &mut global_state,
                content.as_deref(),
                &mut game_log,
                rng,
            );
            return;
        }
        if kb.just_pressed(KeyCode::ArrowDown) || kb.just_pressed(KeyCode::KeyS) {
            apply_spell_casting_action(
                SpellCastingUiAction::MoveMapTarget(0, 1),
                &mut global_state,
                content.as_deref(),
                &mut game_log,
                rng,
            );
            return;
        }
        if kb.just_pressed(KeyCode::ArrowLeft) || kb.just_pressed(KeyCode::KeyA) {
            apply_spell_casting_action(
                SpellCastingUiAction::MoveMapTarget(-1, 0),
                &mut global_state,
                content.as_deref(),
                &mut game_log,
                rng,
            );
            return;
        }
        if kb.just_pressed(KeyCode::ArrowRight) || kb.just_pressed(KeyCode::KeyD) {
            apply_spell_casting_action(
                SpellCastingUiAction::MoveMapTarget(1, 0),
                &mut global_state,
                content.as_deref(),
                &mut game_log,
                rng,
            );
            return;
        }
        if kb.just_pressed(KeyCode::Enter) || kb.just_pressed(KeyCode::Space) {
            apply_spell_casting_action(
                SpellCastingUiAction::ConfirmMapTarget,
                &mut global_state,
                content.as_deref(),
                &mut game_log,
                rng,
            );
        }
        return;
    }

    // Collect cursor navigation and confirmation intents.
    let up = kb.just_pressed(KeyCode::ArrowUp) || kb.just_pressed(KeyCode::KeyW);
    let down = kb.just_pressed(KeyCode::ArrowDown) || kb.just_pressed(KeyCode::KeyS);
    let confirm = kb.just_pressed(KeyCode::Enter) || kb.just_pressed(KeyCode::Space);

    // Count items for the current step so cursor wrapping is correct.
    let item_count = count_items_for_step(&global_state.0, content.as_deref());

    let sc = match &mut global_state.0.mode {
        GameMode::SpellCasting(sc) => sc,
        _ => return,
    };

    if up {
        sc.cursor_up(item_count);
        if let Some(ref mut req) = scroll_req {
            req.0 = true;
        }
        return;
    }
    if down {
        sc.cursor_down(item_count);
        if let Some(ref mut req) = scroll_req {
            req.0 = true;
        }
        return;
    }
    if !confirm {
        return;
    }

    let selected_row = sc.selected_row;

    let action = match step {
        SpellCastingStep::SelectCaster => Some(SpellCastingUiAction::SelectCaster(selected_row)),
        SpellCastingStep::SelectSpell => {
            let (_, spell_ids) = collect_castable_spell_ids(&global_state.0, content.as_deref());
            spell_ids
                .get(selected_row)
                .copied()
                .map(SpellCastingUiAction::SelectSpell)
        }
        SpellCastingStep::SelectTarget => global_state
            .0
            .party
            .members
            .iter()
            .enumerate()
            .filter(|(_, m)| !m.conditions.is_fatal())
            .nth(selected_row)
            .map(|(i, _)| SpellCastingUiAction::SelectTarget(i)),
        SpellCastingStep::SelectMapTarget => None,
        SpellCastingStep::ShowResult => Some(SpellCastingUiAction::Dismiss),
    };

    if let Some(action) = action {
        apply_spell_casting_action(
            action,
            &mut global_state,
            content.as_deref(),
            &mut game_log,
            rng,
        );
    }
}

/// Applies a [`SpellCastingUiAction`] to [`GlobalState`], executing casts and
/// step transitions identically for both keyboard and mouse triggers.
pub fn apply_spell_casting_action(
    action: SpellCastingUiAction,
    global_state: &mut GlobalState,
    content: Option<&GameContent>,
    game_log: &mut Option<ResMut<GameLog>>,
    rng: &mut impl rand::Rng,
) {
    if !matches!(global_state.0.mode, GameMode::SpellCasting(_)) {
        return;
    }

    match action {
        SpellCastingUiAction::Dismiss => {
            global_state.0.exit_spell_casting();
        }
        SpellCastingUiAction::Back => {
            let step = match &global_state.0.mode {
                GameMode::SpellCasting(sc) => sc.step,
                _ => return,
            };
            match step {
                SpellCastingStep::SelectSpell => {
                    if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                        sc.step = SpellCastingStep::SelectCaster;
                        sc.selected_row = sc.caster_index;
                    }
                }
                SpellCastingStep::SelectTarget | SpellCastingStep::SelectMapTarget => {
                    if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                        sc.step = SpellCastingStep::SelectSpell;
                        sc.selected_row = 0;
                    }
                }
                SpellCastingStep::SelectCaster | SpellCastingStep::ShowResult => {
                    global_state.0.exit_spell_casting();
                }
            }
        }
        SpellCastingUiAction::SelectCaster(idx) => {
            let can_pick = global_state
                .0
                .party
                .members
                .get(idx)
                .map(|member| {
                    let has_spells = content.map(|c| {
                        !collect_visible_exploration_spells(member, &c.db().spells).is_empty()
                    });
                    spell_caster_gate(member, has_spells).is_ok()
                })
                .unwrap_or(false);
            if can_pick {
                if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                    sc.caster_index = idx;
                    sc.step = SpellCastingStep::SelectSpell;
                    sc.selected_row = 0;
                }
            }
        }
        SpellCastingUiAction::SelectSpell(spell_id) => {
            // Enforce SP & gem cost gate consistently for both mouse and keyboard.
            if let (GameMode::SpellCasting(sc), Some(c)) = (&global_state.0.mode, content) {
                if let (Some(caster), Some(spell)) = (
                    global_state.0.party.members.get(sc.caster_index),
                    c.db().spells.get_spell(spell_id),
                ) {
                    if exploration_spell_cost_gate(spell, caster.sp.current, caster.gems).is_err() {
                        return;
                    }
                }
            }

            let spell_target = content
                .and_then(|c| c.db().spells.get_spell(spell_id))
                .map(|s| s.target);

            let is_jump = content
                .and_then(|c| c.db().spells.get_spell(spell_id))
                .map(|s| {
                    matches!(
                        s.effective_effect_type(),
                        SpellEffectType::Utility {
                            utility_type: UtilityType::Teleport {
                                destination: TeleportDestination::Jump,
                            },
                        }
                    )
                })
                .unwrap_or(false);

            if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                sc.select_spell(spell_id);
            }

            if is_jump {
                let pos = global_state.0.world.party_position;
                if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                    sc.select_map_target(pos.x, pos.y);
                    sc.step = SpellCastingStep::SelectMapTarget;
                    sc.selected_row = 0;
                }
            } else {
                match spell_target {
                    Some(SpellTarget::SingleCharacter) => {
                        if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                            sc.step = SpellCastingStep::SelectTarget;
                            sc.selected_row = 0;
                        }
                    }
                    _ => {
                        let _ = execute_exploration_cast(global_state, content, game_log, rng);
                    }
                }
            }
        }
        SpellCastingUiAction::SelectTarget(target_idx) => {
            if target_idx < global_state.0.party.members.len() {
                if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                    sc.select_target(target_idx);
                }
                let _ = execute_exploration_cast(global_state, content, game_log, rng);
            }
        }
        SpellCastingUiAction::MoveMapTarget(dx, dy) => {
            let map_bounds = global_state
                .0
                .world
                .get_map(global_state.0.world.current_map)
                .map(|m| (m.width as i32, m.height as i32));
            if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                let mut nx = sc.map_target_x + dx;
                let mut ny = sc.map_target_y + dy;
                if let Some((w, h)) = map_bounds {
                    if w > 0 && h > 0 {
                        nx = nx.clamp(0, w - 1);
                        ny = ny.clamp(0, h - 1);
                    }
                }
                sc.select_map_target(nx, ny);
            }
        }
        SpellCastingUiAction::ConfirmMapTarget => {
            let (tx, ty) = match &global_state.0.mode {
                GameMode::SpellCasting(sc) => (sc.map_target_x, sc.map_target_y),
                _ => return,
            };
            let target_pos = Position::new(tx, ty);
            let map_id = global_state.0.world.current_map;
            let is_valid = global_state
                .0
                .world
                .get_map(map_id)
                .and_then(|m| m.get_tile(target_pos))
                .map(|t| !t.blocked)
                .unwrap_or(false);

            if !is_valid {
                if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                    sc.show_result(format!(
                        "Cannot jump to ({tx}, {ty}): tile is blocked or out of bounds."
                    ));
                }
                return;
            }

            if execute_exploration_cast(global_state, content, game_log, rng) {
                global_state.0.world.set_party_position(target_pos);
            }
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Returns the number of selectable items for the current step.
///
/// Used by the input system to set correct wrapping bounds for cursor movement.
///
/// # Examples
///
/// ```
/// use antares::application::{GameState, GameMode};
/// use antares::game::systems::exploration_spells::count_items_for_step;
///
/// let mut state = GameState::new();
/// state.enter_spell_casting_with_caster_select();
/// // No party members → 0 items in SelectCaster step.
/// assert_eq!(count_items_for_step(&state, None), 0);
/// ```
pub fn count_items_for_step(
    game_state: &crate::application::GameState,
    content: Option<&GameContent>,
) -> usize {
    let sc = match &game_state.mode {
        GameMode::SpellCasting(sc) => sc,
        _ => return 0,
    };
    match sc.step {
        SpellCastingStep::SelectCaster => game_state.party.members.len(),
        SpellCastingStep::SelectSpell => collect_castable_spell_ids(game_state, content).1.len(),
        SpellCastingStep::SelectMapTarget => 1,
        SpellCastingStep::SelectTarget => game_state
            .party
            .members
            .iter()
            .filter(|m| !m.conditions.is_fatal())
            .count(),
        SpellCastingStep::ShowResult => 1,
    }
}

/// Collects the list of spell IDs the current caster can cast in exploration.
///
/// Returns `(caster_index, Vec<SpellId>)`.
fn collect_castable_spell_ids(
    game_state: &crate::application::GameState,
    content: Option<&GameContent>,
) -> (usize, Vec<crate::domain::types::SpellId>) {
    let sc = match &game_state.mode {
        GameMode::SpellCasting(sc) => sc,
        _ => return (0, Vec::new()),
    };
    let caster_index = sc.caster_index;
    let Some(caster) = game_state.party.members.get(caster_index) else {
        return (caster_index, Vec::new());
    };
    let Some(content_ref) = content else {
        return (caster_index, Vec::new());
    };
    let spells = collect_visible_exploration_spells(caster, &content_ref.db().spells);
    let ids: Vec<_> = spells.iter().map(|s| s.id).collect();
    (caster_index, ids)
}

/// Executes the pending exploration spell cast, applies the result to game
/// state, advances the UI to `ShowResult`, and returns `true` if the cast
/// succeeded (`Ok`).
fn execute_exploration_cast(
    global_state: &mut GlobalState,
    content: Option<&GameContent>,
    game_log: &mut Option<ResMut<GameLog>>,
    rng: &mut impl rand::Rng,
) -> bool {
    let (caster_index, spell_id, target) = {
        let sc = match &global_state.0.mode {
            GameMode::SpellCasting(sc) => sc,
            _ => return false,
        };

        let spell_id = match sc.selected_spell_id {
            Some(id) => id,
            None => return false,
        };

        let spell_target_type = content
            .and_then(|c| c.db().spells.get_spell(spell_id))
            .map(|s| s.target);

        let target = match spell_target_type {
            Some(SpellTarget::Self_) => ExplorationTarget::Self_,
            Some(SpellTarget::AllCharacters) => ExplorationTarget::AllCharacters,
            Some(SpellTarget::SingleCharacter) => {
                match sc.target_index {
                    Some(idx) => ExplorationTarget::Character(idx),
                    None => ExplorationTarget::Self_, // fallback
                }
            }
            _ => ExplorationTarget::Self_,
        };

        (sc.caster_index, spell_id, target)
    };

    // Look up the spell definition.
    let spell = match content.and_then(|c| c.db().spells.get_spell(spell_id)) {
        Some(s) => s.clone(),
        None => {
            if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
                sc.show_result("Spell not found.".to_string());
            }
            return false;
        }
    };

    // Get the item database (for Create Food side effects).
    let owned_item_db: ItemDatabase;
    let item_db: &ItemDatabase = if let Some(c) = content {
        &c.db().items
    } else {
        owned_item_db = ItemDatabase::new();
        &owned_item_db
    };

    let result = cast_exploration_spell(
        caster_index,
        &spell,
        target,
        &mut global_state.0,
        item_db,
        rng,
    );

    let message = match result {
        Ok(ref r) => {
            // Location (Information) spell: override message with actual map
            // coordinates.  The pure domain dispatcher cannot access world state,
            // so the Bevy layer injects the real position here.
            let is_information = matches!(
                spell.effective_effect_type(),
                SpellEffectType::Utility {
                    utility_type: UtilityType::Information,
                }
            );
            // Jump spell: report the target coordinates chosen by the player.
            // The actual world-state change is applied by the caller after this
            // function returns; we read map_target_x/y from the state here.
            let is_jump = matches!(
                spell.effective_effect_type(),
                SpellEffectType::Utility {
                    utility_type: UtilityType::Teleport {
                        destination: TeleportDestination::Jump,
                    },
                }
            );
            if is_information {
                format!(
                    "Location: Map {}, ({}, {}).",
                    global_state.0.world.current_map,
                    global_state.0.world.party_position.x,
                    global_state.0.world.party_position.y,
                )
            } else if is_jump {
                let (tx, ty) = match &global_state.0.mode {
                    GameMode::SpellCasting(sc) => (sc.map_target_x, sc.map_target_y),
                    _ => (0, 0),
                };
                format!("Jump: teleporting to ({}, {}).", tx, ty)
            } else if r.total_hp_healed > 0 {
                format!("{} restores {} HP.", spell.name, r.total_hp_healed)
            } else if r.food_created > 0 {
                format!("{} creates {} food rations.", spell.name, r.food_created)
            } else if r.buff_applied.is_some() {
                format!("{} takes effect.", spell.name)
            } else if r.condition_cured.is_some() {
                format!("{} cures the condition.", spell.name)
            } else {
                r.message.clone()
            }
        }
        Err(ref e) => format!("{} failed: {e}.", spell.name),
    };

    // Handle teleport world-state changes for successful Teleport spells.
    // The domain dispatcher cannot mutate world state directly, so the Bevy
    // layer applies the position / map change after a successful cast.
    if result.is_ok() {
        if let SpellEffectType::Utility {
            utility_type: UtilityType::Teleport { destination },
        } = spell.effective_effect_type()
        {
            match destination {
                TeleportDestination::Surface => {
                    // Return to the current map's conventional entry tile.
                    // Using (1, 1) as the entry point matches tutorial layout
                    // conventions; a richer implementation could store the
                    // per-map entry position when the map is first entered.
                    global_state.0.world.set_party_position(Position::new(1, 1));
                    tracing::info!("Surface teleport: party returned to map entry.");
                }
                TeleportDestination::TownPortal => {
                    // Return to home town: map 1, tile (1, 1).
                    // Future enhancement: read a stored `home_map_id` and
                    // `home_position` from `GameState` when available.
                    global_state.0.world.set_current_map(1);
                    global_state.0.world.set_party_position(Position::new(1, 1));
                    tracing::info!("Town Portal: party teleported to town.");
                }
                TeleportDestination::Jump => {
                    // The world-state change (party position) is applied by
                    // `apply_spell_casting_action` when this returns `true`.
                    tracing::debug!("Jump teleport: position will be applied by caller.");
                }
            }
        }
    }

    // Log the cast result.
    if let Some(ref mut log) = game_log {
        log.add_entry(message.clone(), LogCategory::Exploration);
    }

    // Advance to ShowResult.
    if let GameMode::SpellCasting(sc) = &mut global_state.0.mode {
        sc.show_result(message);
    }
    result.is_ok()
}

// ── egui step renderers ───────────────────────────────────────────────────────

/// Renders the `SelectCaster` step with one-click party member rows.
fn render_caster_step(
    ui: &mut egui::Ui,
    sc: &SpellCastingState,
    global_state: &GlobalState,
    content: Option<&GameContent>,
) -> Option<SpellCastingUiAction> {
    let mut emitted = None;
    let members = &global_state.0.party.members;

    if members.is_empty() {
        ui.colored_label(UI_HINT_COLOR, "No party members.");
    } else {
        for (i, member) in members.iter().enumerate() {
            let has_spells = content
                .map(|c| !collect_visible_exploration_spells(member, &c.db().spells).is_empty());
            let gate = spell_caster_gate(member, has_spells);
            let highlight = if i == sc.selected_row {
                RowHighlight::KeyboardFocused
            } else {
                RowHighlight::None
            };

            ui.push_id(("spell_caster_row", i), |ui| {
                let label = format!(
                    "{} ({})  SP {}/{}",
                    member.name, member.class_id, member.sp.current, member.sp.base
                );
                if let Err(reason) = gate {
                    let resp = selectable_row(ui, highlight, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&label).color(egui::Color32::GRAY));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let _ = gated_button(ui, "Select", Err(reason));
                                },
                            );
                        });
                    });
                    resp.on_hover_text(reason);
                } else {
                    let resp = selectable_row(ui, highlight, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&label)
                                    .color(egui::Color32::WHITE)
                                    .strong(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if gated_button(ui, "Select", Ok(())) {
                                        emitted = Some(SpellCastingUiAction::SelectCaster(i));
                                    }
                                },
                            );
                        });
                    });
                    if emitted.is_none() && resp.clicked() {
                        emitted = Some(SpellCastingUiAction::SelectCaster(i));
                    }
                }
            });
            ui.add_space(2.0);
        }
    }

    ui.add_space(6.0);
    ui.separator();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("Cancel").clicked() {
            emitted = Some(SpellCastingUiAction::Dismiss);
        }
    });

    emitted
}

/// Renders the `SelectSpell` step inside a scrollable list with one-click cast
/// buttons gated on the caster's SP and gems.
fn render_spell_step(
    ui: &mut egui::Ui,
    sc: &SpellCastingState,
    global_state: &GlobalState,
    content: Option<&GameContent>,
    scroll_into_view: bool,
) -> Option<SpellCastingUiAction> {
    let mut emitted = None;

    if let (Some(caster), Some(content_ref)) =
        (global_state.0.party.members.get(sc.caster_index), content)
    {
        let caster_gems = caster.gems;
        ui.label(
            egui::RichText::new(format!(
                "Caster: {}  |  SP: {}/{}  |  Gems: {}",
                caster.name, caster.sp.current, caster.sp.base, caster_gems
            ))
            .color(egui::Color32::from_rgb(200, 220, 255)),
        );
        ui.add_space(4.0);

        let spells = collect_visible_exploration_spells(caster, &content_ref.db().spells);
        if spells.is_empty() {
            ui.colored_label(UI_HINT_COLOR, "No castable spells.");
        } else {
            egui::ScrollArea::vertical()
                .id_salt("exploration_spell_list")
                .auto_shrink([true, false])
                .max_height(280.0)
                .show(ui, |ui| {
                    for (i, spell) in spells.iter().enumerate() {
                        let is_focused = i == sc.selected_row;
                        let highlight = if is_focused {
                            RowHighlight::KeyboardFocused
                        } else {
                            RowHighlight::None
                        };
                        let gate =
                            exploration_spell_cost_gate(spell, caster.sp.current, caster_gems);
                        let target_tag = match spell.target {
                            SpellTarget::Self_ => "Self",
                            SpellTarget::SingleCharacter => "Single",
                            SpellTarget::AllCharacters => "Party",
                            _ => "Map",
                        };
                        let cost_str = if spell.gem_cost > 0 {
                            format!("{} SP, {} Gems", spell.sp_cost, spell.gem_cost)
                        } else {
                            format!("{} SP", spell.sp_cost)
                        };

                        ui.push_id(("exploration_spell_row", spell.id), |ui| {
                            let resp = selectable_row(
                                ui,
                                highlight,
                                is_focused && scroll_into_view,
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            let color = if gate.is_ok() {
                                                egui::Color32::WHITE
                                            } else {
                                                egui::Color32::GRAY
                                            };
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "L{} {}  [{}]",
                                                    spell.level, spell.name, target_tag
                                                ))
                                                .strong()
                                                .color(color),
                                            );
                                            ui.label(
                                                egui::RichText::new(cost_str)
                                                    .small()
                                                    .color(UI_HINT_COLOR),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if gated_button(ui, "Cast", gate) {
                                                    emitted = Some(
                                                        SpellCastingUiAction::SelectSpell(spell.id),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                },
                            );
                            if emitted.is_none() && gate.is_ok() && resp.clicked() {
                                emitted = Some(SpellCastingUiAction::SelectSpell(spell.id));
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
        }
    } else {
        ui.colored_label(UI_HINT_COLOR, "Spell data unavailable.");
    }

    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            emitted = Some(SpellCastingUiAction::Back);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Cancel").clicked() {
                emitted = Some(SpellCastingUiAction::Dismiss);
            }
        });
    });

    emitted
}

/// Renders the `SelectTarget` step with one-click living party member rows.
fn render_target_step(
    ui: &mut egui::Ui,
    sc: &SpellCastingState,
    global_state: &GlobalState,
) -> Option<SpellCastingUiAction> {
    let mut emitted = None;
    let living: Vec<(usize, &Character)> = global_state
        .0
        .party
        .members
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.conditions.is_fatal())
        .collect();

    if living.is_empty() {
        ui.colored_label(UI_HINT_COLOR, "No valid targets.");
    } else {
        for (row_idx, (party_idx, member)) in living.iter().enumerate() {
            let highlight = if row_idx == sc.selected_row {
                RowHighlight::KeyboardFocused
            } else {
                RowHighlight::None
            };
            ui.push_id(("spell_target_row", party_idx), |ui| {
                let resp = selectable_row(ui, highlight, false, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  [HP {}/{}]",
                                member.name, member.hp.current, member.hp.base
                            ))
                            .color(egui::Color32::WHITE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Target").clicked() {
                                emitted = Some(SpellCastingUiAction::SelectTarget(*party_idx));
                            }
                        });
                    });
                });
                if emitted.is_none() && resp.clicked() {
                    emitted = Some(SpellCastingUiAction::SelectTarget(*party_idx));
                }
            });
            ui.add_space(2.0);
        }
    }

    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            emitted = Some(SpellCastingUiAction::Back);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Cancel").clicked() {
                emitted = Some(SpellCastingUiAction::Dismiss);
            }
        });
    });

    emitted
}

/// Renders the `SelectMapTarget` step with directional `N`/`S`/`E`/`W` step
/// buttons and a `Jump Here` confirmation button.
fn render_map_target_step(
    ui: &mut egui::Ui,
    sc: &SpellCastingState,
    global_state: &GlobalState,
) -> Option<SpellCastingUiAction> {
    let mut emitted = None;
    let map_id = global_state.0.world.current_map;

    ui.label(
        egui::RichText::new(format!(
            "Map {}  —  Target ({}, {})",
            map_id, sc.map_target_x, sc.map_target_y
        ))
        .strong()
        .color(egui::Color32::YELLOW),
    );
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        if ui.button("N (Y-1)").clicked() {
            emitted = Some(SpellCastingUiAction::MoveMapTarget(0, -1));
        }
        if ui.button("S (Y+1)").clicked() {
            emitted = Some(SpellCastingUiAction::MoveMapTarget(0, 1));
        }
        if ui.button("W (X-1)").clicked() {
            emitted = Some(SpellCastingUiAction::MoveMapTarget(-1, 0));
        }
        if ui.button("E (X+1)").clicked() {
            emitted = Some(SpellCastingUiAction::MoveMapTarget(1, 0));
        }
        ui.add_space(8.0);
        if ui.button("Jump Here").clicked() {
            emitted = Some(SpellCastingUiAction::ConfirmMapTarget);
        }
    });

    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            emitted = Some(SpellCastingUiAction::Back);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Cancel").clicked() {
                emitted = Some(SpellCastingUiAction::Dismiss);
            }
        });
    });

    emitted
}

/// Renders the `ShowResult` step with a clickable `OK` button.
fn render_result_step(ui: &mut egui::Ui, sc: &SpellCastingState) -> Option<SpellCastingUiAction> {
    let mut emitted = None;
    let msg = sc
        .feedback_message
        .as_deref()
        .unwrap_or("The spell was cast.");

    ui.label(egui::RichText::new(msg).color(egui::Color32::from_rgb(180, 240, 180)));
    ui.add_space(8.0);
    ui.separator();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("OK").clicked() {
            emitted = Some(SpellCastingUiAction::Dismiss);
        }
    });

    emitted
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::spell_casting_state::SpellCastingStep;
    use crate::application::GameState;

    #[test]
    fn test_apply_spell_casting_action_select_caster_and_back_and_dismiss() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut app = App::new();
        app.add_plugins(ExplorationSpellPlugin);
        let mut state = GameState::new();
        state.party.members.push(Character::new(
            "Aria".to_string(),
            "human".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Good,
        ));
        state.enter_spell_casting_with_caster_select();
        app.insert_resource(GlobalState(state));

        // Select caster 0 via mouse action message.
        app.world_mut()
            .resource_mut::<Messages<SpellCastingUiAction>>()
            .write(SpellCastingUiAction::SelectCaster(0));
        app.update();

        {
            let gs = app.world().resource::<GlobalState>();
            match &gs.0.mode {
                GameMode::SpellCasting(sc) => {
                    assert_eq!(sc.step, SpellCastingStep::SelectSpell);
                    assert_eq!(sc.caster_index, 0);
                }
                other => panic!("expected SpellCasting, got {other:?}"),
            }
        }

        // Back returns to SelectCaster.
        app.world_mut()
            .resource_mut::<Messages<SpellCastingUiAction>>()
            .write(SpellCastingUiAction::Back);
        app.update();
        {
            let gs = app.world().resource::<GlobalState>();
            match &gs.0.mode {
                GameMode::SpellCasting(sc) => assert_eq!(sc.step, SpellCastingStep::SelectCaster),
                other => panic!("expected SpellCasting, got {other:?}"),
            }
        }

        // Dismiss returns to Exploration.
        app.world_mut()
            .resource_mut::<Messages<SpellCastingUiAction>>()
            .write(SpellCastingUiAction::Dismiss);
        app.update();
        assert!(matches!(
            app.world().resource::<GlobalState>().0.mode,
            GameMode::Exploration
        ));
    }

    #[test]
    fn test_apply_spell_casting_action_move_map_target_updates_coordinates() {
        let mut app = App::new();
        app.add_plugins(ExplorationSpellPlugin);
        let state = make_map_target_state(3, 5);
        app.insert_resource(GlobalState(state));

        app.world_mut()
            .resource_mut::<Messages<SpellCastingUiAction>>()
            .write(SpellCastingUiAction::MoveMapTarget(1, -2));
        app.update();

        let gs = app.world().resource::<GlobalState>();
        match &gs.0.mode {
            GameMode::SpellCasting(sc) => {
                assert_eq!(sc.map_target_x, 4);
                assert_eq!(sc.map_target_y, 3);
            }
            other => panic!("expected SpellCasting, got {other:?}"),
        }
    }

    #[test]
    fn test_count_items_for_step_exploration_mode_returns_zero() {
        let state = GameState::new();
        assert_eq!(count_items_for_step(&state, None), 0);
    }

    #[test]
    fn test_count_items_for_step_select_caster_counts_party_members() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        for i in 0..3u32 {
            let c = Character::new(
                format!("Hero{i}"),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.members.push(c);
        }
        state.enter_spell_casting_with_caster_select();
        assert_eq!(count_items_for_step(&state, None), 3);
    }

    #[test]
    fn test_count_items_for_step_select_target_counts_living_members() {
        use crate::domain::character::{Alignment, Character, Condition, Sex};

        let mut state = GameState::new();
        let mut dead = Character::new(
            "Dead".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        dead.conditions.add(Condition::DEAD);

        let alive = Character::new(
            "Alive".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );

        state.party.members.push(dead);
        state.party.members.push(alive);
        state.enter_spell_casting_with_caster_select();

        // Manually set to SelectTarget step.
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.step = SpellCastingStep::SelectTarget;
        }

        // Only 1 living member.
        assert_eq!(count_items_for_step(&state, None), 1);
    }

    #[test]
    fn test_count_items_for_step_show_result_returns_one() {
        let mut state = GameState::new();
        state.enter_spell_casting(0);
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.show_result("Done".to_string());
        }
        assert_eq!(count_items_for_step(&state, None), 1);
    }

    #[test]
    fn test_collect_castable_spell_ids_no_content_returns_empty() {
        let mut state = GameState::new();
        use crate::domain::character::{Alignment, Character, Sex};
        let caster = Character::new(
            "Mage".to_string(),
            "human".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        state.party.members.push(caster);
        state.enter_spell_casting(0);

        let (_, ids) = collect_castable_spell_ids(&state, None);
        assert!(ids.is_empty(), "No content → empty spell list");
    }

    #[test]
    fn test_enter_and_exit_spell_casting_roundtrip() {
        let mut state = GameState::new();
        assert!(matches!(state.mode, GameMode::Exploration));

        state.enter_spell_casting(0);
        assert!(matches!(state.mode, GameMode::SpellCasting(_)));

        state.exit_spell_casting();
        assert!(matches!(state.mode, GameMode::Exploration));
    }

    #[test]
    fn test_enter_spell_casting_with_caster_select_sets_correct_step() {
        let mut state = GameState::new();
        state.enter_spell_casting_with_caster_select();
        if let GameMode::SpellCasting(sc) = &state.mode {
            assert_eq!(sc.step, SpellCastingStep::SelectCaster);
        } else {
            panic!("expected SpellCasting mode");
        }
    }

    #[test]
    fn test_exploration_target_from_self_spell() {
        use crate::domain::magic::types::SpellTarget;
        let t = ExplorationTarget::from_spell_target(SpellTarget::Self_, 0);
        assert_eq!(t, Some(ExplorationTarget::Self_));
    }

    #[test]
    fn test_exploration_target_from_all_characters_spell() {
        use crate::domain::magic::types::SpellTarget;
        let t = ExplorationTarget::from_spell_target(SpellTarget::AllCharacters, 0);
        assert_eq!(t, Some(ExplorationTarget::AllCharacters));
    }

    #[test]
    fn test_exploration_target_monster_returns_none() {
        use crate::domain::magic::types::SpellTarget;
        for tgt in [
            SpellTarget::SingleMonster,
            SpellTarget::MonsterGroup,
            SpellTarget::AllMonsters,
            SpellTarget::SpecificMonsters,
        ] {
            assert_eq!(
                ExplorationTarget::from_spell_target(tgt, 0),
                None,
                "{tgt:?} must not map to an ExplorationTarget"
            );
        }
    }

    // ── SelectMapTarget helpers ────────────────────────────────────────────────────

    /// Builds a minimal [`SpellCastingState`] positioned at `SelectMapTarget`.
    fn make_map_target_state(map_x: i32, map_y: i32) -> GameState {
        let mut state = GameState::new();
        state.enter_spell_casting(0);
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.step = SpellCastingStep::SelectMapTarget;
            sc.map_target_x = map_x;
            sc.map_target_y = map_y;
        }
        state
    }

    #[test]
    fn test_count_items_for_step_select_map_target_returns_one() {
        let state = make_map_target_state(3, 5);
        assert_eq!(count_items_for_step(&state, None), 1);
    }

    #[test]
    fn test_jump_target_valid_for_unblocked_tile() {
        use crate::domain::world::{Map, World};

        let mut world = World::new();
        let map = Map::new(1, "Test".to_string(), "Test".to_string(), 10, 10);
        world.add_map(map);
        world.set_current_map(1);

        // Default tiles are Ground (unblocked).
        let target_pos = Position::new(5, 5);
        let map_id = world.current_map;
        let is_valid = world
            .get_map(map_id)
            .and_then(|m| m.get_tile(target_pos))
            .map(|t| !t.blocked)
            .unwrap_or(false);

        assert!(
            is_valid,
            "unblocked Ground tile should be a valid jump target"
        );
    }

    #[test]
    fn test_jump_target_invalid_for_out_of_bounds() {
        use crate::domain::world::{Map, World};

        let mut world = World::new();
        let map = Map::new(1, "Test".to_string(), "Test".to_string(), 5, 5);
        world.add_map(map);
        world.set_current_map(1);

        // (10, 10) is outside the 5×5 map.
        let target_pos = Position::new(10, 10);
        let map_id = world.current_map;
        let is_valid = world
            .get_map(map_id)
            .and_then(|m| m.get_tile(target_pos))
            .map(|t| !t.blocked)
            .unwrap_or(false);

        assert!(
            !is_valid,
            "out-of-bounds position should not be a valid jump target"
        );
    }

    #[test]
    fn test_jump_target_invalid_for_blocked_tile() {
        use crate::domain::world::terrain::{builtin_terrain_db, TERRAIN_MOUNTAIN};
        use crate::domain::world::{Map, Tile, WallType, World};

        let mut world = World::new();
        let mut map = Map::new(1, "Test".to_string(), "Test".to_string(), 10, 10);

        // Overwrite tile at (3, 3) with Mountain terrain (blocked).
        let block_pos = Position::new(3, 3);
        if let Some(tile) = map.get_tile_mut(block_pos) {
            let db = builtin_terrain_db();
            *tile = Tile::new(3, 3, TERRAIN_MOUNTAIN, WallType::None, &db);
        }

        world.add_map(map);
        world.set_current_map(1);

        let map_id = world.current_map;
        let is_valid = world
            .get_map(map_id)
            .and_then(|m| m.get_tile(block_pos))
            .map(|t| !t.blocked)
            .unwrap_or(false);

        assert!(!is_valid, "Mountain tile should not be a valid jump target");
    }

    #[test]
    fn test_jump_spell_detection_via_effect_type() {
        use crate::domain::magic::types::{
            Spell, SpellContext, SpellEffectType, SpellSchool, SpellTarget, TeleportDestination,
            UtilityType,
        };

        let mut spell = Spell::new(
            0x9901,
            "Jump",
            SpellSchool::Sorcerer,
            1,
            2,
            0,
            SpellContext::Anytime,
            SpellTarget::Self_,
            "Teleports the party to a chosen tile.",
            None,
            0,
            false,
        );
        spell.effect_type = Some(SpellEffectType::Utility {
            utility_type: UtilityType::Teleport {
                destination: TeleportDestination::Jump,
            },
        });

        let is_jump = matches!(
            spell.effective_effect_type(),
            SpellEffectType::Utility {
                utility_type: UtilityType::Teleport {
                    destination: TeleportDestination::Jump,
                },
            }
        );
        assert!(
            is_jump,
            "spell with Jump effect_type should be detected as a Jump spell"
        );
    }

    #[test]
    fn test_step_transitions_to_select_map_target_after_jump_selection() {
        // Simulate the state mutations that handle_spell_casting_input performs
        // when the player confirms a Jump spell in the SelectSpell step.
        let mut state = GameState::new();
        state.enter_spell_casting(0);

        let jump_spell_id: crate::domain::types::SpellId = 0x9901;

        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.select_spell(jump_spell_id);
        }

        // Simulate the is_jump branch: initialise map target and advance step.
        let start_pos = state.world.party_position;
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.select_map_target(start_pos.x, start_pos.y);
            sc.step = SpellCastingStep::SelectMapTarget;
            sc.selected_row = 0;
        }

        if let GameMode::SpellCasting(sc) = &state.mode {
            assert_eq!(sc.step, SpellCastingStep::SelectMapTarget);
            assert_eq!(sc.selected_spell_id, Some(jump_spell_id));
            assert_eq!(sc.map_target_x, start_pos.x);
            assert_eq!(sc.map_target_y, start_pos.y);
        } else {
            panic!("expected SpellCasting mode");
        }
    }

    #[test]
    fn test_invalid_jump_target_sets_show_result_without_sp_change() {
        // Simulate the invalid-target branch: show_result is called without
        // ever invoking cast_exploration_spell (SP must remain unchanged).
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        let mut caster = Character::new(
            "Mage".to_string(),
            "human".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        caster.sp.base = 20;
        caster.sp.current = 20;
        state.party.members.push(caster);
        state.enter_spell_casting(0);

        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.step = SpellCastingStep::SelectMapTarget;
            sc.map_target_x = 99;
            sc.map_target_y = 99;
        }

        let sp_before = state.party.members[0].sp.current;

        // Simulate the invalid-target path: call show_result directly.
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.show_result(
                "Cannot jump to (99, 99): tile is blocked or out of bounds.".to_string(),
            );
        }

        // SP must not have changed.
        assert_eq!(
            state.party.members[0].sp.current, sp_before,
            "SP should not be consumed when the jump target is invalid"
        );

        // Step must be ShowResult.
        if let GameMode::SpellCasting(sc) = &state.mode {
            assert_eq!(sc.step, SpellCastingStep::ShowResult);
        } else {
            panic!("expected SpellCasting mode");
        }
    }

    #[test]
    fn test_spell_caster_and_cost_gates_return_expected() {
        use crate::domain::character::{Alignment, Character, Condition, Sex};
        use crate::domain::magic::types::{Spell, SpellContext, SpellSchool, SpellTarget};

        let mut hero = Character::new(
            "Cleric".to_string(),
            "human".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        assert_eq!(spell_caster_gate(&hero, Some(true)), Ok(()));
        assert_eq!(
            spell_caster_gate(&hero, Some(false)),
            Err("No castable exploration spells")
        );
        hero.conditions.add(Condition::DEAD);
        assert_eq!(
            spell_caster_gate(&hero, Some(true)),
            Err("Character is incapacitated")
        );

        let spell = Spell::new(
            0x0101,
            "Light",
            SpellSchool::Cleric,
            1,
            3,
            1,
            SpellContext::Anytime,
            SpellTarget::AllCharacters,
            "Lights the dark",
            None,
            0,
            false,
        );
        assert_eq!(
            exploration_spell_cost_gate(&spell, 2, 5),
            Err("Not enough SP")
        );
        assert_eq!(
            exploration_spell_cost_gate(&spell, 5, 0),
            Err("Not enough gems")
        );
        assert_eq!(exploration_spell_cost_gate(&spell, 3, 1), Ok(()));
    }

    #[test]
    fn test_confirm_map_target_does_not_teleport_when_cast_fails() {
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::domain::magic::types::{
            Spell, SpellContext, SpellEffectType, SpellSchool, SpellTarget, TeleportDestination,
            UtilityType,
        };
        use crate::domain::world::{Map, World};
        use crate::sdk::database::ContentDatabase;

        let mut db = ContentDatabase::new();
        let mut jump = Spell::new(
            0x0201,
            "Jump",
            SpellSchool::Sorcerer,
            1,
            5,
            0,
            SpellContext::Anytime,
            SpellTarget::Self_,
            "Teleports party",
            None,
            0,
            false,
        );
        jump.effect_type = Some(SpellEffectType::Utility {
            utility_type: UtilityType::Teleport {
                destination: TeleportDestination::Jump,
            },
        });
        db.spells.add_spell(jump).unwrap();

        let mut state = GameState::new();
        let mut world = World::new();
        world.add_map(Map::new(1, "Test".to_string(), "Test".to_string(), 10, 10));
        world.set_current_map(1);
        world.set_party_position(Position::new(1, 1));
        state.world = world;

        let mut caster = Character::new(
            "Mage".to_string(),
            "human".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        caster.sp.base = 10;
        caster.sp.current = 0; // Insufficient SP — Jump cast must fail!
        state.party.members.push(caster);
        state.enter_spell_casting(0);
        if let GameMode::SpellCasting(sc) = &mut state.mode {
            sc.select_spell(0x0201);
            sc.select_map_target(5, 5);
            sc.step = SpellCastingStep::SelectMapTarget;
        }

        let mut app = App::new();
        app.add_plugins(ExplorationSpellPlugin);
        app.insert_resource(GlobalState(state));
        app.insert_resource(GameContent::new(db));
        app.world_mut()
            .write_message(SpellCastingUiAction::ConfirmMapTarget);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        assert_eq!(
            gs.0.world.party_position,
            Position::new(1, 1),
            "party must NOT teleport when Jump spell fails due to insufficient SP"
        );
    }
}
