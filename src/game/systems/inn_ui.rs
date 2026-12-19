// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Inn UI System - Party management interface at inns
//!
//! Provides an egui-based interface for recruiting, dismissing, and swapping
//! party members when visiting an inn. This system is active when the game
//! is in `GameMode::InnManagement` mode.

use crate::application::resources::GameContent;
use crate::application::GameMode;
use crate::domain::character::{CharacterLocation, PARTY_MAX_SIZE};
use crate::game::resources::GlobalState;
use crate::game::systems::map::DespawnRecruitableVisual;
use crate::game::systems::ui::{GameLogEvent, LogCategory};
use crate::game::systems::ui_helpers::{gated_button, title_bar_with_hints};
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass};

/// Inn mouse/keyboard parity audit
///
/// Current mouse parity status against `inn_input_system`:
/// - Select party member: mouse card click emits `SelectPartyMember` and
///   `inn_selection_system` syncs both `InnManagementState::selected_party_slot`
///   and `InnNavigationState::selected_party_index`.
/// - Dismiss party member: mouse `Dismiss` button emits `InnDismissCharacter`.
/// - Select roster member: mouse card click emits `SelectRosterMember` and
///   `inn_selection_system` syncs both `InnManagementState::selected_roster_slot`
///   and `InnNavigationState::selected_roster_index`.
/// - Recruit roster member: mouse `Recruit` button emits `InnRecruitCharacter`.
/// - Swap party ↔ roster: mouse `Swap` button becomes available after a party
///   card click because `selected_party_slot` and `selected_party_index` are
///   both populated by the same selection event path.
/// - Exit inn: mouse `Exit Inn` button emits `ExitInn`.
///
/// Conclusion:
/// Mouse and keyboard selection state are already synchronized through
/// `inn_selection_system`, so the work here is to preserve that parity
/// explicitly and lock it in with regression tests.
pub struct InnUiPlugin;

impl Plugin for InnUiPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<InnRecruitCharacter>()
            .add_message::<InnDismissCharacter>()
            .add_message::<InnSwapCharacters>()
            .add_message::<ExitInn>()
            .add_message::<SelectPartyMember>()
            .add_message::<SelectRosterMember>()
            .init_resource::<InnNavigationState>()
            // Process keyboard input first, then selection (keyboard),
            // render UI, then selection (mouse), then actions.
            // Running the selection system twice ensures both keyboard-initiated
            // and UI-initiated selection events are handled within the same frame.
            .add_systems(Update, (inn_input_system, inn_selection_system).chain())
            .add_systems(EguiPrimaryContextPass, inn_ui_system)
            .add_systems(
                PostUpdate,
                (inn_selection_system, inn_action_system)
                    .chain()
                    .after(EguiPostUpdateSet::EndPass),
            );
    }
}

// ===== Events =====

/// Event to recruit a character from the roster to the party
#[derive(Message)]
pub struct InnRecruitCharacter {
    /// Index in the full roster
    pub roster_index: usize,
}

/// Event to dismiss a character from the party to the current inn
#[derive(Message)]
pub struct InnDismissCharacter {
    /// Index in the party (0-5)
    pub party_index: usize,
}

/// Event to swap a party member with a roster member
#[derive(Message)]
pub struct InnSwapCharacters {
    /// Index in the party (0-5)
    pub party_index: usize,
    /// Index in the full roster
    pub roster_index: usize,
}

/// Event to exit the inn and return to exploration mode
#[derive(Message)]
pub struct ExitInn;

/// Event to select a party member (for mouse or keyboard selection)
#[derive(Message)]
pub struct SelectPartyMember {
    /// Index in the party (0-5), or usize::MAX to clear selection
    pub party_index: usize,
}

/// Event to select a roster member (for mouse or keyboard selection)
#[derive(Message)]
pub struct SelectRosterMember {
    /// Index in the full roster, or usize::MAX to clear selection
    pub roster_index: usize,
}

/// Tracks keyboard navigation state for inn party management
#[derive(Resource, Default)]
pub struct InnNavigationState {
    /// Selected party slot (0-5) for keyboard navigation
    pub selected_party_index: Option<usize>,
    /// Selected roster index for keyboard navigation (global roster index)
    pub selected_roster_index: Option<usize>,
    /// Which section has focus: Party(true) or Roster(false)
    pub focus_on_party: bool,
    /// Whether the Exit button currently has keyboard focus
    pub focus_on_exit: bool,
}

// ===== Private UI helpers (extracted from `inn_ui_system`) ====================

/// Action produced by interacting with a party-member card in the inn UI.
enum InnPartyCardAction {
    /// Toggle selection of this party member.
    Select(usize),
    /// Deselect (clicked an already-selected card).
    Deselect,
    /// Dismiss this party member to the inn.
    Dismiss(usize),
}

/// Action produced by interacting with a roster-member card in the inn UI.
enum InnRosterCardAction {
    /// Select this roster member.
    Select(usize),
    /// Deselect (clicked an already-selected card).
    Deselect,
    /// Recruit this roster member into the party.
    Recruit(usize),
    /// Swap a party member with this roster member.
    Swap {
        /// Party index of the member being swapped out.
        party_index: usize,
        /// Roster index of the member being swapped in.
        roster_index: usize,
    },
}

/// Evaluates whether a party member may be dismissed at the inn.
///
/// Returns `Err("Cannot dismiss the last party member")` when `party_len <= 1`,
/// otherwise `Ok(())`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::inn_ui::inn_dismiss_gate;
///
/// assert!(inn_dismiss_gate(2).is_ok());
/// assert_eq!(
///     inn_dismiss_gate(1).unwrap_err(),
///     "Cannot dismiss the last party member"
/// );
/// ```
pub fn inn_dismiss_gate(party_len: usize) -> Result<(), &'static str> {
    if party_len <= 1 {
        Err("Cannot dismiss the last party member")
    } else {
        Ok(())
    }
}

/// Evaluates whether a roster character may be recruited into the party.
///
/// Returns `Err("Party is full (6/6)")` when `party_len >= PARTY_MAX_SIZE`,
/// otherwise `Ok(())`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::inn_ui::inn_recruit_gate;
///
/// assert!(inn_recruit_gate(5).is_ok());
/// assert_eq!(inn_recruit_gate(6).unwrap_err(), "Party is full (6/6)");
/// ```
pub fn inn_recruit_gate(party_len: usize) -> Result<(), &'static str> {
    if party_len >= PARTY_MAX_SIZE {
        Err("Party is full (6/6)")
    } else {
        Ok(())
    }
}

