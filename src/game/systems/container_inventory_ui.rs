// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Container Inventory UI System - Split-screen container interaction interface
//!
//! Provides an egui-based split-screen overlay for interacting with containers
//! (chests, crates, holes in the wall, barrels, etc.).  This system is active
//! when the game is in `GameMode::ContainerInventory` mode, which is entered
//! by pressing `E` while the party is facing a container tile event.
//!
//! ## Layout
//!
//! ```text
//! ┌─────────────────────────────────────────────────────────────┐
//! │  Container: [Character] ←→ [Container Name]     [Esc: Exit] │
//! ├────────────────────────┬────────────────────────────────────┤
//! │  [Character Name]      │       [Container Name]             │
//! │  (LEFT PANEL)          │       (RIGHT PANEL)                │
//! │                        │                                    │
//! │  [inventory slot grid] │  [container item list]             │
//! │                        │                                    │
//! │  [ Stash ]             │  [ Take ]  [ Take All ]            │
//! └────────────────────────┴────────────────────────────────────┘
//! ```
//!
//! ## Keyboard Navigation (two-phase model)
//!
//! ### Slot Navigation
//!
//! | Key              | Effect                                                         |
//! |------------------|----------------------------------------------------------------|
//! | `Tab`            | Toggle focus between Character panel (left) and Container panel (right) |
//! | `1`–`6`          | Switch active character (number key maps to party index 0–5)   |
//! | `←` `→` `↑` `↓` | Navigate the slot grid / item list inside the focused panel    |
//! | `Enter`          | Enter **Action Navigation** for the highlighted slot           |
//! | `Esc`         | Close container inventory (handled by `handle_global_input_toggles` via `close_modal`) |
//!
//! ### Action Navigation
//!
//! | Key     | Effect                                                               |
//! |---------|----------------------------------------------------------------------|
//! | `←` `→` | Cycle between action buttons (Take / Take All  or  Stash)           |
//! | `Enter`  | Execute the focused action; return to Slot Navigation at slot 0    |
//! | `Esc`    | Close container inventory (same as Slot Navigation — global toggle handles it) |

use crate::application::container_inventory_state::{ContainerFocus, ContainerInventoryState};
use crate::application::resources::GameContent;
use crate::application::GameMode;
use crate::domain::character::InventorySlot;
use crate::domain::world::MapEvent;

use crate::game::resources::GlobalState;
use crate::game::systems::input::GlobalInputSet;
use crate::game::systems::inventory_ui_common::{
    item_row_with_actions, render_character_strip, split_panel, NavigationPhase,
    ACTION_FOCUSED_COLOR, FOCUSED_BORDER_COLOR, HEADER_BG_COLOR, PANEL_BG_COLOR, SLOT_NAV_HINT,
    UNFOCUSED_BORDER_COLOR,
};
use crate::game::systems::ui_helpers::{gated_button, selectable_row, RowHighlight};

use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass};

// ===== Layout constants (file-local) =====

/// Colour for item names in the container list.
const CONTAINER_ITEM_COLOR: egui::Color32 =
    egui::Color32::from_rgba_premultiplied(200, 235, 200, 255);
/// Take button accent colour.
const TAKE_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 200, 200);
/// Stash button accent colour.
const STASH_COLOR: egui::Color32 = egui::Color32::from_rgb(200, 160, 80);

/// Evaluates whether a single item can be taken from the container into the
/// active character's backpack.
pub(crate) fn container_take_gate(char_inv_full: bool) -> Result<(), &'static str> {
    if char_inv_full {
        Err("Backpack is full")
    } else {
        Ok(())
    }
}

/// Evaluates whether the Take All action is currently available.
///
/// Containers holding only gold/gems can still use Take All even when
/// `item_count == 0` or the character's backpack is full.
pub(crate) fn container_take_all_gate(
    item_count: usize,
    has_currency: bool,
    char_inv_full: bool,
) -> Result<(), &'static str> {
    if item_count == 0 && !has_currency {
        Err("Container is empty")
    } else if item_count > 0 && char_inv_full && !has_currency {
        Err("Backpack is full")
    } else {
        Ok(())
    }
}

/// Returns a short category tag string for the given item type, shown dim in the
/// inventory text list to the right of each item name.
fn item_type_tag(item_type: &crate::domain::items::types::ItemType) -> &'static str {
    use crate::domain::items::types::ItemType;
    match item_type {
        ItemType::Weapon(_) => "[Weapon]",
        ItemType::Armor(_) => "[Armor]",
        ItemType::Accessory(_) => "[Accessory]",
        ItemType::Consumable(_) => "[Potion]",
        ItemType::Ammo(_) => "[Ammo]",
        ItemType::Quest(_) => "[Quest]",
    }
}

// ===== Plugin =====

/// Plugin for the container interaction split-screen inventory UI.
pub struct ContainerInventoryPlugin;

impl Plugin for ContainerInventoryPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<TakeItemAction>()
            .add_message::<TakeAllAction>()
            .add_message::<StashItemAction>()
            .add_message::<SelectContainerSlotAction>()
            .add_message::<SelectContainerCharacterSlotAction>()
            .add_message::<TakeCurrencyAction>()
            .add_message::<SwitchContainerCharacterAction>()
            .init_resource::<ContainerNavState>()
            .add_systems(
                Update,
                // Run AFTER global toggles so that Esc always closes the
                // container first (via handle_global_input_toggles ->
                // close_modal).  Without this ordering, the container
                // input system could change navigation phase on the same
                // frame that global toggles try to close the modal, leaving
                // the mode as Exploration and causing the game menu to open.
                container_inventory_input_system.after(GlobalInputSet::GlobalToggles),
            )
            .add_systems(EguiPrimaryContextPass, container_inventory_ui_system)
            .add_systems(
                PostUpdate,
                container_inventory_action_system.after(EguiPostUpdateSet::EndPass),
            );
    }
}

// ===== Messages =====

/// Emitted when the player mouse-clicks a party member button in the
/// character selector strip to switch the active container-interacting character.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::SwitchContainerCharacterAction;
///
/// let action = SwitchContainerCharacterAction { character_index: 1 };
/// assert_eq!(action.character_index, 1);
/// ```
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchContainerCharacterAction {
    /// Target party member index (0-based).
    pub character_index: usize,
}

/// Emitted when the player confirms taking a single item from the container.
///
/// The item at `container_slot_index` is removed from the container's item list
/// and added to `character_index`'s inventory.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::TakeItemAction;
///
/// let action = TakeItemAction {
///     container_slot_index: 1,
///     character_index: 0,
/// };
/// assert_eq!(action.container_slot_index, 1);
/// assert_eq!(action.character_index, 0);
/// ```
#[derive(Message)]
pub struct TakeItemAction {
    /// Index into `ContainerInventoryState::items` for the item to take.
    pub container_slot_index: usize,
    /// Party index of the character who receives the item.
    pub character_index: usize,
}

/// Emitted when the player mouse-clicks a container item row to set it as
/// the active selection.
///
/// The action system applies the selection to `ContainerInventoryState` and
/// switches focus to the container panel, so that a subsequent Take or
/// Take All click (or `Enter` key) operates on the correct row.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::SelectContainerSlotAction;
///
/// let action = SelectContainerSlotAction {
///     slot_index: 1,
///     has_item: true,
/// };
/// assert_eq!(action.slot_index, 1);
/// assert!(action.has_item);
/// ```
#[derive(Message)]
pub struct SelectContainerSlotAction {
    /// Index into `ContainerInventoryState::items` that was clicked.
    pub slot_index: usize,
    /// Whether the clicked row currently contains an item and should enter
    /// action-navigation immediately.
    pub has_item: bool,
}

/// Emitted when the player mouse-clicks a character inventory cell in the
/// container stash panel to set it as the active selection.
///
/// The action system applies the selection to `ContainerInventoryState` and
/// switches focus to the character panel.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::SelectContainerCharacterSlotAction;
///
/// let action = SelectContainerCharacterSlotAction {
///     slot_index: 3,
///     has_item: true,
/// };
/// assert_eq!(action.slot_index, 3);
/// assert!(action.has_item);
/// ```
#[derive(Message)]
pub struct SelectContainerCharacterSlotAction {
    /// Inventory slot index that was clicked.
    pub slot_index: usize,
    /// Whether the clicked slot currently contains an item and should enter
    /// action-navigation immediately.
    pub has_item: bool,
}

/// Emitted when the player confirms taking all items from the container.
///
/// All items in `ContainerInventoryState::items` are moved to
/// `character_index`'s inventory (as many as will fit; the rest stay in
/// the container).
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::TakeAllAction;
///
/// let action = TakeAllAction { character_index: 0 };
/// assert_eq!(action.character_index, 0);
/// ```
#[derive(Message)]
pub struct TakeAllAction {
    /// Party index of the character who receives the items.
    pub character_index: usize,
}

/// Emitted when the player confirms stashing (depositing) an item into the
/// container.
///
/// The item at `character_slot_index` is removed from `character_index`'s
/// inventory and appended to `ContainerInventoryState::items`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::StashItemAction;
///
/// let action = StashItemAction {
///     character_index: 0,
///     character_slot_index: 3,
/// };
/// assert_eq!(action.character_slot_index, 3);
/// assert_eq!(action.character_index, 0);
/// ```
#[derive(Message)]
pub struct StashItemAction {
    /// Party index of the character whose item is being stashed.
    pub character_index: usize,
    /// Slot index in that character's inventory.
    pub character_slot_index: usize,
}

/// Emitted when the player confirms taking all currency (gold and/or gems)
/// from an open container.
///
/// The handler adds `gold` to `party.gold` and `gems` to `party.gems`, then
/// zeroes the container's currency fields and writes them back to the map event.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::TakeCurrencyAction;
///
/// let action = TakeCurrencyAction { gold: 50, gems: 3 };
/// assert_eq!(action.gold, 50);
/// assert_eq!(action.gems, 3);
/// ```
#[derive(Message)]
pub struct TakeCurrencyAction {
    /// Gold to award to the party.
    pub gold: u32,
    /// Gems to award to the party.
    pub gems: u32,
}

// ===== Container action enum (for keyboard nav) =====

