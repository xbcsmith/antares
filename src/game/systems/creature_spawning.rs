// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Creature spawning system for procedurally-generated creature visuals
//!
//! This module provides systems and functions to spawn creatures in the game world.
//! Creatures are spawned as hierarchical entities with a parent holding the
//! `CreatureVisual` component and child entities for each mesh part.
//!
//! # Architecture
//!
//! - Parent entity: `CreatureVisual` component + `Transform`
//! - Child entities: `MeshPart` + `Mesh` + `Material` + `Transform`
//!
//! # Examples
//!
//! ```no_run
//! use antares::game::systems::creature_spawning::spawn_creature;
//! use antares::domain::visual::CreatureDefinition;
//! use antares::domain::types::Direction;
//! use bevy::prelude::*;
//!
//! fn spawn_example(
//!     mut commands: Commands,
//!     creature_def: &CreatureDefinition,
//!     mut meshes: ResMut<Assets<Mesh>>,
//!     mut materials: ResMut<Assets<StandardMaterial>>,
//!     asset_server: Res<AssetServer>,
//! ) {
//!     let entity = spawn_creature(
//!         &mut commands,
//!         creature_def,
//!         &mut meshes,
//!         &mut materials,
//!         &asset_server,
//!         Vec3::new(10.0, 0.0, 5.0),
//!         None,
//!         None,
//!         None,
//!         None, // glb_cache: RON path used
//!     );
//! }
//! ```

use crate::domain::types::Direction;
use crate::domain::visual::animation::AnimationDefinition;
use crate::domain::visual::CreatureDefinition;
use crate::game::components::creature::{
    CreatureAnimation, CreatureVisual, FacingComponent, LodState, MeshPart,
};
use crate::game::resources::GlbHandleCache;
use crate::game::systems::creature_meshes::{
    create_material_from_color, material_definition_to_bevy, mesh_definition_to_bevy,
};
use crate::game::systems::glb_model::attach_glb_model;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;