/// Renders a single filled party-member card (or an empty slot placeholder).
///
/// Returns `Some(InnPartyCardAction)` when the user clicks a button/card,
/// or `None` if no interaction occurred this frame.
fn render_party_member_card(
    ui: &mut egui::Ui,
    party_idx: usize,
    member: &crate::domain::character::Character,
    party_len: usize,
    is_mouse_selected: bool,
    is_keyboard_focused: bool,
) -> Option<InnPartyCardAction> {
    let mut action = None;
    let is_active = is_mouse_selected || is_keyboard_focused;

    let mut frame = egui::Frame::group(ui.style()).multiply_with_opacity(0.7);
    if is_active {
        frame = frame.fill(egui::Color32::from_rgba_premultiplied(80, 80, 0, 100));
        frame = frame.stroke(egui::Stroke::new(2.0_f32, egui::Color32::YELLOW));
    } else {
        frame = frame.fill(egui::Color32::from_gray(30));
    }

    let size = egui::vec2(110.0, 160.0);
    let card_response = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            frame.inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_min_size(size - egui::vec2(16.0, 16.0));
                ui.vertical(|ui| {
                    let name_text = if is_keyboard_focused {
                        egui::RichText::new(&member.name)
                            .strong()
                            .color(egui::Color32::from_rgb(150, 220, 120))
                    } else if is_mouse_selected {
                        egui::RichText::new(&member.name)
                            .strong()
                            .color(egui::Color32::YELLOW)
                    } else {
                        egui::RichText::new(&member.name).strong()
                    };

                    ui.label(name_text);
                    ui.label(format!("Lvl {}", member.level));
                    ui.label(format!("HP: {}/{}", member.hp.current, member.hp.base));
                    ui.label(format!("SP: {}/{}", member.sp.current, member.sp.base));
                    ui.label(&member.class_id);
                    ui.label(&member.race_id);

                    ui.add_space(5.0);

                    if gated_button(ui, "Dismiss", inn_dismiss_gate(party_len)) {
                        action = Some(InnPartyCardAction::Dismiss(party_idx));
                    }
                });
            });
        })
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if card_response.hovered() && !is_active {
        ui.painter().rect_stroke(
            card_response.rect,
            4.0,
            egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
            egui::StrokeKind::Inside,
        );
    }

    if action.is_none() && card_response.clicked() {
        if is_mouse_selected {
            action = Some(InnPartyCardAction::Deselect);
        } else {
            action = Some(InnPartyCardAction::Select(party_idx));
        }
    }

    action
}

/// Renders a single roster-member card in the inn UI.
///
/// Returns `Some(InnRosterCardAction)` when the user clicks a button/card,
/// or `None` if no interaction occurred this frame.
fn render_roster_member_card(
    ui: &mut egui::Ui,
    roster_idx: usize,
    character: &crate::domain::character::Character,
    party_len: usize,
    is_mouse_selected: bool,
    is_keyboard_focused: bool,
    swap_party_index: Option<usize>,
) -> Option<InnRosterCardAction> {
    let mut action = None;
    let is_active = is_mouse_selected || is_keyboard_focused;

    let mut frame = egui::Frame::group(ui.style()).multiply_with_opacity(0.7);
    if is_active {
        frame = frame.fill(egui::Color32::from_rgba_premultiplied(80, 80, 0, 100));
        frame = frame.stroke(egui::Stroke::new(2.0_f32, egui::Color32::YELLOW));
    } else {
        frame = frame.fill(egui::Color32::from_gray(30));
    }

    let size = egui::vec2(130.0, 180.0);
    let card_response = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            frame.inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_min_size(size - egui::vec2(16.0, 16.0));
                ui.vertical(|ui| {
                    let name_text = if is_keyboard_focused {
                        egui::RichText::new(&character.name)
                            .strong()
                            .color(egui::Color32::from_rgb(150, 220, 120))
                    } else if is_mouse_selected {
                        egui::RichText::new(&character.name)
                            .strong()
                            .color(egui::Color32::YELLOW)
                    } else {
                        egui::RichText::new(&character.name).strong()
                    };

                    ui.label(name_text);
                    ui.label(&character.race_id);
                    ui.label(&character.class_id);
                    ui.label(format!("Lvl {}", character.level));
                    ui.label(format!(
                        "HP: {}/{}",
                        character.hp.current, character.hp.base
                    ));

                    ui.add_space(5.0);

                    if gated_button(ui, "Recruit", inn_recruit_gate(party_len)) {
                        action = Some(InnRosterCardAction::Recruit(roster_idx));
                    }

                    if let Some(party_idx) = swap_party_index {
                        if ui.button("Swap").clicked() {
                            action = Some(InnRosterCardAction::Swap {
                                party_index: party_idx,
                                roster_index: roster_idx,
                            });
                        }
                    }
                });
            });
        })
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if card_response.hovered() && !is_active {
        ui.painter().rect_stroke(
            card_response.rect,
            4.0,
            egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
            egui::StrokeKind::Inside,
        );
    }

    if action.is_none() && card_response.clicked() {
        if is_mouse_selected {
            action = Some(InnRosterCardAction::Deselect);
        } else {
            action = Some(InnRosterCardAction::Select(roster_idx));
        }
    }

    action
}

// ===== UI System =====