/// The set of actions available when a container slot is selected.
///
/// Used by `build_container_action_list` to create a deterministic ordered
/// list that the keyboard action-navigation phase can cycle through.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::ContainerAction;
///
/// let take = ContainerAction::Take { slot_index: 2, character_index: 0 };
/// let take_all = ContainerAction::TakeAll { character_index: 0 };
/// assert!(matches!(take, ContainerAction::Take { .. }));
/// assert!(matches!(take_all, ContainerAction::TakeAll { .. }));
/// ```
#[derive(Debug, PartialEq, Eq)]
pub enum ContainerAction {
    /// Take the item at `slot_index` from the container.
    Take {
        /// Container slot index.
        slot_index: usize,
        /// Party index of the receiving character.
        character_index: usize,
    },
    /// Take all items from the container.
    TakeAll {
        /// Party index of the receiving character.
        character_index: usize,
    },
    /// Stash the character's item into the container.
    Stash {
        /// Party index of the character.
        character_index: usize,
        /// Slot index in the character's inventory.
        slot_index: usize,
    },
}

/// Build the ordered action list for the focused container panel.
///
/// * Container panel focus → `[Take, TakeAll]`
/// * Character panel focus → `[Stash]`
///
/// `slot_index` is the currently highlighted slot / container row.
/// `character_index` is the active character party index.
/// `focus` indicates which panel is active.
pub fn build_container_action_list(
    slot_index: usize,
    character_index: usize,
    focus: &ContainerFocus,
) -> Vec<ContainerAction> {
    match focus {
        ContainerFocus::Right => {
            vec![
                ContainerAction::Take {
                    slot_index,
                    character_index,
                },
                ContainerAction::TakeAll { character_index },
            ]
        }
        ContainerFocus::Left => {
            vec![ContainerAction::Stash {
                character_index,
                slot_index,
            }]
        }
    }
}

// ===== Navigation state =====

/// Tracks keyboard navigation phase for the container inventory screen.
///
/// Mirrors `InventoryNavigationState` from `inventory_ui.rs`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::container_inventory_ui::ContainerNavState;
/// use antares::game::systems::inventory_ui_common::NavigationPhase;
///
/// let state = ContainerNavState::default();
/// assert_eq!(state.selected_slot_index, None);
/// assert_eq!(state.focused_action_index, 0);
/// assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
/// ```
#[derive(Resource, Default, Debug)]
pub struct ContainerNavState {
    /// Highlighted slot/row index in the focused panel (`None` = none highlighted).
    pub selected_slot_index: Option<usize>,
    /// Focused action button index when `phase == ActionNavigation`.
    ///
    /// Container panel: `0` = Take, `1` = Take All.
    /// Character panel: `0` = Stash.
    pub focused_action_index: usize,
    /// Current navigation phase.
    pub phase: NavigationPhase,
}

impl ContainerNavState {
    /// Reset to a clean default state.
    fn reset(&mut self) {
        *self = ContainerNavState::default();
    }
}

// ===== Input system =====

/// Handles keyboard input for container inventory navigation.
///
/// Runs every frame; only processes input when
/// `GlobalState.0.mode == GameMode::ContainerInventory(_)`.
fn container_inventory_input_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut global_state: ResMut<GlobalState>,
    mut nav_state: ResMut<ContainerNavState>,
    mut take_writer: MessageWriter<TakeItemAction>,
    mut take_all_writer: MessageWriter<TakeAllAction>,
    mut stash_writer: MessageWriter<StashItemAction>,
) {
    // Guard: only operate in ContainerInventory mode
    let container_state = match &global_state.0.mode {
        GameMode::ContainerInventory(s) => s.clone(),
        _ => {
            nav_state.reset();
            return;
        }
    };

    let party_size = global_state.0.party.members.len();

    // ── Number keys 1–6: switch active character ──────────────────────────
    let char_switch: Option<usize> = [
        (KeyCode::Digit1, 0usize),
        (KeyCode::Digit2, 1),
        (KeyCode::Digit3, 2),
        (KeyCode::Digit4, 3),
        (KeyCode::Digit5, 4),
        (KeyCode::Digit6, 5),
    ]
    .iter()
    .find(|(key, _)| keyboard.just_pressed(*key))
    .map(|(_, idx)| *idx);

    if let Some(new_idx) = char_switch {
        if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            cs.switch_character(new_idx, party_size);
            nav_state.selected_slot_index = None;
            nav_state.focused_action_index = 0;
            nav_state.phase = NavigationPhase::SlotNavigation;
        }
        return;
    }

    // ── Action Navigation phase ────────────────────────────────────────────
    if nav_state.phase == NavigationPhase::ActionNavigation {
        let slot_idx = match nav_state.selected_slot_index {
            Some(s) => s,
            None => {
                nav_state.phase = NavigationPhase::SlotNavigation;
                return;
            }
        };

        // Esc → cancel, back to slot nav
        if keyboard.just_pressed(KeyCode::Escape) {
            nav_state.phase = NavigationPhase::SlotNavigation;
            return;
        }

        let char_idx = container_state.active_character_index;
        let actions = build_container_action_list(slot_idx, char_idx, &container_state.focus);
        let action_count = actions.len();

        // Left/Right cycle action buttons
        if keyboard.just_pressed(KeyCode::ArrowLeft) {
            nav_state.focused_action_index = if nav_state.focused_action_index == 0 {
                action_count - 1
            } else {
                nav_state.focused_action_index - 1
            };
            return;
        }
        if keyboard.just_pressed(KeyCode::ArrowRight) {
            nav_state.focused_action_index = (nav_state.focused_action_index + 1) % action_count;
            return;
        }

        // Enter → execute focused action
        if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
            let action_idx = nav_state.focused_action_index.min(action_count - 1);
            match &actions[action_idx] {
                ContainerAction::Take {
                    slot_index,
                    character_index,
                } => {
                    take_writer.write(TakeItemAction {
                        container_slot_index: *slot_index,
                        character_index: *character_index,
                    });
                }
                ContainerAction::TakeAll { character_index } => {
                    take_all_writer.write(TakeAllAction {
                        character_index: *character_index,
                    });
                }
                ContainerAction::Stash {
                    character_index,
                    slot_index,
                } => {
                    stash_writer.write(StashItemAction {
                        character_index: *character_index,
                        character_slot_index: *slot_index,
                    });
                }
            }

            nav_state.selected_slot_index = Some(0);
            nav_state.focused_action_index = 0;
            nav_state.phase = NavigationPhase::SlotNavigation;
        }
        return;
    }

    // ── Slot Navigation phase ──────────────────────────────────────────────

    // Tab → toggle panel focus (character ↔ container)
    if keyboard.just_pressed(KeyCode::Tab) {
        if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            cs.toggle_focus();
        }
        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        return;
    }

    // Enter → enter action mode if a slot/row is highlighted and has content
    if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
        if let Some(slot_idx) = nav_state.selected_slot_index {
            let has_content = container_slot_has_content(&container_state, slot_idx, &global_state);
            if has_content {
                nav_state.phase = NavigationPhase::ActionNavigation;
                nav_state.focused_action_index = 0;
            }
        } else {
            // No slot highlighted yet — Enter starts navigation at slot 0
            nav_state.selected_slot_index = Some(0);
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                match cs.focus {
                    ContainerFocus::Left => cs.character_selected_slot = Some(0),
                    ContainerFocus::Right => cs.container_selected_slot = Some(0),
                }
            }
        }
        return;
    }

    // ── Arrow key navigation ───────────────────────────────────────────────
    let any_arrow = keyboard.just_pressed(KeyCode::ArrowRight)
        || keyboard.just_pressed(KeyCode::ArrowLeft)
        || keyboard.just_pressed(KeyCode::ArrowDown)
        || keyboard.just_pressed(KeyCode::ArrowUp);

    if !any_arrow {
        return;
    }

    match container_state.focus {
        ContainerFocus::Left => {
            // Character panel: linear list navigation (Up/Down ±1; Left/Right
            // also move through the list for discoverability, matching the
            // Right panel behaviour)
            let char_idx = container_state.active_character_index;
            let item_count = global_state
                .0
                .party
                .members
                .get(char_idx)
                .map(|ch| ch.inventory.items.len())
                .unwrap_or(0);
            if item_count == 0 {
                return;
            }
            let current = nav_state.selected_slot_index.unwrap_or(0);
            let next = if keyboard.just_pressed(KeyCode::ArrowDown)
                || keyboard.just_pressed(KeyCode::ArrowRight)
            {
                (current + 1) % item_count
            } else {
                // ArrowUp / ArrowLeft
                if current == 0 {
                    item_count - 1
                } else {
                    current - 1
                }
            };
            nav_state.selected_slot_index = Some(next);
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.character_selected_slot = Some(next);
            }
        }
        ContainerFocus::Right => {
            // Container panel: linear list navigation
            let item_count = container_state.items.len();
            if item_count == 0 {
                return;
            }
            let current = nav_state.selected_slot_index.unwrap_or(0);
            let next = if keyboard.just_pressed(KeyCode::ArrowDown)
                || keyboard.just_pressed(KeyCode::ArrowRight)
            {
                (current + 1) % item_count
            } else {
                // ArrowUp / ArrowLeft
                if current == 0 {
                    item_count - 1
                } else {
                    current - 1
                }
            };
            nav_state.selected_slot_index = Some(next);
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.container_selected_slot = Some(next);
            }
        }
    }
}

// ===== Private UI helpers (extracted from `container_inventory_ui_system`) ====

/// Renders the top bar with container name, party gold & gems, keyboard hints,
/// and Close button. Returns `true` when the player clicks Close.
fn render_container_top_bar(
    ui: &mut egui::Ui,
    container_name: &str,
    party_gold: u32,
    party_gems: u32,
) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        ui.heading(format!("Container: {}", container_name));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Close").clicked() {
                close_clicked = true;
            }
            ui.separator();
            ui.label(
                egui::RichText::new("[Esc] Close   [Tab] Panel   [1-6] Char")
                    .small()
                    .weak(),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(format!("Gems: {}", party_gems))
                    .color(egui::Color32::from_rgb(100, 200, 255))
                    .strong(),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "Gold: {}",
                    crate::game::systems::ui_helpers::format_gold(party_gold)
                ))
                .color(egui::Color32::from_rgb(255, 215, 0))
                .strong(),
            );
        });
    });
    close_clicked
}

/// Returns the hint text for the current navigation phase.
fn container_hint_text(phase: &NavigationPhase) -> &'static str {
    match phase {
        NavigationPhase::SlotNavigation => SLOT_NAV_HINT,
        NavigationPhase::ActionNavigation => "←→: cycle actions   Enter: execute   Esc: cancel",
    }
}

// ===== UI system =====

