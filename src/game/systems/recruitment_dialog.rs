// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Recruitment dialog UI when encountering recruitable NPCs on maps.
//!
//! Displays a centered egui modal prompting the player to add the encountered
//! character to the party (or send them to the nearest inn when the party is
//! full). Supports both mouse clicks and keyboard (`Enter` accept, `Esc`
//! decline) via [`recruitment_dialog_input_system`] in `Update`.

use crate::application::resources::GameContent;
use crate::application::{GameMode, RecruitResult};
use crate::game::resources::GlobalState;
use crate::game::systems::input::GlobalInputSet;
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPostUpdateSet, EguiPrimaryContextPass};

/// Plugin that handles recruitment dialog UI when encountering NPCs on maps.
///
/// # Examples
///
/// ```no_run
/// use bevy::prelude::*;
/// use antares::game::systems::recruitment_dialog::RecruitmentDialogPlugin;
///
/// let mut app = App::new();
/// app.add_plugins(RecruitmentDialogPlugin);
/// ```
pub struct RecruitmentDialogPlugin;

impl Plugin for RecruitmentDialogPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<RecruitmentDialogMessage>()
            .add_message::<RecruitmentResponseMessage>()
            .init_resource::<RecruitmentDialogState>()
            .add_systems(
                Update,
                recruitment_dialog_input_system.before(GlobalInputSet::GlobalToggles),
            )
            .add_systems(EguiPrimaryContextPass, show_recruitment_dialog)
            .add_systems(
                PostUpdate,
                process_recruitment_responses.after(EguiPostUpdateSet::EndPass),
            );
    }
}

/// Active recruitment dialog state shared between keyboard input and egui UI.
///
/// # Examples
///
/// ```
/// use antares::game::systems::recruitment_dialog::RecruitmentDialogState;
///
/// let state = RecruitmentDialogState::default();
/// assert!(state.active.is_none());
/// ```
#[derive(Resource, Default, Debug, Clone)]
pub struct RecruitmentDialogState {
    /// Currently displayed recruitment encounter, if any.
    pub active: Option<RecruitmentDialogMessage>,
}

/// Message to trigger recruitment dialog display.
///
/// # Examples
///
/// ```
/// use antares::game::systems::recruitment_dialog::RecruitmentDialogMessage;
///
/// let msg = RecruitmentDialogMessage {
///     character_id: "gareth".to_string(),
///     character_name: "Gareth".to_string(),
///     character_description: "A veteran knight.".to_string(),
/// };
/// assert_eq!(msg.character_id, "gareth");
/// ```
#[derive(Message, Debug, Clone)]
pub struct RecruitmentDialogMessage {
    /// Character definition ID in the campaign database.
    pub character_id: String,
    /// Character display name shown in the dialog heading.
    pub character_name: String,
    /// Narrative description shown under the character name.
    pub character_description: String,
}

/// Message sent when player responds to a recruitment dialog.
///
/// # Examples
///
/// ```
/// use antares::game::systems::recruitment_dialog::RecruitmentResponseMessage;
///
/// let msg = RecruitmentResponseMessage::Accept("gareth".to_string());
/// assert!(matches!(msg, RecruitmentResponseMessage::Accept(_)));
/// ```
#[derive(Message, Debug, Clone)]
pub enum RecruitmentResponseMessage {
    /// Player accepted recruitment for the given `character_id`.
    Accept(String),
    /// Player declined recruitment for the given `character_id`.
    Decline(String),
}

/// Captures incoming [`RecruitmentDialogMessage`] triggers and handles keyboard
/// shortcuts (`Enter` to accept, `Esc` to decline) before global toggles run.
pub fn recruitment_dialog_input_system(
    mut dialog_messages: MessageReader<RecruitmentDialogMessage>,
    mut dialog_state: ResMut<RecruitmentDialogState>,
    mut keyboard: Option<ResMut<ButtonInput<KeyCode>>>,
    mut response_writer: MessageWriter<RecruitmentResponseMessage>,
    global_state: Option<Res<GlobalState>>,
) {
    for msg in dialog_messages.read() {
        dialog_state.active = Some(msg.clone());
    }

    let Some(dialog) = dialog_state.active.clone() else {
        return;
    };

    if let Some(ref gs) = global_state {
        if !matches!(gs.0.mode, GameMode::Exploration) {
            return;
        }
    }

    let Some(ref mut kb) = keyboard else {
        return;
    };

    if kb.just_pressed(KeyCode::Escape) {
        kb.clear_just_pressed(KeyCode::Escape);
        response_writer.write(RecruitmentResponseMessage::Decline(dialog.character_id));
        dialog_state.active = None;
    } else if kb.just_pressed(KeyCode::Enter) {
        kb.clear_just_pressed(KeyCode::Enter);
        response_writer.write(RecruitmentResponseMessage::Accept(dialog.character_id));
        dialog_state.active = None;
    }
}

