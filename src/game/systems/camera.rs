// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Camera System
//!
//! Provides camera setup and update logic for the game, supporting multiple camera modes
//! and configuration-driven behavior.
//!
//! # Camera Modes
//!
//! - **FirstPerson**: Classic Might and Magic 1 style first-person view
//! - **Tactical**: Overhead orthographic top-down view for tactical RPG play
//! - **Isometric**: Classic 45° / ~35° elevation perspective view
//!
//! # Configuration
//!
//! Camera behavior is driven by `CameraConfig` loaded from campaign configuration.
//! See [`CameraConfigResource`] for available settings.

use crate::domain::types::Direction;
use crate::game::resources::GlobalState;
use crate::game::systems::terrain_height::TerrainHeightField;
use crate::sdk::game_config::{CameraConfig, CameraMode};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;

/// Camera plugin that sets up and manages the game camera
///
/// This plugin must be initialized with a [`CameraConfig`] that controls
/// camera behavior, field of view, clipping planes, and lighting.
pub struct CameraPlugin {
    /// Camera configuration from campaign
    pub config: CameraConfig,
}

impl CameraPlugin {
    /// Create a new camera plugin with the given configuration
    ///
    /// # Arguments
    ///
    /// * `config` - Camera configuration from campaign
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::camera::CameraPlugin;
    /// use antares::sdk::game_config::CameraConfig;
    ///
    /// let config = CameraConfig::default();
    /// let plugin = CameraPlugin::new(config);
    /// ```
    pub fn new(config: CameraConfig) -> Self {
        Self { config }
    }
}

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        // Insert camera configuration as a resource
        app.insert_resource(CameraConfigResource(self.config.clone()));

        app.add_systems(Startup, setup_camera)
            .add_systems(Update, update_camera);
    }
}

/// Bevy resource wrapping camera configuration
///
/// This resource is inserted by [`CameraPlugin`] and used by camera systems
/// to control camera behavior.
#[derive(Resource, Clone)]
pub struct CameraConfigResource(pub CameraConfig);

/// Marker component for the main game camera
#[derive(Component)]
pub struct MainCamera;

/// Marker component for the main game light source
#[derive(Component)]
pub struct MainLight;

/// Sets up the camera and lighting based on configuration
///
/// Creates a 3D camera at the appropriate position and a point light source.
/// The camera mode determines the initial setup behavior.
fn setup_camera(mut commands: Commands, config: Res<CameraConfigResource>) {
    let camera_config = &config.0;

    debug!(
        "Setting up camera: mode={:?}, eye_height={}, fov={}",
        camera_config.mode, camera_config.eye_height, camera_config.fov
    );

    // Setup camera based on mode
    match camera_config.mode {
        CameraMode::FirstPerson => {
            setup_first_person_camera(&mut commands, camera_config);
        }
        CameraMode::Tactical => {
            setup_tactical_camera(&mut commands, camera_config);
        }
        CameraMode::Isometric => {
            setup_isometric_camera(&mut commands, camera_config);
        }
    }

    // Add a light source - positioned above to illuminate dungeon walls
    // Bevy 0.17 uses lumen-based physically-based rendering
    debug!(
        "Adding point light at (0, {}, 0) with intensity {} lumens, range {}, shadows={}",
        camera_config.light_height,
        camera_config.light_intensity,
        camera_config.light_range,
        camera_config.shadows_enabled
    );

    commands.spawn((
        PointLight {
            intensity: camera_config.light_intensity,
            shadow_maps_enabled: camera_config.shadows_enabled,
            range: camera_config.light_range,
            ..default()
        },
        Transform::from_xyz(0.0, camera_config.light_height, 0.0),
        MainLight,
    ));

    debug!("Camera setup complete");
}