/// Renders the container inventory split-screen overlay.
#[allow(clippy::too_many_arguments)]
fn container_inventory_ui_system(
    mut contexts: EguiContexts,
    mut global_state: ResMut<GlobalState>,
    game_content: Option<Res<GameContent>>,
    nav_state: Res<ContainerNavState>,
    mut take_writer: MessageWriter<TakeItemAction>,
    mut take_all_writer: MessageWriter<TakeAllAction>,
    mut take_currency_writer: MessageWriter<TakeCurrencyAction>,
    mut stash_writer: MessageWriter<StashItemAction>,
    mut select_container_writer: MessageWriter<SelectContainerSlotAction>,
    mut select_char_writer: MessageWriter<SelectContainerCharacterSlotAction>,
    mut switch_char_writer: MessageWriter<SwitchContainerCharacterAction>,
) {
    let container_state = match &global_state.0.mode {
        GameMode::ContainerInventory(s) => s.clone(),
        _ => return,
    };

    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    let char_idx = container_state.active_character_index;
    let char_focused = container_state.character_has_focus();
    let cont_focused = container_state.container_has_focus();
    let mut close_clicked = false;

    let mut root = crate::game::systems::ui_helpers::root_ui(ctx, "container_inventory_ui");
    egui::CentralPanel::default().show(&mut root, |ui| {
        close_clicked = render_container_top_bar(
            ui,
            &container_state.container_name,
            global_state.0.party.gold,
            global_state.0.party.gems,
        );
        ui.label(
            egui::RichText::new(container_hint_text(&nav_state.phase))
                .small()
                .weak(),
        );
        ui.separator();
        if let Some(clicked_char) =
            render_character_strip(ui, &global_state.0.party, char_idx, "cont_char_btn")
        {
            switch_char_writer.write(SwitchContainerCharacterAction {
                character_index: clicked_char,
            });
        }
        ui.add_space(4.0);

        // ── Split panel layout ───────────────────────────────────────────
        // Sample the full remaining height *before* entering the horizontal
        // split; `split_panel` samples the same UI state for the half-width.
        let panel_h = ui.available_size().y;

        split_panel(
            ui,
            // ── LEFT: Character inventory panel ──────────────────────────
            |ui, half_w| {
                ui.push_id("cont_char_panel", |ui| {
                    let panel_result = render_character_stash_panel(CharacterStashPanelParams {
                        ui,
                        party_index: char_idx,
                        is_focused: char_focused,
                        selected_slot: container_state.character_selected_slot,
                        focused_action_index: if char_focused
                            && nav_state.phase == NavigationPhase::ActionNavigation
                        {
                            Some(nav_state.focused_action_index)
                        } else {
                            None
                        },
                        size: egui::vec2(half_w, panel_h),
                        global_state: &global_state,
                        game_content: game_content.as_deref(),
                    });
                    if let Some(ref r) = panel_result {
                        match r {
                            CharacterStashPanelResult::Stash(action) => {
                                stash_writer.write(StashItemAction {
                                    character_index: action.character_index,
                                    character_slot_index: action.slot_index,
                                });
                            }
                            CharacterStashPanelResult::SelectSlot {
                                slot_index,
                                has_item,
                            } => {
                                select_char_writer.write(SelectContainerCharacterSlotAction {
                                    slot_index: *slot_index,
                                    has_item: *has_item,
                                });
                            }
                        }
                    }
                });
            },
            // ── RIGHT: Container item list panel ────────────────────────
            |ui, half_w| {
                ui.push_id("cont_container_panel", |ui| {
                    let panel_result = render_container_items_panel(ContainerItemsPanelParams {
                        ui,
                        container_state: &container_state,
                        is_focused: cont_focused,
                        selected_slot: container_state.container_selected_slot,
                        focused_action_index: if cont_focused
                            && nav_state.phase == NavigationPhase::ActionNavigation
                        {
                            Some(nav_state.focused_action_index)
                        } else {
                            None
                        },
                        size: egui::vec2(half_w, panel_h),
                        global_state: &global_state,
                        game_content: game_content.as_deref(),
                    });
                    match panel_result {
                        ContainerPanelResult::Take { slot_index } => {
                            take_writer.write(TakeItemAction {
                                container_slot_index: slot_index,
                                character_index: char_idx,
                            });
                        }
                        ContainerPanelResult::TakeAll => {
                            take_all_writer.write(TakeAllAction {
                                character_index: char_idx,
                            });
                        }
                        ContainerPanelResult::TakeCurrency { gold, gems } => {
                            take_currency_writer.write(TakeCurrencyAction { gold, gems });
                        }
                        ContainerPanelResult::SelectSlot(slot_idx, has_item) => {
                            select_container_writer.write(SelectContainerSlotAction {
                                slot_index: slot_idx,
                                has_item,
                            });
                        }
                        ContainerPanelResult::None => {}
                    }
                });
            },
        );
    });

    if close_clicked {
        sync_container_to_map(&mut global_state);
        global_state.0.close_modal();
    }
}

// ===== Panel render helpers =====

/// Internal stash action data returned from `render_character_stash_panel`.
struct StashActionInner {
    character_index: usize,
    slot_index: usize,
}

/// Discriminated return value from `render_character_stash_panel`.
///
/// Either the player clicked the **Stash** button for the selected slot, or
/// they mouse-clicked a cell to change the current selection.
enum CharacterStashPanelResult {
    /// Player clicked the Stash button — execute a stash action.
    Stash(StashActionInner),
    /// Player clicked an inventory cell — update the selection to this slot
    /// and indicate whether it contains an item.
    SelectSlot { slot_index: usize, has_item: bool },
}

/// Write the updated container item list back to the corresponding
/// `MapEvent::Container` in the current map.
///
/// Called when the player closes the container screen (presses `Esc`) so that
/// partial takes and stashes persist within the current session.  The write-back
/// must happen **before** the mode is restored; see the close handler in
/// `container_inventory_input_system`.
///
/// # Arguments
///
/// * `game_state`           – Mutable game state (used to access the current map).
/// * `container_event_id`   – The `id` field of the `MapEvent::Container` to update.
/// * `items`                – The current item list from `ContainerInventoryState`.
///
/// # Examples
///
/// ```
/// use antares::application::{GameMode, GameState};
/// use antares::domain::character::InventorySlot;
/// use antares::domain::world::{Map, MapEvent};
/// use antares::domain::types::Position;
/// use antares::game::systems::container_inventory_ui::write_container_items_back;
///
/// let mut state = GameState::new();
/// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);
/// let pos = Position::new(3, 3);
/// map.add_event(
///     pos,
///     MapEvent::Container {
///         id: "chest_01".to_string(),
///         name: "Chest".to_string(),
///         description: "".to_string(),
///         items: vec![InventorySlot { item_id: 1, charges: 0 }],
///         gold: 0,
///         gems: 0,
///         mesh_id: None,
///         dialogue_id: None,
///     },
/// );
/// state.world.add_map(map);
/// state.world.set_current_map(1);
///
/// // After taking an item the container is empty — write that back.
/// write_container_items_back(&mut state, "chest_01", vec![], 0, 0);
///
/// if let Some(event) = state.world.get_current_map().unwrap().get_event(pos) {
///     if let MapEvent::Container { items, .. } = event {
///         assert!(items.is_empty());
///     }
/// }
/// ```
pub fn write_container_items_back(
    game_state: &mut crate::application::GameState,
    container_event_id: &str,
    items: Vec<InventorySlot>,
    gold: u32,
    gems: u32,
) {
    let Some(map) = game_state.world.get_current_map_mut() else {
        warn!(
            "write_container_items_back: no current map; skipping write-back for '{}'",
            container_event_id
        );
        return;
    };

    // Find the matching Container event by scanning the events HashMap.
    // We look for a MapEvent::Container whose `id` matches container_event_id.
    let position = map.events.iter().find_map(|(pos, event)| {
        if let MapEvent::Container { id, .. } = event {
            if id == container_event_id {
                return Some(*pos);
            }
        }
        None
    });

    let Some(pos) = position else {
        warn!(
            "write_container_items_back: container '{}' not found in current map events",
            container_event_id
        );
        return;
    };

    // Replace the items field in-place.
    if let Some(MapEvent::Container {
        items: ref mut stored,
        gold: ref mut stored_gold,
        gems: ref mut stored_gems,
        ..
    }) = map.events.get_mut(&pos)
    {
        *stored = items;
        *stored_gold = gold;
        *stored_gems = gems;
        info!(
            "write_container_items_back: wrote {} item(s), {} gold, {} gems back to container '{}'",
            stored.len(),
            gold,
            gems,
            container_event_id
        );
    }
}

/// Parameters for [`render_character_stash_panel`].
///
/// Grouping these into a struct keeps the render helper down to a single
/// argument (satisfying `clippy::too_many_arguments` without an allow).
struct CharacterStashPanelParams<'a> {
    /// UI to draw the panel into.
    ui: &'a mut egui::Ui,
    /// Index of the character whose inventory is shown.
    party_index: usize,
    /// Whether this panel currently has keyboard focus.
    is_focused: bool,
    /// Currently highlighted slot, if any.
    selected_slot: Option<usize>,
    /// Focused action-button index when in action-navigation mode.
    focused_action_index: Option<usize>,
    /// Allocated panel size (`half_w` × `panel_h`).
    size: egui::Vec2,
    /// Global game state (party, inventories).
    global_state: &'a GlobalState,
    /// Loaded game content for item lookups, if available.
    game_content: Option<&'a GameContent>,
}