/// System that displays the recruitment dialog UI in [`EguiPrimaryContextPass`].
fn show_recruitment_dialog(
    mut contexts: Option<EguiContexts>,
    mut dialog_state: ResMut<RecruitmentDialogState>,
    mut response_writer: MessageWriter<RecruitmentResponseMessage>,
    global_state: Res<GlobalState>,
) {
    // Only show dialog if we have an active one
    let Some(dialog) = dialog_state.active.clone() else {
        return;
    };

    // Only show in exploration mode
    if !matches!(global_state.0.mode, GameMode::Exploration) {
        return;
    }

    let Some(ref mut contexts) = contexts else {
        return;
    };

    let ctx = match contexts.ctx_mut() {
        Ok(ctx) => ctx,
        Err(_) => return,
    };

    egui::Window::new("Character Encounter")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                // Character name
                ui.label(
                    egui::RichText::new(&dialog.character_name)
                        .size(20.0)
                        .strong(),
                );

                ui.add_space(5.0);

                // Character description
                ui.label(&dialog.character_description);

                ui.add_space(10.0);

                // Check if party is full
                let party_full =
                    global_state.0.party.size() >= crate::domain::character::Party::MAX_MEMBERS;

                if party_full {
                    ui.label(
                        egui::RichText::new("Your party is full!").color(egui::Color32::YELLOW),
                    );

                    if let Some(inn_id) = global_state.0.find_nearest_inn() {
                        ui.label(format!(
                            "{} can meet you at the inn in town {}.",
                            dialog.character_name, inn_id
                        ));
                    }

                    ui.add_space(10.0);
                }

                // Recruitment prompt
                ui.label(
                    egui::RichText::new("Will you join our party?")
                        .italics()
                        .size(16.0),
                );

                ui.add_space(15.0);

                // Action buttons
                ui.horizontal(|ui| {
                    let (accept_label, accept_tip) = if party_full {
                        (
                            "Send to inn",
                            "Party is full; send this character to wait at the nearest inn.",
                        )
                    } else {
                        ("Yes, join us!", "Add this character to the active party.")
                    };

                    if ui.button(accept_label).on_hover_text(accept_tip).clicked() {
                        response_writer.write(RecruitmentResponseMessage::Accept(
                            dialog.character_id.clone(),
                        ));
                        dialog_state.active = None;
                    }

                    if ui
                        .button("Not now")
                        .on_hover_text("Leave this character here for later.")
                        .clicked()
                    {
                        response_writer.write(RecruitmentResponseMessage::Decline(
                            dialog.character_id.clone(),
                        ));
                        dialog_state.active = None;
                    }
                });
            });
        });
}

/// System that processes recruitment responses and updates game state
fn process_recruitment_responses(
    mut response_messages: MessageReader<RecruitmentResponseMessage>,
    mut global_state: ResMut<GlobalState>,
    content: Res<GameContent>,
    mut despawn_writer: MessageWriter<crate::game::systems::map::DespawnRecruitableVisual>,
) {
    for response in response_messages.read() {
        match response {
            RecruitmentResponseMessage::Accept(character_id) => {
                match global_state.0.recruit_from_map(character_id, content.db()) {
                    Ok(RecruitResult::AddedToParty) => {
                        info!("Character '{}' joined the party", character_id);
                        remove_recruitment_event_and_despawn(
                            &mut global_state.0,
                            character_id,
                            &mut despawn_writer,
                        );
                    }
                    Ok(RecruitResult::SentToInn(inn_id)) => {
                        info!(
                            "Character '{}' sent to inn {} (party full)",
                            character_id, inn_id
                        );
                        remove_recruitment_event_and_despawn(
                            &mut global_state.0,
                            character_id,
                            &mut despawn_writer,
                        );
                    }
                    Ok(RecruitResult::Declined) => {
                        // This shouldn't happen from Accept response
                        warn!("Unexpected Declined result from recruitment");
                    }
                    Err(e) => {
                        error!("Failed to recruit character '{}': {}", character_id, e);
                    }
                }
            }
            RecruitmentResponseMessage::Decline(character_id) => {
                info!("Player declined to recruit character '{}'", character_id);
                // Don't mark as encountered - player can return later
            }
        }
    }
}