/// Renders the inn management UI when in InnManagement mode
#[allow(clippy::too_many_arguments)]
fn inn_ui_system(
    mut contexts: EguiContexts,
    global_state: Res<GlobalState>,
    nav_state: Res<InnNavigationState>,
    mut recruit_events: MessageWriter<InnRecruitCharacter>,
    mut dismiss_events: MessageWriter<InnDismissCharacter>,
    mut swap_events: MessageWriter<InnSwapCharacters>,
    mut exit_events: MessageWriter<ExitInn>,
    mut select_party_events: MessageWriter<SelectPartyMember>,
    mut select_roster_events: MessageWriter<SelectRosterMember>,
) {
    // Only render if we're in InnManagement mode
    let inn_state = match &global_state.0.mode {
        GameMode::InnManagement(state) => state,
        _ => return,
    };

    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    let current_inn_id = inn_state.current_inn_id.clone();
    let selected_party = inn_state.selected_party_slot;
    let selected_roster = inn_state.selected_roster_slot;

    // Main inn panel
    let party_len = global_state.0.party.members.len();
    let mut root = crate::game::systems::ui_helpers::root_ui(ctx, "inn_ui");
    egui::CentralPanel::default().show(&mut root, |ui| {
        title_bar_with_hints(
            ui,
            format!("Inn: Town {} \u{2014} Party Management", current_inn_id),
            &[
                "[ESC] Exit",
                "[D/R/S] Dismiss/Recruit/Swap",
                "[Tab] Switch Section",
                "[\u{2190}\u{2192}] Navigate",
            ],
        );
        ui.add_space(6.0);

        // Active Party Section
        ui.label(egui::RichText::new("ACTIVE PARTY").size(16.0).strong());
        ui.label("Click a member to select for dismissal or swap");
        ui.add_space(5.0);

        ui.horizontal_wrapped(|ui| {
            for party_idx in 0..PARTY_MAX_SIZE {
                ui.push_id(format!("party_card_{}", party_idx), |ui| {
                    if let Some(member) = global_state.0.party.members.get(party_idx) {
                        let is_mouse_selected = selected_party == Some(party_idx);
                        let is_keyboard_focused = nav_state.focus_on_party
                            && nav_state.selected_party_index == Some(party_idx);

                        let card_action = render_party_member_card(
                            ui,
                            party_idx,
                            member,
                            party_len,
                            is_mouse_selected,
                            is_keyboard_focused,
                        );
                        match card_action {
                            Some(InnPartyCardAction::Select(idx)) => {
                                select_party_events.write(SelectPartyMember { party_index: idx });
                            }
                            Some(InnPartyCardAction::Deselect) => {
                                select_party_events.write(SelectPartyMember {
                                    party_index: usize::MAX,
                                });
                            }
                            Some(InnPartyCardAction::Dismiss(idx)) => {
                                dismiss_events.write(InnDismissCharacter { party_index: idx });
                            }
                            None => {}
                        }
                    } else {
                        egui::Frame::group(ui.style())
                            .fill(egui::Color32::from_gray(20))
                            .show(ui, |ui| {
                                ui.set_min_width(110.0);
                                ui.set_min_height(160.0);
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new("[Empty]").italics().weak());
                                    ui.add_space(60.0);
                                });
                            });
                    }
                });
            }
        });

        ui.add_space(20.0);
        ui.separator();
        ui.add_space(10.0);

        // Available Characters Section
        ui.label(
            egui::RichText::new("AVAILABLE AT THIS INN")
                .size(16.0)
                .strong(),
        );
        ui.label("Click a character to recruit or swap");
        ui.add_space(5.0);

        // Find characters at this inn (exclude those currently in party)
        let mut inn_characters = Vec::new();
        for (roster_idx, character) in global_state.0.roster.characters.iter().enumerate() {
            if let Some(CharacterLocation::AtInn(inn_id)) =
                global_state.0.roster.character_locations.get(roster_idx)
            {
                if inn_id == &current_inn_id {
                    inn_characters.push((roster_idx, character));
                }
            }
        }

        if inn_characters.is_empty() {
            ui.label(egui::RichText::new("No characters available at this inn").italics());
        } else {
            let swap_party_index = selected_party.or(nav_state.selected_party_index);

            ui.horizontal_wrapped(|ui| {
                for (roster_idx, character) in inn_characters {
                    ui.push_id(format!("roster_card_{}", roster_idx), |ui| {
                        let is_mouse_selected = selected_roster == Some(roster_idx);
                        let is_keyboard_focused = !nav_state.focus_on_party
                            && nav_state.selected_roster_index == Some(roster_idx);

                        let card_action = render_roster_member_card(
                            ui,
                            roster_idx,
                            character,
                            party_len,
                            is_mouse_selected,
                            is_keyboard_focused,
                            swap_party_index,
                        );
                        match card_action {
                            Some(InnRosterCardAction::Select(idx)) => {
                                select_roster_events
                                    .write(SelectRosterMember { roster_index: idx });
                            }
                            Some(InnRosterCardAction::Deselect) => {
                                select_roster_events.write(SelectRosterMember {
                                    roster_index: usize::MAX,
                                });
                            }
                            Some(InnRosterCardAction::Recruit(idx)) => {
                                recruit_events.write(InnRecruitCharacter { roster_index: idx });
                            }
                            Some(InnRosterCardAction::Swap {
                                party_index,
                                roster_index,
                            }) => {
                                swap_events.write(InnSwapCharacters {
                                    party_index,
                                    roster_index,
                                });
                            }
                            None => {}
                        }
                    });
                }
            });
        }

        ui.add_space(20.0);
        ui.separator();
        ui.add_space(10.0);

        // Exit button - make it more prominent
        ui.horizontal(|ui| {
            // Highlight Exit when it has keyboard focus
            let exit_text = if nav_state.focus_on_exit {
                egui::RichText::new("Exit Inn")
                    .strong()
                    .size(16.0)
                    .color(egui::Color32::from_rgb(144, 238, 144))
            } else {
                egui::RichText::new("Exit Inn").size(16.0)
            };

            if ui
                .add_sized([120.0, 30.0], egui::Button::new(exit_text))
                .clicked()
            {
                debug!("inn_ui: exit button clicked by mouse");
                exit_events.write(ExitInn);
            }
        });
    });
}

// ===== Action System =====
// ===== Action Handler System =====

fn inn_selection_system(
    mut select_party_events: ResMut<Messages<SelectPartyMember>>,
    mut select_roster_events: ResMut<Messages<SelectRosterMember>>,
    mut global_state: ResMut<GlobalState>,
    mut nav_state: ResMut<InnNavigationState>,
) {
    // Drain so each selection event is consumed strictly once across Update
    // and PostUpdate (preventing double-toggle from separate MessageReaders).
    for event in select_party_events.drain() {
        debug!(
            "inn_selection_system: received SelectPartyMember event -> {}",
            event.party_index
        );
        if let GameMode::InnManagement(state) = &mut global_state.0.mode {
            if event.party_index == usize::MAX {
                debug!("inn_selection_system: clearing party selection");
                // Clear selection
                state.selected_party_slot = None;
                nav_state.selected_party_index = None;
            } else {
                // Toggle selection
                if state.selected_party_slot == Some(event.party_index) {
                    debug!(
                        "inn_selection_system: toggling off selection for party idx={}",
                        event.party_index
                    );
                    state.selected_party_slot = None;
                    nav_state.selected_party_index = None;
                } else {
                    debug!(
                        "inn_selection_system: selecting party idx={}",
                        event.party_index
                    );
                    state.selected_party_slot = Some(event.party_index);
                    // Sync keyboard navigation state
                    nav_state.selected_party_index = Some(event.party_index);
                    nav_state.selected_roster_index = None;
                    nav_state.focus_on_party = true;
                    nav_state.focus_on_exit = false;
                }
            }
        }
    }

    // Handle roster selection events
    for event in select_roster_events.drain() {
        debug!(
            "inn_selection_system: received SelectRosterMember event -> {}",
            event.roster_index
        );
        if let GameMode::InnManagement(state) = &mut global_state.0.mode {
            if event.roster_index == usize::MAX {
                debug!("inn_selection_system: clearing roster selection");
                // Clear selection
                state.selected_roster_slot = None;
                nav_state.selected_roster_index = None;
            } else {
                // Toggle selection
                if state.selected_roster_slot == Some(event.roster_index) {
                    debug!(
                        "inn_selection_system: toggling off selection for roster idx={}",
                        event.roster_index
                    );
                    state.selected_roster_slot = None;
                    nav_state.selected_roster_index = None;
                } else {
                    debug!(
                        "inn_selection_system: selecting roster idx={}",
                        event.roster_index
                    );
                    state.selected_roster_slot = Some(event.roster_index);
                    // Sync keyboard navigation state
                    nav_state.selected_roster_index = Some(event.roster_index);
                    nav_state.selected_party_index = None;
                    nav_state.focus_on_party = false;
                    nav_state.focus_on_exit = false;
                }
            }
        }
    }
}