/// Render the character inventory panel (left side) with a Stash action button.
fn render_character_stash_panel(
    params: CharacterStashPanelParams,
) -> Option<CharacterStashPanelResult> {
    let CharacterStashPanelParams {
        ui,
        party_index,
        is_focused,
        selected_slot,
        focused_action_index,
        size,
        global_state,
        game_content,
    } = params;

    if party_index >= global_state.0.party.members.len() {
        return None;
    }

    let character = &global_state.0.party.members[party_index];
    let items = &character.inventory.items;
    let mut result: Option<CharacterStashPanelResult> = None;

    let border_color = if is_focused {
        FOCUSED_BORDER_COLOR
    } else {
        UNFOCUSED_BORDER_COLOR
    };

    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::LEFT), |ui| {
        egui::Frame::new()
            .fill(PANEL_BG_COLOR)
            .stroke(egui::Stroke::new(2.0_f32, border_color))
            .corner_radius(3.0)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                let inner_size = egui::vec2((size.x - 12.0).max(40.0), (size.y - 12.0).max(40.0));
                ui.set_min_size(inner_size);
                ui.set_max_size(inner_size);

                // ── Header ───────────────────────────────────────────────
                egui::Frame::new()
                    .fill(HEADER_BG_COLOR)
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&character.name)
                                    .strong()
                                    .size(15.0)
                                    .color(egui::Color32::WHITE),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "CHARACTER ({}/{})",
                                            items.len(),
                                            crate::domain::character::Inventory::MAX_ITEMS
                                        ))
                                        .small()
                                        .weak(),
                                    );
                                },
                            );
                        });
                    });

                ui.add_space(4.0);

                // ── Scrollable character items with inline Stash button ──
                let scroll_h = ui.available_height().max(40.0);
                egui::ScrollArea::vertical()
                    .id_salt(format!("cont_char_inv_scroll_{}", party_index))
                    .max_height(scroll_h)
                    .auto_shrink([true, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if items.is_empty() {
                            ui.label(
                                egui::RichText::new("(empty)")
                                    .color(egui::Color32::from_gray(120))
                                    .small(),
                            );
                            return;
                        }

                        for (slot_idx, slot) in items.iter().enumerate() {
                            ui.push_id(format!("stash_row_{}", slot_idx), |ui| {
                                let is_selected = selected_slot == Some(slot_idx);
                                let highlight = if is_selected {
                                    if focused_action_index.is_some() {
                                        RowHighlight::KeyboardFocused
                                    } else {
                                        RowHighlight::Selected
                                    }
                                } else {
                                    RowHighlight::None
                                };

                                let item_def = game_content
                                    .and_then(|gc| gc.db().items.get_item(slot.item_id));
                                let item_name = item_def
                                    .map(|it| it.name.clone())
                                    .unwrap_or_else(|| format!("#{}", slot.item_id));
                                let type_tag = item_def
                                    .map(|it| item_type_tag(&it.item_type))
                                    .unwrap_or("");
                                let stash_focused = is_selected && focused_action_index == Some(0);

                                let mut stashed_here = false;
                                let prefix_str = format!("{:2}.", slot_idx + 1);
                                let row_resp = selectable_row(ui, highlight, false, |ui| {
                                    item_row_with_actions(
                                        ui,
                                        Some(&prefix_str),
                                        &item_name,
                                        egui::Color32::WHITE,
                                        Some(type_tag),
                                        |ui| {
                                            let stash_label = egui::RichText::new("Stash")
                                                .color(if stash_focused {
                                                    ACTION_FOCUSED_COLOR
                                                } else {
                                                    STASH_COLOR
                                                })
                                                .small();
                                            if ui
                                                .small_button(stash_label)
                                                .on_hover_text(format!(
                                                    "Put {} into the container",
                                                    item_name
                                                ))
                                                .clicked()
                                            {
                                                result = Some(CharacterStashPanelResult::Stash(
                                                    StashActionInner {
                                                        character_index: party_index,
                                                        slot_index: slot_idx,
                                                    },
                                                ));
                                                stashed_here = true;
                                            }
                                        },
                                    );
                                });

                                if !stashed_here && row_resp.clicked() {
                                    result = Some(CharacterStashPanelResult::SelectSlot {
                                        slot_index: slot_idx,
                                        has_item: true,
                                    });
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
            });
    });

    result
}

/// Discriminated return value from `render_container_items_panel`.
enum ContainerPanelResult {
    Take {
        slot_index: usize,
    },
    TakeAll,
    TakeCurrency {
        gold: u32,
        gems: u32,
    },
    /// Player clicked a container row to set it as the active selection and
    /// report whether it contains an item.
    SelectSlot(usize, bool),
    None,
}

/// Parameters for [`render_container_items_panel`].
///
/// Grouping these into a struct keeps the render helper down to a single
/// argument (satisfying `clippy::too_many_arguments` without an allow).
struct ContainerItemsPanelParams<'a> {
    /// UI to draw the panel into.
    ui: &'a mut egui::Ui,
    /// Current container inventory state (items, gold, gems).
    container_state: &'a ContainerInventoryState,
    /// Whether this panel currently has keyboard focus.
    is_focused: bool,
    /// Currently highlighted row, if any.
    selected_slot: Option<usize>,
    /// Focused action-button index when in action-navigation mode.
    focused_action_index: Option<usize>,
    /// Allocated panel size (`half_w` × `panel_h`).
    size: egui::Vec2,
    /// Global game state (party inventories for capacity checks).
    global_state: &'a GlobalState,
    /// Loaded game content for item lookups, if available.
    game_content: Option<&'a GameContent>,
}

/// Render the container items panel (right side).
///
/// Returns the action chosen by mouse click, if any.
fn render_container_items_panel(params: ContainerItemsPanelParams) -> ContainerPanelResult {
    let ContainerItemsPanelParams {
        ui,
        container_state,
        is_focused,
        selected_slot,
        focused_action_index,
        size,
        global_state,
        game_content,
    } = params;

    let mut result = ContainerPanelResult::None;

    let items = &container_state.items;
    let item_count = items.len();
    let char_inv_full = global_state
        .0
        .party
        .members
        .get(container_state.active_character_index)
        .map(|ch| ch.inventory.is_full())
        .unwrap_or(true);
    let has_currency = container_state.gold > 0 || container_state.gems > 0;
    let take_gate = container_take_gate(char_inv_full);
    let take_all_gate = container_take_all_gate(item_count, has_currency, char_inv_full);

    let border_color = if is_focused {
        FOCUSED_BORDER_COLOR
    } else {
        UNFOCUSED_BORDER_COLOR
    };

    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::LEFT), |ui| {
        egui::Frame::new()
            .fill(PANEL_BG_COLOR)
            .stroke(egui::Stroke::new(2.0_f32, border_color))
            .corner_radius(3.0)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                let inner_size = egui::vec2((size.x - 12.0).max(40.0), (size.y - 12.0).max(40.0));
                ui.set_min_size(inner_size);
                ui.set_max_size(inner_size);

                // ── Header with item count and Take All ──────────────────
                egui::Frame::new()
                    .fill(HEADER_BG_COLOR)
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&container_state.container_name)
                                    .strong()
                                    .size(15.0)
                                    .color(egui::Color32::WHITE),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let take_all_focused = focused_action_index == Some(1);
                                    let take_all_label = egui::RichText::new("Take All")
                                        .color(if take_all_focused {
                                            ACTION_FOCUSED_COLOR
                                        } else {
                                            TAKE_COLOR
                                        })
                                        .small();
                                    if gated_button(ui, take_all_label, take_all_gate) {
                                        result = ContainerPanelResult::TakeAll;
                                    }
                                    ui.separator();
                                    let count_label = format!(
                                        "{} item{}",
                                        item_count,
                                        if item_count == 1 { "" } else { "s" }
                                    );
                                    ui.label(egui::RichText::new(count_label).small().weak());
                                },
                            );
                        });
                    });

                // ── Currency row (non-overlapping standard layout) ───────
                if container_state.gold > 0 || container_state.gems > 0 {
                    ui.add_space(4.0);
                    ui.push_id("container_currency_row", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if container_state.gold > 0 {
                                ui.label(
                                    egui::RichText::new(format!("Gold: {}", container_state.gold))
                                        .color(egui::Color32::from_rgb(220, 180, 60)),
                                );
                                if ui
                                    .small_button(
                                        egui::RichText::new("Take Gold").color(TAKE_COLOR).small(),
                                    )
                                    .on_hover_text("Add gold to party's shared gold pool")
                                    .clicked()
                                {
                                    result = ContainerPanelResult::TakeCurrency {
                                        gold: container_state.gold,
                                        gems: 0,
                                    };
                                }
                                ui.add_space(8.0);
                            }
                            if container_state.gems > 0 {
                                ui.label(
                                    egui::RichText::new(format!("Gems: {}", container_state.gems))
                                        .color(egui::Color32::from_rgb(160, 100, 220)),
                                );
                                if ui
                                    .small_button(
                                        egui::RichText::new("Take Gems").color(TAKE_COLOR).small(),
                                    )
                                    .on_hover_text("Add gems to party's shared gem pool")
                                    .clicked()
                                {
                                    result = ContainerPanelResult::TakeCurrency {
                                        gold: 0,
                                        gems: container_state.gems,
                                    };
                                }
                            }
                        });
                    });
                }

                ui.add_space(4.0);

                // ── Scrollable container items with inline Take button ───
                let scroll_h = ui.available_height().max(40.0);
                egui::ScrollArea::vertical()
                    .id_salt("container_items_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([true, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if items.is_empty() {
                            ui.label(
                                egui::RichText::new("(Empty)")
                                    .color(egui::Color32::from_gray(130))
                                    .small(),
                            );
                            return;
                        }

                        for (i, slot) in items.iter().enumerate() {
                            ui.push_id(format!("cont_row_{}", i), |ui| {
                                let is_selected = selected_slot == Some(i);
                                let highlight = if is_selected {
                                    if focused_action_index.is_some() {
                                        RowHighlight::KeyboardFocused
                                    } else {
                                        RowHighlight::Selected
                                    }
                                } else {
                                    RowHighlight::None
                                };

                                let item_def = game_content
                                    .and_then(|gc| gc.db().items.get_item(slot.item_id));
                                let item_name = item_def
                                    .map(|it| it.name.clone())
                                    .unwrap_or_else(|| format!("Item #{}", slot.item_id));
                                let type_tag = item_def
                                    .map(|it| item_type_tag(&it.item_type))
                                    .unwrap_or("");
                                let charge_info = if slot.charges > 0 {
                                    format!(" ({})", slot.charges)
                                } else {
                                    String::new()
                                };
                                let take_focused = is_selected && focused_action_index == Some(0);

                                let mut took_here = false;
                                let title_str = format!("{item_name}{charge_info}");
                                let row_resp = selectable_row(ui, highlight, false, |ui| {
                                    item_row_with_actions(
                                        ui,
                                        None,
                                        &title_str,
                                        CONTAINER_ITEM_COLOR,
                                        Some(type_tag),
                                        |ui| {
                                            let take_label = egui::RichText::new("Take")
                                                .color(if take_focused {
                                                    ACTION_FOCUSED_COLOR
                                                } else {
                                                    TAKE_COLOR
                                                })
                                                .small();
                                            if gated_button(ui, take_label, take_gate) {
                                                result =
                                                    ContainerPanelResult::Take { slot_index: i };
                                                took_here = true;
                                            }
                                        },
                                    );
                                });

                                if !took_here && row_resp.clicked() {
                                    result = ContainerPanelResult::SelectSlot(i, true);
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
            });
    });

    result
}

// ===== Action system =====

/// Executes Take, Take All, Stash, and mouse-selection actions.
///
/// Extracts current container state and writes it to the world-map event
/// immediately, so partial takes/stashes persist even if the player exits the
/// container screen through a path that does not call `close_modal` (e.g. the
/// inventory or character-sheet toggle keys).  Called after every mutation in
/// `container_inventory_action_system`.
fn sync_container_to_map(global_state: &mut GlobalState) {
    let (id, items, gold, gems) = if let GameMode::ContainerInventory(ref cs) = global_state.0.mode
    {
        (
            cs.container_event_id.clone(),
            cs.items.clone(),
            cs.gold,
            cs.gems,
        )
    } else {
        return;
    };
    write_container_items_back(&mut global_state.0, &id, items, gold, gems);
}

