// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Pure helper for toggling the in-game menu state.

use crate::application::menu::{MenuState, MenuType};
use crate::application::{GameMode, GameState};
use bevy::prelude::info;

/// Toggle the in-game menu.
///
/// If the current mode is `GameMode::Menu`, this closes the menu and restores
/// the previously suspended mode — except when inside the initial campaign
/// start screen flow, where Escape returns from submenus back to
/// [`MenuType::StartScreen`] and is a no-op on [`MenuType::StartScreen`]
/// itself. Otherwise, this opens the menu and records the current mode as the
/// resume target.
///
/// This helper intentionally ignores movement cooldown and input-routing rules
/// so callers can prioritize menu toggling independently of movement handling.
///
/// # Arguments
///
/// * `game_state` - Mutable game state whose mode will be toggled
///
/// # Examples
///
/// ```
/// use antares::application::{GameMode, GameState};
/// use antares::game::systems::input::toggle_menu_state;
///
/// let mut state = GameState::new();
/// assert!(matches!(state.mode, GameMode::Exploration));
///
/// toggle_menu_state(&mut state);
/// assert!(matches!(state.mode, GameMode::Menu(_)));
///
/// toggle_menu_state(&mut state);
/// assert!(matches!(state.mode, GameMode::Exploration));
/// ```
pub fn toggle_menu_state(game_state: &mut GameState) {
    match &mut game_state.mode {
        GameMode::Menu(menu_state) => {
            if menu_state.is_start_screen_flow() {
                if menu_state.current_submenu != MenuType::StartScreen {
                    info!("Returning to campaign start screen");
                    menu_state.set_submenu(MenuType::StartScreen);
                }
                return;
            }
            let resume_mode = menu_state.get_resume_mode();
            info!("Closing menu, resuming to: {:?}", resume_mode);
            game_state.mode = resume_mode;
        }
        current_mode => {
            let prev = current_mode.clone();
            info!("Opening menu from: {:?}", prev);
            let menu_state = MenuState::new(prev);
            game_state.mode = GameMode::Menu(menu_state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_toggle_menu_state_from_exploration_and_back() {
        let mut state = GameState::new();
        assert!(matches!(state.mode, GameMode::Exploration));

        toggle_menu_state(&mut state);
        assert!(matches!(state.mode, GameMode::Menu(_)));

        toggle_menu_state(&mut state);
        assert!(matches!(state.mode, GameMode::Exploration));
    }

    #[test]
    fn test_toggle_menu_state_preserves_previous_mode() {
        let mut state = GameState::new();

        toggle_menu_state(&mut state);

        if let GameMode::Menu(menu_state) = &state.mode {
            assert!(matches!(
                menu_state.get_resume_mode(),
                GameMode::Exploration
            ));
        } else {
            panic!("Expected to be in Menu mode after toggle");
        }
    }

    #[test]
    fn test_toggle_menu_state_from_automap_and_back() {
        let mut state = GameState::new();
        state.mode = GameMode::Automap;

        toggle_menu_state(&mut state);

        if let GameMode::Menu(menu_state) = &state.mode {
            assert!(matches!(menu_state.get_resume_mode(), GameMode::Automap));
        } else {
            panic!("Expected to be in Menu mode after opening from Automap");
        }

        toggle_menu_state(&mut state);
        assert!(matches!(state.mode, GameMode::Automap));
    }

    #[test]
    fn test_toggle_menu_state_in_start_screen_flow() {
        let mut state = GameState::new();
        state.enter_start_screen();

        // Escape on StartScreen itself is a no-op (does not drop into Exploration).
        toggle_menu_state(&mut state);
        assert!(matches!(
            state.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.from_start_screen
        ));

        // Escape on SaveLoad opened from StartScreen returns to StartScreen.
        if let GameMode::Menu(ref mut ms) = state.mode {
            ms.set_submenu(MenuType::SaveLoad);
        }
        toggle_menu_state(&mut state);
        assert!(matches!(
            state.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.from_start_screen
        ));
    }
}
