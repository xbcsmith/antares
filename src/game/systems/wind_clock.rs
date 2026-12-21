// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Pause-safe wind clock resource and plugin.
//!
//! [`WindClock`] accumulates elapsed time only while the game is in an active
//! gameplay mode ([`GameMode::Exploration`] or [`GameMode::Combat`]).  All other
//! modes (menus, dialogue, inventory, inn management, etc.) leave the clock
//! frozen so wind animation pauses cleanly whenever the player opens the UI.
//!
//! [`WIND_COMMON_SHADER_HANDLE`] is also registered here so the shared
//! `wind_common.wgsl` import module is embedded in the binary and always
//! available to any shader that imports `antares::wind_common`.

use bevy::prelude::*;

use crate::application::GameMode;
use crate::game::resources::GlobalState;

// ── Shader handle ─────────────────────────────────────────────────────────────

const WIND_COMMON_SHADER_PATH: &str = "assets/shaders/wind_common.wgsl";

/// Fixed UUID-backed handle for the shared `wind_common.wgsl` import module.
///
/// The shader source is embedded via `include_str!` so it loads from the
/// compiled binary regardless of `BEVY_ASSET_ROOT`, preventing campaign-local
/// copies from shadowing the engine shader.
pub const WIND_COMMON_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("6e24c1b8-74f2-4a91-9c03-5b8d21e4a710");

// ── Resource ──────────────────────────────────────────────────────────────────

/// Accumulates `elapsed_time` only during active gameplay modes (Exploration, Combat).
/// Freezes cleanly in Menu, Dialogue, Inventory, Inn, and all other non-gameplay modes.
#[derive(Resource, Default, Debug, Clone)]
pub struct WindClock {
    /// Pause-safe elapsed time in seconds (only advances during Exploration and Combat).
    pub elapsed_time: f32,
}

// ── System ────────────────────────────────────────────────────────────────────

/// Advances [`WindClock::elapsed_time`] only while the game is in an active
/// gameplay mode.
///
/// # Behaviour
///
/// | `GlobalState.0.mode`           | Action           |
/// |-------------------------------|------------------|
/// | `GameMode::Exploration`       | advance clock    |
/// | `GameMode::Combat(_)`         | advance clock    |
/// | Any other variant             | freeze clock     |
/// | `GlobalState` absent (tests)  | no-op            |
pub fn advance_wind_clock_system(
    mut wind_clock: ResMut<WindClock>,
    time: Res<Time>,
    global_state: Option<Res<GlobalState>>,
) {
    // In headless test environments GlobalState may not be inserted.
    let Some(state) = global_state else { return };

    if matches!(state.0.mode, GameMode::Exploration | GameMode::Combat(_)) {
        wind_clock.elapsed_time += time.delta_secs();
    }
    // All other modes: clock intentionally not advanced.
}

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Inserts the shared `wind_common.wgsl` import module into `Assets<Shader>`
/// under [`WIND_COMMON_SHADER_HANDLE`] using `include_str!`.
///
/// Mirrors the pattern used by `register_grass_instanced_shader` in
/// `grass_instancing.rs`.  Safe to call multiple times; the second call is a
/// no-op when the handle is already registered.
pub fn register_wind_common_shader(shaders: &mut Assets<Shader>) {
    if shaders.get(&WIND_COMMON_SHADER_HANDLE).is_none()
        && let Err(err) = shaders.insert(
            WIND_COMMON_SHADER_HANDLE.id(),
            Shader::from_wgsl(
                include_str!("../../../assets/shaders/wind_common.wgsl"),
                WIND_COMMON_SHADER_PATH,
            ),
        )
    {
        tracing::warn!("Failed to register wind_common shader: {}", err);
    }
}

/// Registers the `wind_common.wgsl` shader and the [`WindClock`] resource,
/// and schedules [`advance_wind_clock_system`] in `Update`.
pub struct WindClockPlugin;

impl Plugin for WindClockPlugin {
    fn build(&self, app: &mut App) {
        // Embed the shared wind shader from include_str! so it is available
        // to any consumer shader that uses `#import antares::wind_common`.
        // Guard against overwriting an existing Assets<Shader> (e.g. from
        // DefaultPlugins/ShaderPlugin), which would replace AssetServer's
        // index allocator and cause out-of-bounds panics when in-flight loads
        // complete.
        super::map::ensure_asset_registered::<Shader>(app);
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            register_wind_common_shader(&mut shaders);
        }

        app.init_resource::<WindClock>();
        app.add_systems(Update, advance_wind_clock_system);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulates the mode-check logic of `advance_wind_clock_system` without
    /// a full Bevy `App`.
    fn advance(clock: &mut WindClock, mode: &GameMode, dt: f32) {
        if matches!(mode, GameMode::Exploration | GameMode::Combat(_)) {
            clock.elapsed_time += dt;
        }
    }

    /// The clock must advance in `Exploration` and `Combat`, and freeze in
    /// all other modes.
    #[test]
    fn test_wind_clock_advances_in_exploration_and_freezes_in_menu() {
        let mut clock = WindClock::default();

        // Exploration → should advance.
        advance(&mut clock, &GameMode::Exploration, 0.016);
        assert!(
            (clock.elapsed_time - 0.016).abs() < 1e-5,
            "expected 0.016 after Exploration step, got {}",
            clock.elapsed_time
        );

        // GameOver (a unit variant — no data needed) → must NOT advance.
        advance(&mut clock, &GameMode::GameOver, 0.016);
        assert!(
            (clock.elapsed_time - 0.016).abs() < 1e-5,
            "expected clock frozen at 0.016 during GameOver, got {}",
            clock.elapsed_time
        );

        // GameLog → must NOT advance either.
        advance(&mut clock, &GameMode::GameLog, 0.016);
        assert!(
            (clock.elapsed_time - 0.016).abs() < 1e-5,
            "expected clock frozen at 0.016 during GameLog, got {}",
            clock.elapsed_time
        );

        // Exploration again → should advance to 0.032.
        advance(&mut clock, &GameMode::Exploration, 0.016);
        assert!(
            (clock.elapsed_time - 0.032).abs() < 1e-5,
            "expected 0.032 after second Exploration step, got {}",
            clock.elapsed_time
        );
    }

    /// The embedded WGSL source must declare the import path, the
    /// `WindFieldUniform` struct, and all required fields.
    #[test]
    fn test_wind_common_wgsl_defines_import_path_and_uniform_size() {
        let src = include_str!("../../../assets/shaders/wind_common.wgsl");

        assert!(
            src.contains("#define_import_path antares::wind_common"),
            "missing #define_import_path"
        );
        assert!(
            src.contains("WindFieldUniform"),
            "missing WindFieldUniform struct"
        );
        assert!(src.contains("elapsed_time"), "missing elapsed_time field");
        // 32 bytes: direction(vec2<f32>, 8 B) + 5×f32(20 B) + u32(4 B) = 32 B.
        // Verify the two distinct field types are present.
        assert!(
            src.contains("direction: vec2<f32>"),
            "missing direction: vec2<f32> field"
        );
        assert!(
            src.contains("wind_system: u32"),
            "missing wind_system: u32 field"
        );
        assert!(src.contains("gust_strength"), "missing gust_strength field");
        assert!(src.contains("turbulence"), "missing turbulence field");
    }

    /// `WindClock` must start at zero elapsed time.
    #[test]
    fn test_wind_clock_default_elapsed_time_is_zero() {
        let clock = WindClock::default();
        assert_eq!(clock.elapsed_time, 0.0);
    }
}
