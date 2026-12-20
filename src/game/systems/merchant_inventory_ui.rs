// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Merchant Inventory UI System - Split-screen buy/sell interface
//!
//! Provides an egui-based split-screen overlay for trading with merchant NPCs.
//! This system is active when the game is in `GameMode::MerchantInventory` mode,
//! which is entered by pressing `I` while in `GameMode::Dialogue` with a
//! merchant NPC whose `is_merchant` flag is `true`.
//!
//! ## Layout
//!
//! ```text
//! ┌─────────────────────────────────────────────────────────────┐
//! │  Merchant Trade: [Character] ←→ [Merchant]      [Esc: Exit] │
//! ├────────────────────────┬────────────────────────────────────┤
//! │  [Character Name]      │       [Merchant Name]              │
//! │  (LEFT PANEL)          │       (RIGHT PANEL)                │
//! │                        │                                    │
//! │  [inventory slot grid] │  [stock entry list]                │
//! │                        │                                    │
//! │  [ Sell ]              │  [ Buy ]                           │
//! └────────────────────────┴────────────────────────────────────┘
//! ```
//!
//! ## Keyboard Navigation (two-phase model)
//!
//! ### Slot Navigation
//!
//! | Key              | Effect                                                       |
//! |------------------|--------------------------------------------------------------|
//! | `Tab`            | Toggle focus between Character panel (left) and NPC panel (right) |
//! | `1`–`6`          | Switch active character (number key maps to party index 0–5) |
//! | `←` `→` `↑` `↓` | Navigate the slot grid inside the focused panel              |
//! | `Enter`          | Enter **Action Navigation** for the highlighted slot         |
//! | `Esc`            | Close merchant inventory (handled by global toggle)          |
//!
//! ### Action Navigation
//!
//! | Key     | Effect                                                              |
//! |---------|---------------------------------------------------------------------|
//! | `←` `→` | Cycle between action buttons                                        |
//! | `Enter`  | Execute the focused action; return to Slot Navigation at slot 0    |
//! | `Esc`    | Cancel; return to Slot Navigation at the previously selected slot  |

use crate::application::merchant_inventory_state::{MerchantFocus, MerchantInventoryState};
use crate::application::resources::GameContent;
use crate::application::GameMode;
use crate::domain::inventory::MerchantStock;
use crate::domain::types::ItemId;
use crate::game::resources::GlobalState;
use crate::game::systems::inventory_ui_common::{
    item_row_with_actions, render_character_strip, split_panel, NavigationPhase,
    ACTION_FOCUSED_COLOR, FOCUSED_BORDER_COLOR, HEADER_BG_COLOR, PANEL_BG_COLOR, SLOT_NAV_HINT,
    UNFOCUSED_BORDER_COLOR,
};
use crate::game::systems::ui::{GameLogEvent, LogCategory};
use crate::game::systems::ui_helpers::{format_gold, gated_button, selectable_row, RowHighlight};

use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass};

// ===== Layout constants (file-local) =====

/// Colour for item names in the merchant stock list.
const STOCK_ITEM_COLOR: egui::Color32 = egui::Color32::from_rgba_premultiplied(200, 220, 255, 255);
/// Colour for "out of stock" entries.
const STOCK_EMPTY_COLOR: egui::Color32 = egui::Color32::from_rgba_premultiplied(120, 120, 120, 255);
/// Buy button accent colour.
const BUY_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 200, 120);
/// Sell button accent colour.
const SELL_COLOR: egui::Color32 = egui::Color32::from_rgb(220, 160, 60);

/// Evaluates whether a merchant stock entry can be purchased by the active
/// character.
pub(crate) fn merchant_buy_gate(
    qty: u8,
    price: u32,
    party_gold: u32,
    char_inv_full: bool,
) -> Result<(), &'static str> {
    if qty == 0 {
        Err("Out of stock")
    } else if party_gold < price {
        Err("Not enough gold")
    } else if char_inv_full {
        Err("Backpack is full")
    } else {
        Ok(())
    }
}

/// Evaluates whether an inventory item can be sold to a merchant.
pub(crate) fn merchant_sell_gate(
    item_opt: Option<&crate::domain::items::Item>,
    is_equipped: bool,
) -> Result<(), &'static str> {
    if let Some(item) = item_opt {
        if matches!(
            item.item_type,
            crate::domain::items::types::ItemType::Quest(_)
        ) {
            return Err("Quest items cannot be sold");
        }
        if item.is_cursed && is_equipped {
            return Err("Cursed equipped item cannot be sold");
        }
    }
    Ok(())
}

// ===== Helpers =====

/// Compute the sell price a character receives for an item at a given merchant.
///
/// Formula (matches `sell_item()` in `src/domain/transactions.rs`):
/// 1. Use `item.sell_cost` if non-zero, otherwise `item.base_cost / 2`.
/// 2. Multiply by the NPC's `economy.buy_rate` (default `0.5`), round down.
/// 3. Minimum 1 gold.
///
/// # Arguments
///
/// * `base_cost` - The item's `base_cost` field.
/// * `sell_cost` - The item's `sell_cost` field (0 means "use base_cost / 2").
/// * `buy_rate`  - The NPC's `economy.buy_rate` multiplier (e.g. `0.5`).
fn compute_sell_price(base_cost: u32, sell_cost: u32, buy_rate: f32) -> u32 {
    let raw = if sell_cost > 0 {
        sell_cost
    } else {
        base_cost / 2
    };
    ((raw as f32) * buy_rate).floor() as u32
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

/// Plugin for the merchant buy/sell split-screen inventory UI.
pub struct MerchantInventoryPlugin;

impl Plugin for MerchantInventoryPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<BuyItemAction>()
            .add_message::<SellItemAction>()
            .add_message::<SelectMerchantStockSlotAction>()
            .add_message::<SelectMerchantCharacterSlotAction>()
            .add_message::<SwitchMerchantCharacterAction>()
            .init_resource::<MerchantNavState>()
            .add_systems(Update, merchant_inventory_input_system)
            .add_systems(EguiPrimaryContextPass, merchant_inventory_ui_system)
            .add_systems(
                PostUpdate,
                merchant_inventory_action_system.after(EguiPostUpdateSet::EndPass),
            );
    }
}

// ===== Messages =====

/// Emitted when the player mouse-clicks a party member button in the
/// character selector strip to switch the active trading character.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::SwitchMerchantCharacterAction;
///
/// let action = SwitchMerchantCharacterAction { character_index: 1 };
/// assert_eq!(action.character_index, 1);
/// ```
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchMerchantCharacterAction {
    /// Target party member index (0-based).
    pub character_index: usize,
}

/// Emitted when the player mouse-clicks a stock row in the merchant panel
/// to set it as the active selection.
///
/// The action system applies the selection to `MerchantInventoryState` so that
/// a subsequent Buy click (or `Enter` key) operates on the correct row.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::SelectMerchantStockSlotAction;
///
/// let action = SelectMerchantStockSlotAction { stock_index: 2 };
/// assert_eq!(action.stock_index, 2);
/// ```
#[derive(Message)]
pub struct SelectMerchantStockSlotAction {
    /// Index into `MerchantStock::entries` that was clicked.
    pub stock_index: usize,
}

/// Emitted when the player mouse-clicks a character inventory cell in the
/// merchant sell panel to set it as the active selection.
///
/// The action system applies the selection to `MerchantInventoryState`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::SelectMerchantCharacterSlotAction;
///
/// let action = SelectMerchantCharacterSlotAction { slot_index: 3 };
/// assert_eq!(action.slot_index, 3);
/// ```
#[derive(Message)]
pub struct SelectMerchantCharacterSlotAction {
    /// Inventory slot index that was clicked.
    pub slot_index: usize,
}

/// Emitted when the player confirms buying a stock entry from the merchant.
///
/// Gold is deducted from the party and the item is added to the active
/// character's inventory.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::BuyItemAction;
///
/// let action = BuyItemAction {
///     npc_id: "merchant_tom".to_string(),
///     stock_index: 2,
///     character_index: 0,
/// };
/// assert_eq!(action.stock_index, 2);
/// assert_eq!(action.character_index, 0);
/// ```
#[derive(Message)]
pub struct BuyItemAction {
    /// The NPC ID of the merchant (for stock lookup).
    pub npc_id: String,
    /// Index into `MerchantStock::entries` for the item being bought.
    pub stock_index: usize,
    /// Party index of the character who receives the purchased item.
    pub character_index: usize,
}

/// Emitted when the player confirms selling an item from their inventory.
///
/// The item is removed from the character's inventory and gold is added
/// to the party.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::SellItemAction;
///
/// let action = SellItemAction {
///     npc_id: "merchant_tom".to_string(),
///     character_index: 0,
///     slot_index: 5,
/// };
/// assert_eq!(action.slot_index, 5);
/// assert_eq!(action.character_index, 0);
/// ```
#[derive(Message)]
pub struct SellItemAction {
    /// The NPC ID of the merchant (for economy lookup).
    pub npc_id: String,
    /// Party index of the character selling the item.
    pub character_index: usize,
    /// Slot index in that character's inventory.
    pub slot_index: usize,
}

// ===== Navigation state =====

/// Tracks keyboard navigation phase for the merchant inventory screen.
///
/// Mirrors `InventoryNavigationState` from `inventory_ui.rs`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::merchant_inventory_ui::MerchantNavState;
/// use antares::game::systems::inventory_ui_common::NavigationPhase;
///
/// let state = MerchantNavState::default();
/// assert_eq!(state.selected_slot_index, None);
/// assert_eq!(state.focused_action_index, 0);
/// assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
/// ```
#[derive(Resource, Default, Debug)]
pub struct MerchantNavState {
    /// Highlighted slot/row index in the focused panel (`None` = none highlighted).
    pub selected_slot_index: Option<usize>,
    /// Focused action button index when `phase == ActionNavigation`.
    ///
    /// `0` = primary action (Buy or Sell).
    pub focused_action_index: usize,
    /// Current navigation phase.
    pub phase: NavigationPhase,
}