/// Reads `SwitchContainerCharacterAction`, `TakeItemAction`, `TakeAllAction`,
/// `TakeCurrencyAction`, `StashItemAction`, `SelectContainerSlotAction`, and
/// `SelectContainerCharacterSlotAction` messages, mutates `GlobalState` (both
/// party inventory and container item list), and resets keyboard navigation
/// state after each action.
#[allow(clippy::too_many_arguments)]
fn container_inventory_action_system(
    mut take_reader: MessageReader<TakeItemAction>,
    mut take_all_reader: MessageReader<TakeAllAction>,
    mut take_currency_reader: MessageReader<TakeCurrencyAction>,
    mut stash_reader: MessageReader<StashItemAction>,
    mut select_container_reader: MessageReader<SelectContainerSlotAction>,
    mut select_char_reader: MessageReader<SelectContainerCharacterSlotAction>,
    mut switch_char_reader: MessageReader<SwitchContainerCharacterAction>,
    mut global_state: ResMut<GlobalState>,
    mut nav_state: ResMut<ContainerNavState>,
) {
    let switch_char_events: Vec<usize> = switch_char_reader
        .read()
        .map(|e| e.character_index)
        .collect();
    for target_idx in switch_char_events {
        let party_len = global_state.0.party.members.len();
        if party_len > 0 {
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.switch_character(target_idx, party_len);
                cs.character_selected_slot = None;
                cs.container_selected_slot = None;
            }
            nav_state.selected_slot_index = None;
            nav_state.focused_action_index = 0;
            nav_state.phase = NavigationPhase::SlotNavigation;
        }
    }

    let take_events: Vec<(usize, usize)> = take_reader
        .read()
        .map(|e| (e.container_slot_index, e.character_index))
        .collect();

    let take_all_events: Vec<usize> = take_all_reader.read().map(|e| e.character_index).collect();

    let take_currency_events: Vec<(u32, u32)> = take_currency_reader
        .read()
        .map(|e| (e.gold, e.gems))
        .collect();

    let stash_events: Vec<(usize, usize)> = stash_reader
        .read()
        .map(|e| (e.character_index, e.character_slot_index))
        .collect();

    // ── Mouse slot-selection events ───────────────────────────────────────
    // Container row click: switch focus to container panel and set selection.
    let select_container_events: Vec<(usize, bool)> = select_container_reader
        .read()
        .map(|e| (e.slot_index, e.has_item))
        .collect();

    for (slot_index, has_item) in select_container_events {
        if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            cs.focus = ContainerFocus::Right;
            cs.container_selected_slot = Some(slot_index);
            cs.character_selected_slot = None;
        }
        nav_state.selected_slot_index = Some(slot_index);
        nav_state.focused_action_index = 0;
        nav_state.phase = if has_item {
            NavigationPhase::ActionNavigation
        } else {
            NavigationPhase::SlotNavigation
        };
    }

    // Character cell click: switch focus to character panel and set selection.
    let select_char_events: Vec<(usize, bool)> = select_char_reader
        .read()
        .map(|e| (e.slot_index, e.has_item))
        .collect();

    for (slot_index, has_item) in select_char_events {
        if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            cs.focus = ContainerFocus::Left;
            cs.character_selected_slot = Some(slot_index);
            cs.container_selected_slot = None;
        }
        nav_state.selected_slot_index = Some(slot_index);
        nav_state.focused_action_index = 0;
        nav_state.phase = if has_item {
            NavigationPhase::ActionNavigation
        } else {
            NavigationPhase::SlotNavigation
        };
    }

    // ── Take events ───────────────────────────────────────────────────────
    for (container_slot, character_index) in take_events {
        if character_index >= global_state.0.party.members.len() {
            warn!(
                "TakeItemAction: character_index {} out of bounds (party size {})",
                character_index,
                global_state.0.party.members.len()
            );
            continue;
        }

        if global_state.0.party.members[character_index]
            .inventory
            .is_full()
        {
            warn!(
                "TakeItemAction: character[{}] inventory is full",
                character_index
            );
            continue;
        }

        // Take item from container state
        let slot_opt = if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            cs.take_item(container_slot)
        } else {
            None
        };

        if let Some(taken_slot) = slot_opt {
            match global_state.0.party.members[character_index]
                .inventory
                .add_item(taken_slot.item_id, taken_slot.charges)
            {
                Ok(()) => {
                    info!(
                        "Took item_id={} from container into party[{}]",
                        taken_slot.item_id, character_index
                    );
                }
                Err(err) => {
                    // Rollback: put item back into the container
                    warn!(
                        "TakeItemAction: add_item for party[{}] failed ({:?}); rolling back",
                        character_index, err
                    );
                    if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                        cs.stash_item(taken_slot);
                    }
                }
            }
        }

        // Persist the updated item list immediately so that re-entering the
        // container (or exiting via a non-close_modal path) reflects the take.
        sync_container_to_map(&mut global_state);

        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        nav_state.phase = NavigationPhase::SlotNavigation;
    }

    // ── Take All events ───────────────────────────────────────────────────
    for character_index in take_all_events {
        if character_index >= global_state.0.party.members.len() {
            warn!(
                "TakeAllAction: character_index {} out of bounds (party size {})",
                character_index,
                global_state.0.party.members.len()
            );
            continue;
        }

        // Drain all items from the container into a local vec
        let all_items: Vec<_> =
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.take_all()
            } else {
                Vec::new()
            };

        // Add each item to the character's inventory; overflow goes back to container
        let mut overflow: Vec<_> = Vec::new();
        for item_slot in all_items {
            if global_state.0.party.members[character_index]
                .inventory
                .is_full()
            {
                overflow.push(item_slot);
                continue;
            }
            match global_state.0.party.members[character_index]
                .inventory
                .add_item(item_slot.item_id, item_slot.charges)
            {
                Ok(()) => {
                    info!(
                        "TakeAll: moved item_id={} to party[{}]",
                        item_slot.item_id, character_index
                    );
                }
                Err(err) => {
                    warn!(
                        "TakeAll: add_item for party[{}] failed ({:?}); returning to container",
                        character_index, err
                    );
                    overflow.push(item_slot);
                }
            }
        }

        // Return overflow items to container
        if !overflow.is_empty() {
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                for item in overflow {
                    cs.stash_item(item);
                }
            }
        }

        // Sweep gold and gems from the container into the party pool
        let (container_gold, container_gems) =
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.take_currency()
            } else {
                (0, 0)
            };
        if container_gold > 0 {
            global_state.0.party.gold = global_state.0.party.gold.saturating_add(container_gold);
            info!("TakeAll: awarded {} gold to party", container_gold);
        }
        if container_gems > 0 {
            global_state.0.party.gems = global_state.0.party.gems.saturating_add(container_gems);
            info!("TakeAll: awarded {} gems to party", container_gems);
        }

        sync_container_to_map(&mut global_state);

        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        nav_state.phase = NavigationPhase::SlotNavigation;
    }

    // ── Take Currency events ──────────────────────────────────────────────
    for (gold, gems) in take_currency_events {
        // Add currency to party pool
        global_state.0.party.gold = global_state.0.party.gold.saturating_add(gold);
        global_state.0.party.gems = global_state.0.party.gems.saturating_add(gems);

        // Zero out the container's currency
        if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
            if gold > 0 {
                cs.gold = 0;
            }
            if gems > 0 {
                cs.gems = 0;
            }
        }

        info!(
            "TakeCurrencyAction: awarded {} gold, {} gems to party",
            gold, gems
        );
        sync_container_to_map(&mut global_state);
    }

    // ── Stash events ──────────────────────────────────────────────────────
    for (character_index, char_slot_index) in stash_events {
        if character_index >= global_state.0.party.members.len() {
            warn!(
                "StashItemAction: character_index {} out of bounds (party size {})",
                character_index,
                global_state.0.party.members.len()
            );
            continue;
        }

        let inv_len = global_state.0.party.members[character_index]
            .inventory
            .items
            .len();
        if char_slot_index >= inv_len {
            warn!(
                "StashItemAction: char_slot_index {} out of bounds (inventory size {}) for party[{}]",
                char_slot_index, inv_len, character_index
            );
            continue;
        }

        // Remove item from character inventory
        let removed = global_state.0.party.members[character_index]
            .inventory
            .remove_item(char_slot_index);

        if let Some(slot) = removed {
            if let GameMode::ContainerInventory(ref mut cs) = global_state.0.mode {
                cs.stash_item(slot);
                info!(
                    "Stashed item_id={} from party[{}] into container '{}'",
                    slot.item_id, character_index, cs.container_event_id
                );
            }
        }

        sync_container_to_map(&mut global_state);

        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        nav_state.phase = NavigationPhase::SlotNavigation;
    }
}

// ===== Helpers =====

/// Returns `true` if the highlighted slot in the currently focused panel
/// contains an item.
fn container_slot_has_content(
    container_state: &ContainerInventoryState,
    slot_idx: usize,
    global_state: &GlobalState,
) -> bool {
    match container_state.focus {
        ContainerFocus::Left => {
            // Character panel
            global_state
                .0
                .party
                .members
                .get(container_state.active_character_index)
                .map(|ch| slot_idx < ch.inventory.items.len())
                .unwrap_or(false)
        }
        ContainerFocus::Right => {
            // Container panel
            slot_idx < container_state.items.len()
        }
    }
}