/// Removes the map recruitment event (and its visual) for a character who has
/// just joined the party through the inn.
///
/// Without this, a premade character recruited at the inn would still appear as
/// a recruitable on the map. Character definitions are matched by name because
/// roster entries do not store their definition id.
fn retire_map_recruitment(
    game_state: &mut crate::application::GameState,
    roster_index: usize,
    content: Option<&GameContent>,
    mut despawn_writer: Option<&mut MessageWriter<DespawnRecruitableVisual>>,
) {
    let (Some(content), Some(name)) = (
        content,
        game_state
            .roster
            .characters
            .get(roster_index)
            .map(|c| c.name.clone()),
    ) else {
        return;
    };

    let character_ids: Vec<String> = content
        .db()
        .characters
        .all_characters()
        .filter(|def| def.name == name)
        .map(|def| def.id.clone())
        .collect();

    for character_id in character_ids {
        for (map_id, position) in game_state.remove_recruitable_events_for(&character_id) {
            if let Some(writer) = despawn_writer.as_deref_mut() {
                writer.write(DespawnRecruitableVisual {
                    map_id,
                    position,
                    character_id: character_id.clone(),
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn inn_action_system(
    mut recruit_events: MessageReader<InnRecruitCharacter>,
    mut dismiss_events: MessageReader<InnDismissCharacter>,
    mut swap_events: MessageReader<InnSwapCharacters>,
    mut exit_events: MessageReader<ExitInn>,
    mut global_state: ResMut<GlobalState>,
    content: Option<Res<GameContent>>,
    mut despawn_writer: Option<MessageWriter<DespawnRecruitableVisual>>,
    mut game_log_writer: Option<MessageWriter<GameLogEvent>>,
) {
    // Get current inn ID before processing events (clone to avoid moving out of state)
    let current_inn_id = match &global_state.0.mode {
        GameMode::InnManagement(state) => state.current_inn_id.clone(),
        _ => return, // Not in inn mode
    };

    // Process recruit events
    for event in recruit_events.read() {
        match global_state.0.recruit_character(event.roster_index) {
            Ok(_) => {
                retire_map_recruitment(
                    &mut global_state.0,
                    event.roster_index,
                    content.as_deref(),
                    despawn_writer.as_mut(),
                );
                if let Some(character) = global_state.0.roster.characters.get(event.roster_index) {
                    if let Some(ref mut writer) = game_log_writer {
                        writer.write(GameLogEvent {
                            text: format!("{} joins the party.", character.name),
                            category: LogCategory::Dialogue,
                        });
                    }
                }
            }
            Err(e) => {
                if let Some(ref mut writer) = game_log_writer {
                    writer.write(GameLogEvent {
                        text: format!("Cannot recruit: {}", e),
                        category: LogCategory::System,
                    });
                }
            }
        }
    }

    // Process dismiss events
    for event in dismiss_events.read() {
        let dismissed_name = global_state
            .0
            .party
            .members
            .get(event.party_index)
            .map(|character| character.name.clone());

        match global_state
            .0
            .dismiss_character(event.party_index, current_inn_id.clone())
        {
            Ok(_) => {
                if let Some(name) = dismissed_name {
                    if let Some(ref mut writer) = game_log_writer {
                        writer.write(GameLogEvent {
                            text: format!("{} waits at the inn.", name),
                            category: LogCategory::Dialogue,
                        });
                    }
                }
            }
            Err(e) => {
                if let Some(ref mut writer) = game_log_writer {
                    writer.write(GameLogEvent {
                        text: format!("Cannot dismiss: {}", e),
                        category: LogCategory::System,
                    });
                }
            }
        }
    }

    // Process swap events
    for event in swap_events.read() {
        match global_state
            .0
            .swap_party_member(event.party_index, event.roster_index)
        {
            Ok(_) => {
                retire_map_recruitment(
                    &mut global_state.0,
                    event.roster_index,
                    content.as_deref(),
                    despawn_writer.as_mut(),
                );
                if let Some(ref mut writer) = game_log_writer {
                    writer.write(GameLogEvent {
                        text: "Party members swapped!".to_string(),
                        category: LogCategory::Dialogue,
                    });
                }
            }
            Err(e) => {
                if let Some(ref mut writer) = game_log_writer {
                    writer.write(GameLogEvent {
                        text: format!("Cannot swap: {}", e),
                        category: LogCategory::System,
                    });
                }
            }
        }
    }

    // Process exit events
    for _event in exit_events.read() {
        global_state.0.mode = GameMode::Exploration;
        if let Some(ref mut writer) = game_log_writer {
            writer.write(GameLogEvent {
                text: "Left the inn.".to_string(),
                category: LogCategory::Exploration,
            });
        }
    }
}

/// Handles keyboard input for inn party management
#[allow(clippy::too_many_arguments)]
fn inn_input_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    global_state: Res<GlobalState>,
    mut nav_state: ResMut<InnNavigationState>,
    mut recruit_events: MessageWriter<InnRecruitCharacter>,
    mut dismiss_events: MessageWriter<InnDismissCharacter>,
    mut swap_events: MessageWriter<InnSwapCharacters>,
    mut exit_events: MessageWriter<ExitInn>,
    mut select_party_events: MessageWriter<SelectPartyMember>,
    mut select_roster_events: MessageWriter<SelectRosterMember>,
) {
    // Only process input when in InnManagement mode
    let inn_state = match &global_state.0.mode {
        GameMode::InnManagement(state) => state,
        _ => {
            *nav_state = InnNavigationState::default();
            return;
        }
    };

    let party_count = global_state.0.party.members.len();

    // Collect roster indices for characters at this inn (exclude InParty)
    let inn_roster_indices: Vec<usize> = global_state
        .0
        .roster
        .character_locations
        .iter()
        .enumerate()
        .filter_map(|(idx, loc)| {
            if let CharacterLocation::AtInn(inn_id) = loc {
                if inn_id == &inn_state.current_inn_id {
                    Some(idx)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();

    let roster_count = inn_roster_indices.len();

    // ESC key exits inn management
    if keyboard.just_pressed(KeyCode::Escape) {
        debug!("inn_input_system: Escape pressed -> exiting inn");
        exit_events.write(ExitInn);
        *nav_state = InnNavigationState::default();
        return;
    }

    // Tab key cycles focus through Party -> Roster -> Exit -> Party ...
    if keyboard.just_pressed(KeyCode::Tab) {
        debug!(
            "inn_input_system: Tab pressed (focus before) party={} exit={}",
            nav_state.focus_on_party, nav_state.focus_on_exit
        );
        if nav_state.focus_on_exit {
            // Exit -> Party
            nav_state.focus_on_exit = false;
            nav_state.focus_on_party = true;
            nav_state.selected_roster_index = None;
            // Automatically select first party member
            if party_count > 0 {
                nav_state.selected_party_index = Some(0);
            } else {
                nav_state.selected_party_index = None;
            }
            debug!("inn_input_system: focus changed -> party=true, exit=false");
        } else if nav_state.focus_on_party {
            // Party -> Roster
            nav_state.focus_on_party = false;
            nav_state.selected_party_index = None;
            // Automatically select first roster member
            if roster_count > 0 {
                nav_state.selected_roster_index = Some(inn_roster_indices[0]);
            } else {
                nav_state.selected_roster_index = None;
            }
            debug!("inn_input_system: focus changed -> roster (party=false, exit=false)");
        } else {
            // Roster -> Exit
            nav_state.focus_on_exit = true;
            nav_state.selected_roster_index = None;
            nav_state.selected_party_index = None;
            debug!("inn_input_system: focus changed -> exit=true");
        }
    }

    // If Exit has focus, Enter/Space should exit the inn
    if nav_state.focus_on_exit
        && (keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::Space))
    {
        debug!("inn_input_system: Enter/Space pressed while Exit focused -> exiting inn");
        exit_events.write(ExitInn);
        *nav_state = InnNavigationState::default();
        return;
    }

    // Arrow key navigation
    if nav_state.focus_on_party {
        if party_count == 0 {
            return;
        }

        // Navigate right (next)
        if keyboard.just_pressed(KeyCode::ArrowRight) {
            let next = match nav_state.selected_party_index {
                Some(i) if i + 1 < party_count => i + 1,
                _ => 0,
            };
            nav_state.selected_party_index = Some(next);
        }

        // Navigate left (previous)
        if keyboard.just_pressed(KeyCode::ArrowLeft) {
            let prev = match nav_state.selected_party_index {
                Some(i) => {
                    if i > 0 {
                        i - 1
                    } else {
                        party_count.saturating_sub(1)
                    }
                }
                None => party_count.saturating_sub(1),
            };
            nav_state.selected_party_index = Some(prev);
        }

        // Enter/Space to select/dismiss party member
        if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::Space) {
            if let Some(party_idx) = nav_state.selected_party_index {
                if party_idx < party_count {
                    debug!(
                        "inn_input_system: Enter/Space pressed -> selecting party idx={}",
                        party_idx
                    );
                    // First select, then dismiss if already selected
                    select_party_events.write(SelectPartyMember {
                        party_index: party_idx,
                    });
                }
            }
        }

        // D key to dismiss selected party member
        if keyboard.just_pressed(KeyCode::KeyD) {
            if let Some(party_idx) = nav_state.selected_party_index {
                if party_idx < party_count {
                    debug!(
                        "inn_input_system: D pressed -> dismiss party idx={}",
                        party_idx
                    );
                    dismiss_events.write(InnDismissCharacter {
                        party_index: party_idx,
                    });
                }
            }
        }
    } else if nav_state.focus_on_exit {
        // Exit is focused: handled above (Enter/Space)
    } else {
        // Roster focused navigation
        if roster_count == 0 {
            nav_state.selected_roster_index = None;
        } else {
            if keyboard.just_pressed(KeyCode::ArrowRight) {
                let pos = nav_state.selected_roster_index.and_then(|global_idx| {
                    inn_roster_indices.iter().position(|&x| x == global_idx)
                });
                let next_pos = match pos {
                    Some(p) if p + 1 < roster_count => p + 1,
                    _ => 0,
                };
                nav_state.selected_roster_index = Some(inn_roster_indices[next_pos]);
            }

            if keyboard.just_pressed(KeyCode::ArrowLeft) {
                let pos = nav_state.selected_roster_index.and_then(|global_idx| {
                    inn_roster_indices.iter().position(|&x| x == global_idx)
                });
                let prev_pos = match pos {
                    Some(p) => {
                        if p > 0 {
                            p - 1
                        } else {
                            roster_count - 1
                        }
                    }
                    None => roster_count - 1,
                };
                nav_state.selected_roster_index = Some(inn_roster_indices[prev_pos]);
            }

            // Enter/Space to select roster character
            if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::Space) {
                if let Some(roster_idx) = nav_state.selected_roster_index {
                    debug!(
                        "inn_input_system: Enter/Space pressed -> selecting roster idx={}",
                        roster_idx
                    );
                    select_roster_events.write(SelectRosterMember {
                        roster_index: roster_idx,
                    });
                }
            }

            // R key to recruit selected roster character
            if keyboard.just_pressed(KeyCode::KeyR) {
                if let Some(roster_idx) = nav_state.selected_roster_index {
                    if party_count < PARTY_MAX_SIZE {
                        debug!(
                            "inn_input_system: R pressed -> recruit roster idx={}",
                            roster_idx
                        );
                        recruit_events.write(InnRecruitCharacter {
                            roster_index: roster_idx,
                        });
                    }
                }
            }

            // S key to swap (if both party and roster characters selected)
            if keyboard.just_pressed(KeyCode::KeyS) {
                let party_sel = if let GameMode::InnManagement(ref st) = global_state.0.mode {
                    st.selected_party_slot.or(nav_state.selected_party_index)
                } else {
                    nav_state.selected_party_index
                };
                let roster_sel = if let GameMode::InnManagement(ref st) = global_state.0.mode {
                    st.selected_roster_slot.or(nav_state.selected_roster_index)
                } else {
                    nav_state.selected_roster_index
                };
                if let (Some(party_idx), Some(roster_idx)) = (party_sel, roster_sel) {
                    debug!(
                        "inn_input_system: S pressed -> swap party_idx={} roster_idx={}",
                        party_idx, roster_idx
                    );
                    swap_events.write(InnSwapCharacters {
                        party_index: party_idx,
                        roster_index: roster_idx,
                    });
                }
            }
        }
    }
}

// ===== Tests =====

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{GameState, InnManagementState};
    use crate::domain::character::{Alignment, Character, CharacterLocation, Sex};

    #[test]
    fn test_inn_management_state_creation() {
        let state = InnManagementState::new("tutorial_innkeeper_town".to_string());
        assert_eq!(state.current_inn_id, "tutorial_innkeeper_town".to_string());
        assert_eq!(state.selected_party_slot, None);
        assert_eq!(state.selected_roster_slot, None);
    }

    #[test]
    fn test_inn_management_state_clear_selection() {
        let mut state = InnManagementState::new("tutorial_innkeeper_town".to_string());
        state.selected_party_slot = Some(2);
        state.selected_roster_slot = Some(5);

        state.clear_selection();

        assert_eq!(state.selected_party_slot, None);
        assert_eq!(state.selected_roster_slot, None);
    }

    #[test]
    fn test_game_mode_inn_management() {
        let state = InnManagementState::new("tutorial_innkeeper_town".to_string());
        let mode = GameMode::InnManagement(state.clone());

        assert!(matches!(mode, GameMode::InnManagement(_)));

        if let GameMode::InnManagement(inner) = mode {
            assert_eq!(inner.current_inn_id, "tutorial_innkeeper_town".to_string());
        }
    }

    #[test]
    fn test_recruit_character_from_inn() {
        let mut game_state = GameState::new();
        let inn_id = "tutorial_innkeeper_town".to_string();

        // Create character at inn
        let character = Character::new(
            "TestChar".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        game_state
            .roster
            .add_character(character, CharacterLocation::AtInn(inn_id.clone()))
            .unwrap();

        // Recruit character
        let result = game_state.recruit_character(0);
        assert!(result.is_ok());
        assert_eq!(game_state.party.members.len(), 1);
        assert_eq!(game_state.party.members[0].name, "TestChar");
    }

    #[test]
    fn test_dismiss_character_to_inn() {
        let mut game_state = GameState::new();
        let inn_id = "tutorial_innkeeper_town".to_string();

        // Create two characters in party (need 2+ to dismiss one)
        let char1 = Character::new(
            "PartyChar1".to_string(),
            "elf".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        let char2 = Character::new(
            "PartyChar2".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );

        game_state
            .roster
            .add_character(char1, CharacterLocation::InParty)
            .unwrap();
        game_state
            .roster
            .add_character(char2, CharacterLocation::InParty)
            .unwrap();

        let char1_clone = game_state.roster.characters[0].clone();
        let char2_clone = game_state.roster.characters[1].clone();
        game_state.party.add_member(char1_clone).unwrap();
        game_state.party.add_member(char2_clone).unwrap();

        // Dismiss first character
        let result = game_state.dismiss_character(0, inn_id.clone());
        assert!(result.is_ok(), "Dismiss failed: {:?}", result.err());
        assert_eq!(game_state.party.members.len(), 1);
        assert!(matches!(
            game_state.roster.character_locations[0],
            CharacterLocation::AtInn(_)
        ));
    }

    #[test]
    fn test_swap_party_member_with_inn_character() {
        let mut game_state = GameState::new();
        let inn_id = "tutorial_innkeeper_town".to_string();

        // Create two characters
        let char1 = Character::new(
            "InParty".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        let char2 = Character::new(
            "AtInn".to_string(),
            "dwarf".to_string(),
            "robber".to_string(),
            Sex::Male,
            Alignment::Good,
        );

        game_state
            .roster
            .add_character(char1, CharacterLocation::InParty)
            .unwrap();
        game_state
            .roster
            .add_character(char2, CharacterLocation::AtInn(inn_id.clone()))
            .unwrap();

        let char_clone = game_state.roster.characters[0].clone();
        game_state.party.add_member(char_clone).unwrap();

        // Swap characters
        let result = game_state.swap_party_member(0, 1);
        assert!(result.is_ok());
        assert_eq!(game_state.party.members.len(), 1);
        assert_eq!(game_state.party.members[0].name, "AtInn");
    }

    #[test]
    fn test_recruit_fails_when_party_full() {
        let mut game_state = GameState::new();
        let inn_id = "tutorial_innkeeper_town".to_string();

        // Fill party with 6 members
        for i in 0..6 {
            let character = Character::new(
                format!("Member{}", i),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            game_state
                .roster
                .add_character(character, CharacterLocation::InParty)
                .unwrap();
            let char_clone = game_state.roster.characters[i].clone();
            game_state.party.add_member(char_clone).unwrap();
        }

        // Add one more at inn
        let extra = Character::new(
            "Extra".to_string(),
            "elf".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Good,
        );
        game_state
            .roster
            .add_character(extra, CharacterLocation::AtInn(inn_id))
            .unwrap();

        // Attempt to recruit should fail
        let result = game_state.recruit_character(6);
        assert!(result.is_err());
        assert_eq!(game_state.party.members.len(), 6);
    }

    #[test]
    fn test_dismiss_fails_when_party_empty() {
        let mut game_state = GameState::new();
        let inn_id = "tutorial_innkeeper_town".to_string();

        // Attempt to dismiss from empty party should fail
        let result = game_state.dismiss_character(0, inn_id);
        assert!(result.is_err());
    }

    #[test]
    fn test_inn_ui_plugin_builds() {
        let mut app = App::new();
        app.add_plugins(InnUiPlugin);

        // Just verify plugin builds without errors
        // Plugin registered successfully if we reach here
    }

    #[test]
    fn test_mouse_only_swap_flow() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<SelectPartyMember>();
        app.add_message::<SelectRosterMember>();
        app.init_resource::<InnNavigationState>();

        app.add_systems(Update, (inn_selection_system, inn_action_system).chain());

        let mut game = GameState::new();
        let inn_id = "test_inn".to_string();

        let party_character = Character::new(
            "PartyHero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        let roster_character = Character::new(
            "InnMage".to_string(),
            "elf".to_string(),
            "mage".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );

        game.roster
            .add_character(party_character.clone(), CharacterLocation::InParty)
            .unwrap();
        game.roster
            .add_character(
                roster_character.clone(),
                CharacterLocation::AtInn(inn_id.clone()),
            )
            .unwrap();
        game.party.add_member(party_character).unwrap();

        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: inn_id,
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<SelectPartyMember>>()
            .write(SelectPartyMember { party_index: 0 });
        app.update();

        {
            let nav = app.world().resource::<InnNavigationState>();
            assert_eq!(nav.selected_party_index, Some(0));
        }

        app.world_mut()
            .resource_mut::<Messages<InnSwapCharacters>>()
            .write(InnSwapCharacters {
                party_index: 0,
                roster_index: 1,
            });
        app.update();

        let global = app.world().resource::<GlobalState>();
        assert_eq!(global.0.party.members.len(), 1);
        assert_eq!(global.0.party.members[0].name, "InnMage");
        assert_eq!(global.0.roster.characters[0].name, "PartyHero");
        assert_eq!(global.0.roster.characters[1].name, "InnMage");
    }

    #[test]
    fn test_inn_recruit_writes_game_log_event() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<GameLogEvent>();
        app.init_resource::<Messages<GameLogEvent>>();

        app.add_systems(Update, inn_action_system);

        let mut game = GameState::new();
        let inn_id = "test_inn".to_string();

        let roster_character = Character::new(
            "RosterC".to_string(),
            "dwarf".to_string(),
            "robber".to_string(),
            Sex::Male,
            Alignment::Good,
        );

        game.roster
            .add_character(roster_character, CharacterLocation::AtInn(inn_id.clone()))
            .unwrap();
        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: inn_id,
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<InnRecruitCharacter>>()
            .write(InnRecruitCharacter { roster_index: 0 });
        app.update();

        let messages = app.world().resource::<Messages<GameLogEvent>>();
        let mut reader = messages.get_cursor();
        let logged: Vec<_> = reader.read(messages).cloned().collect();

        assert!(
            logged.iter().any(|event| {
                event.category == LogCategory::Dialogue && event.text == "RosterC joins the party."
            }),
            "expected recruit action to emit a dialogue game log event, got: {:?}",
            logged
        );
    }

    #[test]
    fn test_inn_swap_writes_game_log_event() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<GameLogEvent>();
        app.init_resource::<Messages<GameLogEvent>>();

        app.add_systems(Update, inn_action_system);

        let mut game = GameState::new();
        let inn_id = "test_inn".to_string();

        let party_character = Character::new(
            "PartyA".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        let roster_character = Character::new(
            "RosterB".to_string(),
            "elf".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );

        game.roster
            .add_character(party_character.clone(), CharacterLocation::InParty)
            .unwrap();
        game.party.add_member(party_character).unwrap();
        game.roster
            .add_character(roster_character, CharacterLocation::AtInn(inn_id.clone()))
            .unwrap();

        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: inn_id,
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<InnSwapCharacters>>()
            .write(InnSwapCharacters {
                party_index: 0,
                roster_index: 1,
            });
        app.update();

        let messages = app.world().resource::<Messages<GameLogEvent>>();
        let mut reader = messages.get_cursor();
        let logged: Vec<_> = reader.read(messages).cloned().collect();

        assert!(
            logged.iter().any(|event| {
                event.category == LogCategory::Dialogue && event.text == "Party members swapped!"
            }),
            "expected swap action to emit a dialogue game log event, got: {:?}",
            logged
        );
    }

    #[test]
    fn test_exit_inn_writes_game_log_event() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<GameLogEvent>();
        app.init_resource::<Messages<GameLogEvent>>();

        app.add_systems(Update, inn_action_system);

        let mut game = GameState::new();
        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: "test_inn".to_string(),
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<ExitInn>>()
            .write(ExitInn);
        app.update();

        let messages = app.world().resource::<Messages<GameLogEvent>>();
        let mut reader = messages.get_cursor();
        let logged: Vec<_> = reader.read(messages).cloned().collect();

        assert!(
            logged.iter().any(|event| {
                event.category == LogCategory::Exploration && event.text == "Left the inn."
            }),
            "expected exit action to emit an exploration game log event, got: {:?}",
            logged
        );
    }

    #[test]
    fn test_mouse_dismiss_then_recruit() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<SelectPartyMember>();
        app.add_message::<SelectRosterMember>();
        app.init_resource::<InnNavigationState>();

        app.add_systems(Update, inn_action_system);

        let mut game = GameState::new();
        let inn_id = "test_inn".to_string();

        let party_a = Character::new(
            "PartyA".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        let party_b = Character::new(
            "PartyB".to_string(),
            "elf".to_string(),
            "cleric".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        let roster_c = Character::new(
            "RosterC".to_string(),
            "dwarf".to_string(),
            "robber".to_string(),
            Sex::Male,
            Alignment::Good,
        );

        game.roster
            .add_character(party_a.clone(), CharacterLocation::InParty)
            .unwrap();
        game.roster
            .add_character(party_b.clone(), CharacterLocation::InParty)
            .unwrap();
        game.roster
            .add_character(roster_c.clone(), CharacterLocation::AtInn(inn_id.clone()))
            .unwrap();

        game.party.add_member(party_a).unwrap();
        game.party.add_member(party_b).unwrap();

        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: inn_id,
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<InnDismissCharacter>>()
            .write(InnDismissCharacter { party_index: 0 });
        app.update();

        {
            let global = app.world().resource::<GlobalState>();
            assert_eq!(global.0.party.members.len(), 1);
            assert_eq!(global.0.party.members[0].name, "PartyB");
        }

        app.world_mut()
            .resource_mut::<Messages<InnRecruitCharacter>>()
            .write(InnRecruitCharacter { roster_index: 2 });
        app.update();

        let global = app.world().resource::<GlobalState>();
        assert_eq!(global.0.party.members.len(), 2);
        assert_eq!(global.0.party.members[0].name, "PartyB");
        assert_eq!(global.0.party.members[1].name, "RosterC");
    }

    #[test]
    fn test_swap_button_visible_after_mouse_party_select() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        app.add_message::<SelectPartyMember>();
        app.add_message::<SelectRosterMember>();
        app.init_resource::<InnNavigationState>();
        app.add_systems(Update, inn_selection_system);

        let mut game = GameState::new();
        game.party
            .add_member(Character::new(
                "PartyHero".to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            ))
            .unwrap();

        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: "test_inn".to_string(),
            selected_party_slot: None,
            selected_roster_slot: None,
        });

        app.insert_resource(GlobalState(game));

        app.world_mut()
            .resource_mut::<Messages<SelectPartyMember>>()
            .write(SelectPartyMember { party_index: 0 });
        app.update();

        let nav = app.world().resource::<InnNavigationState>();
        assert_eq!(nav.selected_party_index, Some(0));

        let global = app.world().resource::<GlobalState>();
        if let GameMode::InnManagement(state) = &global.0.mode {
            assert_eq!(state.selected_party_slot, Some(0));
        } else {
            panic!("Expected InnManagement mode");
        }
    }

    #[test]
    fn test_tab_cycle_focus_and_exit_activation() {
        // Arrange: Create app and register only the systems/resources needed to test
        // the input -> selection -> action flow (avoid any Egui/plugin render
        // dependencies during the unit test).
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        // Register messages used by inn systems (normally provided by InnUiPlugin)
        app.add_message::<InnRecruitCharacter>();
        app.add_message::<InnDismissCharacter>();
        app.add_message::<InnSwapCharacters>();
        app.add_message::<ExitInn>();
        app.add_message::<SelectPartyMember>();
        app.add_message::<SelectRosterMember>();

        // Initialize navigation state resource and keyboard input resource
        app.init_resource::<InnNavigationState>();
        app.insert_resource(ButtonInput::<KeyCode>::default());

        // Install only the input -> selection -> action systems (no UI/Egui)
        app.add_systems(
            Update,
            (inn_input_system, inn_selection_system, inn_action_system).chain(),
        );

        // Set GameState into InnManagement mode
        let mut game = GameState::new();
        // Add a member so party_count > 0
        game.party
            .add_member(Character::new(
                "Hero".to_string(),
                "human".to_string(),
                "knight".to_string(),
                crate::domain::character::Sex::Male,
                crate::domain::character::Alignment::Good,
            ))
            .unwrap();

        // Add a roster member at this inn
        game.roster
            .add_character(
                Character::new(
                    "RosterChar".to_string(),
                    "elf".to_string(),
                    "mage".to_string(),
                    crate::domain::character::Sex::Female,
                    crate::domain::character::Alignment::Neutral,
                ),
                CharacterLocation::AtInn("test_inn".to_string()),
            )
            .unwrap();

        game.mode = GameMode::InnManagement(InnManagementState {
            current_inn_id: "test_inn".to_string(),
            selected_party_slot: None,
            selected_roster_slot: None,
        });
        app.insert_resource(GlobalState(game));

        // Ensure navigation state starts in roster focus (default)
        assert!(!app.world().resource::<InnNavigationState>().focus_on_party);
        assert!(!app.world().resource::<InnNavigationState>().focus_on_exit);

        // Press Tab once -> should move to Exit (roster -> exit)
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.press(KeyCode::Tab);
        }
        app.update();
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.clear();
            keyboard.release(KeyCode::Tab);
        }

        let nav = app.world().resource::<InnNavigationState>();
        assert!(nav.focus_on_exit, "Tab should move focus to Exit");

        // Tab again -> should move to Party (exit -> party)
        // And should automatically select the first party member (index 0)
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.press(KeyCode::Tab);
        }
        app.update();
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.clear();
            keyboard.release(KeyCode::Tab);
        }

        let nav = app.world().resource::<InnNavigationState>();
        assert!(nav.focus_on_party, "Tab should move focus to Party");
        assert_eq!(
            nav.selected_party_index,
            Some(0),
            "First party member should be auto-selected"
        );

        // Tab again -> should move to Roster (party -> roster)
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.press(KeyCode::Tab);
        }
        app.update();
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.clear();
            keyboard.release(KeyCode::Tab);
        }

        let nav = app.world().resource::<InnNavigationState>();
        assert!(!nav.focus_on_party, "Should move away from Party");
        assert!(!nav.focus_on_exit, "Should not be on Exit");
        assert_eq!(
            nav.selected_roster_index,
            Some(0),
            "First roster member should be auto-selected"
        );

        // Tab again -> should move to Exit (roster -> exit)
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.press(KeyCode::Tab);
        }
        app.update();
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.clear();
            keyboard.release(KeyCode::Tab);
        }

        let nav = app.world().resource::<InnNavigationState>();
        assert!(nav.focus_on_exit, "Should move back to Exit");

        // Press Enter -> should write Exit and cause mode to become Exploration
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.press(KeyCode::Enter);
        }
        app.update();
        {
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.clear();
            keyboard.release(KeyCode::Enter);
        }

        let global = app.world().resource::<GlobalState>();
        assert!(matches!(global.0.mode, GameMode::Exploration));
    }

    #[test]
    fn test_inn_dismiss_and_recruit_gates() {
        assert_eq!(
            inn_dismiss_gate(0),
            Err("Cannot dismiss the last party member")
        );
        assert_eq!(
            inn_dismiss_gate(1),
            Err("Cannot dismiss the last party member")
        );
        assert!(inn_dismiss_gate(2).is_ok());

        assert!(inn_recruit_gate(0).is_ok());
        assert!(inn_recruit_gate(PARTY_MAX_SIZE - 1).is_ok());
        assert_eq!(inn_recruit_gate(PARTY_MAX_SIZE), Err("Party is full (6/6)"));
    }

    #[test]
    fn test_inn_plugin_selection_persists_across_two_frames_without_double_toggle() {
        use crate::application::GameState;
        use crate::domain::character::{Alignment, Character, Sex};
        use crate::sdk::database::ContentDatabase;

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, InnUiPlugin));
        app.init_resource::<ButtonInput<KeyCode>>();
        app.insert_resource(GameContent::new(ContentDatabase::new()));

        let mut gs = GameState::new();
        gs.party.members.push(Character::new(
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        ));
        gs.mode = GameMode::InnManagement(crate::application::InnManagementState::new(
            "town_1".to_string(),
        ));
        app.insert_resource(GlobalState(gs));

        // Emit a single SelectPartyMember (as mouse click or keyboard Enter does).
        app.world_mut()
            .resource_mut::<Messages<SelectPartyMember>>()
            .write(SelectPartyMember { party_index: 0 });

        // Frame 1 & Frame 2: selection must remain Some(0) and NOT toggle back off!
        app.update();
        app.update();

        let gs = app.world().resource::<GlobalState>();
        if let GameMode::InnManagement(ref st) = gs.0.mode {
            assert_eq!(
                st.selected_party_slot,
                Some(0),
                "selection must persist across frames without double-toggle"
            );
        } else {
            panic!("expected InnManagement mode");
        }
    }
}