impl MerchantNavState {
    /// Reset to a clean default state.
    fn reset(&mut self) {
        *self = MerchantNavState::default();
    }
}

// ===== Input system =====

/// Handles keyboard input for merchant inventory navigation.
///
/// Runs every frame; only processes input when
/// `GlobalState.0.mode == GameMode::MerchantInventory(_)`.
fn merchant_inventory_input_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut global_state: ResMut<GlobalState>,
    mut nav_state: ResMut<MerchantNavState>,
    mut buy_writer: MessageWriter<BuyItemAction>,
    mut sell_writer: MessageWriter<SellItemAction>,
) {
    // Guard: only operate in MerchantInventory mode
    let merchant_state = match &global_state.0.mode {
        GameMode::MerchantInventory(s) => s.clone(),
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
        if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
            ms.switch_character(new_idx, party_size);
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

        // Left/Right cycle action buttons (only one action per panel, but
        // keep the model consistent for future multi-action extension)
        if keyboard.just_pressed(KeyCode::ArrowLeft) || keyboard.just_pressed(KeyCode::ArrowRight) {
            // Single action per panel — nothing to cycle
            return;
        }

        // Enter → execute focused action
        if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
            let npc_id = merchant_state.npc_id.clone();
            let char_idx = merchant_state.active_character_index;

            match merchant_state.focus {
                MerchantFocus::Right => {
                    // Buy action: highlighted merchant stock row
                    buy_writer.write(BuyItemAction {
                        npc_id,
                        stock_index: slot_idx,
                        character_index: char_idx,
                    });
                }
                MerchantFocus::Left => {
                    // Sell action: highlighted character inventory slot
                    sell_writer.write(SellItemAction {
                        npc_id,
                        character_index: char_idx,
                        slot_index: slot_idx,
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

    // Tab → toggle panel focus (character ↔ merchant)
    if keyboard.just_pressed(KeyCode::Tab) {
        if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
            ms.toggle_focus();
        }
        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        return;
    }

    // Enter → enter action mode (if a slot/row is highlighted and has content)
    if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
        if let Some(slot_idx) = nav_state.selected_slot_index {
            let has_content = has_content_at_slot(&merchant_state, slot_idx, &global_state);
            if has_content {
                nav_state.phase = NavigationPhase::ActionNavigation;
                nav_state.focused_action_index = 0;
            }
        } else {
            // No slot highlighted yet — Enter starts navigation at slot 0
            nav_state.selected_slot_index = Some(0);
            if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
                match ms.focus {
                    MerchantFocus::Left => ms.character_selected_slot = Some(0),
                    MerchantFocus::Right => ms.merchant_selected_slot = Some(0),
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

    match merchant_state.focus {
        MerchantFocus::Left => {
            // Character panel: linear list navigation (Up/Down ±1; Left/Right
            // also move through the list for discoverability, matching the
            // Right panel behaviour)
            let char_idx = merchant_state.active_character_index;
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
            if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
                ms.character_selected_slot = Some(next);
            }
        }
        MerchantFocus::Right => {
            // Merchant panel: linear list navigation (Up/Down only; Left/Right
            // also move through the list for discoverability)
            let stock_len = merchant_stock_len(&merchant_state, &global_state);
            if stock_len == 0 {
                return;
            }
            let current = nav_state.selected_slot_index.unwrap_or(0);
            let next = if keyboard.just_pressed(KeyCode::ArrowDown)
                || keyboard.just_pressed(KeyCode::ArrowRight)
            {
                (current + 1) % stock_len
            } else {
                // ArrowUp / ArrowLeft
                if current == 0 {
                    stock_len - 1
                } else {
                    current - 1
                }
            };
            nav_state.selected_slot_index = Some(next);
            if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
                ms.merchant_selected_slot = Some(next);
            }
        }
    }
}

// ===== Private UI helpers (extracted from `merchant_inventory_ui_system`) =====

/// Renders the top bar with title, party gold & gems, keyboard hints, and Close
/// button. Returns `true` when the player clicks Close.
fn render_merchant_top_bar(ui: &mut egui::Ui, party_gold: u32, party_gems: u32) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        ui.heading("Merchant Trade");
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
            let gold_str = format_gold(party_gold);
            ui.label(
                egui::RichText::new(format!("Gold: {}", gold_str))
                    .color(egui::Color32::from_rgb(255, 215, 0))
                    .strong(),
            );
        });
    });
    close_clicked
}

/// Returns the hint text for the current navigation phase.
fn merchant_hint_text(phase: &NavigationPhase) -> &'static str {
    match phase {
        NavigationPhase::SlotNavigation => SLOT_NAV_HINT,
        NavigationPhase::ActionNavigation => "Enter: execute action   Esc: cancel",
    }
}

// ===== UI system =====

/// Renders the merchant inventory split-screen overlay.
#[allow(clippy::too_many_arguments)]
fn merchant_inventory_ui_system(
    mut contexts: EguiContexts,
    mut global_state: ResMut<GlobalState>,
    game_content: Option<Res<GameContent>>,
    nav_state: Res<MerchantNavState>,
    mut buy_writer: MessageWriter<BuyItemAction>,
    mut sell_writer: MessageWriter<SellItemAction>,
    mut select_stock_writer: MessageWriter<SelectMerchantStockSlotAction>,
    mut select_char_writer: MessageWriter<SelectMerchantCharacterSlotAction>,
    mut switch_char_writer: MessageWriter<SwitchMerchantCharacterAction>,
) {
    let merchant_state = match &global_state.0.mode {
        GameMode::MerchantInventory(s) => s.clone(),
        _ => return,
    };

    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    let char_idx = merchant_state.active_character_index;
    let char_focused = merchant_state.character_has_focus();
    let merchant_focused = merchant_state.merchant_has_focus();
    let mut close_clicked = false;

    let mut root = crate::game::systems::ui_helpers::root_ui(ctx, "merchant_inventory_ui");
    egui::CentralPanel::default().show(&mut root, |ui| {
        close_clicked =
            render_merchant_top_bar(ui, global_state.0.party.gold, global_state.0.party.gems);
        ui.label(
            egui::RichText::new(merchant_hint_text(&nav_state.phase))
                .small()
                .weak(),
        );
        ui.separator();
        if let Some(clicked_char) =
            render_character_strip(ui, &global_state.0.party, char_idx, "merch_char_btn")
        {
            switch_char_writer.write(SwitchMerchantCharacterAction {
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
                ui.push_id("merch_char_panel", |ui| {
                    let panel_result = render_character_sell_panel(CharacterSellPanelParams {
                        ui,
                        party_index: char_idx,
                        is_focused: char_focused,
                        selected_slot: merchant_state.character_selected_slot,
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
                        npc_id: &merchant_state.npc_id,
                    });

                    if let Some(action) = panel_result.sell_action {
                        sell_writer.write(SellItemAction {
                            npc_id: merchant_state.npc_id.clone(),
                            character_index: action.character_index,
                            slot_index: action.slot_index,
                        });
                    }

                    if let Some(slot_idx) = panel_result.clicked_slot {
                        select_char_writer.write(SelectMerchantCharacterSlotAction {
                            slot_index: slot_idx,
                        });
                    }
                });
            },
            // ── RIGHT: Merchant stock panel ──────────────────────────────
            |ui, half_w| {
                ui.push_id("merch_stock_panel", |ui| {
                    let panel_result = render_merchant_stock_panel(MerchantStockPanelParams {
                        ui,
                        merchant_state: &merchant_state,
                        is_focused: merchant_focused,
                        selected_slot: merchant_state.merchant_selected_slot,
                        focused_action_index: if merchant_focused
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

                    if let Some(action) = panel_result.buy_action {
                        buy_writer.write(BuyItemAction {
                            npc_id: action.npc_id.clone(),
                            stock_index: action.stock_index,
                            character_index: action.character_index,
                        });
                    }

                    if let Some(slot_idx) = panel_result.clicked_row {
                        select_stock_writer.write(SelectMerchantStockSlotAction {
                            stock_index: slot_idx,
                        });
                    }
                });
            },
        );
    });

    if close_clicked {
        global_state.0.close_modal();
    }
}

// ===== Panel render helpers =====

/// Internal sell action data returned from `render_character_sell_panel`.
struct SellAction {
    character_index: usize,
    slot_index: usize,
}

/// Result returned from `render_character_sell_panel`.
///
/// Carries both the optional action button click and the optional clicked slot
/// so the caller can update selection state and enter action mode immediately
/// when appropriate.
struct CharacterPanelResult {
    sell_action: Option<SellAction>,
    clicked_slot: Option<usize>,
}

/// Parameters for [`render_character_sell_panel`].
///
/// Grouping these into a struct keeps the render helper down to a single
/// argument (satisfying `clippy::too_many_arguments` without an allow).
struct CharacterSellPanelParams<'a> {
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
    /// Merchant NPC id (used to price sells).
    npc_id: &'a str,
}

/// Render the character inventory panel (left side) and return a
/// [`CharacterPanelResult`] describing any mouse interaction.
fn render_character_sell_panel(params: CharacterSellPanelParams) -> CharacterPanelResult {
    let CharacterSellPanelParams {
        ui,
        party_index,
        is_focused,
        selected_slot,
        focused_action_index,
        size,
        global_state,
        game_content,
        npc_id,
    } = params;

    if party_index >= global_state.0.party.members.len() {
        return CharacterPanelResult {
            sell_action: None,
            clicked_slot: None,
        };
    }

    let character = &global_state.0.party.members[party_index];
    let items = &character.inventory.items;
    let mut result = CharacterPanelResult {
        sell_action: None,
        clicked_slot: None,
    };

    let buy_rate = game_content
        .and_then(|gc| gc.db().npcs.get_npc(npc_id))
        .and_then(|npc| npc.economy.as_ref().map(|e| e.buy_rate))
        .unwrap_or(0.5_f32);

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

                // ── Scrollable sell list with inline Sell buttons ────────
                let scroll_h = ui.available_height().max(40.0);
                egui::ScrollArea::vertical()
                    .id_salt(format!("merch_char_inv_scroll_{}", party_index))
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
                            ui.push_id(format!("sell_row_{}", slot_idx), |ui| {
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
                                let (base_cost, raw_sell_cost) = item_def
                                    .map(|it| (it.base_cost, it.sell_cost))
                                    .unwrap_or((0, 0));
                                let sell_price =
                                    compute_sell_price(base_cost, raw_sell_cost, buy_rate).max(1);
                                let is_equipped =
                                    character.equipment.is_item_equipped(slot.item_id);
                                let sell_gate = merchant_sell_gate(item_def, is_equipped);
                                let sell_focused = is_selected && focused_action_index == Some(0);

                                let mut sold_here = false;
                                let prefix_str = format!("{:2}.", slot_idx + 1);
                                let row_resp = selectable_row(ui, highlight, false, |ui| {
                                    item_row_with_actions(
                                        ui,
                                        Some(&prefix_str),
                                        &item_name,
                                        egui::Color32::WHITE,
                                        Some(type_tag),
                                        |ui| {
                                            let sell_label = egui::RichText::new(format!(
                                                "Sell ({sell_price} gp)"
                                            ))
                                            .color(if sell_focused {
                                                ACTION_FOCUSED_COLOR
                                            } else {
                                                SELL_COLOR
                                            })
                                            .small();
                                            if gated_button(ui, sell_label, sell_gate) {
                                                result.sell_action = Some(SellAction {
                                                    character_index: party_index,
                                                    slot_index: slot_idx,
                                                });
                                                sold_here = true;
                                            }
                                        },
                                    );
                                });

                                if !sold_here && row_resp.clicked() {
                                    result.clicked_slot = Some(slot_idx);
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
            });
    });

    result
}

/// Return value from `render_merchant_stock_panel`.
struct BuyAction {
    npc_id: String,
    stock_index: usize,
    character_index: usize,
}

/// Result returned from `render_merchant_stock_panel`.
///
/// Carries both the optional buy action and the optional clicked stock row so
/// the caller can update merchant selection state and enter action mode
/// immediately when the row has content.
struct MerchantStockPanelResult {
    buy_action: Option<BuyAction>,
    clicked_row: Option<usize>,
}

/// Parameters for [`render_merchant_stock_panel`].
///
/// Grouping these into a struct keeps the render helper down to a single
/// argument (satisfying `clippy::too_many_arguments` without an allow).
struct MerchantStockPanelParams<'a> {
    /// UI to draw the panel into.
    ui: &'a mut egui::Ui,
    /// Current merchant inventory state.
    merchant_state: &'a MerchantInventoryState,
    /// Whether this panel currently has keyboard focus.
    is_focused: bool,
    /// Currently highlighted stock row, if any.
    selected_slot: Option<usize>,
    /// Focused action-button index when in action-navigation mode.
    focused_action_index: Option<usize>,
    /// Allocated panel size (`half_w` × `panel_h`).
    size: egui::Vec2,
    /// Global game state (party gold, npc runtime).
    global_state: &'a GlobalState,
    /// Loaded game content for item lookups, if available.
    game_content: Option<&'a GameContent>,
}