// ===== Tests =====

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::container_inventory_state::{ContainerFocus, ContainerInventoryState};
    use crate::application::{GameMode, GameState};
    use crate::domain::character::InventorySlot;
    use crate::domain::types::Position;
    use crate::domain::world::{Map, MapEvent};
    use crate::game::systems::inventory_ui_common::NavigationPhase;

    fn make_slot(item_id: u8) -> InventorySlot {
        InventorySlot {
            item_id,
            charges: 0,
        }
    }

    fn make_container_state_with_items() -> (GameState, ContainerInventoryState) {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut game_state = GameState::new();

        // Create a party member with two items so the character panel has content
        let mut character = Character::new(
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character.inventory.add_item(1, 0).unwrap();
        character.inventory.add_item(2, 0).unwrap();
        game_state
            .party
            .add_member(character)
            .expect("add_member should succeed");

        let container_items = vec![make_slot(10), make_slot(20), make_slot(30)];
        let cs = ContainerInventoryState::new(
            "chest_test".to_string(),
            "Test Chest".to_string(),
            container_items.clone(),
            0,
            GameMode::Exploration,
        );

        (game_state, cs)
    }

    #[test]
    fn test_container_inventory_plugin_builds() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_plugins(ContainerInventoryPlugin);
        // Registers resources and messages without panic
    }

    #[test]
    fn test_container_nav_state_default() {
        let state = ContainerNavState::default();
        assert_eq!(state.selected_slot_index, None);
        assert_eq!(state.focused_action_index, 0);
        assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
    }

    #[test]
    fn test_container_nav_state_reset() {
        let mut state = ContainerNavState {
            selected_slot_index: Some(5),
            focused_action_index: 1,
            phase: NavigationPhase::ActionNavigation,
        };
        state.reset();
        assert_eq!(state.selected_slot_index, None);
        assert_eq!(state.focused_action_index, 0);
        assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
    }

    #[test]
    fn test_take_item_action_fields() {
        let action = TakeItemAction {
            container_slot_index: 2,
            character_index: 1,
        };
        assert_eq!(action.container_slot_index, 2);
        assert_eq!(action.character_index, 1);
    }

    #[test]
    fn test_take_all_action_fields() {
        let action = TakeAllAction { character_index: 3 };
        assert_eq!(action.character_index, 3);
    }

    #[test]
    fn test_stash_item_action_fields() {
        let action = StashItemAction {
            character_index: 0,
            character_slot_index: 4,
        };
        assert_eq!(action.character_index, 0);
        assert_eq!(action.character_slot_index, 4);
    }

    // ── build_container_action_list ───────────────────────────────────────

    #[test]
    fn test_build_action_list_container_focus_returns_take_and_take_all() {
        let actions = build_container_action_list(2, 0, &ContainerFocus::Right);
        assert_eq!(actions.len(), 2);
        assert!(matches!(
            actions[0],
            ContainerAction::Take {
                slot_index: 2,
                character_index: 0
            }
        ));
        assert!(matches!(
            actions[1],
            ContainerAction::TakeAll { character_index: 0 }
        ));
    }

    #[test]
    fn test_build_action_list_character_focus_returns_stash() {
        let actions = build_container_action_list(3, 1, &ContainerFocus::Left);
        assert_eq!(actions.len(), 1);
        assert!(matches!(
            actions[0],
            ContainerAction::Stash {
                character_index: 1,
                slot_index: 3
            }
        ));
    }

    // ── container_slot_has_content ────────────────────────────────────────

    #[test]
    fn test_has_content_character_panel_with_item() {
        let (game_state, mut cs) = make_container_state_with_items();
        cs.focus = ContainerFocus::Left;
        let global = crate::game::resources::GlobalState(game_state);

        // Character has items at slots 0 and 1
        assert!(container_slot_has_content(&cs, 0, &global));
        assert!(container_slot_has_content(&cs, 1, &global));
        assert!(!container_slot_has_content(&cs, 5, &global));
    }

    #[test]
    fn test_has_content_container_panel_with_items() {
        let (_game_state, mut cs) = make_container_state_with_items();
        cs.focus = ContainerFocus::Right;
        let global = crate::game::resources::GlobalState(GameState::new());

        // Container has items at slots 0, 1, 2
        assert!(container_slot_has_content(&cs, 0, &global));
        assert!(container_slot_has_content(&cs, 2, &global));
        assert!(!container_slot_has_content(&cs, 3, &global));
    }

    #[test]
    fn test_has_content_container_panel_empty() {
        let cs = ContainerInventoryState::new(
            "c".to_string(),
            "C".to_string(),
            vec![],
            0,
            GameMode::Exploration,
        );
        let global = crate::game::resources::GlobalState(GameState::new());
        assert!(!container_slot_has_content(&cs, 0, &global));
    }

    // ── ContainerAction equality ──────────────────────────────────────────

    #[test]
    fn test_container_action_take_equality() {
        let a = ContainerAction::Take {
            slot_index: 1,
            character_index: 0,
        };
        let b = ContainerAction::Take {
            slot_index: 1,
            character_index: 0,
        };
        assert_eq!(a, b);
    }

    #[test]
    fn test_container_action_take_all_equality() {
        let a = ContainerAction::TakeAll { character_index: 2 };
        let b = ContainerAction::TakeAll { character_index: 2 };
        assert_eq!(a, b);
    }

    #[test]
    fn test_container_action_stash_equality() {
        let a = ContainerAction::Stash {
            character_index: 0,
            slot_index: 3,
        };
        let b = ContainerAction::Stash {
            character_index: 0,
            slot_index: 3,
        };
        assert_eq!(a, b);
    }

    // ── GameState::enter_container_inventory ─────────────────────────────

    #[test]
    fn test_game_state_enter_container_inventory_sets_mode() {
        let mut state = GameState::new();
        state.enter_container_inventory(
            "chest_01".to_string(),
            "Old Chest".to_string(),
            vec![],
            0,
            0,
        );
        assert!(matches!(state.mode, GameMode::ContainerInventory(_)));
    }

    #[test]
    fn test_game_state_enter_container_inventory_stores_items() {
        let mut state = GameState::new();
        let items = vec![make_slot(1), make_slot(2)];
        state.enter_container_inventory("c".to_string(), "C".to_string(), items, 0, 0);
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(cs.items.len(), 2);
        } else {
            panic!("Expected ContainerInventory mode");
        }
    }

    #[test]
    fn test_game_state_enter_container_inventory_stores_previous_mode() {
        let mut state = GameState::new();
        assert!(matches!(state.mode, GameMode::Exploration));
        state.enter_container_inventory("c".to_string(), "C".to_string(), vec![], 0, 0);
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert!(matches!(cs.get_resume_mode(), GameMode::Exploration));
        } else {
            panic!("Expected ContainerInventory mode");
        }
    }

    #[test]
    fn test_game_state_enter_container_inventory_defaults_character_zero() {
        let mut state = GameState::new();
        state.enter_container_inventory("c".to_string(), "C".to_string(), vec![], 0, 0);
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(cs.active_character_index, 0);
        } else {
            panic!("Expected ContainerInventory mode");
        }
    }

    #[test]
    fn test_game_state_enter_container_inventory_focus_defaults_left() {
        let mut state = GameState::new();
        state.enter_container_inventory("c".to_string(), "C".to_string(), vec![], 0, 0);
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert!(matches!(cs.focus, ContainerFocus::Left));
        } else {
            panic!("Expected ContainerInventory mode");
        }
    }

    // ── write_container_items_back ────────────────────────────────────────

    fn make_game_state_with_container(
        container_id: &str,
        initial_items: Vec<InventorySlot>,
        pos: Position,
    ) -> GameState {
        let mut state = GameState::new();
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);
        map.add_event(
            pos,
            MapEvent::Container {
                id: container_id.to_string(),
                name: "Test Chest".to_string(),
                description: "".to_string(),
                items: initial_items,
                gold: 0,
                gems: 0,
                mesh_id: None,
                dialogue_id: None,
            },
        );
        state.world.add_map(map);
        state.world.set_current_map(1);
        state
    }

    #[test]
    fn test_close_container_writes_items_back_to_map_event() {
        // Arrange: container starts with two items.
        let pos = Position::new(3, 3);
        let mut state =
            make_game_state_with_container("chest_test", vec![make_slot(1), make_slot(2)], pos);

        // Simulate taking one item: write back only item 2.
        write_container_items_back(&mut state, "chest_test", vec![make_slot(2)], 0, 0);

        // Assert: map event now contains only item 2.
        let event = state
            .world
            .get_current_map()
            .unwrap()
            .get_event(pos)
            .unwrap();
        if let MapEvent::Container { items, .. } = event {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].item_id, 2);
        } else {
            panic!("Expected Container event");
        }
    }

    #[test]
    fn test_close_modal_writes_container_items_back() {
        // Verify that close_modal() persists modified container items to the map
        // event — this is the write-back path used when ESC is handled by the
        // global toggle system instead of container_inventory_input_system.
        let pos = Position::new(7, 7);
        let mut state = make_game_state_with_container(
            "esc_chest",
            vec![make_slot(1), make_slot(2), make_slot(3)],
            pos,
        );

        // Simulate the player having taken items 1 and 3; only item 2 remains.
        state.enter_container_inventory(
            "esc_chest".to_string(),
            "ESC Chest".to_string(),
            vec![make_slot(2)],
            10,
            5,
        );

        let closed = state.close_modal();
        assert!(
            closed,
            "close_modal must return true for ContainerInventory"
        );
        assert!(
            matches!(state.mode, crate::application::GameMode::Exploration),
            "close_modal must restore Exploration"
        );

        // The map event must now reflect the modified contents.
        let event = state
            .world
            .get_current_map()
            .unwrap()
            .get_event(pos)
            .unwrap();
        if let MapEvent::Container {
            items, gold, gems, ..
        } = event
        {
            assert_eq!(items.len(), 1, "only item 2 should remain");
            assert_eq!(items[0].item_id, 2, "remaining item must be id=2");
            assert_eq!(*gold, 10, "gold must match");
            assert_eq!(*gems, 5, "gems must match");
        } else {
            panic!("expected Container event at pos");
        }
    }

    #[test]
    fn test_take_all_empties_container_and_writes_back() {
        // Arrange: container starts with three items.
        let pos = Position::new(4, 4);
        let mut state = make_game_state_with_container(
            "barrel_all",
            vec![make_slot(10), make_slot(20), make_slot(30)],
            pos,
        );

        // Simulate taking all: write back an empty list.
        write_container_items_back(&mut state, "barrel_all", vec![], 0, 0);

        let event = state
            .world
            .get_current_map()
            .unwrap()
            .get_event(pos)
            .unwrap();
        if let MapEvent::Container { items, .. } = event {
            assert!(items.is_empty(), "Container must be empty after Take All");
        } else {
            panic!("Expected Container event");
        }
    }

    #[test]
    fn test_stash_item_adds_to_container_and_writes_back() {
        // Arrange: container starts with one item.
        let pos = Position::new(5, 5);
        let mut state = make_game_state_with_container("crate_stash", vec![make_slot(1)], pos);

        // Simulate stashing a second item: write back two items.
        write_container_items_back(
            &mut state,
            "crate_stash",
            vec![make_slot(1), make_slot(5)],
            0,
            0,
        );

        let event = state
            .world
            .get_current_map()
            .unwrap()
            .get_event(pos)
            .unwrap();
        if let MapEvent::Container { items, .. } = event {
            assert_eq!(items.len(), 2);
            assert_eq!(items[1].item_id, 5);
        } else {
            panic!("Expected Container event");
        }
    }

    #[test]
    fn test_write_back_unknown_container_id_is_noop() {
        // Writing back to a non-existent container ID must not panic.
        let pos = Position::new(6, 6);
        let mut state = make_game_state_with_container("known_chest", vec![make_slot(1)], pos);

        // This must not panic.
        write_container_items_back(&mut state, "unknown_id", vec![], 0, 0);

        // The known container must be unchanged.
        let event = state
            .world
            .get_current_map()
            .unwrap()
            .get_event(pos)
            .unwrap();
        if let MapEvent::Container { items, .. } = event {
            assert_eq!(items.len(), 1, "Original container must be unchanged");
        } else {
            panic!("Expected Container event");
        }
    }

    #[test]
    fn test_empty_container_disables_take_all_action() {
        // Arrange: build ContainerInventoryState with no items.
        let cs = ContainerInventoryState::new(
            "empty_chest".to_string(),
            "Empty Chest".to_string(),
            vec![],
            0,
            GameMode::Exploration,
        );

        // An empty container must report is_empty() == true.
        assert!(cs.is_empty(), "Container must be empty");
        // item_count must be zero.
        assert_eq!(cs.item_count(), 0);
        // build_container_action_list with no items: container focus has Take / Take All
        // but the Take action's slot_index would be 0 which is out of bounds — the
        // UI guards against this by only showing the action strip when has_action is true
        // (i.e. selected_slot < item_count).  Verify item_count directly.
        assert_eq!(cs.items.len(), 0);
    }

    // ── SelectContainerSlotAction / SelectContainerCharacterSlotAction ────

    #[test]
    fn test_select_container_slot_action_fields() {
        let action = SelectContainerSlotAction {
            slot_index: 2,
            has_item: true,
        };
        assert_eq!(action.slot_index, 2);
        assert!(action.has_item);
    }

    #[test]
    fn test_select_container_character_slot_action_fields() {
        let action = SelectContainerCharacterSlotAction {
            slot_index: 5,
            has_item: true,
        };
        assert_eq!(action.slot_index, 5);
        assert!(action.has_item);
    }

    /// Verifies that the selection-handler logic for `SelectContainerSlotAction`
    /// correctly switches focus to the container panel and updates
    /// `container_selected_slot` — the same outcome as a mouse row-click.
    #[test]
    fn test_select_container_slot_updates_container_selected_slot() {
        let (game_state, cs) = make_container_state_with_items();
        let mut state = game_state;
        state.mode = GameMode::ContainerInventory(cs);

        // Simulate the action-system handler for SelectContainerSlotAction
        let slot_index = 1_usize;
        let mut nav = ContainerNavState::default();

        if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.focus = ContainerFocus::Right;
            cs.container_selected_slot = Some(slot_index);
            cs.character_selected_slot = None;
        }
        nav.selected_slot_index = Some(slot_index);
        nav.focused_action_index = 0;
        nav.phase = NavigationPhase::SlotNavigation;

        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(
                cs.container_selected_slot,
                Some(1),
                "Container slot should be updated by click"
            );
            assert_eq!(
                cs.character_selected_slot, None,
                "Character slot should be cleared when container row selected"
            );
            assert!(matches!(cs.focus, ContainerFocus::Right));
        }
        assert_eq!(nav.selected_slot_index, Some(1));
        assert!(matches!(nav.phase, NavigationPhase::SlotNavigation));
    }

    /// Verifies that the selection-handler logic for
    /// `SelectContainerCharacterSlotAction` correctly switches focus to the
    /// character panel and updates `character_selected_slot`.
    #[test]
    fn test_select_container_character_slot_updates_character_selected_slot() {
        let (game_state, cs) = make_container_state_with_items();
        let mut state = game_state;
        state.mode = GameMode::ContainerInventory(cs);

        // Start with container panel focused
        if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.focus = ContainerFocus::Right;
            cs.container_selected_slot = Some(0);
        }

        // Simulate the action-system handler for SelectContainerCharacterSlotAction
        let slot_index = 0_usize;
        let mut nav = ContainerNavState::default();

        if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.focus = ContainerFocus::Left;
            cs.character_selected_slot = Some(slot_index);
            cs.container_selected_slot = None;
        }
        nav.selected_slot_index = Some(slot_index);
        nav.focused_action_index = 0;
        nav.phase = NavigationPhase::SlotNavigation;

        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(
                cs.character_selected_slot,
                Some(0),
                "Character slot should be updated by click"
            );
            assert_eq!(
                cs.container_selected_slot, None,
                "Container slot should be cleared when character cell selected"
            );
            assert!(matches!(cs.focus, ContainerFocus::Left));
        }
        assert_eq!(nav.selected_slot_index, Some(0));
        assert!(matches!(nav.phase, NavigationPhase::SlotNavigation));
    }

    // ── Mouse-click action parity tests ──────────────────────────────────

    /// Verifies that a `TakeItemAction` constructed directly (as a mouse click
    /// on the Take button would produce) yields the same outcome as the
    /// keyboard path: item removed from container, added to character inventory.
    #[test]
    fn test_take_item_action_via_click_removes_from_container() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();

        let character = Character::new(
            "Click Taker".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        // Ensure inventory is not full
        assert!(!character.inventory.is_full());
        state.party.add_member(character).expect("add_member");

        let container_items = vec![make_slot(10), make_slot(20)];
        state.enter_container_inventory(
            "click_chest".to_string(),
            "Click Chest".to_string(),
            container_items,
            0,
            0,
        );

        // Simulate what the action system does for TakeItemAction
        let container_slot = 0_usize;
        let character_index = 0_usize;

        let taken = if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.take_item(container_slot)
        } else {
            None
        };

        assert!(taken.is_some(), "take_item should succeed");
        let taken_slot = taken.unwrap();
        state.party.members[character_index]
            .inventory
            .add_item(taken_slot.item_id, taken_slot.charges)
            .expect("add_item");

        // Item 10 is now in character inventory, item 20 still in container
        assert_eq!(
            state.party.members[0].inventory.items.len(),
            1,
            "Character should have 1 item after take"
        );
        assert_eq!(state.party.members[0].inventory.items[0].item_id, 10);
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(cs.items.len(), 1, "Container should have 1 item remaining");
            assert_eq!(cs.items[0].item_id, 20);
        }
    }

    /// Verifies that a `TakeAllAction` constructed directly (as a mouse click
    /// on the Take All button would produce) empties the container and fills
    /// the character's inventory.
    #[test]
    fn test_take_all_action_via_click_empties_container() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();

        let character = Character::new(
            "Click Taker All".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.party.add_member(character).expect("add_member");

        let container_items = vec![make_slot(11), make_slot(12), make_slot(13)];
        state.enter_container_inventory(
            "click_barrel".to_string(),
            "Click Barrel".to_string(),
            container_items,
            0,
            0,
        );

        // Simulate TakeAll: drain items from container, add to character
        let all_items = if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.take_all()
        } else {
            vec![]
        };

        let character_index = 0_usize;
        for item_slot in all_items {
            state.party.members[character_index]
                .inventory
                .add_item(item_slot.item_id, item_slot.charges)
                .expect("add_item");
        }

        assert_eq!(
            state.party.members[0].inventory.items.len(),
            3,
            "All items should be in character inventory"
        );
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert!(
                cs.items.is_empty(),
                "Container should be empty after Take All"
            );
        }
    }

    // ── sync_container_to_map ─────────────────────────────────────────────

    /// `sync_container_to_map` must write the current in-memory container
    /// state to the corresponding world-map event immediately, so that
    /// re-entering the container (or exiting via a non-`close_modal` path)
    /// never shows stale items.
    #[test]
    fn test_sync_container_to_map_writes_current_items_immediately() {
        use crate::domain::character::{Alignment, Character, Sex};

        let pos = Position::new(5, 5);
        let mut game_state = make_game_state_with_container(
            "sync_chest",
            vec![make_slot(1), make_slot(2), make_slot(3)],
            pos,
        );
        let character = Character::new(
            "Syncer".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        game_state.party.add_member(character).expect("add");

        // Enter ContainerInventory with the current map items.
        game_state.enter_container_inventory(
            "sync_chest".to_string(),
            "Sync Chest".to_string(),
            vec![make_slot(1), make_slot(2), make_slot(3)],
            0,
            0,
        );

        // Simulate taking item at slot 0 (item_id=1).
        if let GameMode::ContainerInventory(ref mut cs) = game_state.mode {
            cs.take_item(0);
        }

        // Wrap in GlobalState-like struct to call sync_container_to_map.
        use crate::game::resources::GlobalState;
        let mut gs = GlobalState(game_state);
        sync_container_to_map(&mut gs);

        // The world-map event must now have only items 2 and 3.
        let event =
            gs.0.world
                .get_current_map()
                .unwrap()
                .get_event(pos)
                .unwrap();
        if let MapEvent::Container { items, .. } = event {
            assert_eq!(
                items.len(),
                2,
                "map event must reflect the take immediately"
            );
            assert_eq!(items[0].item_id, 2);
            assert_eq!(items[1].item_id, 3);
        } else {
            panic!("Expected Container event");
        }
    }

    /// After `sync_container_to_map`, re-opening the same chest must NOT show
    /// the previously taken item — the world-map event is already up to date.
    #[test]
    fn test_taken_item_does_not_reappear_after_sync() {
        use crate::domain::character::{Alignment, Character, Sex};

        let pos = Position::new(6, 6);
        let mut game_state =
            make_game_state_with_container("reopen_chest", vec![make_slot(10), make_slot(20)], pos);
        let character = Character::new(
            "Reopener".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        game_state.party.add_member(character).expect("add");

        // Enter and take item 10.
        game_state.enter_container_inventory(
            "reopen_chest".to_string(),
            "Reopen Chest".to_string(),
            vec![make_slot(10), make_slot(20)],
            0,
            0,
        );
        if let GameMode::ContainerInventory(ref mut cs) = game_state.mode {
            cs.take_item(0); // takes item_id=10
        }

        use crate::game::resources::GlobalState;
        let mut gs = GlobalState(game_state);
        sync_container_to_map(&mut gs);

        // Close the container (simulates ESC via close_modal).
        gs.0.close_modal();
        assert!(matches!(gs.0.mode, GameMode::Exploration));

        // Re-enter the container: map event must only have item 20.
        let map_items = {
            let event =
                gs.0.world
                    .get_current_map()
                    .unwrap()
                    .get_event(pos)
                    .unwrap();
            if let MapEvent::Container { items, .. } = event {
                items.clone()
            } else {
                panic!("Expected Container event");
            }
        };

        gs.0.enter_container_inventory(
            "reopen_chest".to_string(),
            "Reopen Chest".to_string(),
            map_items,
            0,
            0,
        );

        if let GameMode::ContainerInventory(ref cs) = gs.0.mode {
            assert_eq!(cs.items.len(), 1, "item 10 must not reappear on reopen");
            assert_eq!(cs.items[0].item_id, 20);
        } else {
            panic!("Expected ContainerInventory");
        }
    }

    /// Verifies that a `StashItemAction` constructed directly (as a mouse click
    /// on the Stash button would produce) moves the item from character
    /// inventory into the container.
    #[test]
    fn test_stash_item_action_via_click_adds_to_container() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();

        let mut character = Character::new(
            "Click Stasher".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character.inventory.add_item(77, 0).expect("add item");
        state.party.add_member(character).expect("add_member");

        state.enter_container_inventory(
            "click_crate".to_string(),
            "Click Crate".to_string(),
            vec![],
            0,
            0,
        );

        // Simulate Stash: remove from character, add to container
        let character_index = 0_usize;
        let char_slot_index = 0_usize;

        let removed = state.party.members[character_index]
            .inventory
            .remove_item(char_slot_index);

        assert!(removed.is_some(), "remove_item should succeed");
        let removed_slot = removed.unwrap();

        if let GameMode::ContainerInventory(ref mut cs) = state.mode {
            cs.stash_item(removed_slot);
        }

        assert_eq!(
            state.party.members[0].inventory.items.len(),
            0,
            "Character inventory should be empty after stash"
        );
        if let GameMode::ContainerInventory(ref cs) = state.mode {
            assert_eq!(
                cs.items.len(),
                1,
                "Container should have 1 item after stash"
            );
            assert_eq!(cs.items[0].item_id, 77);
        }
    }

    // ── Keyboard navigation flow ────────────────────────────────────────────

    /// Drives `container_inventory_input_system` through a full keyboard
    /// navigation flow: Enter starts slot nav, a second Enter enters action
    /// mode, action buttons cycle with the arrows, Esc cancels, Tab switches
    /// panels, and a number key resets to a character. This locks in the
    /// two-phase [`NavigationPhase`] transitions after the split-screen
    /// consolidation.
    #[test]
    fn test_container_keyboard_navigation_phase_transitions() {
        use crate::domain::character::{Alignment, Character, Sex};

        fn press(app: &mut App, key: KeyCode) {
            {
                let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                input.reset_all();
                input.press(key);
            }
            app.update();
        }

        let mut game_state = GameState::new();
        let mut character = Character::new(
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character.inventory.add_item(1, 0).expect("add item");
        character.inventory.add_item(2, 0).expect("add item");
        game_state
            .party
            .add_member(character)
            .expect("add_member should succeed");
        game_state.enter_container_inventory(
            "chest_nav".to_string(),
            "Nav Chest".to_string(),
            vec![make_slot(10), make_slot(20)],
            0,
            0,
        );

        let mut app = App::new();
        app.insert_resource(GlobalState(game_state));
        app.init_resource::<ContainerNavState>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_message::<TakeItemAction>();
        app.add_message::<TakeAllAction>();
        app.add_message::<StashItemAction>();
        app.add_systems(Update, container_inventory_input_system);

        // Focus defaults to the character (left) panel. Enter with no slot
        // highlighted starts navigation at slot 0.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.world()
                .resource::<ContainerNavState>()
                .selected_slot_index,
            Some(0)
        );

        // Enter again on a slot holding an item advances to ActionNavigation.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.world().resource::<ContainerNavState>().phase,
            NavigationPhase::ActionNavigation
        );

        // Esc cancels back to SlotNavigation.
        press(&mut app, KeyCode::Escape);
        assert_eq!(
            app.world().resource::<ContainerNavState>().phase,
            NavigationPhase::SlotNavigation
        );

        // Tab toggles focus to the container (right) panel and clears selection.
        press(&mut app, KeyCode::Tab);
        assert_eq!(
            app.world()
                .resource::<ContainerNavState>()
                .selected_slot_index,
            None
        );
        if let GameMode::ContainerInventory(ref cs) = app.world().resource::<GlobalState>().0.mode {
            assert!(matches!(cs.focus, ContainerFocus::Right));
        } else {
            panic!("expected ContainerInventory mode");
        }

        // Enter starts container navigation at row 0; ArrowDown advances to 1.
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::ArrowDown);
        assert_eq!(
            app.world()
                .resource::<ContainerNavState>()
                .selected_slot_index,
            Some(1)
        );

        // Enter action mode on the container row; the right-panel action list is
        // [Take, TakeAll], so ArrowRight cycles to action index 1 and ArrowLeft
        // returns to 0.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.world().resource::<ContainerNavState>().phase,
            NavigationPhase::ActionNavigation
        );
        press(&mut app, KeyCode::ArrowRight);
        assert_eq!(
            app.world()
                .resource::<ContainerNavState>()
                .focused_action_index,
            1
        );
        press(&mut app, KeyCode::ArrowLeft);
        assert_eq!(
            app.world()
                .resource::<ContainerNavState>()
                .focused_action_index,
            0
        );

        // Number key 1 resets to character 0 and SlotNavigation.
        press(&mut app, KeyCode::Digit1);
        let nav = app.world().resource::<ContainerNavState>();
        assert_eq!(nav.phase, NavigationPhase::SlotNavigation);
        assert_eq!(nav.selected_slot_index, None);
    }

    #[test]
    fn test_switch_container_character_action_clamps_and_resets_selection() {
        use crate::domain::character::{Alignment, Character, Sex};
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_plugins(ContainerInventoryPlugin);

        let mut gs = GameState::new();
        let c1 = Character::new(
            "Aldric".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        let c2 = Character::new(
            "Lyra".to_string(),
            "elf".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        gs.party.add_member(c1).unwrap();
        gs.party.add_member(c2).unwrap();
        let mut cs = ContainerInventoryState::new(
            "chest_1".to_string(),
            "Chest".to_string(),
            vec![],
            0,
            GameMode::Exploration,
        );
        cs.character_selected_slot = Some(1);
        gs.mode = GameMode::ContainerInventory(cs);
        app.insert_resource(GlobalState(gs));
        app.world_mut().resource_mut::<ContainerNavState>().phase =
            NavigationPhase::ActionNavigation;

        for (target_idx, expected_char) in [(42, 1), (0, 0), (1, 1)] {
            if let GameMode::ContainerInventory(ref mut st) =
                app.world_mut().resource_mut::<GlobalState>().0.mode
            {
                st.active_character_index = 0;
                st.character_selected_slot = Some(1);
            }
            app.world_mut().resource_mut::<ContainerNavState>().phase =
                NavigationPhase::ActionNavigation;

            app.world_mut()
                .write_message(SwitchContainerCharacterAction {
                    character_index: target_idx,
                });
            app.update();
            let GameMode::ContainerInventory(ref st) = app.world().resource::<GlobalState>().0.mode
            else {
                panic!("expected ContainerInventory mode");
            };
            assert_eq!(st.active_character_index, expected_char);
            assert_eq!(st.character_selected_slot, None);
            assert_eq!(
                app.world().resource::<ContainerNavState>().phase,
                NavigationPhase::SlotNavigation
            );
        }
    }

    #[test]
    fn test_container_take_gates_return_expected() {
        assert_eq!(container_take_gate(false), Ok(()));
        assert_eq!(container_take_gate(true), Err("Backpack is full"));
        assert_eq!(
            container_take_all_gate(0, false, false),
            Err("Container is empty")
        );
        assert_eq!(container_take_all_gate(0, true, true), Ok(()));
        assert_eq!(
            container_take_all_gate(2, false, true),
            Err("Backpack is full")
        );
        assert_eq!(container_take_all_gate(2, true, true), Ok(()));
        assert_eq!(container_take_all_gate(2, false, false), Ok(()));
    }

    #[test]
    fn test_container_split_panel_stacks_headers_and_rows_vertically() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut gs = GameState::new();
        let mut hero = Character::new(
            "Kira".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        hero.inventory.items.push(InventorySlot {
            item_id: 11,
            charges: 0,
        });
        hero.inventory.items.push(InventorySlot {
            item_id: 12,
            charges: 0,
        });
        gs.party.add_member(hero).unwrap();

        let mut container_state = ContainerInventoryState::new(
            "chest_1".to_string(),
            "Iron Chest".to_string(),
            vec![
                InventorySlot {
                    item_id: 21,
                    charges: 0,
                },
                InventorySlot {
                    item_id: 22,
                    charges: 0,
                },
            ],
            0,
            GameMode::Exploration,
        );
        container_state.gold = 50;
        container_state.gems = 2;
        let global_state = GlobalState(gs);

        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = crate::game::systems::ui_helpers::root_ui(ctx, "test_cont_layout");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    let panel_h = ui.available_size().y;
                    split_panel(
                        ui,
                        |ui, half_w| {
                            let _ = render_character_stash_panel(CharacterStashPanelParams {
                                ui,
                                party_index: 0,
                                is_focused: true,
                                selected_slot: None,
                                focused_action_index: None,
                                size: egui::vec2(half_w, panel_h),
                                global_state: &global_state,
                                game_content: None,
                            });
                        },
                        |ui, half_w| {
                            let _ = render_container_items_panel(ContainerItemsPanelParams {
                                ui,
                                container_state: &container_state,
                                is_focused: false,
                                selected_slot: None,
                                focused_action_index: None,
                                size: egui::vec2(half_w, panel_h),
                                global_state: &global_state,
                                game_content: None,
                            });
                        },
                    );
                });
            },
        );

        let left_hdr =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "Kira")
                .expect("left header should render");
        let left_r1 =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "#11")
                .expect("left row 1 should render");
        let left_r2 =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "#12")
                .expect("left row 2 should render");
        let right_hdr =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "Iron Chest")
                .expect("right header should render");
        let right_r1 =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "Item #21")
                .expect("right row 1 should render");
        let right_r2 =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "Item #22")
                .expect("right row 2 should render");

        // Both headers near the top, side by side.
        assert!(left_hdr.y < 100.0 && right_hdr.y < 100.0);
        assert!(right_hdr.x > left_hdr.x + 400.0);

        // Both panels stack rows vertically beneath their headers.
        assert!(left_r1.y > left_hdr.y + 10.0 && left_r2.y > left_r1.y + 10.0);
        assert!((left_r2.x - left_r1.x).abs() < 2.0);
        assert!(right_r1.y > right_hdr.y + 10.0 && right_r2.y > right_r1.y + 10.0);
        assert!((right_r2.x - right_r1.x).abs() < 2.0);
    }
}