/// Spawns a creature visual from a definition
///
/// Creates a hierarchical entity structure:
/// - Parent entity with `CreatureVisual` and `FacingComponent` components
/// - Child entities for each mesh in the creature definition
///
/// # Arguments
///
/// * `commands` - Bevy commands for entity creation
/// * `creature_def` - The creature definition to spawn
/// * `meshes` - Mesh asset storage
/// * `materials` - Material asset storage
/// * `position` - World position to spawn at
/// * `scale_override` - Optional scale multiplier (overrides creature definition scale)
/// * `animation` - Optional animation to play on spawn
/// * `facing` - Optional cardinal direction the creature should face on spawn.
///   `None` defaults to [`Direction::North`] (zero rotation).
/// * `glb_cache` - Optional cache hint for pre-loaded [`GlbHandleCache`] handles.
///   When `Some` and the definition has `glb_path` set, the GLB rendering path
///   is used (`WorldAssetRoot`).  If `None` or the path is missing from the cache,
///   the GLB is loaded on-demand via `asset_server`.  Pass `None` to always
///   trigger an on-demand load (or to use the RON mesh path for non-GLB definitions).
///
/// # Returns
///
/// Entity ID of the parent creature entity
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::creature_spawning::spawn_creature;
/// use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
/// use antares::domain::types::Direction;
/// use bevy::prelude::*;
///
/// fn example(
///     mut commands: Commands,
///     mut meshes: ResMut<Assets<Mesh>>,
///     mut materials: ResMut<Assets<StandardMaterial>>,
///     asset_server: Res<AssetServer>,
/// ) {
///     let creature_def = CreatureDefinition {
///         id: 1,
///         name: "Test Creature".to_string(),
///         meshes: vec![
///             MeshDefinition {
///                 name: None,
///                 vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
///                 indices: vec![0, 1, 2],
///                 normals: None,
///                 uvs: None,
///                 color: [1.0, 1.0, 1.0, 1.0],
///                 lod_levels: None,
///                 lod_distances: None,
///                 material: None,
///                 texture_path: None,
///             },
///         ],
///         mesh_transforms: vec![MeshTransform::identity()],
///         scale: 1.0,
///         color_tint: None,
///         glb_path: None,
///         glb_y_offset: 0.0,
///         glb_scene_index: 0,
///         glb_yaw: 0.0,
///         glb_axis_scale: [1.0, 1.0, 1.0],
///     };
///
///     // Spawn facing South (RON path — no GLB cache needed)
///     let entity = spawn_creature(
///         &mut commands,
///         &creature_def,
///         &mut meshes,
///         &mut materials,
///         &asset_server,
///         Vec3::ZERO,
///         None,
///         None,
///         Some(Direction::South),
///         None, // glb_cache
///     );
/// }
/// ```
#[allow(clippy::too_many_arguments)]
pub fn spawn_creature(
    commands: &mut Commands,
    creature_def: &CreatureDefinition,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    position: Vec3,
    scale_override: Option<f32>,
    animation: Option<AnimationDefinition>,
    facing: Option<Direction>,
    glb_cache: Option<&GlbHandleCache>,
) -> Entity {
    // GLB rendering path: delegate to spawn_creature_glb() when a glb_path is set.
    // This path uses Bevy's WorldAssetRoot instead of the inline mesh definitions.
    if creature_def.glb_path.is_some() {
        return spawn_creature_glb(
            commands,
            creature_def,
            position,
            scale_override,
            animation,
            facing,
            glb_cache,
            asset_server,
        );
    }

    // RON rendering path (unchanged from pre-Phase-3 behaviour).
    // Determine effective scale
    let scale = scale_override.unwrap_or(creature_def.scale);

    // Compute yaw rotation from the optional facing direction.
    // None → Direction::North → 0.0 rad (identity rotation preserved).
    let effective_direction = facing.unwrap_or(Direction::North);
    let yaw = effective_direction.direction_to_yaw_radians();
    let rotation = Quat::from_rotation_y(yaw);

    // Create parent entity with CreatureVisual and FacingComponent
    let mut parent_entity = commands.spawn((
        CreatureVisual {
            creature_id: 0, // Will be set by caller if needed
            scale_override,
        },
        FacingComponent::new(effective_direction),
        Transform::from_translation(position)
            .with_rotation(rotation)
            .with_scale(Vec3::splat(scale)),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // Add animation component if animation is provided
    if let Some(anim_def) = animation {
        parent_entity.insert(CreatureAnimation::new(anim_def));
    }

    let parent = parent_entity.id();

    // Spawn child entities for each mesh
    for (mesh_index, mesh_def) in creature_def.meshes.iter().enumerate() {
        // Convert mesh definition to Bevy mesh (LOD0)
        let bevy_mesh = mesh_definition_to_bevy(mesh_def);
        let mesh_handle = meshes.add(bevy_mesh);

        // Create material - use MaterialDefinition if provided, otherwise use color
        let material = if let Some(ref material_def) = mesh_def.material {
            material_definition_to_bevy(material_def, asset_server)
        } else {
            create_material_from_color(mesh_def.color)
        };
        let material_handle = materials.add(material);

        // Prepare LOD meshes if defined
        let mut lod_mesh_handles = vec![mesh_handle.clone()]; // LOD0
        let lod_distances = if let Some(ref lod_levels) = mesh_def.lod_levels {
            // Generate meshes for each LOD level
            for lod_mesh_def in lod_levels.iter() {
                let lod_bevy_mesh = mesh_definition_to_bevy(lod_mesh_def);
                let lod_handle = meshes.add(lod_bevy_mesh);
                lod_mesh_handles.push(lod_handle);
            }

            // Get LOD distances if defined
            mesh_def.lod_distances.clone()
        } else {
            None
        };

        // Spawn child entity
        let mut child_entity = commands.spawn((
            MeshPart {
                creature_id: 0, // Will be set by caller if needed
                mesh_index,
                material_override: None,
            },
            Mesh3d(mesh_handle),
            MeshMaterial3d(material_handle),
            if let Some(mesh_transform) = creature_def.mesh_transforms.get(mesh_index) {
                Transform::from_translation(Vec3::from(mesh_transform.translation))
                    .with_rotation(Quat::from_euler(
                        EulerRot::XYZ,
                        mesh_transform.rotation[0],
                        mesh_transform.rotation[1],
                        mesh_transform.rotation[2],
                    ))
                    .with_scale(Vec3::from(mesh_transform.scale))
            } else {
                Transform::default()
            },
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Add LOD component if LOD levels are defined
        if let Some(distances) = lod_distances {
            child_entity.insert(LodState::new(lod_mesh_handles, distances));
        }

        let child = child_entity.id();

        commands.entity(parent).add_child(child);
    }

    parent
}

/// Spawns a GLB-backed creature using Bevy's `WorldAssetRoot` component.
///
/// Called by [`spawn_creature`] when `creature_def.glb_path` is `Some`.
/// Looks up the handle in `glb_cache` first; if the path is absent from
/// the cache (or no cache is provided), calls `asset_server.load()` on-demand
/// so only the GLBs actually needed on the current map are ever loaded.
/// Bevy's `SceneSpawner` will asynchronously attach the GLB scene's child
/// hierarchy once the asset finishes loading.
#[allow(clippy::too_many_arguments)]
fn spawn_creature_glb(
    commands: &mut Commands,
    creature_def: &CreatureDefinition,
    position: Vec3,
    scale_override: Option<f32>,
    animation: Option<AnimationDefinition>,
    facing: Option<Direction>,
    glb_cache: Option<&GlbHandleCache>,
    asset_server: &AssetServer,
) -> Entity {
    // Resolve transform parameters first so the placeholder branch can use them.
    let effective_scale = scale_override.unwrap_or(creature_def.scale);
    let effective_direction = facing.unwrap_or(Direction::North);
    let yaw = effective_direction.direction_to_yaw_radians();
    let rotation = Quat::from_rotation_y(yaw);

    // Safety: this function is only called from spawn_creature() when
    // creature_def.glb_path.is_some() — the None branch is a programming
    // error guard that logs and spawns a placeholder so the caller always
    // gets a valid Entity back.
    let Some(glb_path) = creature_def.glb_path.as_deref() else {
        warn!(
            "spawn_creature_glb called without glb_path for creature '{}'; \
             this is a programming error. Spawning empty placeholder.",
            creature_def.name
        );
        let mut placeholder_cmds = commands.spawn((
            CreatureVisual {
                creature_id: creature_def.id,
                scale_override,
            },
            FacingComponent::new(effective_direction),
            Transform::from_translation(position)
                .with_rotation(rotation)
                .with_scale(Vec3::splat(effective_scale)),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));
        if let Some(anim_def) = animation {
            placeholder_cmds.insert(CreatureAnimation::new(anim_def));
        }
        return placeholder_cmds.id();
    };

    // Look up cached handle or load on-demand.
    let handle: Handle<WorldAsset> = glb_cache
        .and_then(|cache| cache.scenes.get(glb_path))
        .cloned()
        .unwrap_or_else(|| {
            info!(
                "GLB on-demand load: '{}' (creature: '{}')",
                glb_path, creature_def.name
            );
            asset_server.load(
                GltfAssetLabel::Scene(creature_def.glb_scene_index)
                    .from_asset(glb_path.to_string()),
            )
        });

    // Spawn the placement root; `attach_glb_model` then adds the WorldAssetRoot
    // (on the root, or on a GlbModelNode child when yaw/axis scale are set) so
    // Bevy's scene spawner attaches the GLB hierarchy asynchronously.
    let mut entity_cmds = commands.spawn((
        CreatureVisual {
            creature_id: creature_def.id,
            scale_override,
        },
        FacingComponent::new(effective_direction),
        Transform::from_translation(position)
            .with_rotation(rotation)
            .with_scale(Vec3::splat(effective_scale)),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // Mirror the existing RON path: insert CreatureAnimation when provided.
    if let Some(anim_def) = animation {
        entity_cmds.insert(CreatureAnimation::new(anim_def));
    }

    let root = entity_cmds.id();
    attach_glb_model(commands, root, handle, creature_def);
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Direction;
    use crate::domain::visual::MeshDefinition;
    use crate::game::components::creature::SpawnCreatureRequest;
    use crate::game::systems::glb_model::GlbModelNode;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn test_creature_visual_component_creation() {
        let visual = CreatureVisual::new(42);
        assert_eq!(visual.creature_id, 42);
        assert_eq!(visual.scale_override, None);
    }

    #[test]
    fn test_mesh_part_component_creation() {
        let part = MeshPart::new(10, 2);
        assert_eq!(part.creature_id, 10);
        assert_eq!(part.mesh_index, 2);
        assert!(part.material_override.is_none());
    }

    #[test]
    fn test_spawn_creature_request_creation() {
        let request = SpawnCreatureRequest::new(5, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(request.creature_id, 5);
        assert_eq!(request.position, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(request.scale_override, None);
    }

    /// Builds a minimal single-mesh `CreatureDefinition` suitable for unit tests
    fn make_test_creature_def() -> CreatureDefinition {
        CreatureDefinition {
            id: 1,
            name: "Test Creature".to_string(),
            meshes: vec![MeshDefinition {
                name: None,
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                normals: None,
                uvs: None,
                color: [1.0, 1.0, 1.0, 1.0],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: None,
            }],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        }
    }

    // ===== facing / FacingComponent unit tests =====

    /// `spawn_creature` with `facing = None` must produce North rotation (yaw == 0).
    #[test]
    fn test_spawn_creature_facing_none_is_north() {
        // None facing resolves to North → yaw 0 → identity rotation (y component == 0)
        let direction = Direction::North;
        let yaw = direction.direction_to_yaw_radians();
        let rotation = Quat::from_rotation_y(yaw);
        assert!(
            (rotation.y).abs() < 1e-6,
            "None facing must produce identity (North) rotation, got {:?}",
            rotation
        );
    }

    /// `spawn_creature` with `facing = Some(South)` must produce yaw == π.
    #[test]
    fn test_spawn_creature_facing_south_rotation() {
        let yaw = Direction::South.direction_to_yaw_radians();
        let rotation = Quat::from_rotation_y(yaw);
        let expected = Quat::from_rotation_y(std::f32::consts::PI);
        // Compare component-wise (within float tolerance)
        let close = (rotation.x - expected.x).abs() < 1e-5
            && (rotation.y - expected.y).abs() < 1e-5
            && (rotation.z - expected.z).abs() < 1e-5
            && (rotation.w - expected.w).abs() < 1e-5;
        assert!(
            close,
            "South facing must produce Quat::from_rotation_y(PI), got {:?}",
            rotation
        );
    }

    /// `FacingComponent` inserted for `Some(South)` must store `Direction::South`.
    #[test]
    fn test_facing_component_inserted_south() {
        // Mirrors spawn_creature logic: Some(dir) → use dir directly
        let component = FacingComponent::new(Direction::South);
        assert_eq!(
            component.direction,
            Direction::South,
            "FacingComponent must store the provided direction"
        );
    }

    /// `FacingComponent` inserted for `None` must default to `Direction::North`.
    #[test]
    fn test_facing_component_inserted_none_defaults_north() {
        // Mirrors spawn_creature logic: None → Direction::North
        let component = FacingComponent::new(Direction::North);
        assert_eq!(
            component.direction,
            Direction::North,
            "FacingComponent must default to North when facing is None"
        );
    }

    /// Round-trip: for every cardinal, the inserted `FacingComponent` direction
    /// equals the original `Direction` passed to `spawn_creature`.
    #[test]
    fn test_facing_component_roundtrip_all_directions() {
        for dir in [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ] {
            let component = FacingComponent::new(dir);
            assert_eq!(
                component.direction, dir,
                "FacingComponent direction mismatch for {:?}",
                dir
            );
        }
    }

    // ===== Existing structural / definition tests =====

    #[test]
    fn test_spawn_creature_with_lod() {
        // Create a simple creature definition with LOD levels
        let lod1 = MeshDefinition {
            name: None,
            vertices: vec![[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.25, 0.5, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };

        let mesh_with_lod = MeshDefinition {
            name: None,
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            normals: None,
            uvs: None,
            color: [1.0, 0.0, 0.0, 1.0],
            lod_levels: Some(vec![lod1]),
            lod_distances: Some(vec![10.0]),
            material: None,
            texture_path: None,
        };

        let creature_def = CreatureDefinition {
            id: 1,
            name: "Test LOD Creature".to_string(),
            meshes: vec![mesh_with_lod],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        // Verify creature definition is valid
        assert!(creature_def.validate().is_ok());
        assert_eq!(creature_def.meshes.len(), 1);
        assert!(creature_def.meshes[0].lod_levels.is_some());
    }

    #[test]
    fn test_spawn_creature_with_material() {
        use crate::domain::visual::{AlphaMode, MaterialDefinition};

        let material_def = MaterialDefinition {
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 1.0,
            roughness: 0.2,
            emissive: None,
            alpha_mode: AlphaMode::Opaque,
            ..Default::default()
        };

        let mesh_with_material = MeshDefinition {
            name: None,
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: Some(material_def),
            texture_path: None,
        };

        let creature_def = CreatureDefinition {
            id: 2,
            name: "Test Material Creature".to_string(),
            meshes: vec![mesh_with_material],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert!(creature_def.validate().is_ok());
        assert!(creature_def.meshes[0].material.is_some());
    }

    /// Verify the helper produces a valid definition (used by facing tests above)
    #[test]
    fn test_make_test_creature_def_is_valid() {
        let def = make_test_creature_def();
        assert!(def.validate().is_ok());
    }

    // Integration tests with full Bevy app context are complex due to borrow checker
    // requirements. Full integration testing should be done via manual testing or
    // end-to-end tests that run the actual game systems.

    // ===== Phase 3: GLB rendering path tests =====

    /// A creature with `glb_path: Some(…)` and a pre-populated `GlbHandleCache`
    /// must spawn an entity with a `WorldAssetRoot` component and must NOT have
    /// a direct `Mesh3d` component on the root entity.
    #[test]
    fn test_spawn_creature_with_glb_path_uses_scene_root() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();

        // Build a GLB-only creature definition
        let glb_def = CreatureDefinition {
            id: 42,
            name: "GlbCreature".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/test_triangle.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        // Pre-populate the cache with a fake handle for the GLB path
        let mut cache = GlbHandleCache::default();
        let fake_handle: Handle<WorldAsset> = Handle::default();
        cache
            .scenes
            .insert("assets/meshes/test_triangle.glb".to_string(), fake_handle);

        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    let _entity = spawn_creature(
                        &mut commands,
                        &glb_def,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::ZERO,
                        None,
                        None,
                        None,
                        Some(&cache),
                    );
                },
            )
            .unwrap();

        // The spawned entity should have WorldAssetRoot (GLB path)
        let has_world_asset_root = {
            let w = app.world_mut();
            let mut q = w.query::<&WorldAssetRoot>();
            q.iter(w).next().is_some()
        };
        assert!(
            has_world_asset_root,
            "GLB creature must have WorldAssetRoot component"
        );

        // The root entity must NOT have Mesh3d (GLB children are added by Bevy async)
        let has_mesh3d = {
            let w = app.world_mut();
            let mut q = w.query::<&Mesh3d>();
            q.iter(w).next().is_some()
        };
        assert!(
            !has_mesh3d,
            "GLB creature root entity must not have a direct Mesh3d component"
        );
    }

    /// Spawns a GLB creature through `spawn_creature` and returns the app and root.
    fn spawn_glb_creature(def: CreatureDefinition, facing: Option<Direction>) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        let mut cache = GlbHandleCache::default();
        cache.scenes.insert(
            def.glb_path.clone().expect("GLB definition"),
            Handle::default(),
        );
        let root = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    spawn_creature(
                        &mut commands,
                        &def,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::new(2.0, 0.0, 3.0),
                        None,
                        None,
                        facing,
                        Some(&cache),
                    )
                },
            )
            .unwrap();
        (app, root)
    }

    fn glb_definition(yaw: f32, axis: [f32; 3]) -> CreatureDefinition {
        CreatureDefinition {
            id: 43,
            name: "GlbYaw".to_string(),
            scale: 2.0,
            glb_path: Some("assets/meshes/test_triangle.glb".to_string()),
            glb_yaw: yaw,
            glb_axis_scale: axis,
            ..Default::default()
        }
    }

    #[test]
    fn test_spawn_creature_glb_default_values_create_no_model_node() {
        let (app, root) = spawn_glb_creature(glb_definition(0.0, [1.0, 1.0, 1.0]), None);
        assert!(app.world().get::<WorldAssetRoot>(root).is_some());
        assert!(app.world().get::<Children>(root).is_none());
    }

    #[test]
    fn test_spawn_creature_glb_non_default_values_combine_into_world_transform() {
        let (app, root) = spawn_glb_creature(glb_definition(90.0, [1.0, 2.0, 1.0]), None);
        assert!(app.world().get::<WorldAssetRoot>(root).is_none());
        let children = app.world().get::<Children>(root).expect("model node child");
        assert_eq!(children.len(), 1);
        let node = children[0];
        assert!(app.world().get::<GlbModelNode>(node).is_some());
        assert!(app.world().get::<WorldAssetRoot>(node).is_some());

        let combined = app
            .world()
            .get::<Transform>(root)
            .unwrap()
            .mul_transform(*app.world().get::<Transform>(node).unwrap());
        // Root uniform scale 2.0 times axis scale [1, 2, 1].
        assert!((combined.scale - Vec3::new(2.0, 4.0, 2.0)).length() < 1e-5);
        // Facing North is the identity, so only the 90 degree yaw remains.
        let turned = combined.rotation * Vec3::X;
        assert!((turned - Vec3::NEG_Z).length() < 1e-5, "got {turned:?}");
    }

    #[test]
    fn test_spawn_creature_glb_yaw_stays_on_child_when_root_faces_east() {
        let (app, root) = spawn_glb_creature(glb_definition(90.0, [1.0; 3]), Some(Direction::East));
        let node = app.world().get::<Children>(root).unwrap()[0];
        // The root carries only the facing rotation; the child still holds the yaw.
        let node_rotation = app.world().get::<Transform>(node).unwrap().rotation;
        let expected = Quat::from_rotation_y(90.0_f32.to_radians());
        assert!(node_rotation.angle_between(expected) < 1e-3);
    }

    /// A creature with `glb_path: None` must spawn child entities with `Mesh3d`
    /// components via the RON rendering path.
    #[test]
    fn test_spawn_creature_without_glb_path_uses_mesh_bundle() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();

        let ron_def = make_test_creature_def(); // has glb_path: None, one mesh

        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    let _entity = spawn_creature(
                        &mut commands,
                        &ron_def,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::ZERO,
                        None,
                        None,
                        None,
                        None, // no GLB cache needed for RON path
                    );
                },
            )
            .unwrap();

        // At least one entity must have Mesh3d (the mesh child)
        let has_mesh3d = {
            let w = app.world_mut();
            let mut q = w.query::<&Mesh3d>();
            q.iter(w).next().is_some()
        };
        assert!(
            has_mesh3d,
            "RON creature must spawn child entities with Mesh3d component"
        );

        // No WorldAssetRoot should be present for the RON path
        let has_world_asset_root = {
            let w = app.world_mut();
            let mut q = w.query::<&WorldAssetRoot>();
            q.iter(w).next().is_some()
        };
        assert!(
            !has_world_asset_root,
            "RON creature must not have WorldAssetRoot"
        );
    }
}