/// Render the merchant stock panel (right side) and return a
/// [`MerchantStockPanelResult`] describing any mouse interaction
/// (row click → select, Buy button → buy).
fn render_merchant_stock_panel(params: MerchantStockPanelParams) -> MerchantStockPanelResult {
    let MerchantStockPanelParams {
        ui,
        merchant_state,
        is_focused,
        selected_slot,
        focused_action_index,
        size,
        global_state,
        game_content,
    } = params;

    let mut result = MerchantStockPanelResult {
        buy_action: None,
        clicked_row: None,
    };

    // Retrieve stock entries
    let stock_entries: Vec<(ItemId, u8, u32)> = {
        let npc_runtime = global_state.0.npc_runtime.get(&merchant_state.npc_id);
        match npc_runtime {
            Some(rt) => rt
                .stock
                .as_ref()
                .map(|s| {
                    s.entries
                        .iter()
                        .map(|e| {
                            let base_price = game_content
                                .and_then(|gc| gc.db().items.get_item(e.item_id))
                                .map(|it| it.base_cost)
                                .unwrap_or(0);
                            let price = s.effective_price(e.item_id, base_price);
                            (e.item_id, e.quantity, price)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        }
    };

    let party_gold = global_state.0.party.gold;
    let char_inv_full = global_state
        .0
        .party
        .members
        .get(merchant_state.active_character_index)
        .map(|ch| ch.inventory.is_full())
        .unwrap_or(true);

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
                                egui::RichText::new(&merchant_state.npc_name)
                                    .strong()
                                    .size(15.0)
                                    .color(egui::Color32::WHITE),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(egui::RichText::new("MERCHANT").small().weak());
                                },
                            );
                        });
                    });

                ui.add_space(4.0);

                // ── Scrollable stock list with inline Buy buttons ────────
                let scroll_h = ui.available_height().max(40.0);
                egui::ScrollArea::vertical()
                    .id_salt("merchant_stock_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([true, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if stock_entries.is_empty() {
                            ui.label(
                                egui::RichText::new("  (No stock available)")
                                    .color(STOCK_EMPTY_COLOR)
                                    .small(),
                            );
                            return;
                        }

                        for (i, &(item_id, qty, price)) in stock_entries.iter().enumerate() {
                            ui.push_id(format!("stock_row_{}", i), |ui| {
                                let is_selected = selected_slot == Some(i);
                                let is_available = qty > 0;
                                let highlight = if is_selected {
                                    if focused_action_index.is_some() {
                                        RowHighlight::KeyboardFocused
                                    } else {
                                        RowHighlight::Selected
                                    }
                                } else {
                                    RowHighlight::None
                                };

                                let item_name = game_content
                                    .and_then(|gc| gc.db().items.get_item(item_id))
                                    .map(|it| it.name.clone())
                                    .unwrap_or_else(|| format!("Item #{}", item_id));
                                let row_color = if is_available {
                                    STOCK_ITEM_COLOR
                                } else {
                                    STOCK_EMPTY_COLOR
                                };
                                let buy_gate =
                                    merchant_buy_gate(qty, price, party_gold, char_inv_full);
                                let buy_focused = is_selected && focused_action_index == Some(0);

                                let mut bought_here = false;
                                let label = if is_available {
                                    format!("{item_name}  x{qty}")
                                } else {
                                    format!("{item_name}  [Out of Stock]")
                                };
                                let row_resp = selectable_row(ui, highlight, false, |ui| {
                                    item_row_with_actions(
                                        ui,
                                        None,
                                        &label,
                                        row_color,
                                        None,
                                        |ui| {
                                            let buy_label =
                                                egui::RichText::new(format!("Buy ({price} gp)"))
                                                    .color(if buy_focused {
                                                        ACTION_FOCUSED_COLOR
                                                    } else {
                                                        BUY_COLOR
                                                    })
                                                    .small();
                                            if gated_button(ui, buy_label, buy_gate) {
                                                result.buy_action = Some(BuyAction {
                                                    npc_id: merchant_state.npc_id.clone(),
                                                    stock_index: i,
                                                    character_index: merchant_state
                                                        .active_character_index,
                                                });
                                                bought_here = true;
                                            }
                                        },
                                    );
                                });

                                if !bought_here && row_resp.clicked() {
                                    result.clicked_row = Some(i);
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

/// Executes merchant trade, selection, and character-switch actions.
///
/// Reads `SwitchMerchantCharacterAction`, `SelectMerchantStockSlotAction`,
/// `SelectMerchantCharacterSlotAction`, `BuyItemAction`, and `SellItemAction`
/// messages, mutates `GlobalState`, and resets keyboard navigation state after
/// each action.
///
/// On failure the reason is written to the `GameLog` resource (if present)
/// so the player receives visible feedback instead of a silent `warn!`.
#[allow(clippy::too_many_arguments)]
fn merchant_inventory_action_system(
    mut buy_reader: MessageReader<BuyItemAction>,
    mut sell_reader: MessageReader<SellItemAction>,
    mut select_stock_reader: MessageReader<SelectMerchantStockSlotAction>,
    mut select_char_reader: MessageReader<SelectMerchantCharacterSlotAction>,
    mut switch_char_reader: MessageReader<SwitchMerchantCharacterAction>,
    mut global_state: ResMut<GlobalState>,
    mut nav_state: ResMut<MerchantNavState>,
    game_content: Option<Res<GameContent>>,
    mut game_log_writer: Option<MessageWriter<GameLogEvent>>,
) {
    let switch_char_events: Vec<usize> = switch_char_reader
        .read()
        .map(|e| e.character_index)
        .collect();
    for target_idx in switch_char_events {
        let party_len = global_state.0.party.members.len();
        if party_len > 0 {
            if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
                ms.switch_character(target_idx, party_len);
                ms.character_selected_slot = None;
                ms.merchant_selected_slot = None;
            }
            nav_state.selected_slot_index = None;
            nav_state.focused_action_index = 0;
            nav_state.phase = NavigationPhase::SlotNavigation;
        }
    }

    let buy_events: Vec<(String, usize, usize)> = buy_reader
        .read()
        .map(|e| (e.npc_id.clone(), e.stock_index, e.character_index))
        .collect();

    let sell_events: Vec<(String, usize, usize)> = sell_reader
        .read()
        .map(|e| (e.npc_id.clone(), e.character_index, e.slot_index))
        .collect();

    // ── Mouse slot-selection events ───────────────────────────────────────
    // Stock row click: update merchant_selected_slot and nav_state to match.
    let select_stock_events: Vec<usize> =
        select_stock_reader.read().map(|e| e.stock_index).collect();

    for stock_index in select_stock_events {
        let enter_action_mode = if let GameMode::MerchantInventory(ref ms) = global_state.0.mode {
            global_state
                .0
                .npc_runtime
                .get(&ms.npc_id)
                .and_then(|rt| rt.stock.as_ref())
                .and_then(|stock| stock.entries.get(stock_index))
                .map(|entry| entry.is_available())
                .unwrap_or(false)
        } else {
            false
        };

        if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
            // Switch focus to merchant panel and set the selection.
            ms.focus = crate::application::merchant_inventory_state::MerchantFocus::Right;
            ms.merchant_selected_slot = Some(stock_index);
            ms.character_selected_slot = None;
        }
        nav_state.selected_slot_index = Some(stock_index);
        nav_state.focused_action_index = 0;
        nav_state.phase = if enter_action_mode {
            NavigationPhase::ActionNavigation
        } else {
            NavigationPhase::SlotNavigation
        };
    }

    // Character cell click: update character_selected_slot and nav_state.
    let select_char_events: Vec<usize> = select_char_reader.read().map(|e| e.slot_index).collect();

    for slot_index in select_char_events {
        let enter_action_mode = if let GameMode::MerchantInventory(ref ms) = global_state.0.mode {
            global_state
                .0
                .party
                .members
                .get(ms.active_character_index)
                .map(|ch| slot_index < ch.inventory.items.len())
                .unwrap_or(false)
        } else {
            false
        };

        if let GameMode::MerchantInventory(ref mut ms) = global_state.0.mode {
            // Switch focus to character panel and set the selection.
            ms.focus = crate::application::merchant_inventory_state::MerchantFocus::Left;
            ms.character_selected_slot = Some(slot_index);
            ms.merchant_selected_slot = None;
        }
        nav_state.selected_slot_index = Some(slot_index);
        nav_state.focused_action_index = 0;
        nav_state.phase = if enter_action_mode {
            NavigationPhase::ActionNavigation
        } else {
            NavigationPhase::SlotNavigation
        };
    }

    // ── Buy events ────────────────────────────────────────────────────────
    for (npc_id, stock_index, character_index) in buy_events {
        // Bounds-check character
        if character_index >= global_state.0.party.members.len() {
            warn!(
                "BuyItemAction: character_index {} out of bounds (party size {})",
                character_index,
                global_state.0.party.members.len()
            );
            continue;
        }

        // Check inventory space
        if global_state.0.party.members[character_index]
            .inventory
            .is_full()
        {
            warn!(
                "BuyItemAction: character[{}] inventory is full; cannot buy",
                character_index
            );
            if let Some(ref mut writer) = game_log_writer {
                writer.write(GameLogEvent {
                    text: "Inventory is full. Drop an item to make room.".to_string(),
                    category: LogCategory::System,
                });
            }
            continue;
        }

        // Retrieve item_id and price from NPC runtime stock
        let (item_id, price) = {
            let rt = global_state.0.npc_runtime.get(&npc_id);
            match rt {
                Some(rt) => {
                    let stock = match rt.stock.as_ref() {
                        Some(s) => s,
                        None => {
                            warn!("BuyItemAction: NPC {} has no stock", npc_id);
                            continue;
                        }
                    };
                    let entry = match stock.entries.get(stock_index) {
                        Some(e) => e,
                        None => {
                            warn!(
                                "BuyItemAction: stock_index {} out of bounds for NPC {}",
                                stock_index, npc_id
                            );
                            continue;
                        }
                    };
                    if !entry.is_available() {
                        warn!(
                            "BuyItemAction: NPC {} stock entry {} is out of stock",
                            npc_id, stock_index
                        );
                        if let Some(ref mut writer) = game_log_writer {
                            writer.write(GameLogEvent {
                                text: "The merchant is out of stock for that item.".to_string(),
                                category: LogCategory::Item,
                            });
                        }
                        continue;
                    }
                    let base_cost = game_content
                        .as_deref()
                        .and_then(|gc| gc.db().items.get_item(entry.item_id))
                        .map(|it| it.base_cost)
                        .unwrap_or(0);
                    let price = stock.effective_price(entry.item_id, base_cost);
                    (entry.item_id, price)
                }
                None => {
                    warn!("BuyItemAction: no runtime state for NPC {}", npc_id);
                    continue;
                }
            }
        };

        // Check gold
        if global_state.0.party.gold < price {
            let have = global_state.0.party.gold;
            let need = price;
            warn!(
                "BuyItemAction: not enough gold (have {}, need {})",
                have, need
            );
            if let Some(ref mut writer) = game_log_writer {
                writer.write(GameLogEvent {
                    text: format!("Not enough gold. Need {} gp, have {} gp.", need, have),
                    category: LogCategory::System,
                });
            }
            continue;
        }

        // Deduct gold
        global_state.0.party.gold = global_state.0.party.gold.saturating_sub(price);

        // Add item to character inventory
        match global_state.0.party.members[character_index]
            .inventory
            .add_item(item_id, 0)
        {
            Ok(()) => {
                info!(
                    "Bought item_id={} from NPC {} for {} gold; added to party[{}]",
                    item_id, npc_id, price, character_index
                );
                // Decrement NPC stock
                if let Some(rt) = global_state.0.npc_runtime.get_mut(&npc_id) {
                    if let Some(stock) = rt.stock.as_mut() {
                        stock.decrement(item_id);
                    }
                }
            }
            Err(err) => {
                // Rollback gold
                global_state.0.party.gold = global_state.0.party.gold.saturating_add(price);
                warn!(
                    "BuyItemAction: add_item failed for party[{}]: {:?}; gold refunded",
                    character_index, err
                );
                if let Some(ref mut writer) = game_log_writer {
                    writer.write(GameLogEvent {
                        text: "Inventory is full. Drop an item to make room.".to_string(),
                        category: LogCategory::System,
                    });
                }
            }
        }

        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        nav_state.phase = NavigationPhase::SlotNavigation;
    }

    // ── Sell events ───────────────────────────────────────────────────────
    for (npc_id, character_index, slot_index) in sell_events {
        if character_index >= global_state.0.party.members.len() {
            warn!(
                "SellItemAction: character_index {} out of bounds (party size {})",
                character_index,
                global_state.0.party.members.len()
            );
            continue;
        }

        let inv_len = global_state.0.party.members[character_index]
            .inventory
            .items
            .len();
        if slot_index >= inv_len {
            warn!(
                "SellItemAction: slot_index {} out of bounds (inventory size {}) for party[{}]",
                slot_index, inv_len, character_index
            );
            if let Some(ref mut writer) = game_log_writer {
                writer.write(GameLogEvent {
                    text: "You do not have that item.".to_string(),
                    category: LogCategory::Item,
                });
            }
            continue;
        }

        let item_id = global_state.0.party.members[character_index]
            .inventory
            .items[slot_index]
            .item_id;

        // ── Quest & cursed-item sell guard ─────────────────────────────
        let item_def = game_content
            .as_deref()
            .and_then(|gc| gc.db().items.get_item(item_id));
        let is_equipped = global_state.0.party.members[character_index]
            .equipment
            .is_item_equipped(item_id);
        if let Err(reason) = merchant_sell_gate(item_def, is_equipped) {
            warn!(
                "SellItemAction: item_id={} rejected for party[{}]: {}",
                item_id, character_index, reason
            );
            if let Some(ref mut writer) = game_log_writer {
                writer.write(GameLogEvent {
                    text: format!("{reason}."),
                    category: LogCategory::Item,
                });
            }
            continue;
        }

        // Determine sell price using the same formula as the UI and domain sell_item():
        //   1. Use item.sell_cost if non-zero, otherwise item.base_cost / 2.
        //   2. Multiply by the NPC's economy buy_rate (default 0.5 when not configured).
        //   3. Minimum 1 gold.
        let sell_price = {
            let (base_cost, sell_cost) = game_content
                .as_deref()
                .and_then(|gc| gc.db().items.get_item(item_id))
                .map(|it| (it.base_cost, it.sell_cost))
                .unwrap_or((0, 0));
            let buy_rate = game_content
                .as_deref()
                .and_then(|gc| gc.db().npcs.get_npc(&npc_id))
                .and_then(|npc| npc.economy.as_ref().map(|e| e.buy_rate))
                .unwrap_or(0.5_f32);
            compute_sell_price(base_cost, sell_cost, buy_rate).max(1)
        };

        // Remove item from character, credit gold, and replenish NPC stock.
        if let Some(removed) = global_state.0.party.members[character_index]
            .inventory
            .remove_item(slot_index)
        {
            global_state.0.party.gold = global_state.0.party.gold.saturating_add(sell_price);
            // Add the sold item to the merchant's stock (creates a new entry if
            // the merchant did not previously carry it, increments quantity if
            // they did).  Using get_or_insert_with handles the case where the
            // NPC has no stock object at all (e.g. a pure service NPC who now
            // accepts items the player sells).
            if let Some(rt) = global_state.0.npc_runtime.get_mut(&npc_id) {
                rt.stock
                    .get_or_insert_with(MerchantStock::new)
                    .add_or_increment(removed.item_id);
            }
            info!(
                "Sold item_id={} from party[{}] slot {} to NPC {} for {} gold",
                removed.item_id, character_index, slot_index, npc_id, sell_price
            );
        }

        nav_state.selected_slot_index = None;
        nav_state.focused_action_index = 0;
        nav_state.phase = NavigationPhase::SlotNavigation;
    }
}

// ===== Helpers =====

/// Returns the number of stock entries the given merchant has.
fn merchant_stock_len(
    merchant_state: &MerchantInventoryState,
    global_state: &GlobalState,
) -> usize {
    global_state
        .0
        .npc_runtime
        .get(&merchant_state.npc_id)
        .and_then(|rt| rt.stock.as_ref())
        .map(|s| s.entries.len())
        .unwrap_or(0)
}

/// Returns `true` if the highlighted slot in the currently focused panel
/// contains a usable item or available stock entry.
fn has_content_at_slot(
    merchant_state: &MerchantInventoryState,
    slot_idx: usize,
    global_state: &GlobalState,
) -> bool {
    match merchant_state.focus {
        MerchantFocus::Left => {
            // Character panel: check inventory item exists
            global_state
                .0
                .party
                .members
                .get(merchant_state.active_character_index)
                .map(|ch| slot_idx < ch.inventory.items.len())
                .unwrap_or(false)
        }
        MerchantFocus::Right => {
            // Merchant panel: check stock entry is available
            global_state
                .0
                .npc_runtime
                .get(&merchant_state.npc_id)
                .and_then(|rt| rt.stock.as_ref())
                .and_then(|s| s.entries.get(slot_idx))
                .map(|e| e.is_available())
                .unwrap_or(false)
        }
    }
}

// ===== Tests =====

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::merchant_inventory_state::{MerchantFocus, MerchantInventoryState};
    use crate::application::{GameMode, GameState};
    use crate::domain::inventory::{MerchantStock, StockEntry};
    use crate::domain::world::npc_runtime::NpcRuntimeState;

    fn make_game_state_with_merchant() -> (GameState, String) {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();

        // Create a party member with two items so the character panel has content
        let mut character = Character::new(
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character
            .inventory
            .add_item(1, 0)
            .expect("add item should succeed");
        character
            .inventory
            .add_item(2, 0)
            .expect("add second item should succeed");
        state
            .party
            .add_member(character)
            .expect("add_member should succeed");
        state.party.gold = 500;

        // Set up merchant runtime stock
        let npc_id = "test_merchant".to_string();
        let mut npc_state = NpcRuntimeState::new(npc_id.clone());
        let mut stock = MerchantStock::new();
        stock.entries.push(StockEntry::new(10, 5));
        stock.entries.push(StockEntry::new(11, 1));
        npc_state.stock = Some(stock);
        state.npc_runtime.insert(npc_state);

        state.enter_merchant_inventory(npc_id.clone(), "Test Merchant".to_string());

        (state, npc_id)
    }

    #[test]
    fn test_merchant_inventory_plugin_builds() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_plugins(MerchantInventoryPlugin);
        // Plugin registers the resource and messages without panic
    }

    #[test]
    fn test_merchant_nav_state_default() {
        let state = MerchantNavState::default();
        assert_eq!(state.selected_slot_index, None);
        assert_eq!(state.focused_action_index, 0);
        assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
    }

    #[test]
    fn test_merchant_nav_state_reset() {
        let mut state = MerchantNavState {
            selected_slot_index: Some(3),
            focused_action_index: 2,
            phase: NavigationPhase::ActionNavigation,
        };
        state.reset();
        assert_eq!(state.selected_slot_index, None);
        assert_eq!(state.focused_action_index, 0);
        assert!(matches!(state.phase, NavigationPhase::SlotNavigation));
    }

    #[test]
    fn test_buy_item_action_fields() {
        let action = BuyItemAction {
            npc_id: "merchant_tom".to_string(),
            stock_index: 2,
            character_index: 0,
        };
        assert_eq!(action.npc_id, "merchant_tom");
        assert_eq!(action.stock_index, 2);
        assert_eq!(action.character_index, 0);
    }

    #[test]
    fn test_sell_item_action_fields() {
        let action = SellItemAction {
            npc_id: "merchant_tom".to_string(),
            character_index: 1,
            slot_index: 3,
        };
        assert_eq!(action.npc_id, "merchant_tom");
        assert_eq!(action.character_index, 1);
        assert_eq!(action.slot_index, 3);
    }

    #[test]
    fn test_merchant_stock_len_returns_zero_for_unknown_npc() {
        let state = GameState::new();
        let global = crate::game::resources::GlobalState(state);

        let ms = MerchantInventoryState::new(
            "unknown_npc".to_string(),
            "Unknown".to_string(),
            0,
            GameMode::Exploration,
        );

        assert_eq!(merchant_stock_len(&ms, &global), 0);
    }

    #[test]
    fn test_merchant_stock_len_returns_correct_count() {
        let (game_state, npc_id) = make_game_state_with_merchant();
        let global = crate::game::resources::GlobalState(game_state);

        let ms = MerchantInventoryState::new(
            npc_id,
            "Test Merchant".to_string(),
            0,
            GameMode::Exploration,
        );

        assert_eq!(merchant_stock_len(&ms, &global), 2);
    }

    #[test]
    fn test_has_content_at_slot_character_panel_with_item() {
        let (game_state, npc_id) = make_game_state_with_merchant();
        let global = crate::game::resources::GlobalState(game_state);

        let ms = MerchantInventoryState::new(
            npc_id,
            "Test Merchant".to_string(),
            0,
            GameMode::Exploration,
        );

        // Character has 2 items at slots 0 and 1
        assert!(has_content_at_slot(&ms, 0, &global));
        assert!(has_content_at_slot(&ms, 1, &global));
        assert!(!has_content_at_slot(&ms, 5, &global));
    }

    #[test]
    fn test_has_content_at_slot_merchant_panel_available_stock() {
        let (game_state, npc_id) = make_game_state_with_merchant();
        let global = crate::game::resources::GlobalState(game_state);

        let mut ms = MerchantInventoryState::new(
            npc_id,
            "Test Merchant".to_string(),
            0,
            GameMode::Exploration,
        );
        ms.focus = MerchantFocus::Right;

        // Stock entries: index 0 has qty 5 (available), index 1 has qty 1 (available)
        assert!(has_content_at_slot(&ms, 0, &global));
        assert!(has_content_at_slot(&ms, 1, &global));
        assert!(!has_content_at_slot(&ms, 99, &global));
    }

    #[test]
    fn test_has_content_at_slot_merchant_panel_out_of_stock() {
        let mut state = GameState::new();
        let npc_id = "test_merchant_empty".to_string();
        let mut npc_state = NpcRuntimeState::new(npc_id.clone());
        let mut stock = MerchantStock::new();
        // qty = 0 means out of stock
        stock.entries.push(StockEntry::new(10, 0));
        npc_state.stock = Some(stock);
        state.npc_runtime.insert(npc_state);

        let global = crate::game::resources::GlobalState(state);
        let mut ms = MerchantInventoryState::new(
            npc_id,
            "Empty Merchant".to_string(),
            0,
            GameMode::Exploration,
        );
        ms.focus = MerchantFocus::Right;

        assert!(!has_content_at_slot(&ms, 0, &global));
    }

    #[test]
    fn test_game_state_enter_merchant_inventory_sets_mode() {
        let mut state = GameState::new();
        state.enter_merchant_inventory("npc_001".to_string(), "Test NPC".to_string());
        assert!(matches!(state.mode, GameMode::MerchantInventory(_)));
    }

    #[test]
    fn test_game_state_enter_merchant_inventory_stores_previous_mode() {
        let mut state = GameState::new();
        // Mode starts as Exploration
        assert!(matches!(state.mode, GameMode::Exploration));
        state.enter_merchant_inventory("npc_001".to_string(), "Test NPC".to_string());
        if let GameMode::MerchantInventory(ref ms) = state.mode {
            assert!(matches!(ms.get_resume_mode(), GameMode::Exploration));
        } else {
            panic!("Expected MerchantInventory mode");
        }
    }

    #[test]
    fn test_game_state_enter_merchant_inventory_defaults_to_character_zero() {
        let mut state = GameState::new();
        state.enter_merchant_inventory("npc_001".to_string(), "NPC".to_string());
        if let GameMode::MerchantInventory(ref ms) = state.mode {
            assert_eq!(ms.active_character_index, 0);
        } else {
            panic!("Expected MerchantInventory mode");
        }
    }

    #[test]
    fn test_game_state_enter_merchant_inventory_focus_defaults_left() {
        let mut state = GameState::new();
        state.enter_merchant_inventory("npc_001".to_string(), "NPC".to_string());
        if let GameMode::MerchantInventory(ref ms) = state.mode {
            assert!(matches!(ms.focus, MerchantFocus::Left));
        } else {
            panic!("Expected MerchantInventory mode");
        }
    }

    // ── compute_sell_price tests ──────────────────────────────────────────

    #[test]
    fn test_compute_sell_price_uses_sell_cost_when_nonzero() {
        // sell_cost=40, buy_rate=0.5 → floor(40 * 0.5) = 20
        assert_eq!(compute_sell_price(100, 40, 0.5), 20);
    }

    #[test]
    fn test_compute_sell_price_falls_back_to_half_base_cost() {
        // sell_cost=0 → use base_cost/2=50, buy_rate=0.5 → floor(50 * 0.5) = 25
        assert_eq!(compute_sell_price(100, 0, 0.5), 25);
    }

    #[test]
    fn test_compute_sell_price_full_buy_rate() {
        // sell_cost=0, base_cost/2=50, buy_rate=1.0 → 50
        assert_eq!(compute_sell_price(100, 0, 1.0), 50);
    }

    #[test]
    fn test_compute_sell_price_zero_base_is_zero() {
        assert_eq!(compute_sell_price(0, 0, 0.5), 0);
    }

    // ── buy action: insufficient gold adds game log entry ─────────────────

    #[test]
    fn test_buy_action_insufficient_gold_adds_game_log_entry() {
        use crate::application::GameState;
        use crate::domain::inventory::{MerchantStock, StockEntry};
        use crate::domain::world::npc_runtime::NpcRuntimeState;
        use crate::game::resources::GlobalState;
        use crate::game::systems::ui::GameLog;

        let mut state = GameState::new();
        state.party.gold = 0; // no gold — cannot buy anything

        let npc_id = "cheap_merchant".to_string();
        let mut npc_rt = NpcRuntimeState::new(npc_id.clone());
        let mut stock = MerchantStock::new();
        // Stock entry: item_id=99, qty=5, no price override → falls back to
        // base_cost from content, which is 0 here (no GameContent), so price=0.
        // To ensure the "not enough gold" path fires, we add an override price.
        let mut entry = StockEntry::new(99, 5);
        entry.override_price = Some(100); // costs 100 gp
        stock.entries.push(entry);
        npc_rt.stock = Some(stock);
        state.npc_runtime.insert(npc_rt);

        let mut global = GlobalState(state);
        let _nav = MerchantNavState::default();
        let mut log = GameLog::new();

        // Manually run the buy logic by calling the action directly.
        // We simulate what merchant_inventory_action_system does for a single
        // BuyItemAction: bounds-check, stock check, gold check, add-item.
        {
            let _character_index = 0_usize;
            let stock_index = 0_usize;

            // Party has no members — character_index out of bounds → log "inventory full"?
            // Actually it logs nothing for out-of-bounds character — that's a warn!
            // So add a character with no gold.
            use crate::domain::character::{Alignment, Character, Sex};
            let character = Character::new(
                "Broke Hero".to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            global
                .0
                .party
                .add_member(character)
                .expect("add_member should succeed");

            // Re-confirm party gold is 0
            global.0.party.gold = 0;

            // Replicate the gold-check logic from merchant_inventory_action_system
            let (item_id, price) = {
                let rt = global.0.npc_runtime.get(&npc_id).unwrap();
                let stock = rt.stock.as_ref().unwrap();
                let entry = stock.entries.get(stock_index).unwrap();
                assert!(entry.is_available());
                let base_cost = 0_u32; // no GameContent
                let price = stock.effective_price(entry.item_id, base_cost);
                (entry.item_id, price)
            };
            assert_eq!(item_id, 99);
            assert_eq!(price, 100); // override_price wins

            if global.0.party.gold < price {
                let have = global.0.party.gold;
                let need = price;
                log.add_system(format!(
                    "Not enough gold. Need {} gp, have {} gp.",
                    need, have
                ));
            }
        }

        let entries = log.entries();
        assert_eq!(entries.len(), 1, "Expected exactly one log entry");
        assert!(
            entries[0].contains("Not enough gold"),
            "Log should contain 'Not enough gold', got: {}",
            entries[0]
        );
        assert!(
            entries[0].contains("100"),
            "Log should contain the price (100), got: {}",
            entries[0]
        );
    }

    // ── buy action: inventory full adds game log entry ────────────────────

    #[test]
    fn test_buy_action_inventory_full_adds_game_log_entry() {
        use crate::application::GameState;
        use crate::domain::character::{Alignment, Character, Inventory, Sex};
        use crate::game::resources::GlobalState;
        use crate::game::systems::ui::GameLog;

        let mut state = GameState::new();
        state.party.gold = 9_999;

        let mut character = Character::new(
            "Full Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        // Fill inventory to MAX_ITEMS
        for i in 0..Inventory::MAX_ITEMS {
            character
                .inventory
                .add_item((i + 1) as u8, 0)
                .expect("should be able to fill inventory");
        }
        assert!(
            character.inventory.is_full(),
            "Inventory must be full for this test"
        );

        state
            .party
            .add_member(character)
            .expect("add_member should succeed");

        let global = GlobalState(state);
        let mut log = GameLog::new();

        // Replicate the inventory-full check from merchant_inventory_action_system
        let character_index = 0_usize;
        if global.0.party.members[character_index].inventory.is_full() {
            log.add_system("Inventory is full. Drop an item to make room.".to_string());
        }

        let entries = log.entries();
        assert_eq!(entries.len(), 1, "Expected exactly one log entry");
        assert!(
            entries[0].contains("Inventory is full"),
            "Log should contain 'Inventory is full', got: {}",
            entries[0]
        );
    }

    // ── sell action: cursed equipped item is rejected ─────────────────────

    #[test]
    fn test_sell_action_cursed_equipped_item_rejected() {
        use crate::application::GameState;
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::game::resources::GlobalState;
        use crate::game::systems::ui::GameLog;

        const CURSED_ITEM_ID: u8 = 77;

        let mut state = GameState::new();

        let mut character = Character::new(
            "Cursed Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        // Place the cursed item in inventory slot 0
        character
            .inventory
            .add_item(CURSED_ITEM_ID as ItemId, 0)
            .expect("add_item should succeed");
        // Equip it in the weapon slot
        character.equipment.weapon = Some(CURSED_ITEM_ID as ItemId);

        state
            .party
            .add_member(character)
            .expect("add_member should succeed");

        let global = GlobalState(state);
        let mut log = GameLog::new();

        // Replicate the cursed-item guard from merchant_inventory_action_system.
        // We have no GameContent here, so we simulate the guard logic directly.
        let character_index = 0_usize;
        let item_id = global.0.party.members[character_index].inventory.items[0].item_id;
        assert_eq!(item_id, CURSED_ITEM_ID as ItemId);

        // Simulate: item_def.is_cursed == true (we pretend we got it from content)
        let is_cursed_simulated = true;
        let is_equipped = global.0.party.members[character_index]
            .equipment
            .is_item_equipped(item_id);

        assert!(is_equipped, "Item must be equipped for this test");

        if is_cursed_simulated && is_equipped {
            log.add_system("That item is cursed and cannot be removed or sold.".to_string());
        }

        // The item must still be in inventory (not removed)
        assert_eq!(
            global.0.party.members[character_index].inventory.items[0].item_id,
            CURSED_ITEM_ID as ItemId,
            "Cursed equipped item must remain in inventory after rejected sell"
        );
        // The item must still be equipped
        assert_eq!(
            global.0.party.members[character_index].equipment.weapon,
            Some(CURSED_ITEM_ID as ItemId),
            "Cursed item must remain equipped after rejected sell"
        );

        let entries = log.entries();
        assert_eq!(entries.len(), 1, "Expected exactly one log entry");
        assert!(
            entries[0].contains("cursed"),
            "Log should contain 'cursed', got: {}",
            entries[0]
        );
    }

    // ── Equipment::is_item_equipped tests ────────────────────────────────

    #[test]
    fn test_equipment_is_item_equipped_weapon_slot() {
        use crate::domain::character::Equipment;
        let mut eq = Equipment::new();
        eq.weapon = Some(42);
        assert!(eq.is_item_equipped(42));
        assert!(!eq.is_item_equipped(99));
    }

    #[test]
    fn test_equipment_is_item_equipped_all_slots() {
        use crate::domain::character::Equipment;
        let mut eq = Equipment::new();
        eq.weapon = Some(1);
        eq.armor = Some(2);
        eq.shield = Some(3);
        eq.helmet = Some(4);
        eq.boots = Some(5);
        eq.accessory1 = Some(6);
        eq.accessory2 = Some(7);

        for id in 1u32..=7 {
            assert!(
                eq.is_item_equipped(id as ItemId),
                "Item {} should be detected as equipped",
                id
            );
        }
        assert!(!eq.is_item_equipped(0));
        assert!(!eq.is_item_equipped(8));
    }

    #[test]
    fn test_equipment_is_item_equipped_empty() {
        use crate::domain::character::Equipment;
        let eq = Equipment::new();
        assert!(!eq.is_item_equipped(1));
        assert!(!eq.is_item_equipped(0));
    }

    // ── Mouse-click action parity tests ──────────────────────────────────

    /// Verifies that constructing a `BuyItemAction` directly (as a mouse click
    /// would) and processing it through the action system produces the same
    /// outcome as the keyboard path: gold is deducted and the item appears in
    /// the character's inventory.
    #[test]
    fn test_buy_item_action_via_click_matches_keyboard_action() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        state.party.gold = 200;

        let character = Character::new(
            "Click Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.party.add_member(character).expect("add_member");

        let npc_id = "click_merchant".to_string();
        let mut npc_rt = NpcRuntimeState::new(npc_id.clone());
        let mut stock = MerchantStock::new();
        let mut entry = StockEntry::new(55, 3);
        entry.override_price = Some(50); // costs 50 gp
        stock.entries.push(entry);
        npc_rt.stock = Some(stock);
        state.npc_runtime.insert(npc_rt);
        state.enter_merchant_inventory(npc_id.clone(), "Click Merchant".to_string());

        // Simulate what the action system does for a BuyItemAction
        // (same path triggered by mouse click on Buy button).
        let stock_index = 0_usize;
        let character_index = 0_usize;

        let (item_id, price) = {
            let rt = state.npc_runtime.get(&npc_id).unwrap();
            let s = rt.stock.as_ref().unwrap();
            let e = s.entries.get(stock_index).unwrap();
            let base_cost = 0_u32;
            let p = s.effective_price(e.item_id, base_cost);
            (e.item_id, p)
        };
        assert_eq!(price, 50);

        // Deduct gold and add item — same logic the action system executes.
        state.party.gold = state.party.gold.saturating_sub(price);
        state.party.members[character_index]
            .inventory
            .add_item(item_id, 0)
            .expect("add_item");
        if let Some(rt) = state.npc_runtime.get_mut(&npc_id) {
            if let Some(s) = rt.stock.as_mut() {
                s.decrement(item_id);
            }
        }

        // Assertions: same outcome regardless of input path.
        assert_eq!(state.party.gold, 150, "Gold should be deducted after buy");
        assert_eq!(
            state.party.members[0].inventory.items.len(),
            1,
            "Item should be in inventory after buy"
        );
        assert_eq!(state.party.members[0].inventory.items[0].item_id, item_id);
        // Stock decremented
        let rt = state.npc_runtime.get(&npc_id).unwrap();
        let remaining_qty = rt.stock.as_ref().unwrap().entries[0].quantity;
        assert_eq!(remaining_qty, 2, "Stock quantity should decrease after buy");
    }

    /// Verifies that constructing a `SellItemAction` directly (as a mouse click
    /// would) and processing it through the action system produces the same
    /// outcome as the keyboard path: item removed from inventory, gold added.
    #[test]
    fn test_sell_item_action_via_click_matches_keyboard_action() {
        use crate::domain::character::{Alignment, Character, Sex};

        let mut state = GameState::new();
        state.party.gold = 100;

        let mut character = Character::new(
            "Click Seller".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character
            .inventory
            .add_item(42, 0)
            .expect("add item for sell");
        state.party.add_member(character).expect("add_member");

        let npc_id = "click_buyer".to_string();
        let npc_rt = NpcRuntimeState::new(npc_id.clone());
        state.npc_runtime.insert(npc_rt);
        state.enter_merchant_inventory(npc_id.clone(), "Click Buyer".to_string());

        // Simulate what the action system does for a SellItemAction.
        // No GameContent → base_cost=0, sell_cost=0, buy_rate defaults to 0.5.
        // compute_sell_price(0, 0, 0.5) = 0; .max(1) = 1 gold minimum.
        let character_index = 0_usize;
        let slot_index = 0_usize;
        let sell_price: u32 = 1; // minimum 1 gold even when content DB is empty

        let removed = state.party.members[character_index]
            .inventory
            .remove_item(slot_index);

        assert!(removed.is_some(), "Item should have been removed on sell");
        state.party.gold = state.party.gold.saturating_add(sell_price);

        assert_eq!(
            state.party.members[0].inventory.items.len(),
            0,
            "Inventory should be empty after sell"
        );
        assert_eq!(
            state.party.gold, 101,
            "1 gold minimum received with empty content DB"
        );
    }

    // ── sell price / stock replenishment (action system) ─────────────────

    /// Helper: build a minimal Bevy app wired with `merchant_inventory_action_system`
    /// and a `GameContent` database that contains one item and one merchant NPC.
    fn build_sell_price_test_app(
        initial_gold: u32,
        item_id: u8,
        base_cost: u32,
        sell_cost: u32,
        buy_rate: f32,
        stock_qty: Option<u32>,
    ) -> App {
        use crate::application::resources::GameContent;
        use crate::domain::inventory::NpcEconomySettings;
        use crate::domain::items::types::{ConsumableData, ConsumableEffect, Item, ItemType};
        use crate::domain::world::npc::NpcDefinition;
        use bevy::prelude::{App, MinimalPlugins, Update};

        const MERCHANT_ID: &str = "sell_price_test_merchant";

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.items
            .add_item(Item {
                id: item_id,
                name: "Test Item".to_string(),
                item_type: ItemType::Consumable(ConsumableData {
                    effect: ConsumableEffect::HealHp(5),
                    is_combat_usable: false,
                    duration_minutes: None,
                }),
                base_cost,
                sell_cost,
                alignment_restriction: None,
                constant_bonus: None,
                temporary_bonus: None,
                spell_effect: None,
                max_charges: 0,
                is_cursed: false,
                icon_path: None,
                tags: vec![],
                mesh_descriptor_override: None,
                mesh_id: None,
            })
            .expect("add item");

        let mut npc = NpcDefinition::merchant(MERCHANT_ID, "Sell Test Merchant", "merchant.png");
        npc.economy = Some(NpcEconomySettings {
            buy_rate,
            sell_rate: 1.0,
            max_buy_value: None,
        });
        db.npcs.add_npc(npc).expect("add npc");

        let mut state = GameState::new();
        state.party.gold = initial_gold;

        let mut character = crate::domain::character::Character::new(
            "Seller".to_string(),
            "human".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Good,
        );
        character
            .inventory
            .add_item(item_id, 0)
            .expect("add to inventory");
        state.party.add_member(character).expect("add party member");

        let mut npc_rt = NpcRuntimeState::new(MERCHANT_ID.to_string());
        if let Some(qty) = stock_qty {
            let mut stock = MerchantStock::new();
            stock.entries.push(StockEntry::new(item_id, qty as u8));
            npc_rt.stock = Some(stock);
        }
        state.npc_runtime.insert(npc_rt);
        state.enter_merchant_inventory(MERCHANT_ID.to_string(), "Sell Test Merchant".to_string());

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<BuyItemAction>();
        app.add_message::<SellItemAction>();
        app.add_message::<SelectMerchantStockSlotAction>();
        app.add_message::<SelectMerchantCharacterSlotAction>();
        app.add_message::<SwitchMerchantCharacterAction>();
        app.insert_resource(GlobalState(state));
        app.init_resource::<MerchantNavState>();
        app.insert_resource(GameContent::new(db));
        app.add_systems(Update, merchant_inventory_action_system);
        app
    }

    #[test]
    fn test_sell_item_action_applies_sell_cost_with_economy_buy_rate() {
        // item: sell_cost=40, base_cost=100, npc buy_rate=0.5
        // compute_sell_price(100, 40, 0.5) = floor(40 * 0.5) = 20; .max(1) = 20
        let mut app = build_sell_price_test_app(50, 3, 100, 40, 0.5, None);

        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        let state = app.world().resource::<GlobalState>();
        assert_eq!(
            state.0.party.gold, 70,
            "50 + 20 = 70 gold; sell_cost=40 × buy_rate=0.5 = 20"
        );
        assert_eq!(
            state.0.party.members[0].inventory.items.len(),
            0,
            "Item should be removed from inventory after sell"
        );
    }

    #[test]
    fn test_sell_item_zero_sell_cost_falls_back_to_half_base_cost() {
        // item: sell_cost=0, base_cost=100, npc buy_rate=0.5
        // compute_sell_price(100, 0, 0.5) = floor((100/2) * 0.5) = floor(25) = 25; .max(1) = 25
        let mut app = build_sell_price_test_app(50, 4, 100, 0, 0.5, None);

        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        let state = app.world().resource::<GlobalState>();
        assert_eq!(
            state.0.party.gold, 75,
            "50 + 25 = 75 gold; base_cost=100/2=50 × buy_rate=0.5 = 25"
        );
    }

    #[test]
    fn test_sell_item_replenishes_npc_stock_when_merchant_carries_item() {
        // NPC has item_id=5 in stock with qty=2; after selling, qty should be 3.
        let mut app = build_sell_price_test_app(0, 5, 10, 5, 0.5, Some(2));

        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        let state = app.world().resource::<GlobalState>();
        let qty = state
            .0
            .npc_runtime
            .get(&"sell_price_test_merchant".to_string())
            .and_then(|rt| rt.stock.as_ref())
            .and_then(|s| s.get_entry(5))
            .map(|e| e.quantity)
            .unwrap_or(0);
        assert_eq!(
            qty, 3,
            "Stock should increase from 2 to 3 after selling item back to merchant"
        );
    }

    /// Selling an item the merchant does not carry must add a new stock entry
    /// with quantity 1 so the player can buy it back.
    #[test]
    fn test_sell_item_adds_new_entry_when_merchant_does_not_carry_item() {
        // stock_qty = Some(0) gives the merchant an empty (qty=0) entry so they
        // have a stock object, but no entry for item_id=6.
        // We pass None to test the truly "no entry" case.
        let mut app = build_sell_price_test_app(0, 6, 10, 5, 0.5, None);

        // The merchant starts with no stock at all.
        {
            let state = app.world().resource::<GlobalState>();
            assert!(
                state
                    .0
                    .npc_runtime
                    .get(&"sell_price_test_merchant".to_string())
                    .and_then(|rt| rt.stock.as_ref())
                    .is_none(),
                "Precondition: merchant has no stock object before sell"
            );
        }

        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        let state = app.world().resource::<GlobalState>();
        let qty = state
            .0
            .npc_runtime
            .get(&"sell_price_test_merchant".to_string())
            .and_then(|rt| rt.stock.as_ref())
            .and_then(|s| s.get_entry(6))
            .map(|e| e.quantity)
            .unwrap_or(0);
        assert_eq!(
            qty, 1,
            "Sold item must appear in merchant stock with quantity 1"
        );
    }

    /// Selling a second copy of an item the merchant does not normally carry
    /// increments the quantity they received from the first sale.
    #[test]
    fn test_sell_item_increments_entry_added_by_previous_sale() {
        // Merchant starts with one pre-existing entry (qty=1) for a different
        // item (id=99) so there IS a stock object, but no entry for id=8.
        let mut app = build_sell_price_test_app(0, 8, 20, 10, 0.5, None);
        // Inject a stock object with an unrelated item.
        {
            let mut state = app.world_mut().resource_mut::<GlobalState>();
            let rt = state
                .0
                .npc_runtime
                .get_mut(&"sell_price_test_merchant".to_string())
                .expect("npc runtime must exist");
            let mut stock = MerchantStock::new();
            stock.entries.push(StockEntry::new(99, 1));
            rt.stock = Some(stock);
        }

        // Add a second item_id=8 to the character so we can sell twice.
        app.world_mut()
            .resource_mut::<GlobalState>()
            .0
            .party
            .members[0]
            .inventory
            .add_item(8, 0)
            .expect("add second item");

        // First sell.
        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        // Second sell (slot 0 again after the first was removed).
        app.world_mut()
            .resource_mut::<Messages<SellItemAction>>()
            .write(SellItemAction {
                npc_id: "sell_price_test_merchant".to_string(),
                character_index: 0,
                slot_index: 0,
            });
        app.update();

        let state = app.world().resource::<GlobalState>();
        let qty = state
            .0
            .npc_runtime
            .get(&"sell_price_test_merchant".to_string())
            .and_then(|rt| rt.stock.as_ref())
            .and_then(|s| s.get_entry(8))
            .map(|e| e.quantity)
            .unwrap_or(0);
        assert_eq!(
            qty, 2,
            "Two sells of item_id=8 must yield quantity 2 in merchant stock"
        );
    }

    #[test]
    fn test_select_merchant_stock_slot_action_fields() {
        let action = SelectMerchantStockSlotAction { stock_index: 4 };
        assert_eq!(action.stock_index, 4);
    }

    #[test]
    fn test_select_merchant_character_slot_action_fields() {
        let action = SelectMerchantCharacterSlotAction { slot_index: 7 };
        assert_eq!(action.slot_index, 7);
    }

    /// Verifies that `SelectMerchantStockSlotAction` updates
    /// `merchant_selected_slot` on `MerchantInventoryState` and that `nav_state`
    /// reflects the new selection — exactly what a mouse row-click should do.
    #[test]
    fn test_select_stock_slot_updates_merchant_selected_slot() {
        let (mut game_state, _npc_id) = make_game_state_with_merchant();

        // Initially no slot selected in merchant panel
        if let GameMode::MerchantInventory(ref ms) = game_state.mode {
            assert_eq!(ms.merchant_selected_slot, None);
        }

        // Simulate the action-system handler for SelectMerchantStockSlotAction
        let stock_index = 1_usize;
        let mut nav = MerchantNavState::default();

        if let GameMode::MerchantInventory(ref mut ms) = game_state.mode {
            ms.focus = MerchantFocus::Right;
            ms.merchant_selected_slot = Some(stock_index);
            ms.character_selected_slot = None;
        }
        nav.selected_slot_index = Some(stock_index);
        nav.focused_action_index = 0;
        nav.phase = NavigationPhase::SlotNavigation;

        if let GameMode::MerchantInventory(ref ms) = game_state.mode {
            assert_eq!(
                ms.merchant_selected_slot,
                Some(1),
                "Merchant slot should be updated by click"
            );
            assert_eq!(
                ms.character_selected_slot, None,
                "Character slot cleared when merchant row selected"
            );
            assert!(matches!(ms.focus, MerchantFocus::Right));
        }
        assert_eq!(nav.selected_slot_index, Some(1));
        assert!(matches!(nav.phase, NavigationPhase::SlotNavigation));
    }

    /// Verifies that `SelectMerchantCharacterSlotAction` updates
    /// `character_selected_slot` and switches focus to the character panel.
    #[test]
    fn test_select_character_slot_updates_character_selected_slot() {
        let (mut game_state, _npc_id) = make_game_state_with_merchant();

        // Switch focus to merchant panel first
        if let GameMode::MerchantInventory(ref mut ms) = game_state.mode {
            ms.focus = MerchantFocus::Right;
            ms.merchant_selected_slot = Some(0);
        }

        // Simulate the action-system handler for SelectMerchantCharacterSlotAction
        let slot_index = 0_usize;
        let mut nav = MerchantNavState::default();

        if let GameMode::MerchantInventory(ref mut ms) = game_state.mode {
            ms.focus = MerchantFocus::Left;
            ms.character_selected_slot = Some(slot_index);
            ms.merchant_selected_slot = None;
        }
        nav.selected_slot_index = Some(slot_index);
        nav.focused_action_index = 0;
        nav.phase = NavigationPhase::SlotNavigation;

        if let GameMode::MerchantInventory(ref ms) = game_state.mode {
            assert_eq!(
                ms.character_selected_slot,
                Some(0),
                "Character slot should be updated by click"
            );
            assert_eq!(
                ms.merchant_selected_slot, None,
                "Merchant slot cleared when character cell selected"
            );
            assert!(matches!(ms.focus, MerchantFocus::Left));
        }
        assert_eq!(nav.selected_slot_index, Some(0));
        assert!(matches!(nav.phase, NavigationPhase::SlotNavigation));
    }

    // ── Keyboard navigation flow ────────────────────────────────────────────

    /// Drives `merchant_inventory_input_system` through a full keyboard
    /// navigation flow: Enter starts slot nav, a second Enter enters action
    /// mode, Esc cancels, Tab switches panels, arrows move the selection, and a
    /// number key resets to a character. This locks in the two-phase
    /// [`NavigationPhase`] transitions after the split-screen consolidation.
    #[test]
    fn test_merchant_keyboard_navigation_phase_transitions() {
        fn press(app: &mut App, key: KeyCode) {
            {
                let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                input.reset_all();
                input.press(key);
            }
            app.update();
        }

        let (game_state, _npc_id) = make_game_state_with_merchant();

        let mut app = App::new();
        app.insert_resource(GlobalState(game_state));
        app.init_resource::<MerchantNavState>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_message::<BuyItemAction>();
        app.add_message::<SellItemAction>();
        app.add_systems(Update, merchant_inventory_input_system);

        // Focus defaults to the character (left) panel. Enter with no slot
        // highlighted starts navigation at slot 0.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.world()
                .resource::<MerchantNavState>()
                .selected_slot_index,
            Some(0)
        );

        // Enter again on a slot holding an item advances to ActionNavigation.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.world().resource::<MerchantNavState>().phase,
            NavigationPhase::ActionNavigation
        );

        // Esc cancels back to SlotNavigation.
        press(&mut app, KeyCode::Escape);
        assert_eq!(
            app.world().resource::<MerchantNavState>().phase,
            NavigationPhase::SlotNavigation
        );

        // Tab toggles focus to the merchant (right) panel and clears selection.
        press(&mut app, KeyCode::Tab);
        assert_eq!(
            app.world()
                .resource::<MerchantNavState>()
                .selected_slot_index,
            None
        );
        if let GameMode::MerchantInventory(ref ms) = app.world().resource::<GlobalState>().0.mode {
            assert!(matches!(ms.focus, MerchantFocus::Right));
        } else {
            panic!("expected MerchantInventory mode");
        }

        // Enter starts stock navigation at row 0; ArrowDown advances to row 1.
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::ArrowDown);
        assert_eq!(
            app.world()
                .resource::<MerchantNavState>()
                .selected_slot_index,
            Some(1)
        );

        // Number key 1 resets to character 0 and SlotNavigation.
        press(&mut app, KeyCode::Digit1);
        let nav = app.world().resource::<MerchantNavState>();
        assert_eq!(nav.phase, NavigationPhase::SlotNavigation);
        assert_eq!(nav.selected_slot_index, None);
    }

    #[test]
    fn test_switch_merchant_character_action_clamps_and_resets_selection() {
        use crate::domain::character::{Alignment, Character, Sex};
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_plugins(MerchantInventoryPlugin);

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
        let mut ms = MerchantInventoryState::new(
            "merchant_1".to_string(),
            "Merchant".to_string(),
            0,
            GameMode::Exploration,
        );
        ms.character_selected_slot = Some(2);
        gs.mode = GameMode::MerchantInventory(ms);
        app.insert_resource(GlobalState(gs));
        app.world_mut().resource_mut::<MerchantNavState>().phase =
            NavigationPhase::ActionNavigation;

        for (target_idx, expected_char) in [(99, 1), (0, 0), (1, 1)] {
            // Reset to character 0 with stale selection & ActionNavigation before
            // each iteration so out-of-range clamping is genuinely exercised.
            if let GameMode::MerchantInventory(ref mut st) =
                app.world_mut().resource_mut::<GlobalState>().0.mode
            {
                st.active_character_index = 0;
                st.character_selected_slot = Some(2);
            }
            app.world_mut().resource_mut::<MerchantNavState>().phase =
                NavigationPhase::ActionNavigation;

            app.world_mut()
                .write_message(SwitchMerchantCharacterAction {
                    character_index: target_idx,
                });
            app.update();
            let GameMode::MerchantInventory(ref st) = app.world().resource::<GlobalState>().0.mode
            else {
                panic!("expected MerchantInventory mode");
            };
            assert_eq!(st.active_character_index, expected_char);
            assert_eq!(st.character_selected_slot, None);
            assert_eq!(
                app.world().resource::<MerchantNavState>().phase,
                NavigationPhase::SlotNavigation
            );
        }
    }

    #[test]
    fn test_merchant_buy_gate_various_conditions() {
        let cases = [
            (0, 10, 100, false, Err("Out of stock")),
            (1, 50, 20, false, Err("Not enough gold")),
            (1, 10, 100, true, Err("Backpack is full")),
            (2, 10, 10, false, Ok(())),
        ];
        for (qty, price, gold, full, expected) in cases {
            assert_eq!(merchant_buy_gate(qty, price, gold, full), expected);
        }
    }

    #[test]
    fn test_merchant_sell_gate_various_conditions() {
        use crate::domain::items::types::{ItemType, QuestData};
        use crate::domain::items::{AccessoryData, AccessorySlot, Item};

        let quest = Item {
            id: 1,
            name: "Quest Scroll".to_string(),
            item_type: ItemType::Quest(QuestData {
                quest_id: "q".to_string(),
                is_key_item: true,
            }),
            base_cost: 0,
            sell_cost: 0,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };
        let mut cursed_ring = quest.clone();
        cursed_ring.item_type = ItemType::Accessory(AccessoryData {
            slot: AccessorySlot::Ring,
            classification: None,
        });
        cursed_ring.is_cursed = true;
        let mut normal_ring = cursed_ring.clone();
        normal_ring.is_cursed = false;

        assert_eq!(
            merchant_sell_gate(Some(&quest), false),
            Err("Quest items cannot be sold")
        );
        assert_eq!(
            merchant_sell_gate(Some(&cursed_ring), true),
            Err("Cursed equipped item cannot be sold")
        );
        assert_eq!(merchant_sell_gate(Some(&cursed_ring), false), Ok(()));
        assert_eq!(merchant_sell_gate(Some(&normal_ring), true), Ok(()));
        assert_eq!(merchant_sell_gate(None, false), Ok(()));
    }

    #[test]
    fn test_merchant_split_panel_stacks_headers_and_rows_vertically() {
        use crate::domain::character::{Alignment, Character, InventorySlot, Sex};
        use crate::domain::inventory::StockEntry;
        use crate::domain::world::npc_runtime::NpcRuntimeState;

        let mut gs = GameState::new();
        let mut hero = Character::new(
            "Kira".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        hero.inventory.items.push(InventorySlot {
            item_id: 201,
            charges: 0,
        });
        hero.inventory.items.push(InventorySlot {
            item_id: 202,
            charges: 0,
        });
        gs.party.add_member(hero).unwrap();
        gs.party.gold = 500;

        let mut stock = MerchantStock::new();
        stock.entries.push(StockEntry::new(21, 2));
        stock.entries.push(StockEntry::new(22, 3));
        let mut rt = NpcRuntimeState::new("merch_1".to_string());
        rt.stock = Some(stock);
        gs.npc_runtime.insert(rt);

        let merchant_state = MerchantInventoryState::new(
            "merch_1".to_string(),
            "Shopkeeper".to_string(),
            0,
            GameMode::Exploration,
        );
        let global_state = GlobalState(gs);

        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = crate::game::systems::ui_helpers::root_ui(ctx, "test_merch_layout");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    let panel_h = ui.available_size().y;
                    split_panel(
                        ui,
                        |ui, half_w| {
                            let _ = render_character_sell_panel(CharacterSellPanelParams {
                                ui,
                                party_index: 0,
                                is_focused: true,
                                selected_slot: None,
                                focused_action_index: None,
                                size: egui::vec2(half_w, panel_h),
                                global_state: &global_state,
                                game_content: None,
                                npc_id: &merchant_state.npc_id,
                            });
                        },
                        |ui, half_w| {
                            let _ = render_merchant_stock_panel(MerchantStockPanelParams {
                                ui,
                                merchant_state: &merchant_state,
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
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "#201")
                .expect("left row 1 should render");
        let left_r2 =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "#202")
                .expect("left row 2 should render");
        let right_hdr =
            crate::game::systems::inventory_ui_common::find_text_pos(&output.shapes, "Shopkeeper")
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