/// Sets up a first-person camera (Might and Magic 1 style)
///
/// Camera is positioned at party location at eye level, looking in the facing direction.
fn setup_first_person_camera(commands: &mut Commands, config: &CameraConfig) {
    // First-person view like Might and Magic 1:
    // - Camera at party position at eye level (configurable)
    // - Looking straight ahead in facing direction
    // - No offset - camera IS the party's viewpoint
    // - FOV and clipping planes are configurable

    let projection = Projection::Perspective(PerspectiveProjection {
        fov: config.fov.to_radians(),
        near: config.near_clip,
        far: config.far_clip,
        ..default()
    });

    commands.spawn((
        Camera3d::default(),
        projection,
        Tonemapping::None,
        Transform::from_xyz(0.0, config.eye_height, 0.0).looking_at(Vec3::NEG_Z, Vec3::Y),
        MainCamera,
    ));
}

/// Sets up a tactical overhead camera
///
/// Camera is positioned above the party looking straight down.
/// Uses orthographic projection for a flat tactical view.
fn setup_tactical_camera(commands: &mut Commands, _config: &CameraConfig) {
    // Overhead tactical view: orthographic projection, looking straight down.
    // The camera is placed directly above tile (0, 0) at startup; it is moved
    // each frame by update_tactical_camera to track the party.
    commands.spawn((
        Camera3d::default(),
        Projection::Orthographic(OrthographicProjection {
            scale: 0.05, // tiles per pixel; smaller = more zoomed in
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_xyz(0.5, 30.0, 0.5).looking_at(Vec3::new(0.5, 0.0, 0.5), Vec3::NEG_Z),
        MainCamera,
    ));
}

/// Sets up an isometric camera
///
/// Camera is positioned at a 45° azimuth angle and ~35° elevation above the map.
/// Uses perspective projection for depth cues.
fn setup_isometric_camera(commands: &mut Commands, config: &CameraConfig) {
    // Isometric perspective: camera offset at 45° from the front-right,
    // elevated to give a classic isometric RPG view.
    let iso_distance = 20.0_f32;
    let iso_height = 14.0_f32; // ~35° elevation angle
    let iso_lateral = iso_distance; // equal X and Z offset for 45° azimuth

    let projection = Projection::Perspective(PerspectiveProjection {
        fov: config.fov.to_radians(),
        near: config.near_clip,
        far: config.far_clip,
        ..default()
    });

    commands.spawn((
        Camera3d::default(),
        projection,
        Tonemapping::None,
        Transform::from_xyz(iso_lateral, iso_height, iso_lateral).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
    ));
}

/// Updates camera position and rotation based on party state
///
/// Synchronizes camera with party position and facing direction from game state.
/// Supports smooth rotation if enabled in configuration.
fn update_camera(
    time: Res<Time>,
    mut camera_query: Query<&mut Transform, With<MainCamera>>,
    mut light_query: Query<&mut Transform, (With<MainLight>, Without<MainCamera>)>,
    global_state: Res<GlobalState>,
    config: Res<CameraConfigResource>,
    height_field: Option<Res<TerrainHeightField>>,
) {
    let game_state = &global_state.0;
    let party_pos = game_state.world.party_position;
    let party_facing = game_state.world.party_facing;
    let camera_config = &config.0;

    let camera_x = party_pos.x as f32 + 0.5;
    let camera_z = party_pos.y as f32 + 0.5;
    let ground_y = height_field
        .as_deref()
        .map_or(0.0, |hf| hf.sample(camera_x, camera_z));

    if let Ok(mut camera_transform) = camera_query.single_mut() {
        match camera_config.mode {
            CameraMode::FirstPerson => {
                update_first_person_camera(
                    &mut camera_transform,
                    party_pos,
                    party_facing,
                    camera_config,
                    time.delta_secs(),
                    ground_y,
                );
            }
            CameraMode::Tactical => {
                update_tactical_camera(&mut camera_transform, party_pos, camera_config, ground_y);
            }
            CameraMode::Isometric => {
                update_isometric_camera(
                    &mut camera_transform,
                    party_pos,
                    camera_config,
                    time.delta_secs(),
                    ground_y,
                );
            }
        }

        // Update light to follow camera, offset forward along the party's
        // facing direction.  Without this offset the light sits directly above
        // the camera position, which places it *behind* any creature the player
        // is looking at — causing their facing side (and chin area) to fall into
        // the shadow hemisphere.  Pushing the light 2 units forward means
        // encountered creatures are front-lit by the torch rather than back-lit.
        if let Ok(mut light_transform) = light_query.single_mut() {
            let forward_offset = 2.0_f32;
            let (fwd_x, fwd_z) = match party_facing {
                Direction::North => (0.0_f32, -forward_offset),
                Direction::South => (0.0_f32, forward_offset),
                Direction::East => (forward_offset, 0.0_f32),
                Direction::West => (-forward_offset, 0.0_f32),
            };
            light_transform.translation = Vec3::new(
                camera_transform.translation.x + fwd_x,
                ground_y + camera_config.light_height,
                camera_transform.translation.z + fwd_z,
            );
        }
    }
}

/// Updates first-person camera position and rotation
///
/// Positions camera at party location at configured eye height above `ground_y`,
/// facing the party's direction. Optionally applies smooth rotation based on configuration.
fn update_first_person_camera(
    transform: &mut Transform,
    party_pos: crate::domain::types::Position,
    party_facing: Direction,
    config: &CameraConfig,
    delta_time: f32,
    ground_y: f32,
) {
    // First-person camera: positioned AT party location at eye level above terrain
    // Party center position in world space
    // Add 0.5 to center camera in the tile
    let camera_pos = Vec3::new(
        party_pos.x as f32 + 0.5,
        ground_y + config.eye_height,
        party_pos.y as f32 + 0.5,
    );

    // Camera rotation based on party facing direction
    // Looking straight ahead (horizontal) in the facing direction
    // Direction mapping:
    // North (0, -1) -> World -Z -> Y-rotation 0
    // South (0, 1) -> World +Z -> Y-rotation PI
    // East (1, 0) -> World +X -> Y-rotation -PI/2
    // West (-1, 0) -> World -X -> Y-rotation PI/2
    let target_y_rotation = match party_facing {
        Direction::North => 0.0,
        Direction::South => std::f32::consts::PI,
        Direction::East => -std::f32::consts::FRAC_PI_2,
        Direction::West => std::f32::consts::FRAC_PI_2,
    };

    transform.translation = camera_pos;

    // Apply rotation (smooth or instant based on config)
    if config.smooth_rotation {
        // Smooth rotation using configured rotation speed
        let current_rotation = transform.rotation;
        let target_rotation = Quat::from_rotation_y(target_y_rotation);

        // Interpolate rotation
        let max_rotation_delta = config.rotation_speed.to_radians() * delta_time;
        let angle_diff = current_rotation.angle_between(target_rotation);

        if angle_diff > max_rotation_delta {
            // Partial rotation
            let t = max_rotation_delta / angle_diff;
            transform.rotation = current_rotation.slerp(target_rotation, t);
        } else {
            // Snap to target if close enough
            transform.rotation = target_rotation;
        }
    } else {
        // Instant rotation
        transform.rotation = Quat::from_rotation_y(target_y_rotation);
    }
}

/// Updates tactical overhead camera position to follow the party.
///
/// Camera stays directly above the party, looking straight down.
fn update_tactical_camera(
    transform: &mut Transform,
    party_pos: crate::domain::types::Position,
    _config: &CameraConfig,
    ground_y: f32,
) {
    let center_x = party_pos.x as f32 + 0.5;
    let center_z = party_pos.y as f32 + 0.5;
    let height = ground_y + 30.0_f32;
    transform.translation = Vec3::new(center_x, height, center_z);
    // Look straight down, using NEG_Z as the "up" direction so the view
    // faces north (world -Z = map north) when the camera points down.
    transform.look_at(Vec3::new(center_x, ground_y, center_z), Vec3::NEG_Z);
}

/// Updates isometric camera position to follow the party.
///
/// Camera maintains a fixed offset relative to the party while always looking
/// at the party's world position.
fn update_isometric_camera(
    transform: &mut Transform,
    party_pos: crate::domain::types::Position,
    _config: &CameraConfig,
    _delta_time: f32,
    ground_y: f32,
) {
    let center_x = party_pos.x as f32 + 0.5;
    let center_z = party_pos.y as f32 + 0.5;

    let iso_distance = 20.0_f32;
    let iso_height = 14.0_f32;

    // Camera is always at a 45° azimuth (NE diagonal) offset from party
    transform.translation = Vec3::new(
        center_x + iso_distance,
        ground_y + iso_height,
        center_z + iso_distance,
    );
    transform.look_at(Vec3::new(center_x, ground_y, center_z), Vec3::Y);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Position;

    #[test]
    fn test_camera_plugin_creation() {
        let config = CameraConfig::default();
        let plugin = CameraPlugin::new(config.clone());
        assert_eq!(plugin.config.mode, config.mode);
        assert_eq!(plugin.config.eye_height, config.eye_height);
    }

    #[test]
    fn test_camera_config_resource() {
        let config = CameraConfig::default();
        let resource = CameraConfigResource(config.clone());
        assert_eq!(resource.0.fov, config.fov);
        assert_eq!(resource.0.near_clip, config.near_clip);
        assert_eq!(resource.0.far_clip, config.far_clip);
    }

    #[test]
    fn test_first_person_camera_rotation_north() {
        let mut transform = Transform::default();
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 5, y: 5 },
            Direction::North,
            &config,
            0.016,
            0.0,
        );

        // North should have 0 rotation
        assert_eq!(transform.rotation, Quat::from_rotation_y(0.0));
        assert_eq!(transform.translation.x, 5.5);
        assert_eq!(transform.translation.z, 5.5);
        assert_eq!(transform.translation.y, config.eye_height);
    }

    #[test]
    fn test_first_person_camera_rotation_south() {
        let mut transform = Transform::default();
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 3, y: 7 },
            Direction::South,
            &config,
            0.016,
            0.0,
        );

        // South should have PI rotation
        assert_eq!(
            transform.rotation,
            Quat::from_rotation_y(std::f32::consts::PI)
        );
    }

    #[test]
    fn test_first_person_camera_rotation_east() {
        let mut transform = Transform::default();
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 2, y: 2 },
            Direction::East,
            &config,
            0.016,
            0.0,
        );

        // East should have -PI/2 rotation
        assert_eq!(
            transform.rotation,
            Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2)
        );
    }

    #[test]
    fn test_first_person_camera_rotation_west() {
        let mut transform = Transform::default();
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 8, y: 1 },
            Direction::West,
            &config,
            0.016,
            0.0,
        );

        // West should have PI/2 rotation
        assert_eq!(
            transform.rotation,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)
        );
    }

    #[test]
    fn test_camera_position_centering() {
        let mut transform = Transform::default();
        let config = CameraConfig::default();

        update_first_person_camera(
            &mut transform,
            Position { x: 10, y: 20 },
            Direction::North,
            &config,
            0.016,
            0.0,
        );

        // Position should be centered in tile (+0.5)
        assert_eq!(transform.translation.x, 10.5);
        assert_eq!(transform.translation.z, 20.5);
        assert_eq!(transform.translation.y, config.eye_height);
    }

    #[test]
    fn test_smooth_rotation_enabled() {
        let start_rotation = Quat::from_rotation_y(0.0);
        let mut transform = Transform::from_rotation(start_rotation);
        let config = CameraConfig {
            smooth_rotation: true,
            rotation_speed: 90.0, // 90 degrees per second
            ..Default::default()
        };

        let target_rotation = Quat::from_rotation_y(std::f32::consts::PI);

        // Target is South (PI radians), current is North (0)
        // Delta time is 0.1 seconds, so max rotation is 90 * 0.1 = 9 degrees = 0.157 radians
        update_first_person_camera(
            &mut transform,
            Position { x: 0, y: 0 },
            Direction::South,
            &config,
            0.1,
            0.0,
        );

        // Should have rotated partially, not snapped to target
        // Check that rotation has changed from start
        let angle_diff_from_start = start_rotation.angle_between(transform.rotation);
        let angle_diff_from_target = target_rotation.angle_between(transform.rotation);

        // Verify rotation occurred (moved away from start)
        assert!(
            angle_diff_from_start > 0.01,
            "Rotation should have moved from start"
        );
        // Verify we haven't reached target (still some distance from target)
        assert!(
            angle_diff_from_target > 0.01,
            "Rotation should not have reached target yet"
        );
    }

    #[test]
    fn test_smooth_rotation_disabled() {
        let mut transform = Transform::from_rotation(Quat::from_rotation_y(0.0));
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 0, y: 0 },
            Direction::South,
            &config,
            0.1,
            0.0,
        );

        // Should snap immediately to target rotation
        assert_eq!(
            transform.rotation,
            Quat::from_rotation_y(std::f32::consts::PI)
        );
    }

    #[test]
    fn test_camera_eye_height_configuration() {
        let mut transform = Transform::default();
        let config = CameraConfig {
            eye_height: 1.5,
            ..Default::default()
        };

        update_first_person_camera(
            &mut transform,
            Position { x: 0, y: 0 },
            Direction::North,
            &config,
            0.016,
            0.0,
        );

        assert_eq!(transform.translation.y, 1.5);
    }

    #[test]
    fn test_tactical_camera_positions_above_party() {
        let mut transform = Transform::default();
        let config = CameraConfig::default();

        update_tactical_camera(&mut transform, Position { x: 5, y: 3 }, &config, 0.0);

        // Camera should be directly above party tile center
        assert!(
            (transform.translation.x - 5.5).abs() < 0.01,
            "Camera X should be centered on tile 5"
        );
        assert!(
            (transform.translation.z - 3.5).abs() < 0.01,
            "Camera Z should be centered on tile 3"
        );
        assert!(
            transform.translation.y > 0.0,
            "Camera should be elevated above the map"
        );
    }

    #[test]
    fn test_tactical_camera_looks_downward() {
        let mut transform = Transform::default();
        let config = CameraConfig::default();

        update_tactical_camera(&mut transform, Position { x: 0, y: 0 }, &config, 0.0);

        // Camera forward direction should be mostly downward (Y < 0 after look_at)
        let forward = transform.forward();
        assert!(
            forward.y < -0.5,
            "Tactical camera forward should have strong downward component"
        );
    }

    #[test]
    fn test_isometric_camera_follows_party() {
        let mut transform = Transform::default();
        let config = CameraConfig::default();

        update_isometric_camera(
            &mut transform,
            Position { x: 10, y: 5 },
            &config,
            0.016,
            0.0,
        );
        let pos1 = transform.translation;

        update_isometric_camera(
            &mut transform,
            Position { x: 11, y: 5 },
            &config,
            0.016,
            0.0,
        );
        let pos2 = transform.translation;

        // Moving party by 1 tile in X should move camera by exactly 1 unit in X
        assert!(
            (pos2.x - pos1.x - 1.0).abs() < 0.01,
            "Isometric camera should track party X movement"
        );
    }

    #[test]
    fn test_isometric_camera_maintains_elevation() {
        let mut transform = Transform::default();
        let config = CameraConfig::default();

        update_isometric_camera(&mut transform, Position { x: 5, y: 5 }, &config, 0.016, 0.0);

        // Camera should be elevated (not on the ground)
        assert!(
            transform.translation.y > 5.0,
            "Isometric camera should be elevated above ground"
        );
    }

    #[test]
    fn test_camera_mode_tactical_not_first_person() {
        // Tactical mode places the camera much higher than first-person.
        // We verify by comparing the Y translation produced by each update fn.
        let mut fp_transform = Transform::default();
        let mut tactical_transform = Transform::default();
        let config = CameraConfig {
            smooth_rotation: false,
            ..Default::default()
        };

        update_first_person_camera(
            &mut fp_transform,
            Position { x: 5, y: 5 },
            crate::domain::types::Direction::North,
            &config,
            0.016,
            0.0,
        );
        update_tactical_camera(
            &mut tactical_transform,
            Position { x: 5, y: 5 },
            &config,
            0.0,
        );

        // Tactical camera should be much higher than first-person
        assert!(
            tactical_transform.translation.y > fp_transform.translation.y + 10.0,
            "Tactical camera should be much higher than first-person"
        );
    }

    #[test]
    fn test_default_camera_config_values() {
        let config = CameraConfig::default();

        // Verify default values match implementation
        assert_eq!(config.mode, CameraMode::FirstPerson);
        assert_eq!(config.eye_height, 0.6);
        assert_eq!(config.fov, 70.0);
        assert_eq!(config.near_clip, 0.1);
        assert_eq!(config.far_clip, 1000.0);
        assert!(!config.smooth_rotation);
        assert_eq!(config.rotation_speed, 180.0);
        assert_eq!(config.light_height, 5.0);
        assert_eq!(config.light_intensity, 2_000_000.0);
        assert_eq!(config.light_range, 60.0);
        assert!(config.shadows_enabled);
    }

    #[test]
    fn test_camera_and_light_track_terrain_height_field() {
        use crate::application::GameState;
        use crate::domain::world::terrain::builtin_terrain_db;
        use crate::domain::world::Map;

        let db = builtin_terrain_db();
        let mut map = Map::new(
            1,
            "Heightfield Camera Test".to_string(),
            "Tests camera and light tracking TerrainHeightField".to_string(),
            10,
            10,
        );
        map.is_outdoor = false;

        // Elevate the 3x3 plateau around tile (5, 5) to 0.6 so vertex
        // averaging yields an exact 0.6 elevation at (5.5, 5.5).
        for tz in 4..=6 {
            for tx in 4..=6 {
                if let Some(tile) = map.get_tile_mut(Position::new(tx, tz)) {
                    tile.visual.y_offset = Some(0.6);
                }
            }
        }

        let hf = TerrainHeightField::from_map(&map, &db, 4);
        assert!(
            hf.sample(1.5, 1.5).abs() < 1e-4,
            "expected ground_y ~ 0.0 at (1.5, 1.5), got {}",
            hf.sample(1.5, 1.5)
        );
        assert!(
            (hf.sample(5.5, 5.5) - 0.6).abs() < 1e-4,
            "expected ground_y ~ 0.6 at (5.5, 5.5), got {}",
            hf.sample(5.5, 5.5)
        );

        let camera_config = CameraConfig::default();
        let eye_height = camera_config.eye_height;
        let light_height = camera_config.light_height;

        let mut game_state = GameState::default();
        game_state.world.party_position = Position::new(1, 1);

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(CameraConfigResource(camera_config))
            .insert_resource(GlobalState(game_state))
            .insert_resource(hf)
            .add_systems(Update, update_camera);

        let camera_entity = app
            .world_mut()
            .spawn((Transform::default(), MainCamera))
            .id();
        let light_entity = app
            .world_mut()
            .spawn((Transform::default(), MainLight))
            .id();

        app.update();

        let cam_y_flat = app
            .world()
            .entity(camera_entity)
            .get::<Transform>()
            .expect("MainCamera must have Transform")
            .translation
            .y;
        let light_y_flat = app
            .world()
            .entity(light_entity)
            .get::<Transform>()
            .expect("MainLight must have Transform")
            .translation
            .y;
        assert!(
            (cam_y_flat - eye_height).abs() < 1e-4,
            "expected camera y = {}, got {}",
            eye_height,
            cam_y_flat
        );
        assert!(
            (light_y_flat - light_height).abs() < 1e-4,
            "expected light y = {}, got {}",
            light_height,
            light_y_flat
        );

        // Move party onto the elevated plateau at (5, 5).
        app.world_mut()
            .resource_mut::<GlobalState>()
            .0
            .world
            .party_position = Position::new(5, 5);

        app.update();

        let cam_y_elev = app
            .world()
            .entity(camera_entity)
            .get::<Transform>()
            .expect("MainCamera must have Transform")
            .translation
            .y;
        let light_y_elev = app
            .world()
            .entity(light_entity)
            .get::<Transform>()
            .expect("MainLight must have Transform")
            .translation
            .y;
        assert!(
            (cam_y_elev - (0.6 + eye_height)).abs() < 1e-4,
            "expected camera y = {}, got {}",
            0.6 + eye_height,
            cam_y_elev
        );
        assert!(
            (light_y_elev - (0.6 + light_height)).abs() < 1e-4,
            "expected light y = {}, got {}",
            0.6 + light_height,
            light_y_elev
        );
    }
}