/// Removes the recruitment event for a character from the current map and emits a despawn message.
///
/// Scans the current map's events to find a `RecruitableCharacter` event matching the
/// given `character_id`, removes it, and writes a [`DespawnRecruitableVisual`] message
/// so the 3D mesh is cleaned up.
fn remove_recruitment_event_and_despawn(
    game_state: &mut crate::application::GameState,
    character_id: &str,
    despawn_writer: &mut MessageWriter<crate::game::systems::map::DespawnRecruitableVisual>,
) {
    use crate::domain::world::MapEvent;
    if let Some(current_map) = game_state.world.get_current_map_mut() {
        let map_id = current_map.id;
        // Scan events to find the matching RecruitableCharacter
        let position = current_map.events.iter().find_map(|(pos, event)| {
            if let MapEvent::RecruitableCharacter {
                character_id: cid, ..
            } = event
            {
                if cid == character_id {
                    return Some(*pos);
                }
            }
            None
        });
        if let Some(pos) = position {
            if current_map.remove_event(pos).is_some() {
                info!(
                    "Removed recruitment event for '{}' at {:?}",
                    character_id, pos
                );
                despawn_writer.write(crate::game::systems::map::DespawnRecruitableVisual {
                    map_id,
                    position: pos,
                    character_id: character_id.to_string(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::GameState;
    use crate::domain::character::{Alignment, Character, CharacterLocation, Sex};
    use crate::domain::character_definition::CharacterDefinition;
    use crate::sdk::database::ContentDatabase;

    fn create_test_character_def() -> CharacterDefinition {
        CharacterDefinition::new(
            "test_npc".to_string(),
            "Test NPC".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        )
    }

    fn create_test_content_db() -> ContentDatabase {
        let mut db = ContentDatabase::new();

        // Add test character definition
        let char_def = create_test_character_def();
        db.characters.add_character(char_def).unwrap();

        // Add minimal race and class data
        db.races = crate::domain::races::RaceDatabase::load_from_string(
            r#"[
            (
                id: "human",
                name: "Human",
                stat_modifiers: (might: 0, intellect: 0, personality: 0, endurance: 0, speed: 0, accuracy: 0, luck: 0),
                description: "Test human",
            ),
        ]"#,
        )
        .unwrap();

        db.classes = crate::domain::classes::ClassDatabase::load_from_string(
            r#"[
            (
                id: "knight",
                name: "Knight",
                description: "Test knight",
                hp_die: (count: 1, sides: 10, bonus: 0),
                spell_school: None,
                is_pure_caster: false,
                spell_stat: None,
                special_abilities: [],
                starting_weapon_id: None,
                starting_armor_id: None,
                hp_per_level: 10,
                sp_per_level: 0,
                base_thac0: 10,
                thac0_per_level: 1,
                stat_modifiers: (might: 2, intellect: 0, personality: 0, endurance: 2, speed: 0, accuracy: 0, luck: 0),
                usable_items: All,
                usable_armor: All,
                usable_weapons: All,
                learnable_spell_levels: None,
            ),
        ]"#,
        )
        .unwrap();

        db
    }

    #[test]
    fn test_recruit_from_map_adds_to_party_when_space_available() {
        let mut state = GameState::new();
        let content_db = create_test_content_db();

        // Party has room (0/6)
        assert_eq!(state.party.size(), 0);

        let result = state.recruit_from_map("test_npc", &content_db).unwrap();

        assert_eq!(result, RecruitResult::AddedToParty);
        assert_eq!(state.party.size(), 1);
        assert_eq!(state.roster.characters.len(), 1);
        assert!(state.encountered_characters.contains("test_npc"));
    }

    #[test]
    fn test_recruit_from_map_sends_to_inn_when_party_full() {
        let mut state = GameState::new();
        let content_db = create_test_content_db();

        // Fill the party to max capacity
        for i in 0..crate::domain::character::Party::MAX_MEMBERS {
            let char = Character::new(
                format!("Hero{}", i),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            state.party.add_member(char.clone()).unwrap();
            state
                .roster
                .add_character(char, CharacterLocation::InParty)
                .unwrap();
        }

        assert_eq!(
            state.party.size(),
            crate::domain::character::Party::MAX_MEMBERS
        );

        let result = state.recruit_from_map("test_npc", &content_db).unwrap();

        // Should send to inn since party is full
        assert!(matches!(result, RecruitResult::SentToInn(_)));
        assert_eq!(
            state.party.size(),
            crate::domain::character::Party::MAX_MEMBERS
        ); // Party size unchanged
        assert_eq!(state.roster.characters.len(), 7); // Roster has original 6 + new character
        assert!(state.encountered_characters.contains("test_npc"));
    }

    #[test]
    fn test_recruit_from_map_prevents_duplicate_recruitment() {
        let mut state = GameState::new();
        let content_db = create_test_content_db();

        // First recruitment succeeds
        let result1 = state.recruit_from_map("test_npc", &content_db);
        assert!(result1.is_ok());

        // Second recruitment fails - already encountered
        let result2 = state.recruit_from_map("test_npc", &content_db);
        assert!(result2.is_err());
        assert!(matches!(
            result2,
            Err(crate::application::RecruitmentError::AlreadyEncountered(_))
        ));
    }

    #[test]
    fn test_recruit_from_map_character_not_found() {
        let mut state = GameState::new();
        let content_db = create_test_content_db();

        let result = state.recruit_from_map("nonexistent_npc", &content_db);

        assert!(result.is_err());
        assert!(matches!(
            result,
            Err(crate::application::RecruitmentError::CharacterNotFound(_))
        ));
    }

    #[test]
    fn test_find_nearest_inn_returns_campaign_starting_inn() {
        // Without campaign - returns None
        let state = GameState::new();
        assert_eq!(state.find_nearest_inn(), None);

        // With campaign - would return starting_inn
        // (tested in integration tests with actual campaign data)
    }

    #[test]
    fn test_encountered_characters_tracking() {
        let mut state = GameState::new();
        let content_db = create_test_content_db();

        assert!(state.encountered_characters.is_empty());

        state.recruit_from_map("test_npc", &content_db).unwrap();

        assert_eq!(state.encountered_characters.len(), 1);
        assert!(state.encountered_characters.contains("test_npc"));
    }

    #[test]
    fn test_recruitment_dialog_message_creation() {
        let msg = RecruitmentDialogMessage {
            character_id: "npc_gareth".to_string(),
            character_name: "Old Gareth".to_string(),
            character_description: "A grizzled dwarf veteran".to_string(),
        };

        assert_eq!(msg.character_id, "npc_gareth");
        assert_eq!(msg.character_name, "Old Gareth");
    }

    #[test]
    fn test_recruitment_response_accept() {
        let response = RecruitmentResponseMessage::Accept("npc_test".to_string());

        match response {
            RecruitmentResponseMessage::Accept(id) => {
                assert_eq!(id, "npc_test");
            }
            _ => panic!("Expected Accept variant"),
        }
    }

    #[test]
    fn test_recruitment_response_decline() {
        let response = RecruitmentResponseMessage::Decline("npc_test".to_string());

        match response {
            RecruitmentResponseMessage::Decline(id) => {
                assert_eq!(id, "npc_test");
            }
            _ => panic!("Expected Decline variant"),
        }
    }

    #[test]
    fn test_recruitment_dialog_escape_declines_and_clears_active_dialog() {
        use crate::application::GameState;
        use crate::sdk::database::ContentDatabase;

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, RecruitmentDialogPlugin));
        app.insert_resource(GlobalState(GameState::new()));
        app.insert_resource(GameContent::new(ContentDatabase::new()));
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_message::<crate::game::systems::map::DespawnRecruitableVisual>();

        app.world_mut().write_message(RecruitmentDialogMessage {
            character_id: "npc_gareth".to_string(),
            character_name: "Gareth".to_string(),
            character_description: "A knight.".to_string(),
        });
        app.update();
        assert!(app
            .world()
            .resource::<RecruitmentDialogState>()
            .active
            .is_some());

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert!(
            app.world()
                .resource::<RecruitmentDialogState>()
                .active
                .is_none(),
            "Esc must dismiss active recruitment dialog"
        );
    }
}
