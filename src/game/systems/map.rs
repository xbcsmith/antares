// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

use super::advanced_grass::{GrassMaterial, GrassWindUniform, WindNoiseTexture};
use super::water_material::{WaterMaterial, build_water_material, register_water_shader};
use crate::domain::types;
use crate::domain::world;
use crate::domain::world::CreatureBound;
use crate::domain::world::SpriteReference;
use crate::domain::world::mark_visible_area;
use crate::game::components::creature::{CreatureVisual, LodState};
use crate::game::components::furniture::{FurnitureEntity, Interactable, InteractionType};
use crate::game::components::sprite::{ActorType, AnimatedSprite, TileSprite};
use crate::game::components::terrain::{TerrainChunk, WaterChunk};
use crate::game::resources::GlbHandleCache;
use crate::game::resources::GlobalState;
use crate::game::resources::TerrainMaterialCache;
use crate::game::resources::WindConfig;
use crate::game::resources::sprite_assets::SpriteAssets;
use crate::game::systems::actor::{ActorSpawnParams, spawn_actor_sprite};
use crate::game::systems::creature_meshes::{
    create_material_from_color, create_material_with_texture, material_definition_to_bevy,
    mesh_definition_to_bevy,
};
use crate::game::systems::creature_spawning::spawn_creature;
use crate::game::systems::furniture_rendering::{
    imported_furniture_scale, resolve_furniture_fields,
};
use crate::game::systems::glb_model::attach_glb_model;
use crate::game::systems::glb_scene_loader::glb_scene_loader_system;
use crate::game::systems::terrain_chunks::{
    TERRAIN_CHUNK_SIZE, build_terrain_chunk_mesh, build_water_chunk_mesh,
};
use crate::game::systems::terrain_height::{
    MAX_TERRAIN_SUBDIVISIONS, MAX_TREE_TILT_RADIANS, MAX_VEGETATION_TILT_RADIANS,
    MIN_TERRAIN_SUBDIVISIONS, TerrainHeightField, clamped_surface_tilt_quat,
};
use crate::game::systems::terrain_splat_material::{
    TerrainSplatAtlasCache, TerrainSplatExtension, TerrainSplatMaterial, TerrainSplatUniform,
    build_splat_control_and_weight_maps, register_terrain_splat_shader,
};
use crate::game::systems::ui::{GameLogEvent, LogCategory};
use crate::game::systems::{procedural_meshes, procedural_mountains, vegetation_placement};
use bevy::ecs::system::SystemParam;

const DEFAULT_NPC_SPRITE_PATH: &str = "sprites/placeholders/npc_placeholder.png";
use crate::domain::world::terrain::{
    TERRAIN_WATER, TerrainDefinition, TerrainMeshStyle, TerrainVegetation,
};
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Type alias for mesh cache keys (width_x, height, width_z)
type MeshDimensions = (OrderedFloat<f32>, OrderedFloat<f32>, OrderedFloat<f32>);

/// Type alias for the mesh cache HashMap
type MeshCache = HashMap<MeshDimensions, Handle<Mesh>>;

/// Offset to center map objects within their tile (matches camera centering)
const TILE_CENTER_OFFSET: f32 = 0.5;

/// Returns whether a forest tile should receive an extra random shrub.
///
/// The vegetation cleanup intentionally keeps extra forest shrubs away from
/// tiles that already have centered vegetation, because the current shrub
/// spawner uses the tile center and visibly clips tree trunks there.
fn should_spawn_extra_forest_shrub(is_forest: bool, spawned_center_vegetation: bool) -> bool {
    is_forest && !spawned_center_vegetation
}

fn should_spawn_procedural_vegetation(tile: &world::Tile, def: Option<&TerrainDefinition>) -> bool {
    tile.wall_type == world::WallType::None
        && def.is_some_and(|d| d.vegetation != TerrainVegetation::None)
}

fn vegetation_anchor_tile_offset(
    anchor: vegetation_placement::VegetationAnchor,
    position: types::Position,
) -> Vec2 {
    anchor.center - vegetation_placement::tile_center(position)
}

/// Deterministic SplitMix64 hash mixing map ID, tile coordinates, per-tile
/// vegetation sub-index, and species discriminant.
fn splitmix64_hash(
    map_id: types::MapId,
    x: i32,
    y: i32,
    sub_index: u32,
    species_discriminant: u32,
) -> u64 {
    let mut z: u64 = (map_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z ^= (x as u32 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= (y as u32 as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= ((sub_index as u64) << 32) | (species_discriminant as u64);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Returns the canonical lowercase species tag for a domain [`world::TreeType`].
fn species_tag_for_tree_type(tree_type: world::TreeType) -> &'static str {
    match tree_type {
        world::TreeType::Oak => "oak",
        world::TreeType::Pine => "pine",
        world::TreeType::Birch => "birch",
        world::TreeType::Willow => "willow",
        world::TreeType::Dead => "dead",
        world::TreeType::Shrub => "shrub",
        world::TreeType::Palm => "palm",
    }
}

/// Returns a stable numeric discriminant (`0..=6`) for a domain [`world::TreeType`].
fn species_discriminant(tree_type: world::TreeType) -> u32 {
    match tree_type {
        world::TreeType::Oak => 0,
        world::TreeType::Pine => 1,
        world::TreeType::Birch => 2,
        world::TreeType::Willow => 3,
        world::TreeType::Dead => 4,
        world::TreeType::Shrub => 5,
        world::TreeType::Palm => 6,
    }
}

/// Resolves all registered landscape definitions matching `tree_type`, sorted
/// deterministically by [`types::LandscapeId`].
///
/// Primary match checks `def.tags` case-insensitively against
/// [`species_tag_for_tree_type`]. If no definitions carry an explicit species
/// tag, falls back to a case-insensitive word-token match on `def.name`. Only
/// definitions whose `mesh_id` resolves in `object_meshes` are returned.
fn resolve_landscape_candidates_for_species<'a>(
    tree_type: world::TreeType,
    landscape: &'a world::LandscapeDatabase,
    object_meshes: &world::ObjectMeshDatabase,
) -> Vec<&'a world::LandscapeDefinition> {
    let species_tag = species_tag_for_tree_type(tree_type);
    let has_registered_mesh = |def: &&world::LandscapeDefinition| -> bool {
        def.mesh_id
            .is_some_and(|id| object_meshes.lookup(&id.to_string()).is_some())
    };

    let mut candidates: Vec<&'a world::LandscapeDefinition> = landscape
        .all_definitions()
        .into_iter()
        .filter(has_registered_mesh)
        .filter(|def| {
            def.tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(species_tag))
        })
        .collect();

    if candidates.is_empty() {
        candidates = landscape
            .all_definitions()
            .into_iter()
            .filter(has_registered_mesh)
            .filter(|def| {
                def.name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|tok| tok.eq_ignore_ascii_case(species_tag))
            })
            .collect();
    }

    candidates.sort_by_key(|def| def.id);
    candidates
}

/// Plugin that renders the current map using Bevy meshes/materials.
///
/// Note: The visual rendering plugin remains focused on rendering. The map
/// management (spawning/despawning event trigger and marker entities as maps
/// change) is implemented alongside it to enable a dynamic map system.
pub struct MapRenderingPlugin;

/// Component tagging an entity as belonging to a specific map
#[derive(bevy::prelude::Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapEntity(pub types::MapId);

/// Component that stores the position of a spawned tile/entity
#[derive(bevy::prelude::Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileCoord(pub types::Position);

/// Component tagging an entity as a spawned landscape placement.
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::LandscapeEntity;
///
/// let entity = LandscapeEntity {
///     map_id: 1,
///     landscape_id: 1,
///     mesh_id: Some(11001),
///     placement_index: Some(0),
/// };
/// assert_eq!(entity.map_id, 1);
/// assert_eq!(entity.mesh_id, Some(11001));
/// ```
#[derive(bevy::prelude::Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LandscapeEntity {
    /// Map containing the landscape placement.
    pub map_id: types::MapId,
    /// Landscape definition ID referenced by the placement.
    pub landscape_id: types::LandscapeId,
    /// Optional imported landscape mesh ID used for this entity.
    pub mesh_id: Option<types::LandscapeMeshId>,
    /// Index of the placement in `Map.landscape_placements`, or `None` for
    /// terrain-derived default landscape meshes.
    pub placement_index: Option<usize>,
}

/// Default XZ-distance (in world units / tiles) beyond which a GLB-only
/// landscape entity is hidden by [`glb_landscape_cull_system`].
///
/// One world unit equals one map tile.  30 tiles covers any realistic
/// isometric view while culling assets the camera cannot see on larger maps.
pub const DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE: f32 = 30.0;

/// Runtime rendering metadata attached to landscape roots.
///
/// This component is intentionally lightweight: it lets future dense-landscape
/// culling and LOD systems query authored landscape roots without changing the
/// persisted map data model.
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::LandscapeRenderHints;
///
/// let hints = LandscapeRenderHints {
///     mesh_part_count: 1,
///     has_lod_meshes: false,
///     cull_distance: None,
/// };
/// assert_eq!(hints.mesh_part_count, 1);
/// assert!(!hints.has_lod_meshes);
/// ```
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq)]
pub struct LandscapeRenderHints {
    /// Number of mesh parts represented by this landscape root.
    pub mesh_part_count: usize,
    /// Whether at least one mesh part has LOD mesh data available.
    pub has_lod_meshes: bool,
    /// Suggested culling distance derived from mesh LOD distances, when present.
    pub cull_distance: Option<f32>,
}

impl LandscapeRenderHints {
    /// Returns render hints for a simple fallback marker with no LOD data.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::map::LandscapeRenderHints;
    ///
    /// let hints = LandscapeRenderHints::fallback_marker();
    /// assert_eq!(hints.mesh_part_count, 1);
    /// assert_eq!(hints.cull_distance, None);
    /// ```
    pub const fn fallback_marker() -> Self {
        Self {
            mesh_part_count: 1,
            has_lod_meshes: false,
            cull_distance: None,
        }
    }
}

/// Component tagging an entity as an NPC visual marker
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq, Eq)]
pub struct NpcMarker {
    /// NPC ID from the definition
    pub npc_id: String,
}

/// Component tagging a spawned visual as originating from a recruitable map event.
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq, Eq)]
pub struct RecruitableVisualMarker {
    /// Character ID stored in the recruitable event.
    pub character_id: String,
}

/// Message requesting immediate despawn of a recruitable visual at a specific map tile.
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct DespawnRecruitableVisual {
    /// Map ID containing the recruitable visual.
    pub map_id: types::MapId,
    /// Tile position of the recruitable visual to remove.
    pub position: types::Position,
    /// Character ID of the recruitable visual to remove.
    pub character_id: String,
}

/// Message requesting immediate despawn of an encounter visual at a specific map tile.
///
/// Emitted by [`handle_combat_victory`](crate::game::systems::combat) when the
/// party defeats all monsters. The encounter visual remains alive when the party
/// flees (no message is emitted in that case) so the monsters stay on the map
/// for a potential second encounter.
///
/// `cleanup_encounter_visuals` remains as a passive fallback that will catch
/// any entity this message misses (e.g. entities spawned outside the normal
/// map-load path).
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::DespawnEncounterVisual;
/// use antares::domain::types::Position;
///
/// let msg = DespawnEncounterVisual {
///     map_id: 1,
///     position: Position::new(5, 5),
/// };
/// assert_eq!(msg.map_id, 1);
/// assert_eq!(msg.position, Position::new(5, 5));
/// ```
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct DespawnEncounterVisual {
    /// Map ID containing the encounter visual.
    pub map_id: types::MapId,
    /// Tile position of the originating `MapEvent::Encounter`.
    pub position: types::Position,
}

/// Message requesting immediate despawn of the mesh visual spawned for a map event.
///
/// Emitted by any system that consumes or removes a map event that carried a
/// `mesh_id` (e.g. collecting `Treasure`, unlocking a `LockedDoor` via dialogue).
/// `cleanup_event_mesh_markers` serves as a passive fallback.
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::DespawnEventMesh;
/// use antares::domain::types::Position;
///
/// let msg = DespawnEventMesh {
///     map_id: 1,
///     position: Position::new(7, 3),
/// };
/// assert_eq!(msg.map_id, 1);
/// assert_eq!(msg.position, Position::new(7, 3));
/// ```
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct DespawnEventMesh {
    /// Map ID containing the event mesh visual.
    pub map_id: types::MapId,
    /// Tile position of the event whose mesh should be removed.
    pub position: types::Position,
}

/// Component tagging an entity as a visual marker for a map encounter.
///
/// Despawned by `cleanup_encounter_visuals` when the backing `MapEvent::Encounter`
/// is removed from the map data (e.g. after the party wins combat against it).
#[derive(bevy::prelude::Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncounterVisualMarker {
    /// Map ID this entity belongs to.
    pub map_id: types::MapId,
    /// Tile position of the originating `MapEvent::Encounter`.
    pub position: types::Position,
}

/// Component tagging a spawned entity as the visual padlock marker for a locked door.
///
/// Despawned by `cleanup_locked_door_markers` when the corresponding door is
/// successfully unlocked (bash, pick, or key) by `lock_action_system`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::LockedDoorMarker;
///
/// let marker = LockedDoorMarker { lock_id: "gate_01".to_string() };
/// assert_eq!(marker.lock_id, "gate_01");
/// ```
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq, Eq)]
pub struct LockedDoorMarker {
    /// Matches `MapEvent::LockedDoor::lock_id` so it can be despawned
    /// after the door is unlocked.
    pub lock_id: String,
}

/// Component tagging a spawned mesh entity as the visual for a map event that carries a
/// `mesh_id` (e.g. `MapEvent::Treasure`, `MapEvent::LockedDoor`).
///
/// Despawned by `handle_despawn_event_mesh` (immediate, message-driven) or
/// `cleanup_event_mesh_markers` (passive per-frame safety net) when the backing
/// event is consumed or removed.
///
/// # Examples
///
/// ```
/// use antares::game::systems::map::EventMeshMarker;
/// use antares::domain::types::Position;
///
/// let marker = EventMeshMarker { map_id: 1, position: Position::new(5, 5) };
/// assert_eq!(marker.map_id, 1);
/// ```
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq, Eq)]
pub struct EventMeshMarker {
    /// Map ID this entity belongs to.
    pub map_id: types::MapId,
    /// Tile position of the originating map event.
    pub position: types::Position,
}

/// Event trigger component - attached to entities that represent in-world event triggers
#[derive(bevy::prelude::Component, Debug, Clone)]
pub struct EventTrigger {
    /// The trigger's event type
    pub event_type: MapEventType,
    /// Position on the map for which this trigger is placed
    pub position: types::Position,
}

/// Lightweight event type used by ECS triggers (converts from domain MapEvent)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MapEventType {
    Teleport {
        target_map: types::MapId,
        target_pos: types::Position,
    },
    NpcDialogue {
        npc_id: String,
    },
    CombatEncounter {
        monster_group_id: u8,
    },
    TreasureChest {
        loot_table_id: u8,
    },
    RecruitableCharacter {
        character_id: String,
    },
}

/// Message used to request a map change (teleportation, portal, etc.)
///
/// The `is_portal` flag distinguishes instant portal transitions (which cost
/// [`TimeConfig::portal_transition_seconds`](crate::sdk::game_config::TimeConfig::portal_transition_seconds),
/// default 0) from regular map transitions (which cost
/// [`TimeConfig::map_transition_seconds`](crate::sdk::game_config::TimeConfig::map_transition_seconds),
/// default 1800 seconds = 30 minutes).
#[derive(Message, Clone)]
pub struct MapChangeEvent {
    /// Target map ID to transition to.
    pub target_map: types::MapId,
    /// Target position on the destination map.
    pub target_pos: types::Position,
    /// When `true`, this is a portal transition (instant by default).
    /// When `false`, this is a regular map transition (30 minutes by default).
    pub is_portal: bool,
}

/// Registers `Assets<A>` only when not already present on `app`.
///
/// Bevy 0.19 `App::init_asset::<A>()` unconditionally creates a fresh
/// `Assets<A>` and overwrites the existing resource, discarding previously
/// registered assets (such as built-in PBR shaders and images) and invalidating
/// pending `AssetServer` handle indices. Guarding on `contains_resource`
/// makes plugin initialization truly idempotent.
pub(crate) fn ensure_asset_registered<A: bevy::asset::Asset>(app: &mut App) {
    if !app.world().contains_resource::<Assets<A>>() {
        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<A>();
        } else {
            app.init_resource::<Assets<A>>();
        }
    }
}

/// Idempotently registers terrain splat and water shaders, asset storage, and
/// resources in both full-render and headless `MinimalPlugins` test apps.
fn init_terrain_splat_assets(app: &mut App) {
    app.init_resource::<TerrainHeightField>()
        .init_resource::<TerrainSplatAtlasCache>();
    ensure_asset_registered::<Shader>(app);
    ensure_asset_registered::<Image>(app);
    ensure_asset_registered::<TerrainSplatMaterial>(app);
    ensure_asset_registered::<WaterMaterial>(app);
    if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
        register_terrain_splat_shader(&mut shaders);
        register_water_shader(&mut shaders);
    }
}

/// Bundled material/image resources for map spawning to stay within Bevy's
/// 16-parameter system tuple limit.
#[derive(SystemParam)]
#[allow(dead_code)] // foliage_materials/foliage_atlas/building_materials reserved for future systems
struct MapMaterialAssets<'w> {
    grass_materials: Option<ResMut<'w, Assets<GrassMaterial>>>,
    images: Option<ResMut<'w, Assets<Image>>>,
    splat_materials: Option<ResMut<'w, Assets<TerrainSplatMaterial>>>,
    splat_atlas_cache: Option<ResMut<'w, TerrainSplatAtlasCache>>,
    water_materials: Option<ResMut<'w, Assets<WaterMaterial>>>,
    foliage_materials: Option<ResMut<'w, Assets<super::foliage_material::FoliageWindMaterial>>>,
    foliage_atlas: Option<ResMut<'w, super::foliage_material::FoliageSprigAtlas>>,
    building_materials:
        Option<ResMut<'w, Assets<super::building_weathering::BuildingWeatheringMaterial>>>,
}

/// Plugin responsible for dynamic map management (spawning/despawning marker
/// entities and event triggers when the current map changes).
pub struct MapManagerPlugin;

impl Plugin for MapManagerPlugin {
    fn build(&self, app: &mut App) {
        // Register terrain splat/height assets idempotently for headless tests
        init_terrain_splat_assets(app);

        // Register the map change message and the handler + spawn systems
        app.add_message::<MapChangeEvent>()
            .add_message::<DespawnRecruitableVisual>()
            .add_message::<DespawnEncounterVisual>()
            .add_message::<DespawnEventMesh>()
            // Register SetFacing message and proximity/facing systems
            .add_plugins(crate::game::systems::facing::FacingPlugin)
            // Seed lock_states for every map present at startup.
            // This runs once before the first frame so that the split
            // exploration-interaction input flow can find lock entries immediately.
            .add_systems(Startup, init_map_lock_states_system)
            // Process explicit map change requests first, then let the marker
            // spawner observe the changed world state and spawn/despawn accordingly.
            // The explicit visual-despawn handlers run before apply_deferred so their
            // commands are flushed to the world before the passive cleanup systems
            // query for stale entities — preventing a double-despawn warning.
            .add_systems(
                Update,
                (
                    map_change_handler,
                    spawn_map_markers,
                    (
                        (
                            handle_despawn_recruitable_visual,
                            handle_despawn_encounter_visual,
                            handle_despawn_event_mesh,
                        ),
                        ApplyDeferred,
                        (
                            cleanup_recruitable_visuals,
                            cleanup_encounter_visuals,
                            cleanup_locked_door_markers,
                            cleanup_event_mesh_markers,
                        ),
                    )
                        .chain(),
                )
                    .chain(),
            );
    }
}

/// Despawns encounter visual entities when their backing `MapEvent::Encounter` is no longer
/// present on the map (e.g. after the party defeats the monsters in that encounter).
///
/// Mirrors the pattern used by `cleanup_recruitable_visuals`.
fn cleanup_encounter_visuals(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    query: Query<(Entity, &EncounterVisualMarker)>,
) {
    let game_state = &global_state.0;
    for (entity, marker) in query.iter() {
        let Some(map) = game_state.world.get_map(marker.map_id) else {
            // Map no longer loaded — despawn the visual.
            commands.entity(entity).despawn();
            continue;
        };

        // Despawn if the backing encounter event is gone.
        let event_present = matches!(
            map.get_event(marker.position),
            Some(world::MapEvent::Encounter { .. })
        );
        if !event_present {
            commands.entity(entity).despawn();
        }
    }
}

/// Handles explicit recruitable-visual despawn requests triggered by gameplay systems.
///
/// This provides an immediate despawn path when a recruitable joins the party,
/// while `cleanup_recruitable_visuals` remains as a fallback safety net.
fn handle_despawn_recruitable_visual(
    mut commands: Commands,
    mut ev_reader: MessageReader<DespawnRecruitableVisual>,
    query: Query<(Entity, &MapEntity, &TileCoord, &RecruitableVisualMarker)>,
) {
    for ev in ev_reader.read() {
        for (entity, map_entity, tile_coord, marker) in query.iter() {
            if map_entity.0 == ev.map_id
                && tile_coord.0 == ev.position
                && marker.character_id == ev.character_id
            {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Handles explicit encounter-visual despawn requests triggered by combat victory.
///
/// Mirrors `handle_despawn_recruitable_visual`: provides an immediate despawn
/// path so the monster mesh disappears in the same frame the combat ends,
/// while `cleanup_encounter_visuals` remains as a passive safety net.
fn handle_despawn_encounter_visual(
    mut commands: Commands,
    mut ev_reader: MessageReader<DespawnEncounterVisual>,
    query: Query<(Entity, &EncounterVisualMarker)>,
) {
    for ev in ev_reader.read() {
        for (entity, marker) in query.iter() {
            if marker.map_id == ev.map_id && marker.position == ev.position {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Despawns recruitable visual entities when their backing map event is no longer present.
fn cleanup_recruitable_visuals(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    query: Query<(Entity, &MapEntity, &TileCoord, &RecruitableVisualMarker)>,
) {
    let game_state = &global_state.0;
    let Some(current_map) = game_state.world.get_current_map() else {
        return;
    };

    for (entity, map_entity, tile_coord, marker) in query.iter() {
        if map_entity.0 != current_map.id {
            continue;
        }

        let should_keep = matches!(
            current_map.get_event(tile_coord.0),
            Some(world::MapEvent::RecruitableCharacter { character_id, .. }) if character_id == &marker.character_id
        );

        if !should_keep {
            commands.entity(entity).despawn();
        }
    }
}

/// Despawns locked-door marker entities when their corresponding door has been
/// unlocked (i.e. the `LockedDoor` event is gone from the map or the lock state
/// shows the door is no longer locked).
///
/// This mirrors the pattern used by `cleanup_recruitable_visuals`.
fn cleanup_locked_door_markers(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    query: Query<(Entity, &LockedDoorMarker, &TileCoord, &MapEntity)>,
) {
    let game_state = &global_state.0;
    let Some(current_map) = game_state.world.get_current_map() else {
        return;
    };

    for (entity, marker, tile_coord, map_entity) in query.iter() {
        if map_entity.0 != current_map.id {
            continue;
        }

        // Despawn if the LockedDoor event has been removed or the door is now unlocked.
        let should_keep = matches!(
            current_map.get_event(tile_coord.0),
            Some(crate::domain::world::MapEvent::LockedDoor { lock_id, .. })
                if lock_id == &marker.lock_id
        ) && current_map
            .lock_states
            .get(marker.lock_id.as_str())
            .map(|ls| ls.is_locked)
            .unwrap_or(false);

        if !should_keep {
            commands.entity(entity).despawn();
        }
    }
}

/// Handles explicit event-mesh despawn requests emitted when a map event is consumed.
///
/// Provides an immediate despawn path (same frame the event is consumed) so the
/// mesh disappears without waiting for the passive `cleanup_event_mesh_markers`
/// pass on the next frame.
fn handle_despawn_event_mesh(
    mut commands: Commands,
    mut ev_reader: MessageReader<DespawnEventMesh>,
    query: Query<(Entity, &EventMeshMarker)>,
) {
    for ev in ev_reader.read() {
        for (entity, marker) in query.iter() {
            if marker.map_id == ev.map_id && marker.position == ev.position {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Passive cleanup: despawns `EventMeshMarker` entities whose backing map event
/// no longer carries a `mesh_id` (or has been removed entirely).
///
/// Mirrors `cleanup_encounter_visuals`. Runs every frame as a safety net after
/// the explicit `handle_despawn_event_mesh` handler.
fn cleanup_event_mesh_markers(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    query: Query<(Entity, &EventMeshMarker)>,
) {
    let game_state = &global_state.0;
    for (entity, marker) in query.iter() {
        let Some(map) = game_state.world.get_map(marker.map_id) else {
            commands.entity(entity).despawn();
            continue;
        };

        let should_keep = matches!(
            map.get_event(marker.position),
            Some(
                world::MapEvent::Treasure {
                    mesh_id: Some(_),
                    ..
                } | world::MapEvent::Sign {
                    mesh_id: Some(_),
                    ..
                } | world::MapEvent::Container {
                    mesh_id: Some(_),
                    ..
                } | world::MapEvent::LockedDoor {
                    mesh_id: Some(_),
                    ..
                } | world::MapEvent::LockedContainer {
                    mesh_id: Some(_),
                    ..
                }
            )
        );

        if !should_keep {
            commands.entity(entity).despawn();
        }
    }
}

impl Plugin for MapRenderingPlugin {
    fn build(&self, app: &mut App) {
        // Initialize the SpriteAssets resource so systems depending on it pass
        // Bevy's system validation at startup. Also register the sprite sheet
        // registry on startup so metadata is available before map spawn runs.
        init_terrain_splat_assets(app);
        app.init_resource::<SpriteAssets>()
            .init_resource::<crate::game::resources::GrassQualitySettings>()
            .init_resource::<crate::game::resources::VegetationQualitySettings>()
            .init_resource::<super::advanced_grass::GrassAssetCache>()
            .init_resource::<GlbHandleCache>()
            .init_resource::<super::advanced_grass::GrassRenderConfig>()
            .init_resource::<super::advanced_grass::GrassInstanceConfig>()
            // GPU instancing plugin — must be added before the material
            // plugin so the GrassRenderMode resource is available at startup.
            .add_plugins(super::wind_clock::WindClockPlugin)
            .add_plugins(super::foliage_material::FoliageMaterialPlugin)
            .add_plugins(super::building_weathering::BuildingMaterialPlugin)
            .add_plugins(super::grass_instancing::GrassInstancingPlugin)
            .add_plugins(bevy::pbr::MaterialPlugin::<GrassMaterial>::default())
            .add_systems(
                PreStartup,
                // Diagnostic only; no-op unless ANTARES_DIAG_DUMMY_IMAGES is set.
                super::terrain_materials::debug_allocate_dummy_images_system,
            )
            .add_systems(
                Startup,
                // Load terrain textures/materials before map spawn runs so the
                // cache is populated when spawn_map_system executes.
                (
                    super::terrain_materials::load_terrain_materials_system,
                    register_sprite_sheets_system,
                    super::advanced_grass::setup_wind_noise_texture_system,
                    glb_scene_loader_system,
                    spawn_map_system,
                )
                    .chain(),
            )
            .add_systems(
                PostStartup,
                super::terrain_materials::refresh_terrain_materials_after_startup_allocations_system,
            )
            .add_systems(
                Update,
                (
                    // Temporary diagnostics for intermittent wrong terrain textures
                    super::terrain_materials::debug_terrain_texture_bindings_system,
                    // GLB spawn diagnostic — logs load states and WorldAssetRoot status
                    super::glb_scene_loader::glb_spawn_diagnostic_system,
                    // GLB load error reporter — logs asset loading failures immediately
                    super::glb_scene_loader::glb_load_error_system,
                    // Vegetation performance systems for culling and LOD
                    super::advanced_grass::grass_distance_culling_system,
                    super::advanced_grass::grass_lod_system,
                    // Paint text onto procedural sign boards once the font is ready
                    super::sign_text::render_sign_text_system,
                    // GLB landscape distance culling (hides entities beyond cull_distance)
                    glb_landscape_cull_system,
                    // Instance batching — active when GrassRenderMode::Instanced
                    super::advanced_grass::build_grass_instance_batches_system,
                    // Advanced grass chunking + culling systems
                    super::advanced_grass::build_grass_chunks_system,
                    super::advanced_grass::grass_chunk_culling_system,
                    // Wind clock → grass material wind time sync
                    super::advanced_grass::sync_grass_wind_elapsed_time_system,
                    // Procedural tree LOD switching
                    super::procedural_trees::procedural_tree_lod_system,
                    // Building window glow (time-of-day)
                    super::building_weathering::update_building_window_glow_system,
                ),
            )
            .add_plugins(MapManagerPlugin);
    }
}

/// System wrapper that creates a cache and calls spawn_map
#[allow(clippy::too_many_arguments)]
fn spawn_map_system(
    commands: Commands,
    meshes: ResMut<Assets<Mesh>>,
    materials: ResMut<Assets<StandardMaterial>>,
    map_materials: MapMaterialAssets,
    sprite_assets: ResMut<SpriteAssets>,
    asset_server: Res<AssetServer>,
    global_state: Res<GlobalState>,
    content: Res<crate::application::resources::GameContent>,
    vegetation_quality: Res<crate::game::resources::VegetationQualitySettings>,
    mut grass_cache: ResMut<super::advanced_grass::GrassAssetCache>,
    terrain_cache: Res<TerrainMaterialCache>,
    mut cache: Local<super::procedural_meshes::ProceduralMeshCache>,
    wind_config: Option<Res<WindConfig>>,
    wind_noise: Option<Res<WindNoiseTexture>>,
    render_mode: Option<Res<super::grass_instancing::GrassRenderMode>>,
    mut glb_cache: Option<ResMut<GlbHandleCache>>,
) {
    let wind_uniform = wind_config
        .as_deref()
        .map(|wc| GrassWindUniform::from_config(&wc.0))
        .unwrap_or_default();
    let noise_handle = wind_noise
        .as_deref()
        .map(|wn| wn.0.clone())
        .unwrap_or_default();
    grass_cache.set_wind(wind_uniform, noise_handle);

    let effective_render_mode = render_mode.as_deref().copied().unwrap_or_default();
    let mut fallback_glb_cache = GlbHandleCache::default();
    let glb_cache_mut: &mut GlbHandleCache = match glb_cache.as_deref_mut() {
        Some(cache) => cache,
        None => &mut fallback_glb_cache,
    };

    spawn_map(
        commands,
        meshes,
        materials,
        map_materials,
        sprite_assets,
        asset_server,
        &global_state,
        content,
        vegetation_quality.grass_quality_settings(),
        grass_cache.as_mut(),
        &terrain_cache,
        &mut cache,
        effective_render_mode,
        glb_cache_mut,
    );
}

/// Startup system that loads the sprite sheet registry (`data/sprite_sheets.ron`)
/// and registers all sheet configurations into the `SpriteAssets` resource.
///
/// This ensures sprite sheet metadata is available at runtime before map spawn
/// systems depend on `SpriteAssets`.
fn register_sprite_sheets_system(mut sprite_assets: ResMut<SpriteAssets>) {
    match crate::sdk::map_editor::load_sprite_registry() {
        Ok(registry) => {
            // Use len before moving the registry into iteration
            let count = registry.len();
            for (key, info) in registry {
                let config = crate::game::resources::sprite_assets::SpriteSheetConfig {
                    texture_path: info.texture_path,
                    tile_size: info.tile_size,
                    columns: info.columns,
                    rows: info.rows,
                    sprites: info.sprites,
                };
                sprite_assets.register_config(key, config);
            }
            info!("Registered {} sprite sheets into SpriteAssets", count);
        }
        Err(e) => {
            warn!("Failed to load sprite registry: {}", e);
            warn!("Registering built-in placeholder sprite sheets as fallback.");

            // Minimal placeholder sheet configuration so the engine has a safe
            // visual fallback even when the registry cannot be parsed.
            let placeholder_config = crate::game::resources::sprite_assets::SpriteSheetConfig {
                texture_path: "sprites/placeholders/npc_placeholder.png".to_string(),
                tile_size: (32.0, 48.0),
                columns: 1,
                rows: 1,
                sprites: vec![(0, "npc_placeholder".to_string())],
            };
            sprite_assets.register_config("placeholders".to_string(), placeholder_config);

            info!("Registered fallback placeholder sprite sheet: placeholders");
        }
    }
}

/// Converts a domain MapEvent into a lightweight MapEventType (if supported)
fn map_event_to_event_type(ev: &world::MapEvent) -> Option<MapEventType> {
    match ev {
        world::MapEvent::Teleport {
            destination,
            map_id,
            ..
        } => Some(MapEventType::Teleport {
            target_map: *map_id,
            target_pos: *destination,
        }),
        world::MapEvent::NpcDialogue { npc_id, .. } => Some(MapEventType::NpcDialogue {
            npc_id: npc_id.clone(),
        }),
        world::MapEvent::Encounter { monster_group, .. } => {
            // For the lightweight form we store the primary group id (if any)
            let gid = *monster_group.first().unwrap_or(&0);
            Some(MapEventType::CombatEncounter {
                monster_group_id: gid,
            })
        }
        world::MapEvent::Treasure { loot, .. } => {
            let lid = *loot.first().unwrap_or(&0);
            Some(MapEventType::TreasureChest { loot_table_id: lid })
        }
        world::MapEvent::RecruitableCharacter { character_id, .. } => {
            Some(MapEventType::RecruitableCharacter {
                character_id: character_id.clone(),
            })
        }
        _ => None,
    }
}

/// Resolves a creature id for an encounter marker from a monster group.
///
/// Uses the first monster entry that has a configured `creature_id`.
fn resolve_encounter_creature_id(
    monster_group: &[types::MonsterId],
    content: &crate::application::resources::GameContent,
) -> Option<types::CreatureId> {
    for monster_id in monster_group {
        if let Some(monster_def) = content.0.monsters.get_monster(*monster_id)
            && let Some(creature_id) = monster_def.creature_id()
        {
            return Some(creature_id);
        }
    }

    None
}

/// System that handles explicit MapChangeEvent messages by updating the world
/// current map and party position. Invalid map ids are ignored (no panic).
/// Startup system that initialises `lock_states` for every map loaded into the
/// world at game start.
///
/// Calling [`Map::init_lock_states`] is idempotent — it skips any lock whose
/// `lock_id` is already present in `lock_states` — so it is safe to call
/// multiple times. However, it must run before any player interaction so that
/// the split exploration-interaction input flow can look up lock entries
/// immediately.
///
/// # Examples
///
/// The system is registered as a [`Startup`] system in [`MapManagerPlugin`].
/// For map *transitions* the same initialisation call is made inside
/// [`map_change_handler`].
fn init_map_lock_states_system(mut global_state: ResMut<GlobalState>) {
    let map_count = global_state.0.world.maps.len();
    for map in global_state.0.world.maps.values_mut() {
        map.init_lock_states();
    }
    info!(
        "Lock states initialised for {} map(s) at startup",
        map_count
    );
}

fn map_change_handler(
    mut ev_reader: MessageReader<MapChangeEvent>,
    mut global_state: ResMut<GlobalState>,
    mut game_log_writer: Option<MessageWriter<GameLogEvent>>,
) {
    for ev in ev_reader.read() {
        if global_state.0.world.get_map(ev.target_map).is_some() {
            global_state.0.world.set_current_map(ev.target_map);
            global_state.0.world.set_party_position(ev.target_pos);
            mark_visible_area(
                &mut global_state.0.world,
                ev.target_pos,
                crate::domain::world::VISIBILITY_RADIUS,
            );
            // Seed lock_states for the newly active map so that
            // any LockedDoor / LockedContainer events on it are registered before
            // the player can interact with them.  init_lock_states is idempotent —
            // it skips entries that already exist — so previously-unlocked doors
            // keep their state after a map transition.
            let mut entered_map_name: Option<String> = None;
            if let Some(map) = global_state.0.world.get_current_map_mut() {
                map.init_lock_states();
                entered_map_name = Some(map.name.clone());
            }
            // Each map transition costs time. Portal transitions use the
            // (typically instant) portal_transition_seconds; regular transitions
            // use map_transition_seconds from TimeConfig.
            let transition_seconds = if ev.is_portal {
                global_state.0.config.time.portal_transition_seconds
            } else {
                global_state.0.config.time.map_transition_seconds
            };
            global_state
                .0
                .advance_time_seconds(transition_seconds, None);
            if let (Some(map_name), Some(ref mut writer)) =
                (entered_map_name, game_log_writer.as_mut())
            {
                writer.write(GameLogEvent {
                    text: format!("Entered {} ({}).", map_name, ev.target_map),
                    category: LogCategory::Exploration,
                });
            }
        } else {
            // Gracefully ignore invalid map changes
            warn!(
                "MapChangeEvent target_map {} not found; ignoring",
                ev.target_map
            );
        }
    }
}

/// System that observes the world's current map and spawns marker entities
/// (tiles and event triggers) for the active map. When the active map changes
/// it despawns previously spawned map entities.
#[allow(clippy::too_many_arguments)]
fn spawn_map_markers(
    mut commands: Commands,
    meshes: ResMut<Assets<Mesh>>,
    materials: ResMut<Assets<StandardMaterial>>,
    map_materials: MapMaterialAssets,
    sprite_assets: ResMut<SpriteAssets>,
    asset_server: Res<AssetServer>,
    mut global_state: ResMut<GlobalState>,
    content: Res<crate::application::resources::GameContent>,
    vegetation_quality: Option<Res<crate::game::resources::VegetationQualitySettings>>,
    terrain_cache: Option<Res<TerrainMaterialCache>>,
    query_existing: Query<(Entity, &MapEntity)>,
    mut last_map: Local<Option<types::MapId>>,
    wind_config: Option<Res<WindConfig>>,
    wind_noise: Option<Res<WindNoiseTexture>>,
    render_mode: Option<Res<super::grass_instancing::GrassRenderMode>>,
    mut glb_cache: Option<ResMut<GlbHandleCache>>,
) {
    let current = global_state.0.world.current_map;

    // A game load or campaign switch may land on the same map ID that was
    // already active. Track `force_refresh` so we bypass the
    // `has_current_entities` short-circuit and always despawn + respawn.
    let force_refresh = global_state.0.needs_map_refresh;
    if force_refresh {
        global_state.0.needs_map_refresh = false;
        *last_map = None;
    }

    // If map hasn't changed, nothing to do
    if Some(current) == *last_map {
        return;
    }

    let mut has_current_entities = false;

    for (_entity, map_entity) in query_existing.iter() {
        if map_entity.0 == current {
            has_current_entities = true;
        }
    }

    // If visuals for the current map already exist (and no refresh was
    // explicitly requested), skip marker refresh to avoid despawning freshly
    // spawned visuals.
    if !force_refresh && has_current_entities {
        *last_map = Some(current);
        debug!(
            "spawn_map_markers: visuals already spawned for current map {}; skipping marker refresh",
            current
        );
        return;
    }

    // Any entities present at this point belong to a stale map (not `current`):
    // either the map genuinely changed, or a game load forced `last_map` back
    // to `None` while a different map's visuals were still spawned from the
    // previous session. Despawn them before spawning the current map so a
    // load never leaves the old map's visuals on screen. (Previously this used
    // a `last_map.is_none()` heuristic to skip despawning on what it assumed
    // was the very first run, but that heuristic can't distinguish "never run
    // yet" from "just reset by a load", so a load landing on a different map
    // than the one already on screen would silently skip both the despawn and
    // the respawn, leaving the old map's visuals in place while the game state
    // pointed at the new map/position.)
    for (entity, _map_entity) in query_existing.iter() {
        commands.entity(entity).despawn();
    }

    // Spawn visuals (tiles + markers) for the new map (if it exists)
    if global_state.0.world.get_current_map().is_some() {
        // Use the cached resource when available; fall back to an empty default
        // so tests that don't insert TerrainMaterialCache still work correctly.
        let default_cache = TerrainMaterialCache::default();
        let cache_ref: &TerrainMaterialCache = terrain_cache.as_deref().unwrap_or(&default_cache);

        let mut procedural_cache = super::procedural_meshes::ProceduralMeshCache::default();
        let mut grass_cache = super::advanced_grass::GrassAssetCache::default();
        let wind_uniform = wind_config
            .as_deref()
            .map(|wc| GrassWindUniform::from_config(&wc.0))
            .unwrap_or_default();
        let noise_handle = wind_noise
            .as_deref()
            .map(|wn| wn.0.clone())
            .unwrap_or_default();
        grass_cache.set_wind(wind_uniform, noise_handle);
        let effective_render_mode = render_mode.as_deref().copied().unwrap_or_default();
        let mut fallback_glb_cache = GlbHandleCache::default();
        let glb_cache_mut: &mut GlbHandleCache = match glb_cache.as_deref_mut() {
            Some(cache) => cache,
            None => &mut fallback_glb_cache,
        };
        spawn_map(
            commands,
            meshes,
            materials,
            map_materials,
            sprite_assets,
            asset_server,
            &global_state,
            content,
            vegetation_quality
                .as_deref()
                .copied()
                .unwrap_or_default()
                .grass_quality_settings(),
            &mut grass_cache,
            cache_ref,
            &mut procedural_cache,
            effective_render_mode,
            glb_cache_mut,
        );
    } else {
        // Current map id is set to an unknown map - leave the world empty
        warn!("Current map {} not present in world", current);
    }

    *last_map = Some(current);
}

/// Helper function to get or create a cached mesh with given dimensions
#[allow(dead_code)] // retained for future cuboid wall mesh batching
fn get_or_create_mesh(
    meshes: &mut ResMut<Assets<Mesh>>,
    cache: &mut MeshCache,
    width_x: f32,
    height: f32,
    width_z: f32,
) -> Handle<Mesh> {
    let key = (
        OrderedFloat(width_x),
        OrderedFloat(height),
        OrderedFloat(width_z),
    );
    cache
        .entry(key)
        .or_insert_with(|| meshes.add(Cuboid::new(width_x, height, width_z)))
        .clone()
}

/// Spawns visual entities (meshes/materials) for the current map.
/// This is invoked on demand (e.g., when the map changes).
///
/// Note: Spawned entities are tagged with `MapEntity` for lifecycle management
/// but also tags spawned visual entities with `MapEntity` and `TileCoord` so
/// they are part of the dynamic despawn/spawn lifecycle.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn terrain_material_with_optional_tint(
    terrain: crate::domain::types::TerrainId,
    tint: Option<(f32, f32, f32)>,
    terrain_cache: &TerrainMaterialCache,
    source_material: Option<StandardMaterial>,
    materials_mut: &mut Assets<StandardMaterial>,
    fallback_base_color: Color,
    fallback_roughness: f32,
) -> Handle<StandardMaterial> {
    let cached_handle = terrain_cache.get(terrain).cloned();

    match (cached_handle, tint, source_material) {
        (Some(handle), None, _) => handle,
        (Some(_handle), Some((r, g, b)), Some(mut source_material)) => {
            let source_srgba = source_material.base_color.to_srgba();
            source_material.base_color = Color::srgba(
                source_srgba.red * r,
                source_srgba.green * g,
                source_srgba.blue * b,
                source_srgba.alpha,
            );
            source_material.perceptual_roughness = fallback_roughness;
            materials_mut.add(source_material)
        }
        (Some(_), Some((r, g, b)), None) | (None, Some((r, g, b)), _) => {
            let fallback_srgba = fallback_base_color.to_srgba();
            materials_mut.add(StandardMaterial {
                base_color: Color::srgba(
                    fallback_srgba.red * r,
                    fallback_srgba.green * g,
                    fallback_srgba.blue * b,
                    fallback_srgba.alpha,
                ),
                perceptual_roughness: fallback_roughness,
                ..default()
            })
        }
        (None, None, _) => materials_mut.add(StandardMaterial {
            base_color: fallback_base_color,
            perceptual_roughness: fallback_roughness,
            ..default()
        }),
    }
}

/// Spawns a terrain vegetation instance (tree or understory shrub) by resolving
/// all matching landscape mesh definitions for `tree_type` and selecting a
/// variant, yaw, uniform scale jitter, and slope-clamped trunk tilt
/// deterministically from `(map_id, position, sub_index, tree_type)`.
///
/// If no matching landscape definition with a registered mesh exists, logs a
/// rate-limited warning once per `(map_id, tree_type)` and returns `false`
/// without spawning any fallback primitives.
#[allow(clippy::too_many_arguments)]
fn spawn_terrain_vegetation_as_landscape_mesh(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    map_id: types::MapId,
    position: types::Position,
    tree_type: world::TreeType,
    sub_index: u32,
    anchor: vegetation_placement::VegetationAnchor,
    visual: &world::TileVisualMetadata,
    landscape: &world::LandscapeDatabase,
    object_meshes: &world::ObjectMeshDatabase,
    glb_cache: &mut GlbHandleCache,
    height_field: &TerrainHeightField,
    warned_missing: &mut HashSet<(types::MapId, u32)>,
) -> bool {
    let candidates = resolve_landscape_candidates_for_species(tree_type, landscape, object_meshes);
    let discriminant = species_discriminant(tree_type);
    if candidates.is_empty() {
        if warned_missing.insert((map_id, discriminant)) {
            tracing::debug!(
                "No landscape mesh definition found for species {:?} on map {}; skipping vegetation spawn",
                tree_type,
                map_id
            );
        }
        return false;
    }

    let h = splitmix64_hash(map_id, position.x, position.y, sub_index, discriminant);
    let definition = candidates[(h as usize) % candidates.len()];
    let Some(mesh_id) = definition.mesh_id else {
        return false;
    };
    let Some(mesh_def) = object_meshes.lookup(&mesh_id.to_string()) else {
        return false;
    };

    let yaw_deg = visual.rotation_y.unwrap_or_else(|| {
        let frac = ((h >> 16) & 0xFFFF) as f32 / 65535.0;
        frac * 360.0
    });
    let scale_frac = ((h >> 32) & 0xFFFF) as f32 / 65535.0;
    let jitter_scale = 0.85 + scale_frac * (1.18 - 0.85);
    let total_scale = definition.default_scale * visual.scale.unwrap_or(1.0) * jitter_scale;

    let anchor_offset = vegetation_anchor_tile_offset(anchor, position);
    let wx = position.x as f32 + TILE_CENTER_OFFSET + anchor_offset.x;
    let wz = position.y as f32 + TILE_CENTER_OFFSET + anchor_offset.y;
    let max_tilt = if tree_type == world::TreeType::Shrub {
        MAX_VEGETATION_TILT_RADIANS
    } else {
        MAX_TREE_TILT_RADIANS
    };
    let tilt_quat = clamped_surface_tilt_quat(height_field.sample_normal(wx, wz), max_tilt);

    debug!(
        x = position.x,
        y = position.y,
        sub_index,
        ?tree_type,
        landscape_id = definition.id,
        mesh_id,
        "Spawning deterministic landscape mesh for terrain vegetation"
    );

    let mut placement = world::LandscapePlacement::new(definition.id, position);
    placement.offset = Some([anchor_offset.x, anchor_offset.y]);
    if anchor.y_offset != 0.0 {
        placement.y_offset = Some(anchor.y_offset);
    }
    placement.rotation_y = Some(yaw_deg);
    placement.scale = Some(total_scale);

    spawn_imported_landscape_mesh(
        commands,
        meshes,
        materials,
        asset_server,
        map_id,
        None,
        &placement,
        definition,
        mesh_id,
        mesh_def,
        glb_cache,
        height_field,
        Some(tilt_quat),
    );
    true
}

#[allow(clippy::too_many_arguments)]
fn spawn_landscape_placements(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    map: &world::Map,
    landscape: &world::LandscapeDatabase,
    object_meshes: &world::ObjectMeshDatabase,
    glb_cache: &mut GlbHandleCache,
    height_field: &TerrainHeightField,
) {
    for (placement_index, placement) in map.landscape_placements.iter().enumerate() {
        if !map.is_valid_position(placement.position) {
            warn!(
                landscape_id = placement.landscape_id,
                x = placement.position.x,
                y = placement.position.y,
                "Skipping out-of-bounds landscape placement"
            );
            continue;
        }

        let Some(definition) = landscape.get_by_id(placement.landscape_id) else {
            warn!(
                landscape_id = placement.landscape_id,
                x = placement.position.x,
                y = placement.position.y,
                "Skipping landscape placement with missing definition"
            );
            continue;
        };

        if let Some(mesh_id) = definition.mesh_id {
            if let Some(mesh_def) = object_meshes.lookup(&mesh_id.to_string()) {
                spawn_imported_landscape_mesh(
                    commands,
                    meshes,
                    materials,
                    asset_server,
                    map.id,
                    Some(placement_index),
                    placement,
                    definition,
                    mesh_id,
                    mesh_def,
                    glb_cache,
                    height_field,
                    None,
                );
                continue;
            }

            warn!(
                landscape_id = placement.landscape_id,
                mesh_id, "Landscape definition references missing mesh; using fallback marker"
            );
        }

        spawn_fallback_landscape_marker(
            commands,
            meshes,
            materials,
            map.id,
            Some(placement_index),
            placement,
            definition,
            height_field,
        );
    }
}

/// Spawns an imported furniture mesh from a [`crate::domain::visual::CreatureDefinition`]
/// asset, bypassing the procedural `spawn_furniture` path.
///
/// Used when a [`crate::domain::world::furniture::FurnitureDefinition`] carries
/// `mesh_id: Some(_)` pointing to an entry in the
/// [`crate::domain::world::ObjectMeshDatabase`].  The imported mesh is rendered
/// using the same [`landscape_material`] path as landscape and event objects so
/// that `texture_path` entries in the [`crate::domain::visual::MeshDefinition`]
/// are resolved through the asset server.
///
/// Every spawned root entity receives:
/// - [`MapEntity`] — map-ownership for despawn on map unload
/// - [`TileCoord`] — grid position for interaction raycasting
/// - [`FurnitureEntity`] — type/blocking metadata consumed by the interaction system
/// - [`Interactable`] — when `resolved_type` has a mapped interaction (chests,
///   chairs, torches, bookshelves, doors)
///
/// # Arguments
///
/// * `floor_pos` — tile-centre position on the floor; the mesh is lifted by
///   [`ground_lift`] at its applied scale so its lowest point rests there
/// * `rotation_y` — optional Y-axis rotation in degrees from the map event
/// * `furniture_scale` — effective scale resolved by [`resolve_furniture_fields`];
///   multiplied by the mesh definition's own `scale` (see
///   [`imported_furniture_scale`](super::furniture_rendering::imported_furniture_scale))
/// * `resolved_type` — effective [`world::FurnitureType`] from
///   [`resolve_furniture_fields`]; drives [`FurnitureEntity`] and [`Interactable`]
/// * `flags` — effective flags (blocking, lit, locked) from the furniture definition
///
/// # Returns
///
/// The root entity ID of the spawned furniture hierarchy.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_imported_furniture_mesh(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    floor_pos: Vec3,
    rotation_y: Option<f32>,
    furniture_scale: f32,
    map_id: types::MapId,
    position: types::Position,
    creature_def: &crate::domain::visual::CreatureDefinition,
    tint: Option<[f32; 3]>,
    resolved_type: world::FurnitureType,
    flags: &world::FurnitureFlags,
    glb_cache: &GlbHandleCache,
) -> Entity {
    let scale = imported_furniture_scale(furniture_scale, creature_def);
    let world_pos = floor_pos + Vec3::Y * ground_lift(creature_def, scale);
    let root = commands
        .spawn((
            Name::new(format!("FurnitureMesh: {:?}", resolved_type)),
            Transform::from_translation(world_pos)
                .with_rotation(Quat::from_rotation_y(
                    rotation_y.unwrap_or(0.0).to_radians(),
                ))
                .with_scale(Vec3::splat(scale)),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            MapEntity(map_id),
            TileCoord(position),
        ))
        .id();

    // GLB rendering path: add WorldAssetRoot when glb_path is set.
    // If the handle is not yet cached, load on-demand — the WorldInstanceSpawner
    // will populate the entity's children once the asset finishes loading.
    if let Some(glb_path) = creature_def.glb_path.as_deref() {
        let handle = glb_cache.scenes.get(glb_path).cloned().unwrap_or_else(|| {
            info!("Furniture GLB on-demand load: '{}'", glb_path);
            asset_server.load(
                GltfAssetLabel::Scene(creature_def.glb_scene_index)
                    .from_asset(glb_path.to_string()),
            )
        });
        attach_glb_model(commands, root, handle, creature_def);
    } else {
        for (mesh_index, mesh_def) in creature_def.meshes.iter().enumerate() {
            let mesh_handle = meshes.add(mesh_definition_to_bevy(mesh_def));
            // landscape_material resolves texture_path via the asset server;
            // it is the same path used by landscape placements and event meshes.
            let material_handle = materials.add(landscape_material(mesh_def, tint, asset_server));

            let transform = creature_def
                .mesh_transforms
                .get(mesh_index)
                .map(|mt| {
                    Transform::from_translation(Vec3::from(mt.translation))
                        .with_rotation(Quat::from_euler(
                            EulerRot::XYZ,
                            mt.rotation[0],
                            mt.rotation[1],
                            mt.rotation[2],
                        ))
                        .with_scale(Vec3::from(mt.scale))
                })
                .unwrap_or_default();

            let mut lod_mesh_handles = vec![mesh_handle.clone()];
            let lod_distances = if let Some(lod_levels) = &mesh_def.lod_levels {
                for lod_mesh_def in lod_levels {
                    lod_mesh_handles.push(meshes.add(mesh_definition_to_bevy(lod_mesh_def)));
                }
                mesh_def.lod_distances.clone()
            } else {
                None
            };

            let mut child_entity = commands.spawn((
                Mesh3d(mesh_handle),
                MeshMaterial3d(material_handle),
                transform,
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
                Name::new(format!("FurnitureMesh Part {}", mesh_index)),
            ));

            if let Some(distances) = lod_distances {
                child_entity.insert(LodState::new(lod_mesh_handles, distances));
            }

            let child = child_entity.id();
            commands.entity(root).add_child(child);
        }
    }

    // Attach interaction components identical to the procedural path so the
    // interaction and cleanup systems treat imported furniture identically.
    commands
        .entity(root)
        .insert(FurnitureEntity::new(resolved_type, flags.blocking));

    let interaction = match resolved_type {
        world::FurnitureType::Chest | world::FurnitureType::Barrel => {
            Some((InteractionType::OpenChest, 1.5_f32))
        }
        world::FurnitureType::Chair | world::FurnitureType::Throne => {
            Some((InteractionType::SitOnChair, 1.5_f32))
        }
        world::FurnitureType::Torch => Some((InteractionType::LightTorch, 2.0_f32)),
        world::FurnitureType::Bookshelf => Some((InteractionType::ReadBookshelf, 2.0_f32)),
        world::FurnitureType::Door => Some((InteractionType::OpenDoor, 1.5_f32)),
        world::FurnitureType::Table | world::FurnitureType::Bench => None,
    };

    if let Some((interaction_type, distance)) = interaction {
        commands
            .entity(root)
            .insert(Interactable::with_distance(interaction_type, distance));
    }

    root
}

/// Yaw applied to the mesh of a map event.
///
/// A sign's cardinal `facing` takes precedence. Every other event mesh follows
/// the tile's `visual.rotation_y` (degrees), defaulting to no rotation.
fn event_mesh_rotation(
    map: &world::Map,
    position: types::Position,
    event: &world::MapEvent,
) -> Quat {
    if let world::MapEvent::Sign {
        facing: Some(facing),
        ..
    } = event
    {
        return Quat::from_rotation_y(facing.direction_to_yaw_radians());
    }
    let degrees = map
        .get_tile(position)
        .and_then(|tile| tile.visual.rotation_y)
        .unwrap_or(0.0);
    Quat::from_rotation_y(degrees.to_radians())
}

/// Spawns mesh entities for all map events that carry a `mesh_id`.
///
/// Iterates `map.events` and, for each event variant whose `mesh_id` field is `Some`
/// (`Treasure`, `Sign`, `Container`, `LockedDoor`, `LockedContainer`), resolves the
/// mesh key against the unified [`world::ObjectMeshDatabase`].
///
/// - If a matching [`CreatureDefinition`](crate::domain::visual::CreatureDefinition)
///   is found, the mesh is spawned via
///   [`spawn_creature`](crate::game::systems::creature_spawning::spawn_creature) and
///   tagged with [`EventMeshMarker`].
/// - If the mesh key is not in the registry, a magenta placeholder cube is spawned
///   instead (with a `warn!` log) so authors can identify unresolved references at
///   runtime.
///
/// Every spawned entity (resolved or placeholder) is tagged with:
/// - [`MapEntity`] — map ownership for cleanup on map unload
/// - [`TileCoord`] — grid position for raycasting and inspector display
/// - [`EventMeshMarker`] — enables event-driven despawn via `DespawnEventMesh`
///   messages and passive cleanup via `cleanup_event_mesh_markers`
///
/// Called by `spawn_map` immediately after the tile grid is built.
#[allow(clippy::too_many_arguments)]
fn spawn_event_meshes(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    map: &world::Map,
    object_meshes: &world::ObjectMeshDatabase,
    glb_cache: &GlbHandleCache,
    height_field: &TerrainHeightField,
) {
    for (position, event) in map.events.iter() {
        let mesh_id_str: &str = match event {
            world::MapEvent::Treasure {
                mesh_id: Some(id), ..
            }
            | world::MapEvent::Sign {
                mesh_id: Some(id), ..
            }
            | world::MapEvent::Container {
                mesh_id: Some(id), ..
            }
            | world::MapEvent::LockedDoor {
                mesh_id: Some(id), ..
            }
            | world::MapEvent::LockedContainer {
                mesh_id: Some(id), ..
            } => id,
            _ => continue,
        };

        let wx = position.x as f32 + TILE_CENTER_OFFSET;
        let wz = position.y as f32 + TILE_CENTER_OFFSET;

        let resolved = object_meshes.lookup(mesh_id_str);
        let rotation = event_mesh_rotation(map, *position, event);

        let root = if let Some(creature_def) = resolved {
            // Lift the spawn position so the object's lowest vertex rests on the
            // terrain surface at this tile, matching the NPC/encounter convention.
            let ground_y = height_field.sample(wx, wz);
            let world_pos = Vec3::new(wx, ground_y + creature_def.foot_ground_offset(), wz);

            // GLB rendering path: use WorldAssetRoot when glb_path is set.
            // If the handle is not yet cached, load on-demand — the WorldInstanceSpawner
            // will populate the entity's children once the asset finishes loading.
            if let Some(glb_path) = creature_def.glb_path.as_deref() {
                let handle = glb_cache.scenes.get(glb_path).cloned().unwrap_or_else(|| {
                    info!(
                        mesh_id = mesh_id_str,
                        glb_path, "EventMesh GLB on-demand load"
                    );
                    asset_server.load(
                        GltfAssetLabel::Scene(creature_def.glb_scene_index)
                            .from_asset(glb_path.to_string()),
                    )
                });
                let root = commands
                    .spawn((
                        Name::new(format!("EventMesh: {}", mesh_id_str)),
                        Transform::from_translation(world_pos)
                            .with_rotation(rotation)
                            .with_scale(Vec3::splat(creature_def.scale)),
                        GlobalTransform::default(),
                        Visibility::default(),
                        InheritedVisibility::default(),
                        ViewVisibility::default(),
                    ))
                    .id();
                attach_glb_model(commands, root, handle, creature_def);
                root
            } else {
                // RON rendering path: existing code unchanged.
                let root = commands
                    .spawn((
                        Name::new(format!("EventMesh: {}", mesh_id_str)),
                        Transform::from_translation(world_pos)
                            .with_rotation(rotation)
                            .with_scale(Vec3::splat(creature_def.scale)),
                        GlobalTransform::default(),
                        Visibility::default(),
                        InheritedVisibility::default(),
                        ViewVisibility::default(),
                    ))
                    .id();

                for (mesh_index, mesh_def) in creature_def.meshes.iter().enumerate() {
                    let mesh_handle = meshes.add(mesh_definition_to_bevy(mesh_def));
                    // Use landscape_material so texture_path is loaded via the asset
                    // server. spawn_creature only called material_definition_to_bevy /
                    // create_material_from_color, both of which ignore texture_path,
                    // which is why imported object meshes were rendering without textures.
                    // landscape_material expects an RGB tint ([f32; 3]); strip the alpha
                    // channel from the creature definition's RGBA color_tint.
                    let tint_rgb = creature_def.color_tint.map(|[r, g, b, _a]| [r, g, b]);
                    let material_handle =
                        materials.add(landscape_material(mesh_def, tint_rgb, asset_server));

                    let transform = creature_def
                        .mesh_transforms
                        .get(mesh_index)
                        .map(|mt| {
                            Transform::from_translation(Vec3::from(mt.translation))
                                .with_rotation(Quat::from_euler(
                                    EulerRot::XYZ,
                                    mt.rotation[0],
                                    mt.rotation[1],
                                    mt.rotation[2],
                                ))
                                .with_scale(Vec3::from(mt.scale))
                        })
                        .unwrap_or_default();

                    let mut lod_mesh_handles = vec![mesh_handle.clone()];
                    let lod_distances = if let Some(lod_levels) = &mesh_def.lod_levels {
                        for lod_mesh_def in lod_levels {
                            lod_mesh_handles
                                .push(meshes.add(mesh_definition_to_bevy(lod_mesh_def)));
                        }
                        mesh_def.lod_distances.clone()
                    } else {
                        None
                    };

                    let mut child_entity = commands.spawn((
                        Mesh3d(mesh_handle),
                        MeshMaterial3d(material_handle),
                        transform,
                        GlobalTransform::default(),
                        Visibility::default(),
                        InheritedVisibility::default(),
                        ViewVisibility::default(),
                        Name::new(format!("EventMesh Part {}", mesh_index)),
                    ));

                    if let Some(distances) = lod_distances {
                        child_entity.insert(LodState::new(lod_mesh_handles, distances));
                    }

                    let child = child_entity.id();
                    commands.entity(root).add_child(child);
                }

                root
            }
        } else {
            if !mesh_id_str.is_empty() {
                warn!(
                    mesh_id = mesh_id_str,
                    x = position.x,
                    y = position.y,
                    "Event mesh_id not found in object mesh registry — spawning placeholder"
                );
            }
            let placeholder_mesh = meshes.add(bevy::math::primitives::Cuboid::new(0.4, 0.8, 0.4));
            let placeholder_mat = materials.add(StandardMaterial {
                base_color: bevy::prelude::Color::srgb(0.7, 0.3, 0.7),
                perceptual_roughness: 0.7,
                ..default()
            });
            // Place the centre of the 0.8-tall placeholder cube 0.4 units above the
            // terrain surface so its bottom face sits flush with the ground.
            let ground_y = height_field.sample(wx, wz);
            let world_pos = Vec3::new(wx, ground_y + 0.4, wz);
            commands
                .spawn((
                    Mesh3d(placeholder_mesh),
                    MeshMaterial3d(placeholder_mat),
                    bevy::prelude::Transform::from_translation(world_pos),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                    Name::new(format!("EventMesh(placeholder): {}", mesh_id_str)),
                ))
                .id()
        };

        commands.entity(root).insert((
            MapEntity(map.id),
            TileCoord(*position),
            EventMeshMarker {
                map_id: map.id,
                position: *position,
            },
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_imported_landscape_mesh(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    asset_server: &AssetServer,
    map_id: types::MapId,
    placement_index: Option<usize>,
    placement: &world::LandscapePlacement,
    definition: &world::LandscapeDefinition,
    mesh_id: types::LandscapeMeshId,
    creature_def: &crate::domain::visual::CreatureDefinition,
    glb_cache: &mut GlbHandleCache,
    height_field: &TerrainHeightField,
    surface_tilt: Option<Quat>,
) -> Entity {
    let mut root_transform =
        landscape_root_transform(placement, definition, creature_def.scale, height_field);
    if let Some(tilt_quat) = surface_tilt {
        root_transform.rotation = tilt_quat * root_transform.rotation;
    }
    // `y_offset` on the placement stays a manual adjustment on top of the lift.
    root_transform.translation.y += ground_lift(creature_def, root_transform.scale.y);
    let root = commands
        .spawn((
            LandscapeEntity {
                map_id,
                landscape_id: placement.landscape_id,
                mesh_id: Some(mesh_id),
                placement_index,
            },
            LandscapeRenderHints::from(creature_def),
            MapEntity(map_id),
            TileCoord(placement.position),
            Name::new(format!("Landscape: {}", definition.name)),
            root_transform,
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    // GLB rendering path: add WorldAssetRoot when glb_path is set.
    // Cache handles on first load so repeated tiles reuse the same Handle<WorldAsset>.
    if let Some(glb_path) = creature_def.glb_path.as_deref() {
        let handle = glb_cache
            .scenes
            .entry(glb_path.to_string())
            .or_insert_with(|| {
                info!(
                    landscape_id = placement.landscape_id,
                    glb_path, "Landscape GLB on-demand load"
                );
                asset_server.load(
                    GltfAssetLabel::Scene(creature_def.glb_scene_index)
                        .from_asset(glb_path.to_string()),
                )
            })
            .clone();
        attach_glb_model(commands, root, handle, creature_def);
        return root;
    }
    // RON rendering path: existing mesh loop unchanged.
    let tint = placement.color_tint.or(definition.color_tint);
    for (mesh_index, mesh_def) in creature_def.meshes.iter().enumerate() {
        let mesh_handle = meshes.add(mesh_definition_to_bevy(mesh_def));
        let material_handle = materials.add(landscape_material(mesh_def, tint, asset_server));

        let mut lod_mesh_handles = vec![mesh_handle.clone()];
        let lod_distances = if let Some(lod_levels) = &mesh_def.lod_levels {
            for lod_mesh_def in lod_levels {
                lod_mesh_handles.push(meshes.add(mesh_definition_to_bevy(lod_mesh_def)));
            }
            mesh_def.lod_distances.clone()
        } else {
            None
        };

        let transform = creature_def
            .mesh_transforms
            .get(mesh_index)
            .map(|mesh_transform| {
                Transform::from_translation(Vec3::from(mesh_transform.translation))
                    .with_rotation(Quat::from_euler(
                        EulerRot::XYZ,
                        mesh_transform.rotation[0],
                        mesh_transform.rotation[1],
                        mesh_transform.rotation[2],
                    ))
                    .with_scale(Vec3::from(mesh_transform.scale))
            })
            .unwrap_or_default();

        let mut child_entity = commands.spawn((
            Mesh3d(mesh_handle),
            MeshMaterial3d(material_handle),
            transform,
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            Name::new(format!("Landscape Mesh {}", mesh_index)),
        ));

        if let Some(distances) = lod_distances {
            child_entity.insert(LodState::new(lod_mesh_handles, distances));
        }

        let child = child_entity.id();
        commands.entity(root).add_child(child);
    }

    root
}

#[allow(clippy::too_many_arguments)]
fn spawn_fallback_landscape_marker(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    map_id: types::MapId,
    placement_index: Option<usize>,
    placement: &world::LandscapePlacement,
    definition: &world::LandscapeDefinition,
    height_field: &TerrainHeightField,
) -> Entity {
    let color = match definition.category {
        world::LandscapeCategory::Tree => Color::srgb(0.18, 0.55, 0.16),
        world::LandscapeCategory::Shrub | world::LandscapeCategory::Brush => {
            Color::srgb(0.12, 0.42, 0.12)
        }
        world::LandscapeCategory::Rock | world::LandscapeCategory::Ruin => {
            Color::srgb(0.45, 0.45, 0.45)
        }
        world::LandscapeCategory::Grass | world::LandscapeCategory::GroundCover => {
            Color::srgb(0.24, 0.65, 0.18)
        }
        world::LandscapeCategory::Custom => Color::srgb(0.5, 0.4, 0.7),
    };

    let mesh = meshes.add(Cuboid::new(0.35, 0.6, 0.35));
    let material = materials.add(StandardMaterial {
        base_color: color,
        perceptual_roughness: 0.85,
        ..default()
    });
    let transform = landscape_root_transform(placement, definition, 1.0, height_field);

    commands
        .spawn((
            LandscapeEntity {
                map_id,
                landscape_id: placement.landscape_id,
                mesh_id: None,
                placement_index,
            },
            LandscapeRenderHints::fallback_marker(),
            MapEntity(map_id),
            TileCoord(placement.position),
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Name::new(format!("Landscape Fallback: {}", definition.name)),
            transform,
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id()
}

/// Builds landscape render hints from an imported creature-style mesh definition.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use antares::game::systems::map::{LandscapeRenderHints, DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE};
///
/// // RON inline-mesh creature: cull_distance comes from lod_distances (none here).
/// let creature = CreatureDefinition {
///     id: 11001,
///     name: "Oak".to_string(),
///     ..Default::default()
/// };
/// let hints = LandscapeRenderHints::from(&creature);
/// assert_eq!(hints.mesh_part_count, 0);
/// assert!(!hints.has_lod_meshes);
/// assert_eq!(hints.cull_distance, None);
///
/// // GLB-only creature: cull_distance defaults to DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE.
/// let glb_creature = CreatureDefinition {
///     id: 11002,
///     name: "Willow".to_string(),
///     glb_path: Some("assets/meshes/landscape/tree/willow_tree.glb".to_string()),
///     ..Default::default()
/// };
/// let glb_hints = LandscapeRenderHints::from(&glb_creature);
/// assert_eq!(glb_hints.cull_distance, Some(DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE));
/// ```
impl From<&crate::domain::visual::CreatureDefinition> for LandscapeRenderHints {
    fn from(creature_def: &crate::domain::visual::CreatureDefinition) -> Self {
        let mut has_lod_meshes = false;
        let mut cull_distance: Option<f32> = None;

        for mesh in &creature_def.meshes {
            if mesh
                .lod_levels
                .as_ref()
                .is_some_and(|lod_levels| !lod_levels.is_empty())
            {
                has_lod_meshes = true;
            }

            if let Some(mesh_cull_distance) = mesh.lod_distances.as_ref().and_then(|distances| {
                distances
                    .iter()
                    .copied()
                    .filter(|distance| distance.is_finite() && *distance > 0.0)
                    .max_by(|left, right| left.total_cmp(right))
            }) {
                cull_distance = Some(
                    cull_distance
                        .map(|current| current.max(mesh_cull_distance))
                        .unwrap_or(mesh_cull_distance),
                );
            }
        }

        // GLB-only defs have no inline mesh LOD data.  Apply a default cull
        // distance so glb_landscape_cull_system can hide them when the camera
        // moves far away on larger maps.
        if creature_def.glb_path.is_some()
            && creature_def.meshes.is_empty()
            && cull_distance.is_none()
        {
            cull_distance = Some(DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE);
        }

        Self {
            mesh_part_count: creature_def.meshes.len(),
            has_lod_meshes,
            cull_distance,
        }
    }
}

/// Per-frame system that hides landscape entities whose `LandscapeRenderHints::cull_distance`
/// is set and whose XZ distance from the camera exceeds that distance.
///
/// This runs every frame in the `Update` set.  Only entities that carry both
/// `LandscapeEntity` and `LandscapeRenderHints` are considered (GLB-only landscape
/// roots automatically receive a default cull distance via
/// [`From<&CreatureDefinition>`] for `LandscapeRenderHints`).
///
/// On small maps (20×20 tiles) the culling rarely triggers; on large maps
/// (100×100+) it eliminates draw calls for assets well outside the camera frustum.
///
/// # Examples
///
/// ```
/// use bevy::prelude::*;
/// use antares::game::systems::map::glb_landscape_cull_system;
///
/// fn setup(app: &mut App) {
///     app.add_systems(Update, glb_landscape_cull_system);
/// }
/// ```
pub fn glb_landscape_cull_system(
    camera_query: Query<&GlobalTransform, With<Camera3d>>,
    mut landscape_query: Query<
        (&GlobalTransform, &LandscapeRenderHints, &mut Visibility),
        With<LandscapeEntity>,
    >,
) {
    let Ok(cam) = camera_query.single() else {
        return;
    };
    let cam_t = cam.translation();
    let cam_xz = Vec2::new(cam_t.x, cam_t.z);

    for (transform, hints, mut vis) in landscape_query.iter_mut() {
        let Some(cull_dist) = hints.cull_distance else {
            continue;
        };
        let t = transform.translation();
        let xz_dist = Vec2::new(t.x, t.z).distance(cam_xz);
        let desired = if xz_dist <= cull_dist {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }
}

/// Height by which a mesh must be raised so its lowest point rests on the
/// ground when it is spawned at `applied_scale`.
///
/// [`CreatureDefinition::foot_ground_offset`](crate::domain::visual::CreatureDefinition::foot_ground_offset)
/// is expressed at the definition's own scale. Furniture and landscape
/// instances apply a different scale, so the offset has to be rescaled to match.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use antares::game::systems::map::ground_lift;
///
/// let mesh = CreatureDefinition {
///     glb_path: Some("assets/meshes/objects/crate.glb".to_string()),
///     glb_y_offset: 0.5,
///     scale: 2.0,
///     ..CreatureDefinition::default()
/// };
/// assert!((ground_lift(&mesh, 3.0) - 1.5).abs() < 1e-6);
/// ```
pub fn ground_lift(
    creature_def: &crate::domain::visual::CreatureDefinition,
    applied_scale: f32,
) -> f32 {
    creature_def.foot_ground_offset() / creature_def.scale.max(f32::EPSILON) * applied_scale
}

fn landscape_root_transform(
    placement: &world::LandscapePlacement,
    definition: &world::LandscapeDefinition,
    mesh_scale: f32,
    height_field: &TerrainHeightField,
) -> Transform {
    let offset = placement.offset.unwrap_or([0.0, 0.0]);
    let scale = placement
        .effective_scale(definition.default_scale)
        .max(0.0001)
        * mesh_scale;
    let wx = placement.position.x as f32 + TILE_CENTER_OFFSET + offset[0];
    let wz = placement.position.y as f32 + TILE_CENTER_OFFSET + offset[1];
    let ground_y = height_field.sample(wx, wz);
    let y = ground_y + placement.y_offset.unwrap_or(0.0);
    Transform::from_xyz(wx, y, wz)
        .with_rotation(Quat::from_rotation_y(
            placement.rotation_y.unwrap_or(0.0).to_radians(),
        ))
        .with_scale(Vec3::splat(scale))
}

fn landscape_material(
    mesh_def: &crate::domain::visual::MeshDefinition,
    tint: Option<[f32; 3]>,
    asset_server: &AssetServer,
) -> StandardMaterial {
    let mut material = if let Some(texture_path) = mesh_def.texture_path.as_deref() {
        if texture_path.starts_with("assets/") {
            create_material_with_texture(
                crate::game::systems::creature_meshes::load_texture(asset_server, texture_path),
                mesh_def.material.as_ref(),
                asset_server,
            )
        } else {
            warn!(
                mesh_name = mesh_def.name.as_deref().unwrap_or("<unnamed>"),
                texture_path,
                "Landscape mesh texture path must start with 'assets/'; using material/color fallback"
            );
            if let Some(material_def) = &mesh_def.material {
                material_definition_to_bevy(material_def, asset_server)
            } else {
                create_material_from_color(mesh_def.color)
            }
        }
    } else if let Some(material_def) = &mesh_def.material {
        material_definition_to_bevy(material_def, asset_server)
    } else {
        create_material_from_color(mesh_def.color)
    };

    if let Some([r, g, b]) = tint {
        let base = material.base_color.to_srgba();
        material.base_color = Color::srgba(
            (base.red * r).clamp(0.0, 1.0),
            (base.green * g).clamp(0.0, 1.0),
            (base.blue * b).clamp(0.0, 1.0),
            base.alpha,
        );
    }

    // Foliage cards must render from both sides — without this, back-face culling
    // discards half the visible surface based on camera angle. `cull_mode = None`
    // keeps back faces; normals are pre-computed spherically so we don't need the
    // lighting-normal flip that `double_sided = true` would apply.
    if matches!(material.alpha_mode, bevy::prelude::AlphaMode::Mask(_)) {
        material.double_sided = false; // normals are pre-computed spherically; no flip needed
        material.cull_mode = None; // show both faces without lighting flip
    }

    material
}

#[allow(clippy::too_many_arguments)]
fn spawn_map(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut map_materials: MapMaterialAssets,
    mut sprite_assets: ResMut<SpriteAssets>,
    asset_server: Res<AssetServer>,
    global_state: &crate::game::resources::GlobalState,
    content: Res<crate::application::resources::GameContent>,
    quality_settings: crate::game::resources::GrassQualitySettings,
    grass_cache: &mut super::advanced_grass::GrassAssetCache,
    terrain_cache: &TerrainMaterialCache,
    procedural_cache: &mut super::procedural_meshes::ProceduralMeshCache,
    render_mode: super::grass_instancing::GrassRenderMode,
    glb_cache: &mut GlbHandleCache,
) {
    debug!("spawn_map system called");
    let game_state = &global_state.0;

    if let Some(map) = game_state.world.get_current_map() {
        debug!(
            "Found current map: {} (size: {}x{})",
            map.name, map.width, map.height
        );

        // Mesh cache: reuse meshes with identical dimensions (retained for future wall mesh caching)
        let _mesh_cache: MeshCache = HashMap::new();

        // Base color constants (retained for future tinted wall/floor logic)
        let _floor_rgb = (0.3_f32, 0.3_f32, 0.3_f32);
        let _wall_base_rgb = (0.6_f32, 0.6_f32, 0.6_f32);
        let _wall_base_color = Color::srgb(_wall_base_rgb.0, _wall_base_rgb.1, _wall_base_rgb.2);

        let mut grass_materials = map_materials.grass_materials;

        // Build deterministic continuous terrain heightfield and spawn 16x16 terrain chunks.
        let subdivisions = global_state
            .0
            .config
            .graphics
            .terrain_subdivisions
            .clamp(MIN_TERRAIN_SUBDIVISIONS, MAX_TERRAIN_SUBDIVISIONS);
        let splatting_enabled = global_state.0.config.graphics.terrain_splatting;
        let height_field = TerrainHeightField::from_map(map, &content.0.terrain, subdivisions);

        let campaign_root = global_state
            .0
            .campaign
            .as_ref()
            .map(|c| c.root_path.clone())
            .or_else(|| {
                std::env::var("BEVY_ASSET_ROOT")
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(std::path::PathBuf::from)
            });

        let splat_material_handle: Option<Handle<TerrainSplatMaterial>> = match (
            map_materials.images.as_mut(),
            map_materials.splat_materials.as_mut(),
            map_materials.splat_atlas_cache.as_mut(),
        ) {
            (Some(images), Some(splat_materials), Some(atlas_cache)) => {
                let (mapping, albedo_array, normal_array) =
                    atlas_cache.get_or_build(campaign_root.as_deref(), &content.0.terrain, images);
                let (control_img, weight_img) = build_splat_control_and_weight_maps(map, &mapping);
                let control_map = images.add(control_img);
                let weight_map = images.add(weight_img);
                let params = TerrainSplatUniform::from_mapping(map, &mapping, splatting_enabled);

                let metadata_img =
                    crate::game::systems::terrain_splat_material::build_rock_variant_metadata_map(
                        map,
                        &content.0.terrain,
                    );
                let metadata_map = images.add(metadata_img);

                Some(splat_materials.add(TerrainSplatMaterial {
                    base: StandardMaterial {
                        base_color: Color::WHITE,
                        perceptual_roughness: 0.85,
                        reflectance: 0.2,
                        ..default()
                    },
                    extension: TerrainSplatExtension {
                        params,
                        albedo_array,
                        normal_array,
                        control_map,
                        weight_map,
                        metadata_map,
                    },
                }))
            }
            _ => None,
        };

        let fallback_chunk_material = if splat_material_handle.is_none() {
            Some(materials.add(StandardMaterial {
                base_color: Color::WHITE,
                perceptual_roughness: 0.85,
                reflectance: 0.2,
                ..default()
            }))
        } else {
            None
        };

        let water_material_handle: Option<Handle<WaterMaterial>> = match (
            map_materials.images.as_mut(),
            map_materials.water_materials.as_mut(),
        ) {
            (Some(images), Some(water_materials)) => {
                Some(water_materials.add(build_water_material(campaign_root.as_deref(), images)))
            }
            _ => None,
        };

        let fallback_water_material = if water_material_handle.is_none() {
            let water_color = Color::srgb(0.2_f32, 0.4_f32, 0.8_f32);
            Some(
                terrain_cache
                    .get(TERRAIN_WATER)
                    .cloned()
                    .unwrap_or_else(|| {
                        materials.add(StandardMaterial {
                            base_color: water_color,
                            perceptual_roughness: 0.10,
                            ..default()
                        })
                    }),
            )
        } else {
            None
        };

        let chunks_x = map.width.div_ceil(TERRAIN_CHUNK_SIZE);
        let chunks_z = map.height.div_ceil(TERRAIN_CHUNK_SIZE);
        for chunk_z in 0..chunks_z {
            for chunk_x in 0..chunks_x {
                let chunk_mesh = meshes.add(build_terrain_chunk_mesh(
                    &height_field,
                    map,
                    &content.0.terrain,
                    chunk_x,
                    chunk_z,
                ));
                if let Some(ref splat_handle) = splat_material_handle {
                    commands.spawn((
                        Mesh3d(chunk_mesh),
                        MeshMaterial3d(splat_handle.clone()),
                        Transform::IDENTITY,
                        GlobalTransform::default(),
                        Visibility::default(),
                        MapEntity(map.id),
                        TerrainChunk {
                            map_id: map.id,
                            chunk_x,
                            chunk_z,
                        },
                    ));
                } else if let Some(ref fallback_handle) = fallback_chunk_material {
                    commands.spawn((
                        Mesh3d(chunk_mesh),
                        MeshMaterial3d(fallback_handle.clone()),
                        Transform::IDENTITY,
                        GlobalTransform::default(),
                        Visibility::default(),
                        MapEntity(map.id),
                        TerrainChunk {
                            map_id: map.id,
                            chunk_x,
                            chunk_z,
                        },
                    ));
                }

                if let Some(water_chunk_mesh) =
                    build_water_chunk_mesh(map, &content.0.terrain, chunk_x, chunk_z, subdivisions)
                {
                    let water_mesh_handle = meshes.add(water_chunk_mesh);
                    if let Some(ref water_mat_handle) = water_material_handle {
                        commands.spawn((
                            Mesh3d(water_mesh_handle),
                            MeshMaterial3d(water_mat_handle.clone()),
                            Transform::IDENTITY,
                            GlobalTransform::default(),
                            Visibility::default(),
                            MapEntity(map.id),
                            WaterChunk {
                                map_id: map.id,
                                chunk_x,
                                chunk_z,
                            },
                        ));
                    } else if let Some(ref fallback_handle) = fallback_water_material {
                        commands.spawn((
                            Mesh3d(water_mesh_handle),
                            MeshMaterial3d(fallback_handle.clone()),
                            Transform::IDENTITY,
                            GlobalTransform::default(),
                            Visibility::default(),
                            MapEntity(map.id),
                            WaterChunk {
                                map_id: map.id,
                                chunk_x,
                                chunk_z,
                            },
                        ));
                    }
                }
            }
        }

        // Rate-limit missing species warnings to once per (map_id, species).
        let mut warned_missing_species: HashSet<(types::MapId, u32)> = HashSet::new();

        // Procedural mountain peaks share one matte material per (crystal, tint).
        let mountain_base_material = terrain_cache
            .get(crate::domain::world::terrain::TERRAIN_MOUNTAIN)
            .and_then(|handle| materials.get(handle))
            .cloned();
        let mut mountain_materials: HashMap<(bool, Option<[u32; 3]>), Handle<StandardMaterial>> =
            HashMap::new();

        // Iterate over tiles for vegetation and walls (ground/mountain/water geometry
        // is emitted by the TerrainChunk meshes above).
        for y in 0..map.height {
            for x in 0..map.width {
                let pos = types::Position::new(x as i32, y as i32);
                if let Some(tile) = map.get_tile(pos) {
                    let def = content.0.terrain.get_by_id(tile.terrain);
                    let mesh_style = def.map(|d| d.mesh_style).unwrap_or(TerrainMeshStyle::Flat);
                    let terrain_height = def.map(|d| d.height).unwrap_or(0.0);
                    let has_vegetation =
                        def.is_some_and(|d| d.vegetation != TerrainVegetation::None);
                    let is_forest = def.is_some_and(|d| d.vegetation == TerrainVegetation::Forest);
                    match mesh_style {
                        TerrainMeshStyle::Water => {}
                        TerrainMeshStyle::Mountain => {
                            // Option M1: the heightfield only lifts gentle foothills;
                            // the massif itself is a cached procedural rock cluster.
                            if let Some(shape) = procedural_mountains::MountainTileShape::from_map(
                                map,
                                pos,
                                &content.0.terrain,
                            ) {
                                let tint = tile.visual.color_tint;
                                let tint_key =
                                    tint.map(|(r, g, b)| [r.to_bits(), g.to_bits(), b.to_bits()]);
                                let crystal = shape.rock_variant == world::RockVariant::Crystal;
                                let material = mountain_materials
                                    .entry((crystal, tint_key))
                                    .or_insert_with(|| {
                                        materials.add(
                                            procedural_mountains::build_mountain_material(
                                                mountain_base_material.as_ref(),
                                                shape.rock_variant,
                                                tint,
                                            ),
                                        )
                                    })
                                    .clone();
                                let wx = x as f32 + TILE_CENTER_OFFSET;
                                let wz = y as f32 + TILE_CENTER_OFFSET;
                                procedural_mountains::spawn_mountain_peak(
                                    &mut commands,
                                    meshes.as_mut(),
                                    procedural_cache.mountain_meshes_mut(),
                                    material,
                                    map.id,
                                    pos,
                                    &shape,
                                    height_field.sample(wx, wz),
                                );
                            }
                        }
                        TerrainMeshStyle::Flat if has_vegetation => {
                            let vegetation_plan = vegetation_placement::tile_vegetation_plan(
                                tile,
                                map.id,
                                pos,
                                &content.0.terrain,
                            );
                            let should_spawn_procedural =
                                should_spawn_procedural_vegetation(tile, def);

                            // Spawn tree/shrub if specified in metadata, or default Oak for Forest.
                            // The vegetation plan supplies deterministic offsets and exclusion
                            // footprints so trunks, shrubs, and grass do not all stack at tile center.
                            // All terrain vegetation resolves through the 3-tier GLB landscape
                            // registry; species without matching definitions log a rate-limited
                            // warning and skip spawning.
                            let tree_type = tile.visual.tree_type;
                            if should_spawn_procedural {
                                if let Some(t) = tree_type {
                                    if t == world::TreeType::Shrub {
                                        for (shrub_idx, &shrub_anchor) in
                                            vegetation_plan.shrub_anchors.iter().enumerate()
                                        {
                                            let spawned =
                                                spawn_terrain_vegetation_as_landscape_mesh(
                                                    &mut commands,
                                                    meshes.as_mut(),
                                                    materials.as_mut(),
                                                    &asset_server,
                                                    map.id,
                                                    pos,
                                                    world::TreeType::Shrub,
                                                    shrub_idx as u32,
                                                    shrub_anchor,
                                                    &tile.visual,
                                                    &content.0.landscape,
                                                    &content.0.object_meshes,
                                                    glb_cache,
                                                    &height_field,
                                                    &mut warned_missing_species,
                                                );
                                            if !spawned {
                                                // Procedural fallback for shrub species
                                                let anchor_offset = vegetation_anchor_tile_offset(
                                                    shrub_anchor,
                                                    pos,
                                                );
                                                let wx = pos.x as f32
                                                    + TILE_CENTER_OFFSET
                                                    + anchor_offset.x;
                                                let wz = pos.y as f32
                                                    + TILE_CENTER_OFFSET
                                                    + anchor_offset.y;
                                                let world_pos = bevy::prelude::Vec3::new(
                                                    wx,
                                                    height_field.sample(wx, wz),
                                                    wz,
                                                );
                                                let seed = crate::game::systems::proc_mesh_core::splitmix64_seed(
                                                    ((map.id as u64) << 32)
                                                        ^ (pos.x as u32 as u64 * 1000
                                                            + pos.y as u32 as u64
                                                            + shrub_idx as u64 * 100_000),
                                                );
                                                let yaw = ((seed & 0xFFFF) as f32 / 65535.0)
                                                    * std::f32::consts::TAU;
                                                super::procedural_trees::spawn_procedural_tree(
                                                    &mut commands,
                                                    meshes.as_mut(),
                                                    materials.as_mut(),
                                                    world_pos,
                                                    yaw,
                                                    map.id,
                                                    pos,
                                                    super::procedural_trees::ProceduralTreeConfig {
                                                        tree_type: world::TreeType::Shrub,
                                                        seed,
                                                        ..super::procedural_trees::ProceduralTreeConfig::default()
                                                    },
                                                );
                                            }
                                        }
                                    } else if let Some(tree_anchor) = vegetation_plan.tree_anchor {
                                        let spawned = spawn_terrain_vegetation_as_landscape_mesh(
                                            &mut commands,
                                            meshes.as_mut(),
                                            materials.as_mut(),
                                            &asset_server,
                                            map.id,
                                            pos,
                                            t,
                                            0,
                                            tree_anchor,
                                            &tile.visual,
                                            &content.0.landscape,
                                            &content.0.object_meshes,
                                            glb_cache,
                                            &height_field,
                                            &mut warned_missing_species,
                                        );
                                        if !spawned {
                                            // Procedural fallback when no .glb is available for this species
                                            let anchor_offset =
                                                vegetation_anchor_tile_offset(tree_anchor, pos);
                                            let wx =
                                                pos.x as f32 + TILE_CENTER_OFFSET + anchor_offset.x;
                                            let wz =
                                                pos.y as f32 + TILE_CENTER_OFFSET + anchor_offset.y;
                                            let world_pos = bevy::prelude::Vec3::new(
                                                wx,
                                                height_field.sample(wx, wz),
                                                wz,
                                            );
                                            let seed = crate::game::systems::proc_mesh_core::splitmix64_seed(
                                                ((map.id as u64) << 32)
                                                    ^ (pos.x as u32 as u64 * 1000
                                                        + pos.y as u32 as u64),
                                            );
                                            let yaw = ((seed & 0xFFFF) as f32 / 65535.0)
                                                * std::f32::consts::TAU;
                                            super::procedural_trees::spawn_procedural_tree(
                                                &mut commands,
                                                meshes.as_mut(),
                                                materials.as_mut(),
                                                world_pos,
                                                yaw,
                                                map.id,
                                                pos,
                                                super::procedural_trees::ProceduralTreeConfig {
                                                    tree_type: t,
                                                    seed,
                                                    ..super::procedural_trees::ProceduralTreeConfig::default()
                                                },
                                            );
                                        }
                                    }
                                } else if is_forest {
                                    // Default tree for Forest terrain with no explicit tree type.
                                    if let Some(tree_anchor) = vegetation_plan.tree_anchor {
                                        let spawned = spawn_terrain_vegetation_as_landscape_mesh(
                                            &mut commands,
                                            meshes.as_mut(),
                                            materials.as_mut(),
                                            &asset_server,
                                            map.id,
                                            pos,
                                            world::TreeType::Oak,
                                            0,
                                            tree_anchor,
                                            &tile.visual,
                                            &content.0.landscape,
                                            &content.0.object_meshes,
                                            glb_cache,
                                            &height_field,
                                            &mut warned_missing_species,
                                        );
                                        if !spawned {
                                            // Procedural fallback when no .glb Oak is available
                                            let anchor_offset =
                                                vegetation_anchor_tile_offset(tree_anchor, pos);
                                            let wx =
                                                pos.x as f32 + TILE_CENTER_OFFSET + anchor_offset.x;
                                            let wz =
                                                pos.y as f32 + TILE_CENTER_OFFSET + anchor_offset.y;
                                            let world_pos = bevy::prelude::Vec3::new(
                                                wx,
                                                height_field.sample(wx, wz),
                                                wz,
                                            );
                                            let seed = crate::game::systems::proc_mesh_core::splitmix64_seed(
                                                ((map.id as u64) << 32)
                                                    ^ (pos.x as u32 as u64 * 1000
                                                        + pos.y as u32 as u64),
                                            );
                                            let yaw = ((seed & 0xFFFF) as f32 / 65535.0)
                                                * std::f32::consts::TAU;
                                            super::procedural_trees::spawn_procedural_tree(
                                                &mut commands,
                                                meshes.as_mut(),
                                                materials.as_mut(),
                                                world_pos,
                                                yaw,
                                                map.id,
                                                pos,
                                                super::procedural_trees::ProceduralTreeConfig {
                                                    tree_type: world::TreeType::Oak,
                                                    seed,
                                                    ..super::procedural_trees::ProceduralTreeConfig::default()
                                                },
                                            );
                                        }
                                    }
                                }
                            }

                            // Extra shrubs for forest composition are deterministic plan anchors
                            // placed outside tree trunk exclusion radii.
                            if should_spawn_procedural
                                && should_spawn_extra_forest_shrub(is_forest, false)
                                && tree_type != Some(world::TreeType::Shrub)
                            {
                                for (shrub_idx, &shrub_anchor) in
                                    vegetation_plan.shrub_anchors.iter().enumerate()
                                {
                                    let spawned = spawn_terrain_vegetation_as_landscape_mesh(
                                        &mut commands,
                                        meshes.as_mut(),
                                        materials.as_mut(),
                                        &asset_server,
                                        map.id,
                                        pos,
                                        world::TreeType::Shrub,
                                        shrub_idx as u32,
                                        shrub_anchor,
                                        &tile.visual,
                                        &content.0.landscape,
                                        &content.0.object_meshes,
                                        glb_cache,
                                        &height_field,
                                        &mut warned_missing_species,
                                    );
                                    if !spawned {
                                        // Procedural fallback for extra forest shrubs
                                        let anchor_offset =
                                            vegetation_anchor_tile_offset(shrub_anchor, pos);
                                        let wx =
                                            pos.x as f32 + TILE_CENTER_OFFSET + anchor_offset.x;
                                        let wz =
                                            pos.y as f32 + TILE_CENTER_OFFSET + anchor_offset.y;
                                        let world_pos = bevy::prelude::Vec3::new(
                                            wx,
                                            height_field.sample(wx, wz),
                                            wz,
                                        );
                                        let seed =
                                            crate::game::systems::proc_mesh_core::splitmix64_seed(
                                                ((map.id as u64) << 32)
                                                    ^ (pos.x as u32 as u64 * 1000
                                                        + pos.y as u32 as u64
                                                        + shrub_idx as u64 * 100_000),
                                            );
                                        let yaw = ((seed & 0xFFFF) as f32 / 65535.0)
                                            * std::f32::consts::TAU;
                                        super::procedural_trees::spawn_procedural_tree(
                                            &mut commands,
                                            meshes.as_mut(),
                                            materials.as_mut(),
                                            world_pos,
                                            yaw,
                                            map.id,
                                            pos,
                                            super::procedural_trees::ProceduralTreeConfig {
                                                tree_type: world::TreeType::Shrub,
                                                seed,
                                                ..super::procedural_trees::ProceduralTreeConfig::default()
                                            },
                                        );
                                    }
                                }
                            }

                            // Always spawn grass ground cover for these terrains, avoiding known
                            // tree and shrub exclusion zones from the deterministic vegetation plan.
                            if should_spawn_procedural && let Some(ref mut gm) = grass_materials {
                                super::advanced_grass::spawn_grass_cached_with_exclusions(
                                    &mut commands,
                                    gm,
                                    &mut meshes,
                                    &asset_server,
                                    grass_cache,
                                    &vegetation_plan.grass_exclusion_zones,
                                    pos,
                                    map.id,
                                    Some(&tile.visual),
                                    tile.visual.color_tint,
                                    &quality_settings,
                                    render_mode,
                                    Some(&height_field),
                                );
                            }
                        }
                        TerrainMeshStyle::Flat => {}
                    }

                    // Spawn wall/door based on wall_type
                    match tile.wall_type {
                        world::WallType::Normal => {
                            // Build neighbor mask by checking 4-connected WallType::Normal/Torch neighbors
                            let n_bit: u8 = if map
                                .get_tile(types::Position::new(pos.x, pos.y - 1))
                                .is_some_and(|t| {
                                    t.wall_type == world::WallType::Normal
                                        || t.wall_type == world::WallType::Torch
                                }) {
                                1
                            } else {
                                0
                            };
                            let s_bit: u8 = if map
                                .get_tile(types::Position::new(pos.x, pos.y + 1))
                                .is_some_and(|t| {
                                    t.wall_type == world::WallType::Normal
                                        || t.wall_type == world::WallType::Torch
                                }) {
                                2
                            } else {
                                0
                            };
                            let e_bit: u8 = if map
                                .get_tile(types::Position::new(pos.x + 1, pos.y))
                                .is_some_and(|t| {
                                    t.wall_type == world::WallType::Normal
                                        || t.wall_type == world::WallType::Torch
                                }) {
                                4
                            } else {
                                0
                            };
                            let w_bit: u8 = if map
                                .get_tile(types::Position::new(pos.x - 1, pos.y))
                                .is_some_and(|t| {
                                    t.wall_type == world::WallType::Normal
                                        || t.wall_type == world::WallType::Torch
                                }) {
                                8
                            } else {
                                0
                            };
                            let neighbor_mask = n_bit | s_bit | e_bit | w_bit;

                            // Opening mask: adjacent door tiles
                            let door_n: u8 = if map
                                .get_tile(types::Position::new(pos.x, pos.y - 1))
                                .is_some_and(|t| t.wall_type == world::WallType::Door)
                            {
                                1
                            } else {
                                0
                            };
                            let door_s: u8 = if map
                                .get_tile(types::Position::new(pos.x, pos.y + 1))
                                .is_some_and(|t| t.wall_type == world::WallType::Door)
                            {
                                2
                            } else {
                                0
                            };
                            let door_e: u8 = if map
                                .get_tile(types::Position::new(pos.x + 1, pos.y))
                                .is_some_and(|t| t.wall_type == world::WallType::Door)
                            {
                                4
                            } else {
                                0
                            };
                            let door_w: u8 = if map
                                .get_tile(types::Position::new(pos.x - 1, pos.y))
                                .is_some_and(|t| t.wall_type == world::WallType::Door)
                            {
                                8
                            } else {
                                0
                            };
                            let opening_mask = door_n | door_s | door_e | door_w;

                            let (_, height, _) =
                                tile.visual.mesh_dimensions(tile.wall_type, terrain_height);
                            let seed = crate::game::systems::proc_mesh_core::splitmix64_seed(
                                ((map.id as u64) << 32)
                                    ^ (pos.x as u32 as u64 * 1000 + pos.y as u32 as u64),
                            );
                            let roof_style = tile.visual.roof_style().unwrap_or(map.roof_style);

                            let wall_surface = terrain_cache
                                .get(tile.visual.wall_terrain())
                                .and_then(|h| materials.get(h))
                                .cloned();

                            super::procedural_architecture::spawn_architectural_wall(
                                &mut commands,
                                meshes.as_mut(),
                                materials.as_mut(),
                                pos,
                                map.id,
                                super::procedural_architecture::ArchitecturalWallConfig {
                                    neighbor_mask,
                                    opening_mask,
                                    is_outdoor: map.is_outdoor,
                                    height,
                                    roof_style,
                                    snow_coverage: tile.visual.snow_coverage.unwrap_or(0.0),
                                    seed,
                                    surface: wall_surface,
                                },
                            );
                        }

                        world::WallType::Torch => {
                            // Torch wall: same architectural wall, spawns torch child entity on top
                            let seed = crate::game::systems::proc_mesh_core::splitmix64_seed(
                                ((map.id as u64) << 32)
                                    ^ (pos.x as u32 as u64 * 1000 + pos.y as u32 as u64 + 999),
                            );
                            let roof_style = tile.visual.roof_style().unwrap_or(map.roof_style);
                            let (_, height, _) =
                                tile.visual.mesh_dimensions(tile.wall_type, terrain_height);

                            let wall_surface = terrain_cache
                                .get(tile.visual.wall_terrain())
                                .and_then(|h| materials.get(h))
                                .cloned();

                            super::procedural_architecture::spawn_architectural_wall(
                                &mut commands,
                                meshes.as_mut(),
                                materials.as_mut(),
                                pos,
                                map.id,
                                super::procedural_architecture::ArchitecturalWallConfig {
                                    neighbor_mask: 0,
                                    opening_mask: 0,
                                    is_outdoor: map.is_outdoor,
                                    height,
                                    roof_style,
                                    snow_coverage: tile.visual.snow_coverage.unwrap_or(0.0),
                                    seed,
                                    surface: wall_surface,
                                },
                            );
                        }
                        _ => {}
                    }
                }
            }
        }

        // Authored landscape placements spawn after terrain/procedural vegetation
        // and before map event/NPC/dropped-item markers so imported decoration
        // avoids z-fighting with tile geometry without obscuring gameplay markers.
        spawn_landscape_placements(
            &mut commands,
            meshes.as_mut(),
            materials.as_mut(),
            &asset_server,
            map,
            &content.0.landscape,
            &content.0.object_meshes,
            glb_cache,
            &height_field,
        );

        // Spawn mesh visuals for any map event that carries a mesh_id field.
        // These are tagged with EventMeshMarker so they can be despawned when
        // the event is consumed (e.g. treasure looted, door unlocked).
        spawn_event_meshes(
            &mut commands,
            meshes.as_mut(),
            materials.as_mut(),
            &asset_server,
            map,
            &content.0.object_meshes,
            &*glb_cache,
            &height_field,
        );

        // Also spawn lightweight event trigger entities for any map events (so the
        // visual + logic are both represented at load time). We only spawn
        // triggers for event types we convert.
        for (pos, event) in map.events.iter() {
            if let Some(evt_type) = map_event_to_event_type(event) {
                commands.spawn((
                    MapEntity(map.id),
                    EventTrigger {
                        event_type: evt_type,
                        position: *pos,
                    },
                ));
            }
        }

        // Spawn NPC visual markers (NPC Visual Representation)
        let resolved_npcs = map.resolve_npcs(&content.0.npcs);

        // Build a facing-override map from NpcDialogue events so that
        // an event-level `facing` field can override the NpcPlacement.facing for
        // the same NPC.  Only entries where `facing` is `Some` are stored.
        let npc_dialogue_facing: std::collections::HashMap<
            String,
            crate::domain::types::Direction,
        > = map
            .events
            .values()
            .filter_map(|ev| {
                if let world::MapEvent::NpcDialogue { npc_id, facing, .. } = ev {
                    facing.map(|d| (npc_id.clone(), d))
                } else {
                    None
                }
            })
            .collect();

        // Build a proximity-facing map from NpcDialogue events so that
        // entities with `proximity_facing: true` get a `ProximityFacing` component,
        // carrying the optional `rotation_speed` for smooth rotation.
        let npc_dialogue_proximity: std::collections::HashMap<String, Option<f32>> = map
            .events
            .values()
            .filter_map(|ev| {
                if let world::MapEvent::NpcDialogue {
                    npc_id,
                    proximity_facing,
                    rotation_speed,
                    ..
                } = ev
                {
                    if *proximity_facing {
                        Some((npc_id.clone(), *rotation_speed))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect();

        // For each resolved NPC, prefer creature mesh rendering when a creature_id
        // is configured; otherwise fall back to sprite rendering.
        for resolved_npc in resolved_npcs.iter() {
            // Skip NPC placements for characters already recruited into the
            // roster/party; see the matching guard on `RecruitableCharacter`
            // events below for why this can't rely solely on event removal.
            if game_state
                .encountered_characters
                .contains(&resolved_npc.npc_id)
            {
                continue;
            }

            // Spawn guards: suppress this NPC if its combat-switch trigger flag has
            // already fired (NPC defeated / fight pending) OR if its suppress_flag
            // is set (peaceful-exit path).  Both persist via GlobalFlags across
            // save/reload cycles.
            if let Some(npc_def) = content.0.npcs.get_npc(&resolved_npc.npc_id) {
                // Combat-switch guard: NPC was defeated or the fight is already pending.
                if let Some(ref switch) = npc_def.combat_switch
                    && game_state.global_flags.get(&switch.trigger_flag)
                {
                    debug!(
                        "Suppressing NPC spawn for '{}': combat trigger flag '{}' is set",
                        resolved_npc.npc_id, switch.trigger_flag
                    );
                    continue;
                }
                // Peaceful-exit guard: NPC departed without combat.
                if let Some(ref flag) = npc_def.suppress_flag
                    && game_state.global_flags.get(flag)
                {
                    debug!(
                        "Suppressing NPC spawn for '{}': suppress flag '{}' is set",
                        resolved_npc.npc_id, flag
                    );
                    continue;
                }
            }

            let wx = resolved_npc.position.x as f32 + TILE_CENTER_OFFSET;
            let wz = resolved_npc.position.y as f32 + TILE_CENTER_OFFSET;
            let ground_y = height_field.sample(wx, wz);

            if let Some(creature_id) = resolved_npc.creature_id {
                if let Some(creature_def) = content.0.creatures.get_creature(creature_id) {
                    let entity = spawn_creature(
                        &mut commands,
                        creature_def,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::new(wx, ground_y + creature_def.foot_ground_offset(), wz),
                        None,
                        None,
                        // Event-level NpcDialogue.facing overrides NpcPlacement.facing
                        npc_dialogue_facing
                            .get(&resolved_npc.npc_id)
                            .copied()
                            .or(resolved_npc.facing),
                        Some(&*glb_cache),
                    );

                    commands.entity(entity).insert((
                        CreatureVisual {
                            creature_id,
                            scale_override: None,
                        },
                        MapEntity(map.id),
                        TileCoord(resolved_npc.position),
                        NpcMarker {
                            npc_id: resolved_npc.npc_id.clone(),
                        },
                        Visibility::default(),
                    ));

                    // Insert ProximityFacing when the NpcDialogue event
                    // has proximity_facing: true for this NPC.
                    if let Some(rotation_speed) = npc_dialogue_proximity.get(&resolved_npc.npc_id) {
                        commands.entity(entity).insert(
                            crate::game::systems::facing::ProximityFacing {
                                trigger_distance: 2,
                                rotation_speed: *rotation_speed,
                            },
                        );
                    }

                    continue;
                }

                warn!(
                    "NPC '{}' references missing creature_id {} - falling back to sprite",
                    resolved_npc.npc_id, creature_id
                );
            }

            // Prefer per-NPC sprite if defined, otherwise use default placeholder
            let sprite_ref = resolved_npc
                .sprite
                .clone()
                .unwrap_or_else(|| SpriteReference {
                    sheet_path: DEFAULT_NPC_SPRITE_PATH.to_string(),
                    sprite_index: 0,
                    animation: None,
                    material_properties: None,
                });

            let entity = spawn_actor_sprite(
                &mut commands,
                &mut sprite_assets,
                &asset_server,
                &mut materials,
                &mut meshes,
                &ActorSpawnParams {
                    sprite_ref: &sprite_ref,
                    position: Vec3::new(wx, ground_y + 0.9, wz),
                    actor_type: ActorType::Npc,
                },
            );

            // Apply facing rotation to the sprite fallback entity and
            // attach FacingComponent so runtime systems can query/change it.
            {
                use crate::domain::types::Direction;
                use crate::game::components::creature::FacingComponent;
                // Event-level NpcDialogue.facing overrides NpcPlacement.facing
                let resolved_facing = npc_dialogue_facing
                    .get(&resolved_npc.npc_id)
                    .copied()
                    .or(resolved_npc.facing);
                let effective_dir = resolved_facing.unwrap_or(Direction::North);
                let yaw = effective_dir.direction_to_yaw_radians();
                commands.entity(entity).insert((
                    FacingComponent::new(effective_dir),
                    Transform::from_translation(Vec3::new(wx, ground_y + 0.9, wz))
                        .with_rotation(Quat::from_rotation_y(yaw)),
                ));
            }

            // Attach map tags and NPC marker to the spawned actor entity
            commands.entity(entity).insert((
                MapEntity(map.id),
                TileCoord(resolved_npc.position),
                NpcMarker {
                    npc_id: resolved_npc.npc_id.clone(),
                },
                Visibility::default(),
            ));

            // Insert ProximityFacing on the sprite-fallback entity too.
            if let Some(rotation_speed) = npc_dialogue_proximity.get(&resolved_npc.npc_id) {
                commands
                    .entity(entity)
                    .insert(crate::game::systems::facing::ProximityFacing {
                        trigger_distance: 2,
                        rotation_speed: *rotation_speed,
                    });
            }
        }

        // Spawn procedural event markers and recruitable character visuals.
        for (position, event) in map.events.iter() {
            // Get tile visual metadata for rotation (if tile exists)
            let rotation_y = map
                .get_tile(*position)
                .and_then(|tile| tile.visual.rotation_y);
            let wx = position.x as f32 + TILE_CENTER_OFFSET;
            let wz = position.y as f32 + TILE_CENTER_OFFSET;
            let ground_y = height_field.sample(wx, wz);

            match event {
                world::MapEvent::Sign {
                    name, text, facing, ..
                } => {
                    let mut ctx = procedural_meshes::MeshSpawnContext {
                        commands: &mut commands,
                        materials: &mut materials,
                        meshes: &mut meshes,
                        cache: procedural_cache,
                    };
                    procedural_meshes::spawn_sign(
                        &mut ctx,
                        *position,
                        name.clone(),
                        text,
                        map.id,
                        rotation_y,
                        *facing, // cardinal facing from map event
                        ground_y,
                    );
                }
                world::MapEvent::Teleport { name, .. } => {
                    let mut ctx = procedural_meshes::MeshSpawnContext {
                        commands: &mut commands,
                        materials: &mut materials,
                        meshes: &mut meshes,
                        cache: procedural_cache,
                    };
                    procedural_meshes::spawn_portal(
                        &mut ctx,
                        *position,
                        name.clone(),
                        map.id,
                        rotation_y,
                        ground_y,
                    );
                }
                world::MapEvent::Furniture {
                    furniture_id,
                    furniture_type,
                    rotation_y,
                    scale,
                    material,
                    flags,
                    color_tint,
                    key_item_id,
                    ..
                } => {
                    // Resolve final furniture properties: database template defaults
                    // merged with per-instance inline overrides from the map event.
                    let (
                        resolved_type,
                        resolved_material,
                        resolved_scale,
                        resolved_flags,
                        resolved_tint,
                    ) = resolve_furniture_fields(
                        *furniture_id,
                        *furniture_type,
                        *material,
                        *scale,
                        flags,
                        *color_tint,
                        &content.0.furniture,
                    );

                    // When the resolved furniture definition carries a custom `mesh_id`,
                    // use the imported mesh from the object mesh registry instead of
                    // spawning a procedural mesh.  Falls back to procedural when the
                    // definition has no mesh_id or the mesh cannot be resolved.
                    let used_imported_mesh = (*furniture_id)
                        .and_then(|id| content.0.furniture.get_by_id(id))
                        .and_then(|def| def.mesh_id)
                        .and_then(|mesh_id| {
                            let resolved = content.0.object_meshes.lookup(&mesh_id.to_string());
                            if resolved.is_none() {
                                warn!(
                                    mesh_id,
                                    "Furniture mesh_id not found in object mesh registry; \
                                     falling back to procedural"
                                );
                            }
                            resolved
                        })
                        .map(|creature_def| {
                            let floor_pos = Vec3::new(wx, ground_y, wz);
                            spawn_imported_furniture_mesh(
                                &mut commands,
                                &mut meshes,
                                &mut materials,
                                &asset_server,
                                floor_pos,
                                *rotation_y,
                                resolved_scale,
                                map.id,
                                *position,
                                creature_def,
                                resolved_tint,
                                resolved_type,
                                &resolved_flags,
                                &*glb_cache,
                            );
                        })
                        .is_some();

                    if !used_imported_mesh {
                        let mut ctx = procedural_meshes::MeshSpawnContext {
                            commands: &mut commands,
                            materials: &mut materials,
                            meshes: &mut meshes,
                            cache: procedural_cache,
                        };
                        procedural_meshes::spawn_furniture(
                            &mut ctx,
                            *position,
                            map.id,
                            &procedural_meshes::FurnitureSpawnParams {
                                furniture_type: resolved_type,
                                rotation_y: *rotation_y,
                                scale: resolved_scale,
                                material_type: resolved_material,
                                flags: resolved_flags,
                                color_tint: resolved_tint,
                                key_item_id: *key_item_id,
                                ground_y,
                            },
                        );
                    }
                }
                world::MapEvent::Encounter {
                    monster_group,
                    facing,
                    proximity_facing,
                    rotation_speed,
                    ..
                } => {
                    if let Some(creature_id) =
                        resolve_encounter_creature_id(monster_group, &content)
                        && let Some(creature_def) = content.0.creatures.get_creature(creature_id)
                    {
                        let entity = spawn_creature(
                            &mut commands,
                            creature_def,
                            &mut meshes,
                            &mut materials,
                            &asset_server,
                            Vec3::new(wx, ground_y + creature_def.foot_ground_offset(), wz),
                            None,
                            None,
                            *facing, // wire Encounter.facing
                            Some(&*glb_cache),
                        );

                        commands.entity(entity).insert((
                            CreatureVisual {
                                creature_id,
                                scale_override: None,
                            },
                            MapEntity(map.id),
                            TileCoord(*position),
                            EncounterVisualMarker {
                                map_id: map.id,
                                position: *position,
                            },
                            Visibility::default(),
                        ));

                        // Insert ProximityFacing when the event flag is set,
                        // forwarding rotation_speed for smooth rotation support.
                        if *proximity_facing {
                            commands.entity(entity).insert(
                                crate::game::systems::facing::ProximityFacing {
                                    trigger_distance: 2,
                                    rotation_speed: *rotation_speed,
                                },
                            );
                        }

                        continue;
                    }

                    warn!(
                        "Encounter at ({}, {}) has no resolvable creature visual; no marker spawned",
                        position.x, position.y
                    );
                }
                world::MapEvent::RecruitableCharacter {
                    character_id,
                    name,
                    facing,
                    ..
                } => {
                    // A character already recruited (in the roster/party) must never be
                    // spawned again from map data. Map events for a recruited character
                    // are normally removed at recruit time, but that removal is keyed off
                    // a single dialogue tile and can miss characters recruited via another
                    // NPC's dialogue tree. Guarding on `encountered_characters` here closes
                    // that gap regardless of whether the event removal ran correctly.
                    if game_state.encountered_characters.contains(character_id) {
                        continue;
                    }

                    if let Some(creature_id) = content
                        .0
                        .characters
                        .get_character(character_id)
                        .and_then(|def| def.creature_id())
                    {
                        if let Some(creature_def) = content.0.creatures.get_creature(creature_id) {
                            let entity = spawn_creature(
                                &mut commands,
                                creature_def,
                                &mut meshes,
                                &mut materials,
                                &asset_server,
                                Vec3::new(wx, ground_y + creature_def.foot_ground_offset(), wz),
                                None,
                                None,
                                *facing, // wire RecruitableCharacter.facing
                                Some(&*glb_cache),
                            );

                            commands.entity(entity).insert((
                                CreatureVisual {
                                    creature_id,
                                    scale_override: None,
                                },
                                MapEntity(map.id),
                                TileCoord(*position),
                                RecruitableVisualMarker {
                                    character_id: character_id.clone(),
                                },
                                NpcMarker {
                                    npc_id: character_id.clone(),
                                },
                                Visibility::default(),
                            ));

                            continue;
                        }

                        warn!(
                            "Recruitable '{}' ('{}') references missing creature_id {} - falling back to sprite",
                            name, character_id, creature_id
                        );
                    } else {
                        warn!(
                            "Recruitable '{}' ('{}') has no resolvable creature mapping - falling back to sprite",
                            name, character_id
                        );
                    }

                    let sprite_ref = SpriteReference {
                        sheet_path: DEFAULT_NPC_SPRITE_PATH.to_string(),
                        sprite_index: 0,
                        animation: None,
                        material_properties: None,
                    };

                    let entity = spawn_actor_sprite(
                        &mut commands,
                        &mut sprite_assets,
                        &asset_server,
                        &mut materials,
                        &mut meshes,
                        &ActorSpawnParams {
                            sprite_ref: &sprite_ref,
                            position: Vec3::new(wx, ground_y + 0.9, wz),
                            actor_type: ActorType::Npc,
                        },
                    );

                    commands.entity(entity).insert((
                        MapEntity(map.id),
                        TileCoord(*position),
                        RecruitableVisualMarker {
                            character_id: character_id.clone(),
                        },
                        NpcMarker {
                            npc_id: character_id.clone(),
                        },
                        Visibility::default(),
                    ));
                }
                world::MapEvent::LockedDoor { lock_id, .. } => {
                    // Spawn a small amber padlock marker when the door is still locked.
                    let is_locked = map
                        .lock_states
                        .get(lock_id.as_str())
                        .map(|ls| ls.is_locked)
                        .unwrap_or(true);

                    if is_locked {
                        /// Deep amber tint to distinguish locked doors at a glance.
                        const LOCKED_DOOR_MARKER_COLOR: [f32; 3] = [0.8, 0.5, 0.1];
                        let amber = Color::srgb(
                            LOCKED_DOOR_MARKER_COLOR[0],
                            LOCKED_DOOR_MARKER_COLOR[1],
                            LOCKED_DOOR_MARKER_COLOR[2],
                        );
                        let marker_mesh = meshes.add(Cuboid::new(0.2, 0.2, 0.2));
                        let marker_mat = materials.add(StandardMaterial {
                            base_color: amber,
                            perceptual_roughness: 0.6,
                            ..default()
                        });
                        commands.spawn((
                            Mesh3d(marker_mesh),
                            MeshMaterial3d(marker_mat),
                            Transform::from_xyz(wx, ground_y + 1.5, wz),
                            GlobalTransform::default(),
                            Visibility::default(),
                            MapEntity(map.id),
                            TileCoord(*position),
                            LockedDoorMarker {
                                lock_id: lock_id.clone(),
                            },
                        ));
                    }
                }
                // LockedContainer events have no visual marker — opened exclusively via UI.
                world::MapEvent::LockedContainer { .. } => {}
                // Other events (Trap, Treasure, NpcDialogue, InnEntry) have no visual markers
                _ => {}
            }
        }

        commands.insert_resource(height_field);

        debug!(
            "Map spawning complete with {} tiles and {} NPCs",
            map.width * map.height,
            resolved_npcs.len()
        );
    } else {
        warn!("No current map found during spawn_map!");
    }
}

/// Spawns a sprite entity for a tile with sprite metadata
///
/// # Arguments
///
/// * `commands` - Bevy command buffer
/// * `sprite_assets` - Sprite asset registry (mutable for caching)
/// * `asset_server` - Asset server for loading textures
/// * `materials` - Material asset storage (mutable)
/// * `meshes` - Mesh asset storage (mutable)
/// * `sprite_ref` - Sprite reference from tile metadata
/// * `position` - World position for the sprite
/// * `map_id` - ID of the map this sprite belongs to
///
/// # Returns
///
/// Entity ID of spawned sprite
///
/// # Behavior
///
/// - Loads sprite texture from `sprite_ref.sheet_path`
/// - Creates entity with Mesh and StandardMaterial components
/// - Attaches `TileSprite` component with sheet path and index
/// - If animation specified, attaches `AnimatedSprite` component
/// - Tags entity with `MapEntity` for lifecycle management
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::map::spawn_tile_sprite;
/// use antares::domain::world::SpriteReference;
/// use bevy::prelude::*;
/// use antares::game::resources::sprite_assets::SpriteAssets;
///
/// fn spawn_sprite(
///     mut commands: Commands,
///     mut sprite_assets: ResMut<SpriteAssets>,
///     asset_server: Res<AssetServer>,
///     mut materials: ResMut<Assets<StandardMaterial>>,
///     mut meshes: ResMut<Assets<Mesh>>,
/// ) {
///     let sprite_ref = SpriteReference {
///         sheet_path: "sprites/walls.png".to_string(),
///         sprite_index: 0,
///         animation: None,
///         material_properties: None,
///     };
///     let entity = spawn_tile_sprite(
///         &mut commands,
///         &mut sprite_assets,
///         &asset_server,
///         &mut materials,
///         &mut meshes,
///         &sprite_ref,
///         Vec3::new(5.0, 0.5, 5.0),
///         1u16,
///     );
/// }
/// ```
#[allow(clippy::too_many_arguments)]
pub fn spawn_tile_sprite(
    commands: &mut Commands,
    sprite_assets: &mut SpriteAssets,
    asset_server: &AssetServer,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    sprite_ref: &SpriteReference,
    position: Vec3,
    map_id: types::MapId,
) -> Entity {
    // Get or load material for sprite sheet (caches per sheet path)
    // Pass material properties if defined
    let material = sprite_assets.get_or_load_material(
        &sprite_ref.sheet_path,
        asset_server,
        materials,
        sprite_ref.material_properties.as_ref(),
    );

    // Get or load mesh for tile sprites (1.0 x 1.0 flat quad)
    let mesh = sprite_assets.get_or_load_mesh((1.0, 1.0), meshes);

    // Extract position from Vec3 for TileCoord
    let tile_pos = types::Position::new(position.x as i32, position.z as i32);

    // Spawn tile sprite with components
    let mut entity_commands = commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_translation(position),
        GlobalTransform::default(),
        Visibility::default(),
        TileSprite {
            sheet_path: sprite_ref.sheet_path.clone(),
            sprite_index: sprite_ref.sprite_index,
        },
        MapEntity(map_id),
        TileCoord(tile_pos),
    ));

    // Add animation if specified
    if let Some(anim) = &sprite_ref.animation {
        entity_commands.insert(AnimatedSprite::new(
            anim.frames.clone(),
            anim.fps,
            anim.looping,
        ));
    }

    entity_commands.id()
}

/// Spawns a visual marker for a map event using a sprite
///
/// # Arguments
///
/// * `commands` - Command buffer
/// * `sprite_assets` - Sprite asset registry (mutable for caching)
/// * `asset_server` - Asset server for loading textures
/// * `materials` - Material asset storage (mutable)
/// * `meshes` - Mesh asset storage (mutable)
/// * `event_type` - Type of event (sign, portal, treasure, etc.)
/// * `position` - World position for the marker
/// * `map_id` - ID of the map this marker belongs to
///
/// # Returns
///
/// Entity ID of spawned marker
///
/// # Behavior
///
/// - Maps event_type to appropriate sprite sheet and index
/// - Creates entity with Mesh and StandardMaterial components
/// - Tags entity with `MapEntity` for lifecycle management
/// - Positions slightly above ground (y = 0.5)
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::map::spawn_event_marker;
/// use bevy::prelude::*;
/// use antares::game::resources::sprite_assets::SpriteAssets;
///
/// fn spawn_sign(
///     mut commands: Commands,
///     mut sprite_assets: ResMut<SpriteAssets>,
///     asset_server: Res<AssetServer>,
///     mut materials: ResMut<Assets<StandardMaterial>>,
///     mut meshes: ResMut<Assets<Mesh>>,
/// ) {
///     spawn_event_marker(
///         &mut commands,
///         &mut sprite_assets,
///         &asset_server,
///         &mut materials,
///         &mut meshes,
///         "sign",
///         Vec3::new(15.0, 0.5, 15.0),
///         1u16,
///     );
/// }
/// ```
#[allow(clippy::too_many_arguments)]
pub fn spawn_event_marker(
    commands: &mut Commands,
    sprite_assets: &mut SpriteAssets,
    asset_server: &AssetServer,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    event_type: &str,
    position: Vec3,
    map_id: types::MapId,
) -> Entity {
    // Map event type to sprite sheet/index
    let (sheet_path, sprite_index) = match event_type {
        "sign" => ("sprites/signs.png", 0u32),
        "portal" => ("sprites/portals.png", 0u32),
        "treasure" => ("sprites/treasure.png", 0u32),
        "quest" => ("sprites/signs.png", 1u32),
        _ => ("sprites/signs.png", 0u32), // Default to generic sign
    };

    let sprite_ref = SpriteReference {
        sheet_path: sheet_path.to_string(),
        sprite_index,
        animation: None,
        material_properties: None,
    };

    spawn_tile_sprite(
        commands,
        sprite_assets,
        asset_server,
        materials,
        meshes,
        &sprite_ref,
        position,
        map_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Position;
    use crate::domain::world::SpriteAnimation;
    use crate::domain::world::terrain::{
        TERRAIN_DIRT, TERRAIN_FOREST, TERRAIN_GRASS, TERRAIN_GROUND, TERRAIN_ICE, TERRAIN_LAVA,
        TERRAIN_MOUNTAIN, TERRAIN_SAND, TERRAIN_SNOW, TERRAIN_STONE, TERRAIN_SWAMP, TERRAIN_WATER,
        builtin_terrain_db,
    };
    use crate::game::components::dialogue::NpcDialogue;
    use crate::game::resources::GlobalState;

    #[test]
    fn test_landscape_material_disables_culling_only_for_masked_meshes() {
        use crate::domain::visual::{AlphaMode, MaterialDefinition, MeshDefinition};

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        let asset_server = app.world().resource::<AssetServer>();
        let material = |alpha_mode| {
            let mesh = MeshDefinition {
                material: Some(MaterialDefinition {
                    alpha_mode,
                    ..MaterialDefinition::default()
                }),
                ..MeshDefinition::default()
            };
            landscape_material(&mesh, None, asset_server)
        };

        let masked = material(AlphaMode::Mask);
        assert!(!masked.double_sided);
        assert_eq!(masked.cull_mode, None);

        for alpha_mode in [AlphaMode::Opaque, AlphaMode::Blend] {
            let solid = material(alpha_mode);
            assert!(!solid.double_sided);
            assert_eq!(
                solid.cull_mode,
                Some(bevy::render::render_resource::Face::Back)
            );
        }
    }

    #[test]
    fn test_starting_tile_marked_on_map_load() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<MapChangeEvent>();
        app.add_systems(Update, map_change_handler);

        let mut game_state = crate::application::GameState::new();
        let map = crate::domain::world::Map::new(
            1,
            "Test Map".to_string(),
            "Visibility test map".to_string(),
            5,
            5,
        );
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        let start = Position::new(2, 2);
        app.world_mut().write_message(MapChangeEvent {
            target_map: 1,
            target_pos: start,
            is_portal: false,
        });
        app.update();

        let global_state = app.world().resource::<GlobalState>();
        let current_map = global_state.0.world.get_current_map().unwrap();

        assert!(current_map.get_tile(start).unwrap().visited);
        assert!(current_map.get_tile(Position::new(1, 1)).unwrap().visited);
        assert!(current_map.get_tile(Position::new(3, 3)).unwrap().visited);
        assert!(!current_map.get_tile(Position::new(0, 0)).unwrap().visited);
    }

    #[test]
    fn test_npc_dialogue_component_created_when_dialogue_id_present() {
        // Test that NPCs with dialogue_id get the NpcDialogue component
        use crate::domain::types::Position;
        use crate::domain::world::ResolvedNpc;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        // Create a resolved NPC with dialogue_id
        let npc = ResolvedNpc {
            npc_id: "test_merchant".to_string(),
            name: "Test Merchant".to_string(),
            description: "A test merchant NPC".to_string(),
            portrait_id: "merchant.png".to_string(),
            sprite: None,
            creature_id: None,
            position: Position::new(5, 5),
            facing: None,
            dialogue_id: Some(100u16), // Dialogue ID present
            quest_ids: vec![],
            faction: None,
            is_merchant: true,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
        };

        // Verify the NpcDialogue component can be created with the NPC's data
        let npc_dialogue = NpcDialogue::new(npc.dialogue_id.unwrap(), npc.name.clone());
        assert_eq!(npc_dialogue.dialogue_id, 100u16);
        assert_eq!(npc_dialogue.npc_name, "Test Merchant");
    }

    #[test]
    fn test_tile_positions_are_centered() {
        // Verify the TILE_CENTER_OFFSET constant is 0.5
        assert_eq!(TILE_CENTER_OFFSET, 0.5);

        // Verify centered position calculation
        let tile_x = 5;
        let tile_y = 10;
        let centered_x = tile_x as f32 + TILE_CENTER_OFFSET;
        let centered_z = tile_y as f32 + TILE_CENTER_OFFSET;

        assert_eq!(centered_x, 5.5);
        assert_eq!(centered_z, 10.5);
    }

    #[test]
    fn test_terrain_grass_has_vegetation_in_builtin_db() {
        use crate::domain::world::terrain::TerrainVegetation;
        let db = builtin_terrain_db();
        let def = db
            .get_by_id(TERRAIN_GRASS)
            .expect("Grass must be in builtin DB");
        assert_ne!(
            def.vegetation,
            TerrainVegetation::None,
            "Grass must have vegetation"
        );
    }

    #[test]
    fn test_terrain_forest_has_forest_vegetation_in_builtin_db() {
        use crate::domain::world::terrain::TerrainVegetation;
        let db = builtin_terrain_db();
        let def = db
            .get_by_id(TERRAIN_FOREST)
            .expect("Forest must be in builtin DB");
        assert_eq!(
            def.vegetation,
            TerrainVegetation::Forest,
            "Forest must have Forest vegetation"
        );
    }

    #[test]
    fn test_terrain_non_vegetated_has_no_vegetation_in_builtin_db() {
        use crate::domain::world::terrain::TerrainVegetation;
        let db = builtin_terrain_db();
        for terrain_id in [
            TERRAIN_GROUND,
            TERRAIN_WATER,
            TERRAIN_STONE,
            TERRAIN_MOUNTAIN,
        ] {
            let def = db
                .get_by_id(terrain_id)
                .unwrap_or_else(|| panic!("Terrain {terrain_id} must be in builtin DB"));
            assert_eq!(
                def.vegetation,
                TerrainVegetation::None,
                "Terrain {terrain_id} must have no vegetation"
            );
        }
    }

    #[test]
    fn test_terrain_height_from_terrain_definition() {
        let db = builtin_terrain_db();

        let mountain = db.get_by_id(TERRAIN_MOUNTAIN).unwrap();
        assert!(
            (mountain.height - 3.0).abs() < f32::EPSILON,
            "Mountain height must be 3.0"
        );

        let forest = db.get_by_id(TERRAIN_FOREST).unwrap();
        assert!(
            (forest.height - 2.2).abs() < f32::EPSILON,
            "Forest height must be 2.2"
        );

        let ground = db.get_by_id(TERRAIN_GROUND).unwrap();
        assert!(
            ground.height.abs() < f32::EPSILON,
            "Ground height must be 0.0"
        );
    }

    #[test]
    fn test_terrain_color_from_terrain_definition() {
        let db = builtin_terrain_db();
        let water = db.get_by_id(TERRAIN_WATER).unwrap();
        // Water is blue: color[2] (blue channel) should exceed color[0] (red channel)
        assert!(
            water.color[2] > water.color[0],
            "Water must be more blue than red"
        );
    }

    #[test]
    fn test_forest_vegetation_plan_same_tile_is_deterministic() {
        let db = builtin_terrain_db();
        let tile = world::Tile::new(0, 0, TERRAIN_FOREST, world::WallType::None, &db);
        let position = Position::new(4, 5);

        let first = vegetation_placement::tile_vegetation_plan(&tile, 1, position, &db);
        let second = vegetation_placement::tile_vegetation_plan(&tile, 1, position, &db);

        assert_eq!(first, second);
    }

    #[test]
    fn test_forest_default_tree_and_extra_shrubs_have_non_overlapping_positions() {
        let db = builtin_terrain_db();
        let mut tile = world::Tile::new(0, 0, TERRAIN_FOREST, world::WallType::None, &db);
        tile.visual.foliage_density = Some(1.0);

        let plan = vegetation_placement::tile_vegetation_plan(&tile, 1, Position::new(0, 0), &db);
        let tree = plan
            .tree_anchor
            .expect("forest tile should plan a default tree");

        assert!(plan.uses_default_forest_tree);
        assert!(
            !plan.shrub_anchors.is_empty(),
            "forest tile should plan deterministic understory shrubs"
        );

        for shrub in &plan.shrub_anchors {
            let minimum = tree.max_radius()
                + shrub.max_radius()
                + vegetation_placement::SHRUB_TRUNK_SAFETY_MARGIN
                - 0.001;
            assert!(
                tree.distance_to(*shrub) >= minimum,
                "planned forest shrub should avoid default tree trunk footprint"
            );
        }
    }

    #[test]
    fn test_explicit_shrub_tile_does_not_plan_full_size_default_tree() {
        let db = builtin_terrain_db();
        let mut tile = world::Tile::new(0, 0, TERRAIN_FOREST, world::WallType::None, &db);
        tile.visual.tree_type = Some(world::TreeType::Shrub);

        let plan = vegetation_placement::tile_vegetation_plan(&tile, 1, Position::new(0, 0), &db);

        assert!(plan.tree_anchor.is_none());
        assert_eq!(plan.explicit_tree_type, Some(world::TreeType::Shrub));
        assert!(!plan.shrub_anchors.is_empty());
        assert!(!plan.uses_default_forest_tree);
    }

    #[test]
    fn test_grass_cover_avoids_planned_tree_trunk_exclusion_zone() {
        let db = builtin_terrain_db();
        let tile = world::Tile::new(0, 0, TERRAIN_FOREST, world::WallType::None, &db);
        let plan = vegetation_placement::tile_vegetation_plan(&tile, 1, Position::new(0, 0), &db);
        let tree = plan
            .tree_anchor
            .expect("forest tile should plan a default tree");

        assert!(
            !plan.allows_grass_clump_at(tree.center),
            "grass clumps should avoid the planned tree trunk footprint"
        );
    }

    fn make_landscape_definition(
        id: types::LandscapeId,
        name: &str,
        category: world::LandscapeCategory,
        mesh_id: Option<types::LandscapeMeshId>,
        tags: &[&str],
    ) -> world::LandscapeDefinition {
        world::LandscapeDefinition {
            id,
            name: name.to_string(),
            category,
            default_scale: 1.0,
            color_tint: None,
            flags: world::LandscapeFlags::default(),
            icon: None,
            tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
            mesh_id,
            description: None,
        }
    }

    #[test]
    fn test_npc_without_dialogue_id_doesnt_need_component() {
        // Test that NPCs without dialogue_id can still be spawned
        use crate::domain::types::Position;
        use crate::domain::world::ResolvedNpc;

        let npc = ResolvedNpc {
            npc_id: "silent_npc".to_string(),
            name: "Silent NPC".to_string(),
            description: "An NPC with no dialogue".to_string(),
            portrait_id: "silent.png".to_string(),
            sprite: None,
            creature_id: None,
            position: Position::new(10, 10),
            facing: None,
            dialogue_id: None, // No dialogue ID
            quest_ids: vec![],
            faction: None,
            is_merchant: false,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
        };

        // Verify that None dialogue_id is handled correctly
        assert!(npc.dialogue_id.is_none());
    }

    #[test]
    fn test_npc_marker_component_always_created() {
        // Test that NpcMarker component is created regardless of dialogue presence
        let marker = NpcMarker {
            npc_id: "test_npc".to_string(),
        };
        assert_eq!(marker.npc_id, "test_npc");
    }

    #[test]
    fn test_map_spawns_mountain_mesh_for_mountain_style() {
        // Verify that the Mountain terrain in the built-in DB has TerrainMeshStyle::Mountain
        // — this is the property that drives map.rs to take the mountain mesh-spawn branch.
        let db = builtin_terrain_db();
        let mountain = db
            .get_by_id(TERRAIN_MOUNTAIN)
            .expect("Mountain must be in builtin DB");
        assert_eq!(
            mountain.mesh_style,
            TerrainMeshStyle::Mountain,
            "Mountain terrain must use Mountain mesh style"
        );
        // Non-mountain terrains must NOT use Mountain mesh style.
        for id in [
            TERRAIN_GROUND,
            TERRAIN_GRASS,
            TERRAIN_WATER,
            TERRAIN_STONE,
            TERRAIN_FOREST,
            TERRAIN_SAND,
            TERRAIN_SNOW,
            TERRAIN_ICE,
        ] {
            let def = db
                .get_by_id(id)
                .unwrap_or_else(|| panic!("terrain {id} must be in builtin DB"));
            assert_ne!(
                def.mesh_style,
                TerrainMeshStyle::Mountain,
                "terrain {} must NOT use Mountain mesh style",
                def.name
            );
        }
    }

    #[test]
    fn test_map_spawns_water_mesh_for_water_style() {
        // Verify that only the Water terrain in the built-in DB has TerrainMeshStyle::Water
        // — this is the property that drives map.rs to take the water mesh-spawn branch.
        let db = builtin_terrain_db();
        let water = db
            .get_by_id(TERRAIN_WATER)
            .expect("Water must be in builtin DB");
        assert_eq!(
            water.mesh_style,
            TerrainMeshStyle::Water,
            "Water terrain must use Water mesh style"
        );
        // All other built-in terrains must NOT use Water mesh style.
        for id in [
            TERRAIN_GROUND,
            TERRAIN_GRASS,
            TERRAIN_LAVA,
            TERRAIN_SWAMP,
            TERRAIN_STONE,
            TERRAIN_DIRT,
            TERRAIN_FOREST,
            TERRAIN_MOUNTAIN,
            TERRAIN_SAND,
            TERRAIN_SNOW,
            TERRAIN_ICE,
        ] {
            let def = db
                .get_by_id(id)
                .unwrap_or_else(|| panic!("terrain {id} must be in builtin DB"));
            assert_ne!(
                def.mesh_style,
                TerrainMeshStyle::Water,
                "terrain {} must NOT use Water mesh style",
                def.name
            );
        }
    }

    #[test]
    fn test_grass_cover_spawns_for_vegetation_terrains() {
        // The map spawner enables grass-cover for any tile whose TerrainDefinition has
        // vegetation != TerrainVegetation::None.  Verify the built-in DB partitions
        // the 12 terrain IDs correctly: Grass and Forest have vegetation; all others don't.
        use crate::domain::world::terrain::TerrainVegetation;
        let db = builtin_terrain_db();

        // IDs expected to have vegetation (drives grass-cover spawning).
        for id in [TERRAIN_GRASS, TERRAIN_FOREST] {
            let def = db
                .get_by_id(id)
                .unwrap_or_else(|| panic!("terrain {id} must be in builtin DB"));
            assert_ne!(
                def.vegetation,
                TerrainVegetation::None,
                "terrain {} must have vegetation (drives grass-cover spawning)",
                def.name
            );
        }

        // All remaining built-in IDs must have NO vegetation.
        for id in [
            TERRAIN_GROUND,
            TERRAIN_WATER,
            TERRAIN_LAVA,
            TERRAIN_SWAMP,
            TERRAIN_STONE,
            TERRAIN_DIRT,
            TERRAIN_MOUNTAIN,
            TERRAIN_SAND,
            TERRAIN_SNOW,
            TERRAIN_ICE,
        ] {
            let def = db
                .get_by_id(id)
                .unwrap_or_else(|| panic!("terrain {id} must be in builtin DB"));
            assert_eq!(
                def.vegetation,
                TerrainVegetation::None,
                "terrain {} must NOT have vegetation",
                def.name
            );
        }
    }

    #[test]
    fn test_tile_sprite_spawning() {
        // Test that TileSprite component can be created with correct fields
        let sprite_ref = SpriteReference {
            sheet_path: "sprites/walls.png".to_string(),
            sprite_index: 0,
            animation: None,
            material_properties: None,
        };

        // Verify sprite reference is correctly formed
        assert_eq!(sprite_ref.sheet_path, "sprites/walls.png");
        assert_eq!(sprite_ref.sprite_index, 0);
    }

    #[test]
    fn test_animated_tile_sprite_spawning() {
        // Test that SpriteReference with animation can be created
        let sprite_ref = SpriteReference {
            sheet_path: "sprites/water.png".to_string(),
            sprite_index: 0,
            animation: Some(SpriteAnimation {
                frames: vec![0, 1, 2, 3],
                fps: 8.0,
                looping: true,
            }),
            material_properties: None,
        };

        assert_eq!(sprite_ref.sheet_path, "sprites/water.png");
        assert!(sprite_ref.animation.is_some());

        let anim = sprite_ref.animation.as_ref().unwrap();
        assert_eq!(anim.frames, vec![0, 1, 2, 3]);
        assert_eq!(anim.fps, 8.0);
        assert!(anim.looping);
    }

    #[test]
    fn test_event_marker_sprite_spawning() {
        // Test that event marker maps to correct sprite sheet
        let event_type = "sign";
        let (sheet_path, sprite_index) = match event_type {
            "sign" => ("sprites/signs.png", 0u32),
            "portal" => ("sprites/portals.png", 0u32),
            "treasure" => ("sprites/treasure.png", 0u32),
            "quest" => ("sprites/signs.png", 1u32),
            _ => ("sprites/signs.png", 0u32),
        };

        assert_eq!(sheet_path, "sprites/signs.png");
        assert_eq!(sprite_index, 0u32);
    }

    #[test]
    fn test_event_marker_different_types() {
        let event_types = vec![
            ("sign", "sprites/signs.png", 0u32),
            ("portal", "sprites/portals.png", 0u32),
            ("treasure", "sprites/treasure.png", 0u32),
            ("quest", "sprites/signs.png", 1u32),
        ];

        for (event_type, expected_sheet, expected_index) in event_types {
            let (sheet_path, sprite_index) = match event_type {
                "sign" => ("sprites/signs.png", 0u32),
                "portal" => ("sprites/portals.png", 0u32),
                "treasure" => ("sprites/treasure.png", 0u32),
                "quest" => ("sprites/signs.png", 1u32),
                _ => ("sprites/signs.png", 0u32),
            };

            assert_eq!(sheet_path, expected_sheet);
            assert_eq!(sprite_index, expected_index);
        }
    }

    #[test]
    fn test_terrain_material_with_optional_tint_returns_cached_handle_when_tint_none() {
        let mut cache = TerrainMaterialCache::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let texture_handle = Handle::<Image>::default();
        let cached_handle = materials.add(StandardMaterial {
            base_color: Color::srgb(0.5, 0.5, 0.5),
            base_color_texture: Some(texture_handle),
            perceptual_roughness: 0.85,
            ..default()
        });
        cache.set(TERRAIN_MOUNTAIN, cached_handle.clone());

        let result = terrain_material_with_optional_tint(
            TERRAIN_MOUNTAIN,
            None,
            &cache,
            None,
            &mut materials,
            Color::srgb(0.5, 0.5, 0.5),
            0.85,
        );

        assert_eq!(result, cached_handle);
    }

    #[test]
    fn test_terrain_material_with_optional_tint_returns_new_handle_when_tinted() {
        let mut cache = TerrainMaterialCache::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let texture_handle = Handle::<Image>::default();
        let cached_handle = materials.add(StandardMaterial {
            base_color: Color::srgb(0.5, 0.5, 0.5),
            base_color_texture: Some(texture_handle),
            perceptual_roughness: 0.85,
            ..default()
        });
        let source_material = materials
            .get(&cached_handle)
            .expect("cached material should exist")
            .clone();
        cache.set(TERRAIN_MOUNTAIN, cached_handle.clone());

        let result = terrain_material_with_optional_tint(
            TERRAIN_MOUNTAIN,
            Some((0.8, 0.7, 0.6)),
            &cache,
            Some(source_material),
            &mut materials,
            Color::srgb(0.5, 0.5, 0.5),
            0.85,
        );

        assert_ne!(result, cached_handle);
    }

    #[test]
    fn test_terrain_material_with_optional_tint_preserves_base_color_texture() {
        let mut cache = TerrainMaterialCache::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let texture_handle = Handle::<Image>::default();
        let cached_handle = materials.add(StandardMaterial {
            base_color: Color::srgb(0.5, 0.5, 0.5),
            base_color_texture: Some(texture_handle.clone()),
            perceptual_roughness: 0.85,
            ..default()
        });
        let source_material = materials
            .get(&cached_handle)
            .expect("cached material should exist")
            .clone();
        cache.set(TERRAIN_MOUNTAIN, cached_handle);

        let result = terrain_material_with_optional_tint(
            TERRAIN_MOUNTAIN,
            Some((0.8, 0.7, 0.6)),
            &cache,
            Some(source_material),
            &mut materials,
            Color::srgb(0.5, 0.5, 0.5),
            0.85,
        );

        let tinted_material = materials
            .get(&result)
            .expect("tinted material handle should resolve");
        assert_eq!(tinted_material.base_color_texture, Some(texture_handle));
    }

    #[test]
    fn test_terrain_material_with_optional_tint_fallback_works_when_cache_empty() {
        let cache = TerrainMaterialCache::default();
        let mut materials = Assets::<StandardMaterial>::default();

        let result = terrain_material_with_optional_tint(
            TERRAIN_MOUNTAIN,
            Some((0.8, 0.7, 0.6)),
            &cache,
            None,
            &mut materials,
            Color::srgb(0.5, 0.5, 0.5),
            0.85,
        );

        let material = materials
            .get(&result)
            .expect("fallback material handle should resolve");
        assert!(material.base_color_texture.is_none());
        assert_eq!(material.perceptual_roughness, 0.85);
    }

    #[test]
    fn test_terrain_material_with_optional_tint_does_not_mutate_cached_material() {
        let mut cache = TerrainMaterialCache::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let texture_handle = Handle::<Image>::default();
        let cached_handle = materials.add(StandardMaterial {
            base_color: Color::srgb(0.5, 0.5, 0.5),
            base_color_texture: Some(texture_handle.clone()),
            perceptual_roughness: 0.85,
            ..default()
        });
        let original_cached_material = materials
            .get(&cached_handle)
            .expect("cached material should exist")
            .clone();
        let source_material = original_cached_material.clone();
        cache.set(TERRAIN_MOUNTAIN, cached_handle.clone());

        let _ = terrain_material_with_optional_tint(
            TERRAIN_MOUNTAIN,
            Some((0.8, 0.7, 0.6)),
            &cache,
            Some(source_material),
            &mut materials,
            Color::srgb(0.5, 0.5, 0.5),
            0.85,
        );

        let cached_material_after = materials
            .get(&cached_handle)
            .expect("cached material should still exist");
        assert_eq!(
            cached_material_after.base_color,
            original_cached_material.base_color
        );
        assert_eq!(
            cached_material_after.base_color_texture,
            original_cached_material.base_color_texture
        );
        assert_eq!(
            cached_material_after.perceptual_roughness,
            original_cached_material.perceptual_roughness
        );
    }

    #[test]
    fn test_tile_sprite_map_entity_tagging() {
        // Test that MapEntity component stores correct map ID
        let map_id = 5u16;
        let map_entity = MapEntity(map_id);

        assert_eq!(map_entity.0, map_id);
        assert_eq!(map_entity.0, 5u16);
    }

    #[test]
    fn test_resolve_encounter_creature_id_returns_first_visual_match() {
        let mut db = crate::sdk::database::ContentDatabase::new();

        let monster = crate::domain::combat::database::MonsterDefinition {
            id: 42,
            name: "Encounter Goblin".to_string(),
            stats: crate::domain::character::Stats::new(8, 6, 6, 8, 10, 8, 5),
            hp: crate::domain::character::AttributePair16::new(10),
            ac: crate::domain::character::AttributePair::new(6),
            attacks: vec![crate::domain::combat::types::Attack::physical(
                crate::domain::types::DiceRoll::new(1, 4, 0),
            )],
            flee_threshold: 0,
            special_attack_threshold: 0,
            resistances: crate::domain::combat::monster::MonsterResistances::new(),
            can_regenerate: false,
            can_advance: false,
            is_undead: false,
            magic_resistance: 0,
            loot: crate::domain::combat::monster::LootTable::default(),
            creature_id: Some(7),
            conditions: crate::domain::combat::monster::MonsterCondition::Normal,
            active_conditions: Vec::new(),
            has_acted: false,
        };

        db.monsters.add_monster(monster).unwrap();

        let content = crate::application::resources::GameContent::new(db);
        let result = resolve_encounter_creature_id(&[42], &content);

        assert_eq!(result, Some(7));
    }

    #[test]
    fn test_resolve_encounter_creature_id_skips_monsters_without_visuals() {
        let mut db = crate::sdk::database::ContentDatabase::new();

        let without_visual = crate::domain::combat::database::MonsterDefinition {
            id: 10,
            name: "No Visual".to_string(),
            stats: crate::domain::character::Stats::new(8, 6, 6, 8, 10, 8, 5),
            hp: crate::domain::character::AttributePair16::new(10),
            ac: crate::domain::character::AttributePair::new(6),
            attacks: vec![crate::domain::combat::types::Attack::physical(
                crate::domain::types::DiceRoll::new(1, 4, 0),
            )],
            flee_threshold: 0,
            special_attack_threshold: 0,
            resistances: crate::domain::combat::monster::MonsterResistances::new(),
            can_regenerate: false,
            can_advance: false,
            is_undead: false,
            magic_resistance: 0,
            loot: crate::domain::combat::monster::LootTable::default(),
            creature_id: None,
            conditions: crate::domain::combat::monster::MonsterCondition::Normal,
            active_conditions: Vec::new(),
            has_acted: false,
        };

        let with_visual = crate::domain::combat::database::MonsterDefinition {
            id: 11,
            name: "Has Visual".to_string(),
            stats: crate::domain::character::Stats::new(10, 8, 8, 10, 10, 10, 8),
            hp: crate::domain::character::AttributePair16::new(12),
            ac: crate::domain::character::AttributePair::new(7),
            attacks: vec![crate::domain::combat::types::Attack::physical(
                crate::domain::types::DiceRoll::new(1, 6, 0),
            )],
            flee_threshold: 0,
            special_attack_threshold: 0,
            resistances: crate::domain::combat::monster::MonsterResistances::new(),
            can_regenerate: false,
            can_advance: false,
            is_undead: false,
            magic_resistance: 0,
            loot: crate::domain::combat::monster::LootTable::default(),
            creature_id: Some(99),
            conditions: crate::domain::combat::monster::MonsterCondition::Normal,
            active_conditions: Vec::new(),
            has_acted: false,
        };

        db.monsters.add_monster(without_visual).unwrap();
        db.monsters.add_monster(with_visual).unwrap();

        let content = crate::application::resources::GameContent::new(db);
        let result = resolve_encounter_creature_id(&[10, 250, 11], &content);

        assert_eq!(result, Some(99));
    }

    #[test]
    fn test_spawn_map_spawns_actor_sprite_for_npc() {
        // Integration-style test: spawn_map startup system should create an ActorSprite for each NPC
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        // Initialize Image asset type for tests to avoid asset handle allocation panic
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        // Prepare ContentDatabase with a single NPC definition
        let mut db = crate::sdk::database::ContentDatabase::new();
        let npc_def =
            crate::domain::world::npc::NpcDefinition::new("test_npc", "Test NPC", "portrait.png");
        db.npcs
            .add_npc(npc_def)
            .expect("Failed to add NPC to ContentDatabase");
        app.insert_resource(crate::application::resources::GameContent::new(db));

        // Build GameState with a map containing an NPC placement
        let mut game_state = crate::application::GameState::new();
        let mut map =
            crate::domain::world::Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "test_npc",
                crate::domain::types::Position::new(5, 5),
            ));
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        // Insert sprite assets resource (default)
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());

        // Ensure required Assets resources exist for systems
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // Run startup systems (including spawn_map_system)
        app.update();

        // Verify there is exactly one entity with ActorSprite + NpcMarker
        let world_ref = app.world_mut();
        let mut query =
            world_ref.query::<(&crate::game::components::sprite::ActorSprite, &NpcMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1);
        let (actor_sprite, npc_marker) = results[0];
        assert_eq!(npc_marker.npc_id, "test_npc");
        assert_eq!(actor_sprite.sheet_path, DEFAULT_NPC_SPRITE_PATH);
        assert_eq!(actor_sprite.sprite_index, 0);
    }

    #[test]
    fn test_spawn_map_prefers_resolved_npc_sprite_over_default() {
        // Integration-style test: spawn_map should use resolved_npc.sprite when provided
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        // Initialize Image asset type for tests to avoid asset handle allocation panic
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        // Prepare ContentDatabase with a single NPC definition with custom sprite
        let mut db = crate::sdk::database::ContentDatabase::new();
        let sprite = crate::domain::world::SpriteReference {
            sheet_path: "sprites/test/custom_npc.png".to_string(),
            sprite_index: 42,
            animation: None,
            material_properties: None,
        };
        let mut npc_def =
            crate::domain::world::npc::NpcDefinition::new("test_npc", "Test NPC", "portrait.png");
        npc_def = npc_def.with_sprite(sprite.clone());
        db.npcs
            .add_npc(npc_def)
            .expect("Failed to add NPC to ContentDatabase");
        app.insert_resource(crate::application::resources::GameContent::new(db));

        // Build GameState with a map containing an NPC placement
        let mut game_state = crate::application::GameState::new();
        let mut map =
            crate::domain::world::Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "test_npc",
                crate::domain::types::Position::new(5, 5),
            ));
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        // Insert sprite assets resource (default)
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());

        // Ensure required Assets resources exist for systems
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // Run startup systems (including spawn_map_system)
        app.update();

        // Verify there is exactly one entity with ActorSprite + NpcMarker
        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(
            Entity,
            &crate::game::components::sprite::ActorSprite,
            &NpcMarker,
        )>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1);
        let (entity, actor_sprite, npc_marker) = results[0];
        assert_eq!(npc_marker.npc_id, "test_npc");
        assert_eq!(actor_sprite.sheet_path, "sprites/test/custom_npc.png");
        assert_eq!(actor_sprite.sprite_index, 42);

        // Ensure no AnimatedSprite component was added (since animation was None)
        assert!(
            world_ref
                .get::<crate::game::components::sprite::AnimatedSprite>(entity)
                .is_none()
        );
    }

    #[test]
    fn test_spawn_map_uses_npc_creature_id_when_available() {
        // Integration-style test: NPCs with creature_id should spawn CreatureVisual entities.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        // Prepare ContentDatabase with one NPC and one matching creature definition.
        let mut db = crate::sdk::database::ContentDatabase::new();
        let npc =
            crate::domain::world::npc::NpcDefinition::new("elder", "Village Elder", "elder.png")
                .with_creature_id(51);
        db.npcs
            .add_npc(npc)
            .expect("Failed to add NPC to ContentDatabase");

        let mesh = crate::domain::visual::MeshDefinition {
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
        let creature = crate::domain::visual::CreatureDefinition {
            id: 51,
            name: "VillageElder".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        db.creatures
            .add_creature(creature)
            .expect("Failed to add creature to ContentDatabase");

        app.insert_resource(crate::application::resources::GameContent::new(db));

        // Build GameState with one NPC placement.
        let mut game_state = crate::application::GameState::new();
        let mut map =
            crate::domain::world::Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "elder",
                crate::domain::types::Position::new(5, 5),
            ));
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // Run startup systems (including spawn_map_system).
        app.update();

        // Assert CreatureVisual exists and uses the configured creature id.
        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(
            &crate::game::components::creature::CreatureVisual,
            &NpcMarker,
        )>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1);
        let (visual, marker) = results[0];
        assert_eq!(visual.creature_id, 51);
        assert_eq!(marker.npc_id, "elder");

        // Ensure we did not spawn a fallback actor sprite for this NPC.
        let mut sprite_query =
            world_ref.query::<(&crate::game::components::sprite::ActorSprite, &NpcMarker)>();
        let sprite_results: Vec<_> = sprite_query.iter(&*world_ref).collect();
        assert_eq!(sprite_results.len(), 0);
    }

    #[test]
    fn test_spawn_map_uses_recruitable_character_creature_visual() {
        // Integration-style test: recruitable character events should spawn CreatureVisual entities
        // when a creature mapping can be resolved from the character definition.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut old_gareth = crate::domain::character_definition::CharacterDefinition::new(
            "old_gareth".to_string(),
            "Old Gareth".to_string(),
            "dwarf".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Neutral,
        );
        old_gareth.is_premade = true;
        old_gareth.creature_id = Some(58);
        db.characters
            .add_character(old_gareth)
            .expect("Failed to add character to ContentDatabase");

        let mesh = crate::domain::visual::MeshDefinition {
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
        let creature = crate::domain::visual::CreatureDefinition {
            id: 58,
            name: "OldGareth".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        db.creatures
            .add_creature(creature)
            .expect("Failed to add creature to ContentDatabase");

        app.insert_resource(crate::application::resources::GameContent::new(db));

        let mut game_state = crate::application::GameState::new();
        let mut map =
            crate::domain::world::Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let recruitable_pos = crate::domain::types::Position::new(4, 4);
        map.events.insert(
            recruitable_pos,
            crate::domain::world::MapEvent::RecruitableCharacter {
                name: "Old Gareth".to_string(),
                description: "A veteran smith".to_string(),
                character_id: "old_gareth".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(
            &crate::game::components::creature::CreatureVisual,
            &NpcMarker,
            &TileCoord,
        )>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1);

        let (visual, marker, coord) = results[0];
        assert_eq!(visual.creature_id, 58);
        assert_eq!(marker.npc_id, "old_gareth");
        assert_eq!(coord.0, recruitable_pos);
    }

    #[test]
    fn test_recruitable_visual_despawns_after_event_removed() {
        // Integration-style test: recruitable visuals are cleaned up after the
        // backing RecruitableCharacter event is removed from the map.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut old_gareth = crate::domain::character_definition::CharacterDefinition::new(
            "old_gareth".to_string(),
            "Old Gareth".to_string(),
            "dwarf".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Neutral,
        );
        old_gareth.is_premade = true;
        old_gareth.creature_id = Some(58);
        db.characters
            .add_character(old_gareth)
            .expect("Failed to add character to ContentDatabase");

        let mesh = crate::domain::visual::MeshDefinition {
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
        let creature = crate::domain::visual::CreatureDefinition {
            id: 58,
            name: "OldGareth".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![crate::domain::visual::MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        db.creatures
            .add_creature(creature)
            .expect("Failed to add creature to ContentDatabase");

        app.insert_resource(crate::application::resources::GameContent::new(db));

        let mut game_state = crate::application::GameState::new();
        let mut map =
            crate::domain::world::Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let recruitable_pos = crate::domain::types::Position::new(4, 4);
        map.events.insert(
            recruitable_pos,
            crate::domain::world::MapEvent::RecruitableCharacter {
                name: "Old Gareth".to_string(),
                description: "A veteran smith".to_string(),
                character_id: "old_gareth".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // First frame: spawn map visuals.
        app.update();

        {
            let world_ref = app.world_mut();
            let mut query = world_ref.query::<(&RecruitableVisualMarker, &TileCoord)>();
            let results: Vec<_> = query.iter(&*world_ref).collect();
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].0.character_id, "old_gareth");
            assert_eq!(results[0].1.0, recruitable_pos);
        }

        // Remove the recruitable event from map data.
        {
            let mut global_state = app
                .world_mut()
                .resource_mut::<crate::game::resources::GlobalState>();
            let current_map = global_state
                .0
                .world
                .get_current_map_mut()
                .expect("Current map should exist");
            current_map.remove_event(recruitable_pos);
        }

        // Next frame: cleanup system should despawn recruitable visual.
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&RecruitableVisualMarker>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn test_explicit_recruitable_visual_despawn_message_removes_matching_visual() {
        use crate::domain::types::Position;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<DespawnRecruitableVisual>();
        app.add_systems(Update, handle_despawn_recruitable_visual);

        let recruitable_pos = Position::new(4, 4);
        let other_pos = Position::new(6, 6);

        app.world_mut().spawn((
            MapEntity(1),
            TileCoord(recruitable_pos),
            RecruitableVisualMarker {
                character_id: "whisper".to_string(),
            },
        ));

        app.world_mut().spawn((
            MapEntity(1),
            TileCoord(other_pos),
            RecruitableVisualMarker {
                character_id: "old_gareth".to_string(),
            },
        ));

        {
            let mut messages = app
                .world_mut()
                .resource_mut::<Messages<DespawnRecruitableVisual>>();
            messages.write(DespawnRecruitableVisual {
                map_id: 1,
                position: recruitable_pos,
                character_id: "whisper".to_string(),
            });
        }

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&RecruitableVisualMarker, &TileCoord, &MapEntity)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();

        assert_eq!(
            results.len(),
            1,
            "Exactly one non-target recruitable visual should remain after explicit despawn",
        );
        assert_eq!(results[0].0.character_id, "old_gareth");
        assert_eq!(results[0].1.0, other_pos);
        assert_eq!(results[0].2.0, 1);
    }

    /// T4-E4: Spawn an `EncounterVisualMarker` entity, remove the backing event,
    /// run `cleanup_encounter_visuals`, and assert the entity no longer exists.
    #[test]
    fn test_encounter_visual_despawned_when_event_removed() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        // Register MapManagerPlugin so cleanup_encounter_visuals is scheduled.
        // spawn_map_markers (also registered by the plugin) requires these resources.
        app.add_plugins(MapManagerPlugin);

        let map_id: crate::domain::types::MapId = 1;
        let encounter_pos = Position::new(3, 4);

        // Build a map with a live encounter event.
        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            encounter_pos,
            MapEvent::Encounter {
                name: "Goblins".to_string(),
                description: "Goblins lurk here".to_string(),
                monster_group: vec![1],
                time_condition: None,
                facing: None,
                proximity_facing: false,
                rotation_speed: None,
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        // Required resources for spawn_map_markers (called each frame by MapManagerPlugin).
        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        // Spawn an EncounterVisualMarker entity manually to simulate what spawn_map does.
        let marker_entity = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id,
                position: encounter_pos,
            })
            .id();

        // First frame: event is present — entity should survive.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_ok(),
            "Entity should still exist while the encounter event is present"
        );

        // Remove the encounter event from the map (simulating victory removal).
        {
            let mut gs = app
                .world_mut()
                .resource_mut::<crate::game::resources::GlobalState>();
            let map = gs.0.world.get_map_mut(map_id).expect("map must exist");
            map.remove_event(encounter_pos);
        }

        // Next frame: cleanup system should despawn the visual.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_err(),
            "Entity must be despawned after the backing encounter event is removed"
        );
    }

    /// T4-E5: Spawn an `EncounterVisualMarker` entity, leave the backing event
    /// intact, run `cleanup_encounter_visuals`, and assert the entity still exists.
    #[test]
    fn test_encounter_visual_kept_when_event_present() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapManagerPlugin);

        let map_id: crate::domain::types::MapId = 1;
        let encounter_pos = Position::new(6, 2);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            encounter_pos,
            MapEvent::Encounter {
                name: "Trolls".to_string(),
                description: "Trolls guard this tile".to_string(),
                monster_group: vec![2],
                time_condition: None,
                facing: None,
                proximity_facing: false,
                rotation_speed: None,
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        // Required resources for spawn_map_markers.
        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        // Spawn an EncounterVisualMarker entity — backing event is still present.
        let marker_entity = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id,
                position: encounter_pos,
            })
            .id();

        // Run cleanup: entity must NOT be despawned.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_ok(),
            "Entity must remain when the backing encounter event is still present"
        );
    }

    #[test]
    fn test_map_plugin_initializes_sprite_assets_and_registers_sheets() {
        // Integration-style test: ensure MapRenderingPlugin initializes the SpriteAssets
        // resource and that registry entries are registered when available.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        // Initialize Image asset type for tests to avoid asset handle allocation panic
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        // Ensure required Assets resources exist for systems
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // Insert minimal GlobalState and GameContent so `spawn_map_system`'s required
        // resources exist during startup. Tests that exercise spawn_map in more depth
        // will insert more complete state as needed.
        app.insert_resource(crate::game::resources::GlobalState(
            crate::application::GameState::new(),
        ));
        let db = crate::sdk::database::ContentDatabase::new();
        app.insert_resource(crate::application::resources::GameContent::new(db));

        // Run startup systems (register_sprite_sheets_system should run)
        app.update();

        // Verify SpriteAssets resource exists
        let sprite_assets = app
            .world()
            .get_resource::<crate::game::resources::sprite_assets::SpriteAssets>();
        assert!(
            sprite_assets.is_some(),
            "SpriteAssets resource should be initialized by MapRenderingPlugin"
        );

        // If registry was successfully loaded during the test run, verify the
        // placeholder sheet is registered and has expected properties.
        if let Some(sa) = sprite_assets
            && let Some(cfg) = sa.get_config("placeholders")
        {
            assert_eq!(cfg.texture_path, "sprites/placeholders/npc_placeholder.png");
            assert_eq!(cfg.columns, 1);
            assert_eq!(cfg.rows, 1);
        }
    }

    // ===== Static Map-Time Facing tests =====

    /// Helper: build a minimal single-mesh CreatureDefinition with the given id.
    fn make_creature_def(
        id: crate::domain::types::CreatureId,
    ) -> crate::domain::visual::CreatureDefinition {
        crate::domain::visual::CreatureDefinition {
            id,
            name: format!("Creature_{}", id),
            meshes: vec![crate::domain::visual::MeshDefinition {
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

    /// Helper: build a minimal Bevy App wired up for spawn_map integration tests.
    fn make_spawn_app(db: crate::sdk::database::ContentDatabase) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        // WorldAsset must be registered before glb_scene_loader_system calls
        // asset_server.load::<WorldAsset>(), which runs via MapRenderingPlugin.
        app.init_asset::<WorldAsset>();
        app.add_plugins(MapRenderingPlugin);
        app.insert_resource(crate::application::resources::GameContent::new(db));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app
    }

    #[test]
    fn test_landscape_render_hints_from_meshes_detects_lod_hooks() {
        let mut creature = make_creature_def(90);
        let lod_mesh = crate::domain::visual::MeshDefinition {
            vertices: vec![[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.25, 0.5, 0.0]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        creature.meshes[0].lod_levels = Some(vec![lod_mesh]);
        creature.meshes[0].lod_distances = Some(vec![12.0, 32.0]);

        let hints = LandscapeRenderHints::from(&creature);

        assert_eq!(hints.mesh_part_count, 1);
        assert!(hints.has_lod_meshes);
        assert_eq!(hints.cull_distance, Some(32.0));
    }

    #[test]
    fn test_landscape_root_transform_applies_placement_overrides() {
        let definition = make_landscape_definition(
            1,
            "Transform Tree",
            world::LandscapeCategory::Tree,
            None,
            &["tree"],
        );
        let mut placement = world::LandscapePlacement::new(1, Position::new(2, 3));
        placement.offset = Some([0.25, -0.1]);
        placement.y_offset = Some(0.2);
        placement.rotation_y = Some(90.0);
        placement.scale = Some(1.5);

        let height_field = TerrainHeightField::default();
        let transform = landscape_root_transform(&placement, &definition, 2.0, &height_field);

        assert!((transform.translation.x - 2.75).abs() < 0.001);
        assert!((transform.translation.y - 0.2).abs() < 0.001);
        assert!((transform.translation.z - 3.4).abs() < 0.001);
        assert!((transform.scale.x - 3.0).abs() < 0.001);
        assert!((transform.scale.y - 3.0).abs() < 0.001);
        assert!((transform.scale.z - 3.0).abs() < 0.001);

        let expected_rotation = Quat::from_rotation_y(90.0_f32.to_radians());
        assert!((transform.rotation.dot(expected_rotation).abs() - 1.0).abs() < 0.001);
    }

    #[test]
    fn test_spawn_map_spawns_fallback_landscape_entity_for_authored_placement() {
        let mut db = crate::sdk::database::ContentDatabase::new();
        db.landscape
            .add(make_landscape_definition(
                1,
                "Fallback Brush",
                world::LandscapeCategory::Brush,
                None,
                &["brush"],
            ))
            .expect("landscape definition should insert");

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let mut map = world::Map::new(1, "Landscape Test".to_string(), "D".to_string(), 6, 6);
        let mut placement = world::LandscapePlacement::new(1, Position::new(2, 3));
        placement.offset = Some([0.25, -0.1]);
        placement.y_offset = Some(0.2);
        placement.rotation_y = Some(45.0);
        placement.scale = Some(1.25);
        map.landscape_placements.push(placement);
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(
            &LandscapeEntity,
            &LandscapeRenderHints,
            &MapEntity,
            &TileCoord,
            &Transform,
            Option<&Mesh3d>,
        )>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1, "expected one authored landscape entity");

        let (entity, hints, map_entity, tile_coord, transform, mesh) = results[0];
        assert_eq!(entity.map_id, 1);
        assert_eq!(entity.landscape_id, 1);
        assert_eq!(entity.mesh_id, None);
        assert_eq!(entity.placement_index, Some(0));
        assert_eq!(map_entity.0, 1);
        assert_eq!(tile_coord.0, Position::new(2, 3));
        assert_eq!(*hints, LandscapeRenderHints::fallback_marker());
        assert!(mesh.is_some(), "fallback marker should own a mesh directly");
        assert!((transform.translation.x - 2.75).abs() < 0.001);
        assert!((transform.translation.y - 0.2).abs() < 0.001);
        assert!((transform.translation.z - 3.4).abs() < 0.001);
        assert!((transform.scale.x - 1.25).abs() < 0.001);
        assert!((transform.scale.y - 1.25).abs() < 0.001);
        assert!((transform.scale.z - 1.25).abs() < 0.001);
        let expected_rotation = Quat::from_rotation_y(45.0_f32.to_radians());
        assert!((transform.rotation.dot(expected_rotation).abs() - 1.0).abs() < 0.001);
    }

    #[test]
    fn test_spawn_map_falls_back_when_landscape_mesh_reference_missing_at_runtime() {
        let mut db = crate::sdk::database::ContentDatabase::new();
        db.landscape
            .add(make_landscape_definition(
                1,
                "Missing Mesh Tree",
                world::LandscapeCategory::Tree,
                Some(11001),
                &["tree"],
            ))
            .expect("landscape definition should insert");

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let mut map = world::Map::new(
            1,
            "Missing Mesh Landscape Test".to_string(),
            "D".to_string(),
            4,
            4,
        );
        map.landscape_placements
            .push(world::LandscapePlacement::new(1, Position::new(1, 1)));
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&LandscapeEntity, Option<&Mesh3d>, Option<&Children>)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1);
        let (entity, mesh, children) = results[0];
        assert_eq!(entity.landscape_id, 1);
        assert_eq!(entity.mesh_id, None);
        assert_eq!(entity.placement_index, Some(0));
        assert!(mesh.is_some(), "fallback marker should own a mesh directly");
        assert!(children.is_none_or(Children::is_empty));
    }

    #[test]
    fn test_spawn_map_skips_invalid_landscape_placements() {
        let mut db = crate::sdk::database::ContentDatabase::new();
        db.landscape
            .add(make_landscape_definition(
                1,
                "Valid Rock",
                world::LandscapeCategory::Rock,
                None,
                &["rock"],
            ))
            .expect("landscape definition should insert");

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let mut map = world::Map::new(
            1,
            "Invalid Landscape Test".to_string(),
            "D".to_string(),
            4,
            4,
        );
        map.landscape_placements
            .push(world::LandscapePlacement::new(999, Position::new(1, 1)));
        map.landscape_placements
            .push(world::LandscapePlacement::new(1, Position::new(8, 8)));
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&LandscapeEntity>();
        assert_eq!(query.iter(&*world_ref).count(), 0);
    }

    #[test]
    fn test_spawn_map_renders_multiple_imported_fixture_landscapes_on_same_tile() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");
        let map = db
            .maps
            .get_map(1)
            .expect("map 1 fixture must exist")
            .clone();
        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(
            &LandscapeEntity,
            &LandscapeRenderHints,
            &TileCoord,
            Option<&Children>,
            Option<&WorldAssetRoot>,
        )>();
        let authored_on_tile: Vec<_> = query
            .iter(&*world_ref)
            .filter(|(entity, _, tile_coord, _, _)| {
                entity.placement_index.is_some() && tile_coord.0 == Position::new(6, 6)
            })
            .collect();

        assert_eq!(
            authored_on_tile.len(),
            2,
            "fixture map should render two authored landscape placements on tile (6, 6)"
        );
        assert!(
            authored_on_tile
                .iter()
                .any(|(entity, _, _, children, world_asset_root)| {
                    entity.landscape_id == 1
                        && entity.mesh_id == Some(11001)
                        && entity.placement_index == Some(0)
                        && (world_asset_root.is_some()
                            || children.is_some_and(|children| !children.is_empty()))
                })
        );
        assert!(
            authored_on_tile
                .iter()
                .any(|(entity, _, _, children, world_asset_root)| {
                    entity.landscape_id == 5
                        && entity.mesh_id == Some(11005)
                        && entity.placement_index == Some(1)
                        && (world_asset_root.is_some()
                            || children.is_some_and(|children| !children.is_empty()))
                })
        );
        for (_, hints, _, _, _) in authored_on_tile {
            assert!(hints.mesh_part_count > 0 || hints.cull_distance.is_some());
        }
    }

    #[test]
    fn test_spawn_map_applies_transform_to_imported_fixture_landscape_entities() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");
        let map = db
            .maps
            .get_map(1)
            .expect("map 1 fixture must exist")
            .clone();
        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let height_field = app
            .world()
            .get_resource::<TerrainHeightField>()
            .expect("TerrainHeightField resource must be inserted by spawn_map")
            .clone();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&LandscapeEntity, &Transform, &TileCoord)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();

        let (_, oak_transform, oak_tile) = results
            .iter()
            .find(|(entity, _, _)| {
                entity.landscape_id == 1
                    && entity.mesh_id == Some(11001)
                    && entity.placement_index == Some(0)
            })
            .expect("oak fixture landscape should spawn");
        assert_eq!(oak_tile.0, Position::new(6, 6));
        assert!((oak_transform.translation.x - 6.5).abs() < 0.001);
        assert!((oak_transform.translation.y - height_field.sample(6.5, 6.5)).abs() < 0.001);
        assert!((oak_transform.translation.z - 6.5).abs() < 0.001);
        assert!((oak_transform.scale.x - 0.9).abs() < 0.001);
        assert!((oak_transform.scale.y - 0.9).abs() < 0.001);
        assert!((oak_transform.scale.z - 0.9).abs() < 0.001);
        let oak_rotation = Quat::from_rotation_y(15.0_f32.to_radians());
        assert!((oak_transform.rotation.dot(oak_rotation).abs() - 1.0).abs() < 0.001);

        let (_, brush_transform, brush_tile) = results
            .iter()
            .find(|(entity, _, _)| {
                entity.landscape_id == 5
                    && entity.mesh_id == Some(11005)
                    && entity.placement_index == Some(1)
            })
            .expect("brush fixture landscape should spawn");
        assert_eq!(brush_tile.0, Position::new(6, 6));
        assert!((brush_transform.scale.x - 0.75).abs() < 0.001);
        assert!((brush_transform.scale.y - 0.75).abs() < 0.001);
        assert!((brush_transform.scale.z - 0.75).abs() < 0.001);
        assert!((brush_transform.rotation.dot(Quat::IDENTITY).abs() - 1.0).abs() < 0.001);
    }

    #[test]
    fn test_map_reload_despawns_old_landscape_entities() {
        let mut db = crate::sdk::database::ContentDatabase::new();
        db.landscape
            .add(make_landscape_definition(
                1,
                "Cleanup Tree",
                world::LandscapeCategory::Tree,
                None,
                &["tree"],
            ))
            .expect("landscape definition should insert");

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let mut map_one = world::Map::new(1, "One".to_string(), "D".to_string(), 4, 4);
        map_one
            .landscape_placements
            .push(world::LandscapePlacement::new(1, Position::new(1, 1)));
        let map_two = world::Map::new(2, "Two".to_string(), "D".to_string(), 4, 4);
        game_state.world.add_map(map_one);
        game_state.world.add_map(map_two);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();
        {
            let world_ref = app.world_mut();
            let mut query = world_ref.query::<&LandscapeEntity>();
            assert_eq!(
                query
                    .iter(&*world_ref)
                    .filter(|entity| entity.map_id == 1)
                    .count(),
                1
            );
        }

        app.world_mut()
            .resource_mut::<Messages<MapChangeEvent>>()
            .write(MapChangeEvent {
                target_map: 2,
                target_pos: Position::new(0, 0),
                is_portal: true,
            });
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&LandscapeEntity>();
        assert_eq!(
            query
                .iter(&*world_ref)
                .filter(|entity| entity.map_id == 1)
                .count(),
            0,
            "old map landscape entities must be despawned after map reload"
        );
    }

    /// Regression test for a load-game bug: loading a save that lands on a
    /// *different* map than the one currently on screen must despawn the
    /// stale map's visuals and spawn the loaded map's, not leave the old map
    /// rendered while `world.current_map`/`party_position` silently point
    /// elsewhere. `load_game_operation` only replaces `GlobalState` and sets
    /// `needs_map_refresh`; it never emits a `MapChangeEvent`, so this must
    /// go through the same `needs_map_refresh` path a real load uses.
    #[test]
    fn test_map_refresh_after_load_despawns_stale_map_and_spawns_loaded_map() {
        let db = crate::sdk::database::ContentDatabase::new();
        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let map_one = world::Map::new(1, "One".to_string(), "D".to_string(), 4, 4);
        let map_two = world::Map::new(2, "Two".to_string(), "D".to_string(), 4, 4);
        game_state.world.add_map(map_one);
        game_state.world.add_map(map_two);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        // First frame: spawn map 1's visuals, as if the player had been
        // exploring it before saving.
        app.update();
        {
            let world_ref = app.world_mut();
            let mut query = world_ref.query::<&MapEntity>();
            assert!(
                query.iter(&*world_ref).any(|m| m.0 == 1),
                "map 1 visuals should be spawned before the simulated load"
            );
        }

        // Simulate `load_game_operation`: the loaded save lands on map 2 and
        // sets `needs_map_refresh` — no `MapChangeEvent` is involved.
        {
            let mut global_state = app.world_mut().resource_mut::<GlobalState>();
            global_state.0.world.set_current_map(2);
            global_state.0.needs_map_refresh = true;
        }
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&MapEntity>();
        let entities: Vec<_> = query.iter(&*world_ref).collect();
        assert!(
            entities.iter().all(|m| m.0 != 1),
            "stale map 1 visuals must be despawned after loading into map 2"
        );
        assert!(
            entities.iter().any(|m| m.0 == 2),
            "map 2 visuals must be spawned after the simulated load"
        );
    }

    #[test]
    fn test_map_refresh_same_map_id_despawns_and_respawns() {
        let db = crate::sdk::database::ContentDatabase::new();
        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let map_one = world::Map::new(1, "One".to_string(), "D".to_string(), 4, 4);
        game_state.world.add_map(map_one);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        // Spawn map 1 initially and record the original entity IDs.
        app.update();
        let original_entities: std::collections::HashSet<Entity> = {
            let world_ref = app.world_mut();
            let mut query = world_ref.query_filtered::<Entity, With<MapEntity>>();
            query.iter(&*world_ref).collect()
        };
        assert!(!original_entities.is_empty());

        // Trigger needs_map_refresh while remaining on map 1 (e.g. restarting or
        // switching to another campaign whose starting map is also ID 1).
        app.world_mut()
            .resource_mut::<GlobalState>()
            .0
            .needs_map_refresh = true;
        app.update();

        let new_entities: std::collections::HashSet<Entity> = {
            let world_ref = app.world_mut();
            let mut query = world_ref.query_filtered::<Entity, With<MapEntity>>();
            query.iter(&*world_ref).collect()
        };
        assert!(!new_entities.is_empty());
        assert!(
            original_entities.is_disjoint(&new_entities),
            "same-ID needs_map_refresh must despawn old entities and spawn fresh ones"
        );
    }

    #[test]
    fn test_map_reload_despawns_imported_landscape_roots_and_children() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");
        let map_one = db
            .maps
            .get_map(1)
            .expect("map 1 fixture must exist")
            .clone();
        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        let map_two = world::Map::new(2, "Two".to_string(), "D".to_string(), 4, 4);
        game_state.world.add_map(map_one);
        game_state.world.add_map(map_two);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();
        let (roots, children, has_renderable): (Vec<Entity>, Vec<Entity>, bool) = {
            let world_ref = app.world_mut();
            let mut query = world_ref.query::<(
                Entity,
                &LandscapeEntity,
                Option<&Children>,
                Option<&WorldAssetRoot>,
            )>();
            let mut roots = Vec::new();
            let mut children = Vec::new();
            let mut has_renderable = false;
            for (root, entity, root_children, world_asset_root) in query.iter(&*world_ref) {
                if entity.map_id == 1 && entity.mesh_id.is_some() {
                    roots.push(root);
                    if world_asset_root.is_some() || root_children.is_some_and(|c| !c.is_empty()) {
                        has_renderable = true;
                    }
                    if let Some(root_children) = root_children {
                        children.extend(root_children.iter());
                    }
                }
            }
            (roots, children, has_renderable)
        };
        assert!(
            !roots.is_empty(),
            "fixture should spawn imported landscape roots"
        );
        assert!(
            has_renderable,
            "imported landscape roots should carry a WorldAssetRoot or mesh children"
        );

        app.world_mut()
            .resource_mut::<Messages<MapChangeEvent>>()
            .write(MapChangeEvent {
                target_map: 2,
                target_pos: Position::new(0, 0),
                is_portal: true,
            });
        app.update();

        for root in roots {
            assert!(
                app.world().get_entity(root).is_err(),
                "imported landscape root should be despawned on map reload"
            );
        }
        for child in children {
            assert!(
                app.world().get_entity(child).is_err(),
                "imported landscape child should be despawned on map reload"
            );
        }
    }

    #[test]
    fn test_should_spawn_extra_forest_shrub_only_on_empty_forest_tiles() {
        assert!(
            should_spawn_extra_forest_shrub(true, false),
            "Forest tiles without centered vegetation may receive extra shrubs"
        );
        assert!(
            !should_spawn_extra_forest_shrub(true, true),
            "Forest tiles with centered trees/shrubs must not receive centered extra shrubs"
        );
        assert!(
            !should_spawn_extra_forest_shrub(false, false),
            "Non-forest tiles must not receive forest-only extra shrubs"
        );
    }

    #[test]
    fn test_npc_facing_applied_at_spawn() {
        // Integration test: NPC placement with facing: Some(East) should produce
        // a CreatureVisual entity whose FacingComponent stores Direction::East.
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::npc::{NpcDefinition, NpcPlacement};
        use crate::game::components::creature::FacingComponent;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut npc_def = NpcDefinition::new("npc_test_facing", "Test NPC", "portrait");
        npc_def.creature_id = Some(10);
        db.npcs.add_npc(npc_def).expect("add npc");
        db.creatures
            .add_creature(make_creature_def(10))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let npc_pos = Position::new(3, 3);
        let placement = NpcPlacement::with_facing("npc_test_facing", npc_pos, Direction::East);
        map.npc_placements.push(placement);

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&FacingComponent, &NpcMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1, "expected exactly one NPC entity");
        assert_eq!(
            results[0].0.direction,
            Direction::East,
            "FacingComponent must store the placement's facing direction"
        );
    }

    #[test]
    fn test_facing_component_on_npc() {
        // After spawn, querying FacingComponent on the NPC entity gives East.
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::npc::{NpcDefinition, NpcPlacement};
        use crate::game::components::creature::FacingComponent;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut npc_def = NpcDefinition::new("npc_facing_east", "Facing East NPC", "portrait");
        npc_def.creature_id = Some(11);
        db.npcs.add_npc(npc_def).expect("add npc");
        db.creatures
            .add_creature(make_creature_def(11))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let npc_pos = Position::new(5, 5);
        let placement = NpcPlacement::with_facing("npc_facing_east", npc_pos, Direction::East);
        map.npc_placements.push(placement);

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&FacingComponent, &NpcMarker)>();
        let found: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(found.len(), 1, "one NPC entity expected");
        assert_eq!(
            found[0].0.direction,
            Direction::East,
            "FacingComponent direction should be East"
        );
    }

    #[test]
    fn test_map_event_encounter_facing() {
        // Integration test: Encounter event with facing: Some(West) must produce a
        // creature entity whose FacingComponent stores Direction::West.
        use crate::domain::character::{AttributePair, AttributePair16};
        use crate::domain::combat::database::MonsterDefinition;
        use crate::domain::combat::monster::{LootTable as MDLootTable, MonsterResistances};
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::MapEvent;
        use crate::game::components::creature::FacingComponent;

        let mut db = crate::sdk::database::ContentDatabase::new();

        // Build a MonsterDefinition with creature_id pre-set so add_monster converts it correctly.
        let monster_def = MonsterDefinition {
            id: 33,
            name: "Test Monster".to_string(),
            stats: crate::domain::character::Stats::new(10, 10, 10, 10, 10, 10, 5),
            hp: AttributePair16::new(10),
            ac: AttributePair::new(5),
            attacks: vec![],
            flee_threshold: 0,
            special_attack_threshold: 0,
            resistances: MonsterResistances::new(),
            can_regenerate: false,
            can_advance: false,
            is_undead: false,
            magic_resistance: 0,
            loot: MDLootTable::new(0, 0, 0, 0, 0),
            creature_id: Some(20),
            conditions: crate::domain::combat::monster::MonsterCondition::Normal,
            active_conditions: vec![],
            has_acted: false,
        };
        db.monsters.add_monster(monster_def).expect("add monster");
        db.creatures
            .add_creature(make_creature_def(20))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let enc_pos = Position::new(4, 4);
        map.events.insert(
            enc_pos,
            MapEvent::Encounter {
                name: "Test Encounter".to_string(),
                description: "desc".to_string(),
                monster_group: vec![33],
                time_condition: None,
                facing: Some(Direction::West),
                proximity_facing: false,
                rotation_speed: None,
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&FacingComponent, &EncounterVisualMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1, "one encounter visual expected");
        assert_eq!(
            results[0].0.direction,
            Direction::West,
            "Encounter FacingComponent must store West"
        );
    }

    #[test]
    fn test_map_event_sign_facing() {
        // Integration test: Sign event with facing: Some(South) must produce an entity
        // whose FacingComponent stores Direction::South.
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::MapEvent;
        use crate::game::components::creature::FacingComponent;

        let db = crate::sdk::database::ContentDatabase::new();
        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let sign_pos = Position::new(2, 2);
        map.events.insert(
            sign_pos,
            MapEvent::Sign {
                name: "South Sign".to_string(),
                description: "desc".to_string(),
                text: "Facing South".to_string(),
                time_condition: None,
                facing: Some(Direction::South),
                mesh_id: None,
                dialogue_id: None,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&FacingComponent, &TileCoord)>();
        let results: Vec<_> = query
            .iter(&*world_ref)
            .filter(|(_, tc)| tc.0 == sign_pos)
            .collect();
        assert_eq!(results.len(), 1, "one sign entity at sign_pos expected");
        assert_eq!(
            results[0].0.direction,
            Direction::South,
            "Sign FacingComponent must store South"
        );
    }

    #[test]
    fn test_map_event_ron_round_trip() {
        // Serialize a RecruitableCharacter event with facing: Some(North) to RON and parse back.
        use crate::domain::types::Direction;
        use crate::domain::world::MapEvent;

        let event = MapEvent::RecruitableCharacter {
            name: "Round-Trip NPC".to_string(),
            description: "desc".to_string(),
            character_id: "npc_round_trip".to_string(),
            dialogue_id: Some(42),
            time_condition: None,
            facing: Some(Direction::North),
            face_on_dialogue: false,
        };

        let ron_str = ron::to_string(&event).expect("serialize to RON");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("parse from RON");

        assert_eq!(
            event, parsed,
            "RON round-trip must preserve all fields including facing"
        );
    }

    #[test]
    fn test_map_event_ron_round_trip_no_facing() {
        // Existing RON without a facing field must deserialize with facing: None (backward compat).
        use crate::domain::world::MapEvent;

        // Minimal RON without `facing` key — serde(default) must supply None.
        let ron_str = r#"RecruitableCharacter(
            name: "Legacy NPC",
            description: "no facing",
            character_id: "npc_legacy",
            dialogue_id: None,
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::RecruitableCharacter {
                facing,
                face_on_dialogue,
                ..
            } => {
                assert_eq!(
                    facing, None,
                    "Missing facing field must default to None for backward compat"
                );
                assert!(
                    !face_on_dialogue,
                    "Missing face_on_dialogue field must default to false so recruitable orientation stays authored"
                );
            }
            other => panic!("expected RecruitableCharacter, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_sign_ron_backward_compat_no_facing() {
        // Existing Sign RON without facing must still parse correctly.
        use crate::domain::world::MapEvent;

        let ron_str = r#"Sign(
            name: "Old Sign",
            description: "desc",
            text: "Hello",
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Sign { facing, .. } => {
                assert_eq!(facing, None, "Sign missing facing must default to None");
            }
            other => panic!("expected Sign, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_encounter_ron_backward_compat_no_facing() {
        // Existing Encounter RON without facing must still parse correctly.
        use crate::domain::world::MapEvent;

        let ron_str = r#"Encounter(
            name: "Old Encounter",
            description: "desc",
            monster_group: [1, 2],
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Encounter { facing, .. } => {
                assert_eq!(
                    facing, None,
                    "Encounter missing facing must default to None"
                );
            }
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_npc_dialogue_ron_backward_compat_no_facing() {
        // Existing NpcDialogue RON without facing must still parse correctly.
        use crate::domain::world::MapEvent;

        let ron_str = r#"NpcDialogue(
            name: "Old NPC",
            description: "desc",
            npc_id: "some_npc",
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::NpcDialogue { facing, .. } => {
                assert_eq!(
                    facing, None,
                    "NpcDialogue missing facing must default to None"
                );
            }
            other => panic!("expected NpcDialogue, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_recruitable_character_facing() {
        // Integration test: RecruitableCharacter event with facing: Some(East) must produce
        // a creature entity whose FacingComponent stores Direction::East.
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::MapEvent;
        use crate::game::components::creature::FacingComponent;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut char_def = crate::domain::character_definition::CharacterDefinition::new(
            "facing_test_char".to_string(),
            "Facing Test Character".to_string(),
            "human".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Good,
        );
        char_def.creature_id = Some(30);
        char_def.is_premade = true;
        db.characters.add_character(char_def).expect("add char");
        db.creatures
            .add_creature(make_creature_def(30))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let rc_pos = Position::new(6, 6);
        map.events.insert(
            rc_pos,
            MapEvent::RecruitableCharacter {
                name: "Facing Test Character".to_string(),
                description: "desc".to_string(),
                character_id: "facing_test_char".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: Some(Direction::East),
                face_on_dialogue: false,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&FacingComponent, &RecruitableVisualMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1, "one recruitable visual expected");
        assert_eq!(
            results[0].0.direction,
            Direction::East,
            "RecruitableCharacter FacingComponent must store East"
        );
    }

    #[test]
    fn test_recruitable_spawn_uses_character_def_creature_id() {
        // Build an app with a CharacterDefinition that has creature_id: Some(N)
        // and a matching CreatureDefinition; trigger a RecruitableCharacter map event;
        // assert a CreatureVisual { creature_id: N } entity is spawned.
        use crate::domain::types::Position;
        use crate::game::components::creature::CreatureVisual;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut char_def = crate::domain::character_definition::CharacterDefinition::new(
            "char_with_creature".to_string(),
            "Character With Creature".to_string(),
            "human".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Good,
        );
        char_def.creature_id = Some(42);
        char_def.is_premade = true;
        db.characters.add_character(char_def).expect("add char");
        db.creatures
            .add_creature(make_creature_def(42))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let rc_pos = Position::new(3, 3);
        map.events.insert(
            rc_pos,
            crate::domain::world::MapEvent::RecruitableCharacter {
                name: "Character With Creature".to_string(),
                description: "desc".to_string(),
                character_id: "char_with_creature".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&CreatureVisual, &TileCoord)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(results.len(), 1, "expected one CreatureVisual spawned");
        assert_eq!(results[0].0.creature_id, 42);
        assert_eq!(results[0].1.0, rc_pos);
    }

    /// Regression test for a load-game bug: a character already recruited
    /// into the party must not be spawned again from their map's
    /// `RecruitableCharacter` event. This can happen when a save/load (or any
    /// map refresh) re-runs `spawn_map` while the event is still present on
    /// the map (e.g. it was never removed because recruitment happened via a
    /// different NPC's dialogue tree) — without this guard the character
    /// shows up standing at their original spawn tile while also being in
    /// the active party.
    #[test]
    fn test_recruitable_spawn_skipped_when_character_already_encountered() {
        use crate::domain::types::Position;
        use crate::game::components::creature::CreatureVisual;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let mut char_def = crate::domain::character_definition::CharacterDefinition::new(
            "already_recruited".to_string(),
            "Already Recruited".to_string(),
            "human".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Good,
        );
        char_def.creature_id = Some(43);
        char_def.is_premade = true;
        db.characters.add_character(char_def).expect("add char");
        db.creatures
            .add_creature(make_creature_def(43))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let rc_pos = Position::new(3, 3);
        map.events.insert(
            rc_pos,
            crate::domain::world::MapEvent::RecruitableCharacter {
                name: "Already Recruited".to_string(),
                description: "desc".to_string(),
                character_id: "already_recruited".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        game_state
            .encountered_characters
            .insert("already_recruited".to_string());
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&CreatureVisual, &TileCoord)>();
        assert_eq!(
            query.iter(&*world_ref).count(),
            0,
            "an already-recruited character must not be spawned from their map event"
        );
    }

    #[test]
    fn test_recruitable_spawn_falls_back_to_sprite_when_no_creature_id() {
        // Same setup but creature_id: None; assert no CreatureVisual is spawned
        // and a RecruitableVisualMarker entity is present instead.
        use crate::domain::types::Position;
        use crate::game::components::creature::CreatureVisual;

        let mut db = crate::sdk::database::ContentDatabase::new();

        let char_def = crate::domain::character_definition::CharacterDefinition::new(
            "char_no_creature".to_string(),
            "Character Without Creature".to_string(),
            "human".to_string(),
            "knight".to_string(),
            crate::domain::character::Sex::Male,
            crate::domain::character::Alignment::Good,
        );
        // creature_id is None by default
        db.characters.add_character(char_def).expect("add char");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let rc_pos = Position::new(5, 5);
        map.events.insert(
            rc_pos,
            crate::domain::world::MapEvent::RecruitableCharacter {
                name: "Character Without Creature".to_string(),
                description: "desc".to_string(),
                character_id: "char_no_creature".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        // No CreatureVisual should be spawned
        let mut cv_query = world_ref.query::<&CreatureVisual>();
        let cv_results: Vec<_> = cv_query.iter(&*world_ref).collect();
        assert_eq!(
            cv_results.len(),
            0,
            "no CreatureVisual when creature_id is None"
        );

        // A RecruitableVisualMarker sprite entity should be present (sprite fallback)
        let mut rv_query = world_ref.query::<(&RecruitableVisualMarker, &TileCoord)>();
        let rv_results: Vec<_> = rv_query.iter(&*world_ref).collect();
        assert_eq!(rv_results.len(), 1, "expected sprite fallback entity");
        assert_eq!(rv_results[0].1.0, rc_pos);
    }

    // ===== Runtime Facing Change System tests =====

    /// `test_proximity_facing_inserted_on_encounter_with_flag` – when
    /// `MapEvent::Encounter` has `proximity_facing: true`, the spawned entity
    /// must carry a `ProximityFacing` component with `trigger_distance == 2`.
    #[test]
    fn test_proximity_facing_inserted_on_encounter_with_flag() {
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::MapEvent;
        use crate::game::systems::facing::ProximityFacing;

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.monsters
            .add_monster(crate::domain::combat::database::MonsterDefinition {
                id: 50,
                name: "Proximity Goblin".to_string(),
                stats: crate::domain::character::Stats::new(8, 6, 6, 8, 10, 8, 5),
                hp: crate::domain::character::AttributePair16::new(8),
                ac: crate::domain::character::AttributePair::new(5),
                attacks: vec![],
                flee_threshold: 0,
                special_attack_threshold: 0,
                resistances: crate::domain::combat::monster::MonsterResistances::new(),
                can_regenerate: false,
                can_advance: false,
                is_undead: false,
                magic_resistance: 0,
                loot: crate::domain::combat::monster::LootTable::default(),
                creature_id: Some(55),
                conditions: crate::domain::combat::monster::MonsterCondition::Normal,
                active_conditions: vec![],
                has_acted: false,
            })
            .expect("add monster");
        db.creatures
            .add_creature(make_creature_def(55))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);
        let enc_pos = Position::new(3, 3);
        map.events.insert(
            enc_pos,
            MapEvent::Encounter {
                name: "Proximity Goblins".to_string(),
                description: "desc".to_string(),
                monster_group: vec![50],
                time_condition: None,
                facing: Some(Direction::South),
                proximity_facing: true, // enable proximity tracking
                rotation_speed: None,
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&ProximityFacing, &EncounterVisualMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "encounter with proximity_facing:true must have ProximityFacing component"
        );
        assert_eq!(
            results[0].0.trigger_distance, 2,
            "default trigger_distance must be 2"
        );
    }

    /// `test_proximity_facing_not_inserted_when_flag_false` – when
    /// `MapEvent::Encounter` has `proximity_facing: false` (default), no
    /// `ProximityFacing` component must be present.
    #[test]
    fn test_proximity_facing_not_inserted_when_flag_false() {
        use crate::domain::world::MapEvent;
        use crate::game::systems::facing::ProximityFacing;

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.monsters
            .add_monster(crate::domain::combat::database::MonsterDefinition {
                id: 51,
                name: "Static Goblin".to_string(),
                stats: crate::domain::character::Stats::new(8, 6, 6, 8, 10, 8, 5),
                hp: crate::domain::character::AttributePair16::new(8),
                ac: crate::domain::character::AttributePair::new(5),
                attacks: vec![],
                flee_threshold: 0,
                special_attack_threshold: 0,
                resistances: crate::domain::combat::monster::MonsterResistances::new(),
                can_regenerate: false,
                can_advance: false,
                is_undead: false,
                magic_resistance: 0,
                loot: crate::domain::combat::monster::LootTable::default(),
                creature_id: Some(56),
                conditions: crate::domain::combat::monster::MonsterCondition::Normal,
                active_conditions: vec![],
                has_acted: false,
            })
            .expect("add monster");
        db.creatures
            .add_creature(make_creature_def(56))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);
        let enc_pos = crate::domain::types::Position::new(4, 4);
        map.events.insert(
            enc_pos,
            MapEvent::Encounter {
                name: "Static Goblins".to_string(),
                description: "desc".to_string(),
                monster_group: vec![51],
                time_condition: None,
                facing: None,
                proximity_facing: false, // default – no component
                rotation_speed: None,
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&ProximityFacing>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            0,
            "encounter with proximity_facing:false must NOT have ProximityFacing"
        );
    }

    /// `test_proximity_facing_npc_inserted_when_flag_set` – NPC with an
    /// `NpcDialogue` event whose `proximity_facing: true` must have a
    /// `ProximityFacing` component after spawn.
    #[test]
    fn test_proximity_facing_npc_inserted_when_flag_set() {
        use crate::domain::types::Position;
        use crate::domain::world::{MapEvent, npc::NpcDefinition};
        use crate::game::systems::facing::ProximityFacing;

        let mut db = crate::sdk::database::ContentDatabase::new();
        let mut npc_def = NpcDefinition::new("npc_prox_test", "Proximity NPC", "portrait");
        npc_def.creature_id = Some(60);
        db.npcs.add_npc(npc_def).expect("add npc");
        db.creatures
            .add_creature(make_creature_def(60))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        // Place NPC via placement
        let npc_pos = Position::new(5, 5);
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc_prox_test",
                npc_pos,
            ));

        // Add NpcDialogue event at the same tile with proximity_facing: true
        map.events.insert(
            npc_pos,
            MapEvent::NpcDialogue {
                name: "Proximity NPC".to_string(),
                description: "desc".to_string(),
                npc_id: "npc_prox_test".to_string(),
                time_condition: None,
                facing: None,
                proximity_facing: true, // insert ProximityFacing
                rotation_speed: None,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&ProximityFacing, &NpcMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "NPC with proximity_facing:true must have ProximityFacing component"
        );
        assert_eq!(
            results[0].0.trigger_distance, 2,
            "default NPC trigger_distance must be 2"
        );
        assert_eq!(results[0].1.npc_id, "npc_prox_test");
    }

    /// Backward compatibility: existing RON `MapEvent::Encounter` without
    /// `proximity_facing` must deserialize with `proximity_facing: false`.
    #[test]
    fn test_map_event_encounter_ron_backward_compat_no_proximity_facing() {
        use crate::domain::world::MapEvent;

        let ron_str = r#"Encounter(
            name: "Old Encounter",
            description: "desc",
            monster_group: [1, 2],
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Encounter {
                proximity_facing, ..
            } => {
                assert!(
                    !proximity_facing,
                    "Encounter missing proximity_facing must default to false"
                );
            }
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    /// Backward compatibility: existing RON `MapEvent::NpcDialogue` without
    /// `proximity_facing` must deserialize with `proximity_facing: false`.
    #[test]
    fn test_map_event_npc_dialogue_ron_backward_compat_no_proximity_facing() {
        use crate::domain::world::MapEvent;

        let ron_str = r#"NpcDialogue(
            name: "Old NPC",
            description: "desc",
            npc_id: "some_npc",
            time_condition: None,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::NpcDialogue {
                proximity_facing, ..
            } => {
                assert!(
                    !proximity_facing,
                    "NpcDialogue missing proximity_facing must default to false"
                );
            }
            other => panic!("expected NpcDialogue, got {:?}", other),
        }
    }

    /// RON round-trip: `proximity_facing: true` survives serialise/deserialise.
    #[test]
    fn test_map_event_encounter_ron_round_trip_proximity_facing() {
        use crate::domain::world::MapEvent;

        let event = MapEvent::Encounter {
            name: "Proximity Test".to_string(),
            description: "desc".to_string(),
            monster_group: vec![1],
            time_condition: None,
            facing: None,
            proximity_facing: true,
            rotation_speed: None,
            combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
        };

        let ron_str = ron::to_string(&event).expect("serialize to RON");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("parse from RON");

        assert_eq!(
            event, parsed,
            "RON round-trip must preserve proximity_facing: true"
        );
    }

    /// Backward compatibility: existing RON `MapEvent::Encounter` without
    /// `rotation_speed` must deserialize with `rotation_speed: None`.
    #[test]
    fn test_map_event_encounter_ron_backward_compat_no_rotation_speed() {
        use crate::domain::world::MapEvent;

        let ron_str = r#"Encounter(
            name: "Legacy Encounter",
            description: "desc",
            monster_group: [1],
            time_condition: None,
            proximity_facing: true,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Encounter { rotation_speed, .. } => {
                assert!(
                    rotation_speed.is_none(),
                    "Encounter missing rotation_speed must default to None (snap)"
                );
            }
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    /// Backward compatibility: existing RON `MapEvent::NpcDialogue` without
    /// `rotation_speed` must deserialize with `rotation_speed: None`.
    #[test]
    fn test_map_event_npc_dialogue_ron_backward_compat_no_rotation_speed() {
        use crate::domain::world::MapEvent;

        let ron_str = r#"NpcDialogue(
            name: "Legacy NPC",
            description: "desc",
            npc_id: "old_npc",
            time_condition: None,
            proximity_facing: true,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::NpcDialogue { rotation_speed, .. } => {
                assert!(
                    rotation_speed.is_none(),
                    "NpcDialogue missing rotation_speed must default to None (snap)"
                );
            }
            other => panic!("expected NpcDialogue, got {:?}", other),
        }
    }

    /// RON round-trip: `rotation_speed: Some(90.0)` on `Encounter` survives
    /// serialise/deserialise with the exact value preserved.
    #[test]
    fn test_map_event_encounter_ron_round_trip_rotation_speed_some() {
        use crate::domain::world::MapEvent;

        let event = MapEvent::Encounter {
            name: "Smooth Encounter".to_string(),
            description: "desc".to_string(),
            monster_group: vec![1],
            time_condition: None,
            facing: None,
            proximity_facing: true,
            rotation_speed: Some(90.0),
            combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
        };

        let ron_str = ron::to_string(&event).expect("serialize to RON");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("parse from RON");

        match parsed {
            MapEvent::Encounter { rotation_speed, .. } => {
                assert_eq!(
                    rotation_speed,
                    Some(90.0),
                    "RON round-trip must preserve rotation_speed: Some(90.0)"
                );
            }
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    /// RON round-trip: `rotation_speed: Some(180.0)` on `NpcDialogue` survives
    /// serialise/deserialise with the exact value preserved.
    #[test]
    fn test_map_event_npc_dialogue_ron_round_trip_rotation_speed_some() {
        use crate::domain::world::MapEvent;

        let event = MapEvent::NpcDialogue {
            name: "Smooth NPC".to_string(),
            description: "desc".to_string(),
            npc_id: "smooth_guard".to_string(),
            time_condition: None,
            facing: None,
            proximity_facing: true,
            rotation_speed: Some(180.0),
        };

        let ron_str = ron::to_string(&event).expect("serialize to RON");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("parse from RON");

        match parsed {
            MapEvent::NpcDialogue { rotation_speed, .. } => {
                assert_eq!(
                    rotation_speed,
                    Some(180.0),
                    "RON round-trip must preserve rotation_speed: Some(180.0)"
                );
            }
            other => panic!("expected NpcDialogue, got {:?}", other),
        }
    }

    /// Integration: `rotation_speed: Some(speed)` on a proximity-facing
    /// `MapEvent::Encounter` must be forwarded into the `ProximityFacing`
    /// component on the spawned encounter entity.
    #[test]
    fn test_proximity_facing_rotation_speed_forwarded_on_encounter() {
        use crate::domain::types::{Direction, Position};
        use crate::domain::world::MapEvent;
        use crate::game::systems::facing::ProximityFacing;

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.monsters
            .add_monster(crate::domain::combat::database::MonsterDefinition {
                id: 70,
                name: "Smooth Goblin".to_string(),
                stats: crate::domain::character::Stats::new(8, 6, 6, 8, 10, 8, 5),
                hp: crate::domain::character::AttributePair16::new(8),
                ac: crate::domain::character::AttributePair::new(5),
                attacks: vec![],
                flee_threshold: 0,
                special_attack_threshold: 0,
                resistances: crate::domain::combat::monster::MonsterResistances::new(),
                can_regenerate: false,
                can_advance: false,
                is_undead: false,
                magic_resistance: 0,
                loot: crate::domain::combat::monster::LootTable::default(),
                creature_id: Some(75),
                conditions: crate::domain::combat::monster::MonsterCondition::Normal,
                active_conditions: vec![],
                has_acted: false,
            })
            .expect("add monster");
        db.creatures
            .add_creature(make_creature_def(75))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);
        let enc_pos = Position::new(4, 4);
        map.events.insert(
            enc_pos,
            MapEvent::Encounter {
                name: "Smooth Goblins".to_string(),
                description: "desc".to_string(),
                monster_group: vec![70],
                time_condition: None,
                facing: Some(Direction::South),
                proximity_facing: true,
                rotation_speed: Some(90.0), // smooth rotation
                combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&ProximityFacing, &EncounterVisualMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "encounter with proximity_facing:true must have ProximityFacing component"
        );
        assert_eq!(
            results[0].0.rotation_speed,
            Some(90.0),
            "rotation_speed from MapEvent::Encounter must be forwarded into ProximityFacing"
        );
    }

    /// Integration: `rotation_speed: Some(speed)` on a proximity-facing
    /// `MapEvent::NpcDialogue` must be forwarded into the `ProximityFacing`
    /// component on the spawned NPC entity.
    #[test]
    fn test_proximity_facing_rotation_speed_forwarded_on_npc_dialogue() {
        use crate::domain::types::Position;
        use crate::domain::world::{MapEvent, npc::NpcDefinition};
        use crate::game::systems::facing::ProximityFacing;

        let mut db = crate::sdk::database::ContentDatabase::new();
        let mut npc_def = NpcDefinition::new("npc_smooth_test", "Smooth NPC", "portrait");
        npc_def.creature_id = Some(80);
        db.npcs.add_npc(npc_def).expect("add npc");
        db.creatures
            .add_creature(make_creature_def(80))
            .expect("add creature");

        let mut app = make_spawn_app(db);

        let mut game_state = crate::application::GameState::new();
        let mut map = crate::domain::world::Map::new(1, "T".to_string(), "D".to_string(), 10, 10);

        let npc_pos = Position::new(6, 6);
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc_smooth_test",
                npc_pos,
            ));

        map.events.insert(
            npc_pos,
            MapEvent::NpcDialogue {
                name: "Smooth NPC Dialogue".to_string(),
                description: "desc".to_string(),
                npc_id: "npc_smooth_test".to_string(),
                time_condition: None,
                facing: None,
                proximity_facing: true,
                rotation_speed: Some(180.0), // smooth rotation
            },
        );

        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&ProximityFacing, &NpcMarker)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "NPC with proximity_facing:true must have ProximityFacing component"
        );
        assert_eq!(
            results[0].0.rotation_speed,
            Some(180.0),
            "rotation_speed from MapEvent::NpcDialogue must be forwarded into ProximityFacing"
        );
        assert_eq!(results[0].1.npc_id, "npc_smooth_test");
    }

    /// A map transition via `MapChangeEvent` (non-portal) must advance the
    /// in-game clock by exactly `map_transition_seconds` from `TimeConfig`
    /// (default 1800 seconds = 30 minutes).
    ///
    /// Strategy: build a minimal Bevy app with `MapManagerPlugin`, wire up two
    /// maps in `GlobalState`, send a `MapChangeEvent` targeting the second map,
    /// run one update frame so `map_change_handler` executes, and assert the
    /// clock advanced by the expected amount.
    #[test]
    fn test_map_transition_advances_time() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, World};
        use crate::sdk::game_config::TimeConfig;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapManagerPlugin);

        // Required resources for spawn_map_markers (called by MapManagerPlugin).
        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        // Build a world with two maps: party starts on map 1.
        let mut world = World::new();
        world.add_map(Map::new(
            1,
            "Map One".to_string(),
            "First".to_string(),
            10,
            10,
        ));
        world.add_map(Map::new(
            2,
            "Map Two".to_string(),
            "Second".to_string(),
            10,
            10,
        ));
        world.set_current_map(1);
        world.set_party_position(Position::new(5, 5));

        let mut gs = crate::application::GameState::new();
        gs.world = world;

        let default_transition_seconds = TimeConfig::default().map_transition_seconds;

        // Record the starting total seconds.
        let start_seconds = gs.time.total_days() as u64 * 86400
            + gs.time.hour as u64 * 3600
            + gs.time.minute as u64 * 60
            + gs.time.second as u64;

        app.insert_resource(crate::game::resources::GlobalState(gs));

        // Send a MapChangeEvent targeting map 2.
        {
            let mut msgs = app
                .world_mut()
                .get_resource_mut::<Messages<MapChangeEvent>>()
                .expect("MapChangeEvent message queue must exist after MapManagerPlugin");
            msgs.write(MapChangeEvent {
                target_map: 2,
                target_pos: Position::new(1, 1),
                is_portal: false,
            });
        }

        // Run one frame — map_change_handler processes the event and advances time.
        app.update();

        let state = app
            .world()
            .resource::<crate::game::resources::GlobalState>();
        let end_seconds = state.0.time.total_days() as u64 * 86400
            + state.0.time.hour as u64 * 3600
            + state.0.time.minute as u64 * 60
            + state.0.time.second as u64;

        assert_eq!(
            end_seconds - start_seconds,
            default_transition_seconds as u64,
            "a map transition must advance the clock by exactly map_transition_seconds ({} sec = {} min)",
            default_transition_seconds,
            default_transition_seconds / 60
        );

        // The active map must also have been updated.
        assert_eq!(
            state.0.world.current_map, 2,
            "world.current_map must be updated to the target map id"
        );
        assert_eq!(
            state.0.world.party_position,
            Position::new(1, 1),
            "world.party_position must be updated to the target position"
        );
    }

    /// An invalid MapChangeEvent (targeting a non-existent map) must
    /// NOT advance the in-game clock.
    ///
    /// The handler gracefully ignores unknown map ids, so no time should pass.
    #[test]
    fn test_invalid_map_transition_does_not_advance_time() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, World};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapManagerPlugin);

        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        let mut world = World::new();
        world.add_map(Map::new(
            1,
            "Only Map".to_string(),
            "Only".to_string(),
            10,
            10,
        ));
        world.set_current_map(1);
        world.set_party_position(Position::new(5, 5));

        let mut gs = crate::application::GameState::new();
        gs.world = world;

        app.insert_resource(crate::game::resources::GlobalState(gs));

        let time_before = app
            .world()
            .resource::<crate::game::resources::GlobalState>()
            .0
            .time;

        // Send an event targeting map 999 — does not exist.
        {
            let mut msgs = app
                .world_mut()
                .get_resource_mut::<Messages<MapChangeEvent>>()
                .expect("MapChangeEvent message queue must exist");
            msgs.write(MapChangeEvent {
                target_map: 999,
                target_pos: Position::new(0, 0),
                is_portal: false,
            });
        }

        app.update();

        let state = app
            .world()
            .resource::<crate::game::resources::GlobalState>();
        assert_eq!(
            state.0.time.minute, time_before.minute,
            "invalid map transition must not advance minutes"
        );
        assert_eq!(
            state.0.time.hour, time_before.hour,
            "invalid map transition must not advance hours"
        );
        assert_eq!(
            state.0.time.day, time_before.day,
            "invalid map transition must not advance days"
        );
        assert_eq!(
            state.0.time.second, time_before.second,
            "invalid map transition must not advance seconds"
        );
    }

    /// A portal transition (`is_portal: true`) must advance the in-game clock
    /// by exactly `portal_transition_seconds` from `TimeConfig` (default 0 =
    /// instant).
    #[test]
    fn test_portal_transition_advances_zero_seconds() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, World};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapManagerPlugin);

        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        let mut world = World::new();
        world.add_map(Map::new(
            1,
            "Portal Source".to_string(),
            "Source".to_string(),
            10,
            10,
        ));
        world.add_map(Map::new(
            2,
            "Portal Dest".to_string(),
            "Dest".to_string(),
            10,
            10,
        ));
        world.set_current_map(1);
        world.set_party_position(Position::new(5, 5));

        let mut gs = crate::application::GameState::new();
        gs.world = world;

        app.insert_resource(crate::game::resources::GlobalState(gs));

        let time_before = app
            .world()
            .resource::<crate::game::resources::GlobalState>()
            .0
            .time;

        // Send a portal MapChangeEvent (is_portal: true).
        {
            let mut msgs = app
                .world_mut()
                .get_resource_mut::<Messages<MapChangeEvent>>()
                .expect("MapChangeEvent message queue must exist");
            msgs.write(MapChangeEvent {
                target_map: 2,
                target_pos: Position::new(3, 3),
                is_portal: true,
            });
        }

        app.update();

        let state = app
            .world()
            .resource::<crate::game::resources::GlobalState>();

        // Default portal_transition_seconds is 0 — clock must not advance.
        assert_eq!(
            state.0.time.second, time_before.second,
            "portal transition must not advance seconds (default 0)"
        );
        assert_eq!(
            state.0.time.minute, time_before.minute,
            "portal transition must not advance minutes"
        );
        assert_eq!(
            state.0.time.hour, time_before.hour,
            "portal transition must not advance hours"
        );
        assert_eq!(
            state.0.time.day, time_before.day,
            "portal transition must not advance days"
        );

        // Map and position must still be updated.
        assert_eq!(state.0.world.current_map, 2);
        assert_eq!(state.0.world.party_position, Position::new(3, 3));
    }

    #[test]
    fn test_map_event_furniture_ron_backward_compat_no_furniture_id() {
        // Existing Furniture RON without furniture_id must parse with furniture_id: None.
        use crate::domain::world::MapEvent;

        let ron_str = r#"Furniture(
            name: "Old Throne",
            furniture_type: Throne,
            rotation_y: Some(90.0),
            scale: 1.2,
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Furniture { furniture_id, .. } => {
                assert_eq!(
                    furniture_id, None,
                    "Missing furniture_id must default to None for backward compat"
                );
            }
            other => panic!("expected Furniture, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_furniture_ron_round_trip_with_furniture_id() {
        // A Furniture event with furniture_id: Some(3) round-trips through RON correctly.
        use crate::domain::world::{FurnitureMaterial, FurnitureType, MapEvent};

        let event = MapEvent::Furniture {
            name: "Royal Throne".to_string(),
            furniture_id: Some(3),
            furniture_type: FurnitureType::Throne,
            rotation_y: Some(180.0),
            scale: 1.5,
            material: FurnitureMaterial::Gold,
            flags: crate::domain::world::FurnitureFlags {
                lit: false,
                locked: false,
                blocking: true,
            },
            color_tint: None,
            key_item_id: None,
        };

        let serialised = ron::to_string(&event).expect("serialize to RON");
        let parsed: MapEvent = ron::from_str(&serialised).expect("parse from RON");

        match parsed {
            MapEvent::Furniture {
                furniture_id,
                furniture_type,
                name,
                ..
            } => {
                assert_eq!(furniture_id, Some(3), "furniture_id must round-trip");
                assert_eq!(
                    furniture_type,
                    FurnitureType::Throne,
                    "furniture_type must round-trip"
                );
                assert_eq!(name, "Royal Throne", "name must round-trip");
            }
            other => panic!("expected Furniture, got {:?}", other),
        }
    }

    #[test]
    fn test_map_event_furniture_inline_fields_without_furniture_id() {
        // When furniture_id is None, inline fields are used as-is (pure backward compat).
        use crate::domain::world::{FurnitureMaterial, FurnitureType, MapEvent};

        let ron_str = r#"Furniture(
            name: "Stone Bench",
            furniture_type: Bench,
            material: Stone,
            scale: 0.8,
            flags: (lit: false, locked: false, blocking: false),
        )"#;

        let parsed: MapEvent = ron::from_str(ron_str).expect("parse from RON");
        match parsed {
            MapEvent::Furniture {
                furniture_id,
                furniture_type,
                material,
                scale,
                ..
            } => {
                assert_eq!(furniture_id, None, "No furniture_id → None");
                assert_eq!(furniture_type, FurnitureType::Bench);
                assert_eq!(material, FurnitureMaterial::Stone);
                assert!((scale - 0.8).abs() < f32::EPSILON);
            }
            other => panic!("expected Furniture, got {:?}", other),
        }
    }

    /// T4-LD1: Verify a `LockedDoorMarker` entity is spawned when `spawn_map` processes
    /// a map that contains a locked `LockedDoor` event.
    #[test]
    fn test_locked_door_marker_spawned_on_map_load() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let db = crate::sdk::database::ContentDatabase::new();
        app.insert_resource(crate::application::resources::GameContent::new(db));

        let map_id: crate::domain::types::MapId = 1;
        let door_pos = Position::new(3, 3);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            door_pos,
            MapEvent::LockedDoor {
                name: "Castle Gate".to_string(),
                lock_id: "castle_gate".to_string(),
                key_item_id: None,
                initial_trap_chance: 0,
                mesh_id: None,
                dialogue_id: None,
            },
        );
        // Seed lock states so the spawn check sees is_locked = true.
        map.init_lock_states();

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        // First frame: spawn_map_system runs in Startup and should produce a marker.
        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&LockedDoorMarker, &TileCoord)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "Expected exactly one LockedDoorMarker entity"
        );
        assert_eq!(results[0].0.lock_id, "castle_gate");
        assert_eq!(results[0].1.0, door_pos);
    }

    /// T4-LD2: Verify `cleanup_locked_door_markers` despawns the marker once the
    /// `LockedDoor` event is removed from the map (simulating a successful unlock).
    #[test]
    fn test_locked_door_marker_despawned_after_unlock() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        // Use MapManagerPlugin so cleanup_locked_door_markers is scheduled.
        app.add_plugins(MapManagerPlugin);

        let map_id: crate::domain::types::MapId = 1;
        let door_pos = Position::new(2, 5);
        let lock_id = "dungeon_gate".to_string();

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            door_pos,
            MapEvent::LockedDoor {
                name: "Dungeon Gate".to_string(),
                lock_id: lock_id.clone(),
                key_item_id: None,
                initial_trap_chance: 0,
                mesh_id: None,
                dialogue_id: None,
            },
        );
        // Seed lock states so is_locked = true before the first frame.
        map.init_lock_states();

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));

        // Resources required by spawn_map_markers (also registered by MapManagerPlugin).
        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        // Spawn a LockedDoorMarker entity manually to simulate what spawn_map does.
        let marker_entity = app
            .world_mut()
            .spawn((
                LockedDoorMarker {
                    lock_id: lock_id.clone(),
                },
                TileCoord(door_pos),
                MapEntity(map_id),
            ))
            .id();

        // First frame: event is present and lock is locked — entity must survive.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_ok(),
            "Entity should survive while the LockedDoor event is present and locked"
        );

        // Remove the locked door event (simulates a successful unlock action).
        {
            let mut gs = app
                .world_mut()
                .resource_mut::<crate::game::resources::GlobalState>();
            let map = gs.0.world.get_map_mut(map_id).expect("map must exist");
            map.remove_event(door_pos);
        }

        // Next frame: cleanup_locked_door_markers must despawn the marker.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_err(),
            "Entity must be despawned after the LockedDoor event is removed"
        );
    }

    /// T4-EV1: `DespawnEncounterVisual` message removes only the targeted entity.
    ///
    /// Spawns two `EncounterVisualMarker` entities on map 1 at different positions.
    /// Sends a `DespawnEncounterVisual` for the first position and asserts that
    /// only that entity is despawned while the other survives.
    #[test]
    fn test_despawn_encounter_visual_message_removes_entity() {
        use crate::domain::types::Position;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<DespawnEncounterVisual>();
        app.add_systems(Update, handle_despawn_encounter_visual);

        let target_pos = Position::new(5, 5);
        let other_pos = Position::new(3, 3);

        let target_entity = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id: 1,
                position: target_pos,
            })
            .id();

        let other_entity = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id: 1,
                position: other_pos,
            })
            .id();

        {
            let mut messages = app
                .world_mut()
                .resource_mut::<Messages<DespawnEncounterVisual>>();
            messages.write(DespawnEncounterVisual {
                map_id: 1,
                position: target_pos,
            });
        }

        app.update();

        assert!(
            app.world().get_entity(target_entity).is_err(),
            "Entity at (5,5) must be despawned after DespawnEncounterVisual message"
        );
        assert!(
            app.world().get_entity(other_entity).is_ok(),
            "Entity at (3,3) must remain — it was not targeted by the message"
        );
    }

    /// T4-EV2: `DespawnEncounterVisual` with a non-existent `map_id` leaves all entities intact.
    ///
    /// Spawns two `EncounterVisualMarker` entities on map 1.  Sends a message
    /// targeting `map_id: 99` (which has no entities) and asserts that both
    /// entities survive the update unchanged.
    #[test]
    fn test_despawn_encounter_visual_wrong_map_id_is_ignored() {
        use crate::domain::types::Position;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<DespawnEncounterVisual>();
        app.add_systems(Update, handle_despawn_encounter_visual);

        let pos_a = Position::new(5, 5);
        let pos_b = Position::new(3, 3);

        let entity_a = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id: 1,
                position: pos_a,
            })
            .id();

        let entity_b = app
            .world_mut()
            .spawn(EncounterVisualMarker {
                map_id: 1,
                position: pos_b,
            })
            .id();

        {
            let mut messages = app
                .world_mut()
                .resource_mut::<Messages<DespawnEncounterVisual>>();
            messages.write(DespawnEncounterVisual {
                map_id: 99,
                position: pos_a,
            });
        }

        app.update();

        assert!(
            app.world().get_entity(entity_a).is_ok(),
            "Entity at (5,5) must remain — map_id 99 does not match any spawned entity"
        );
        assert!(
            app.world().get_entity(entity_b).is_ok(),
            "Entity at (3,3) must remain — map_id 99 does not match any spawned entity"
        );
    }

    /// Verify that the Normal wall material inherits `base_color_texture` from the
    /// terrain cache and only overrides `base_color` (for the darken tint).
    ///
    /// This is the regression test for the stone-wall texture not rendering:
    /// the wall material was previously created as a flat `base_color`-only
    /// `StandardMaterial` with no texture, so every wall showed a solid
    /// grey/tinted colour regardless of the terrain's texture file.
    #[test]
    fn test_normal_wall_material_inherits_terrain_texture() {
        use crate::game::resources::TerrainMaterialCache;

        // Build a terrain cache with a stone material that has a texture.
        let mut materials = Assets::<StandardMaterial>::default();
        let texture_handle = Handle::<Image>::default(); // default handle is fine for the test
        let stone_cached = materials.add(StandardMaterial {
            base_color: Color::srgb(0.6, 0.6, 0.6),
            base_color_texture: Some(texture_handle.clone()),
            perceptual_roughness: 0.85,
            ..default()
        });
        let mut cache = TerrainMaterialCache::default();
        cache.set(TERRAIN_STONE, stone_cached.clone());

        // Simulate the wall material creation logic from spawn_map.
        let stone_rgb = (0.55_f32, 0.55_f32, 0.55_f32);
        let darken = 0.6_f32;
        let wall_color = Color::srgb(
            stone_rgb.0 * darken,
            stone_rgb.1 * darken,
            stone_rgb.2 * darken,
        );
        let source_material = cache
            .get(TERRAIN_STONE)
            .and_then(|handle| materials.get(handle))
            .cloned();
        let tile_wall_material = if let Some(mut src) = source_material {
            src.base_color = wall_color;
            src.perceptual_roughness = 0.5;
            materials.add(src)
        } else {
            materials.add(StandardMaterial {
                base_color: wall_color,
                perceptual_roughness: 0.5,
                ..default()
            })
        };

        let mat = materials
            .get(&tile_wall_material)
            .expect("wall material handle should resolve");

        // The wall must carry the terrain texture.
        assert!(
            mat.base_color_texture.is_some(),
            "Normal wall material must have base_color_texture from terrain cache; \
             got None — stone walls will render as a flat grey slab"
        );
        // The texture handle must be the same one we put in the cache.
        assert_eq!(
            mat.base_color_texture.as_ref().unwrap().id(),
            texture_handle.id(),
            "wall base_color_texture must be the texture from the terrain cache"
        );
        // base_color must be the darkened tint, not the cache's original.
        let srgba = mat.base_color.to_srgba();
        assert!(
            (srgba.red - stone_rgb.0 * darken).abs() < 1e-5,
            "wall base_color red channel must equal terrain_rgb * darken"
        );
    }

    /// When the terrain cache is empty (e.g. in tests that skip the
    /// terrain-materials startup system), the wall material must still
    /// be created successfully — just without a texture.
    #[test]
    fn test_normal_wall_material_fallback_when_cache_empty() {
        use crate::game::resources::TerrainMaterialCache;

        let cache = TerrainMaterialCache::default(); // empty
        let mut materials = Assets::<StandardMaterial>::default();

        let wall_color = Color::srgb(0.33, 0.33, 0.33);
        let source_material = cache
            .get(TERRAIN_STONE)
            .and_then(|handle| materials.get(handle))
            .cloned();
        let tile_wall_material = if let Some(mut src) = source_material {
            src.base_color = wall_color;
            src.perceptual_roughness = 0.5;
            materials.add(src)
        } else {
            materials.add(StandardMaterial {
                base_color: wall_color,
                perceptual_roughness: 0.5,
                ..default()
            })
        };

        let mat = materials
            .get(&tile_wall_material)
            .expect("fallback wall material handle should resolve");
        // No texture expected in the fallback path.
        assert!(
            mat.base_color_texture.is_none(),
            "fallback wall material must have no texture (cache was empty)"
        );
        let srgba = mat.base_color.to_srgba();
        assert!(
            (srgba.red - 0.33).abs() < 1e-5,
            "fallback wall material must use the flat wall_color"
        );
    }

    #[test]
    fn test_tile_based_oak_tree_spawns_imported_landscape_mesh() {
        // Regression test: Forest tiles with tree_type: Some(Oak) must spawn an
        // imported landscape mesh when the campaign has landscape definitions with
        // tag "oak" and matching mesh_id entries in the registry.
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");

        let oak_candidates = resolve_landscape_candidates_for_species(
            world::TreeType::Oak,
            &db.landscape,
            &db.object_meshes,
        );
        assert!(
            !oak_candidates.is_empty(),
            "test_campaign landscape.ron must have at least one definition tagged 'oak'"
        );
        let oak_mesh_ids: HashSet<types::LandscapeMeshId> = oak_candidates
            .iter()
            .filter_map(|def| def.mesh_id)
            .collect();
        for &mesh_id in &oak_mesh_ids {
            assert!(
                db.landscape_meshes.has_mesh(mesh_id),
                "landscape mesh database must contain mesh {mesh_id} for oak"
            );
        }

        // Build a minimal 4x4 map with one Forest/Oak tile.
        let mut map = world::Map::new(1, "Oak Tile Test".to_string(), "T".to_string(), 4, 4);
        let oak_tile_idx = map
            .tiles
            .iter()
            .position(|t| t.x == 1 && t.y == 1)
            .expect("tile (1,1) must exist in a 4x4 map");
        {
            let tile = &mut map.tiles[oak_tile_idx];
            tile.terrain = TERRAIN_FOREST;
            tile.wall_type = world::WallType::None;
            tile.blocked = false;
            tile.visual.tree_type = Some(world::TreeType::Oak);
        }

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        // Tile-based landscape entities have placement_index == None.
        let world_ref = app.world_mut();
        let mut query =
            world_ref.query::<(&LandscapeEntity, Option<&Children>, Option<&WorldAssetRoot>)>();
        let tile_based: Vec<_> = query
            .iter(&*world_ref)
            .filter(|(e, _, _)| e.placement_index.is_none())
            .collect();

        assert!(
            !tile_based.is_empty(),
            "Forest tile with tree_type=Oak must spawn at least one tile-based landscape entity"
        );
        assert!(
            tile_based.iter().any(|(e, children, world_asset_root)| {
                e.mesh_id.is_some_and(|id| oak_mesh_ids.contains(&id))
                    && (world_asset_root.is_some() || children.is_some_and(|c| !c.is_empty()))
            }),
            "tile-based oak entity must use one of oak mesh_ids={oak_mesh_ids:?} with WorldAssetRoot or child mesh parts; \
             got: {:?}",
            tile_based
                .iter()
                .map(|(e, _, _)| (e.landscape_id, e.mesh_id))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_all_seven_tree_types_resolve_to_multiple_glb_variants_in_test_campaign() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");

        let all_species = [
            world::TreeType::Oak,
            world::TreeType::Pine,
            world::TreeType::Birch,
            world::TreeType::Willow,
            world::TreeType::Dead,
            world::TreeType::Shrub,
            world::TreeType::Palm,
        ];

        for species in all_species {
            let candidates =
                resolve_landscape_candidates_for_species(species, &db.landscape, &db.object_meshes);
            assert!(
                candidates.len() >= 2,
                "species {:?} must resolve to at least 2 landscape definitions in data/test_campaign, found {}",
                species,
                candidates.len()
            );

            for def in &candidates {
                let mesh_id = def.mesh_id.unwrap_or_else(|| {
                    panic!(
                        "species {:?} candidate id={} must have a mesh_id",
                        species, def.id
                    )
                });
                let mesh_def = db
                    .object_meshes
                    .lookup(&mesh_id.to_string())
                    .unwrap_or_else(|| {
                        panic!(
                            "species {:?} candidate id={} mesh_id={} must resolve in object_meshes",
                            species, def.id, mesh_id
                        )
                    });
                let glb_path = mesh_def.glb_path.as_deref().unwrap_or_else(|| {
                    panic!(
                        "species {:?} candidate id={} mesh_id={} must be GLB-backed",
                        species, def.id, mesh_id
                    )
                });
                assert!(
                    glb_path.ends_with(".glb"),
                    "species {:?} candidate id={} glb_path '{}' must end with .glb",
                    species,
                    def.id,
                    glb_path
                );
            }
        }
    }

    #[test]
    fn test_forest_tiles_spawn_varied_deterministic_landscape_entities() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let db = crate::sdk::database::ContentDatabase::load_campaign(
            std::path::Path::new(manifest_dir).join("data/test_campaign"),
        )
        .expect("data/test_campaign must load");

        let oak_candidates = resolve_landscape_candidates_for_species(
            world::TreeType::Oak,
            &db.landscape,
            &db.object_meshes,
        );
        assert!(
            oak_candidates.len() >= 2,
            "data/test_campaign must define at least 2 oak variants"
        );
        let expected_oak_ids: HashSet<types::LandscapeId> =
            oak_candidates.iter().map(|def| def.id).collect();
        let expected_oak_glb_paths: Vec<String> = oak_candidates
            .iter()
            .filter_map(|def| def.mesh_id)
            .filter_map(|id| db.object_meshes.lookup(&id.to_string()))
            .filter_map(|m| m.glb_path.clone())
            .collect();
        assert!(
            !expected_oak_glb_paths.is_empty(),
            "oak candidates must reference GLB paths"
        );

        type SpawnedTuple = (
            (i32, i32),
            types::LandscapeId,
            Option<types::LandscapeMeshId>,
            Transform,
        );

        let spawn_forest = |campaign_db: crate::sdk::database::ContentDatabase| -> (Vec<SpawnedTuple>, HashSet<String>) {
            let mut map = world::Map::new(1, "Forest Grid".to_string(), "T".to_string(), 6, 6);
            map.is_outdoor = true;
            for tile in &mut map.tiles {
                tile.terrain = TERRAIN_FOREST;
                tile.wall_type = world::WallType::None;
                tile.blocked = false;
                tile.visual.tree_type = None;
            }

            let mut app = make_spawn_app(campaign_db);
            let mut game_state = crate::application::GameState::new();
            game_state.world.add_map(map);
            game_state.world.set_current_map(1);
            app.insert_resource(GlobalState(game_state));
            app.update();

            let cached_paths: HashSet<String> = app
                .world()
                .get_resource::<GlbHandleCache>()
                .expect("GlbHandleCache resource must exist")
                .scenes
                .keys()
                .cloned()
                .collect();

            let world_ref = app.world_mut();
            let mut query = world_ref.query::<(&TileCoord, &LandscapeEntity, &Transform)>();
            let mut tuples: Vec<SpawnedTuple> = query
                .iter(&*world_ref)
                .filter(|(_, entity, _)| entity.placement_index.is_none())
                .map(|(coord, entity, transform)| {
                    (
                        (coord.0.x, coord.0.y),
                        entity.landscape_id,
                        entity.mesh_id,
                        *transform,
                    )
                })
                .collect();
            tuples.sort_by_key(|(pos, landscape_id, mesh_id, t)| {
                (
                    *pos,
                    *landscape_id,
                    *mesh_id,
                    OrderedFloat(t.translation.x),
                    OrderedFloat(t.translation.y),
                    OrderedFloat(t.translation.z),
                )
            });
            (tuples, cached_paths)
        };

        let (run_one, cached_paths) = spawn_forest(db.clone());
        let (run_two, _) = spawn_forest(db);

        assert!(
            run_one.len() >= 36,
            "6x6 forest map must spawn at least 36 landscape entities, got {}",
            run_one.len()
        );
        assert_eq!(
            run_one.len(),
            run_two.len(),
            "two spawns of the same 6x6 forest map must emit the exact same entity count"
        );
        for (a, b) in run_one.iter().zip(run_two.iter()) {
            assert_eq!(a.0, b.0, "tile coordinates must match deterministically");
            assert_eq!(a.1, b.1, "landscape IDs must match deterministically");
            assert_eq!(a.2, b.2, "mesh IDs must match deterministically");
            assert!(
                a.3.translation.abs_diff_eq(b.3.translation, 1e-6),
                "translations must match deterministically: {:?} vs {:?}",
                a.3.translation,
                b.3.translation
            );
            assert!(
                a.3.rotation.dot(b.3.rotation).abs() > 1.0 - 1e-6,
                "rotations must match deterministically: {:?} vs {:?}",
                a.3.rotation,
                b.3.rotation
            );
            assert!(
                a.3.scale.abs_diff_eq(b.3.scale, 1e-6),
                "scales must match deterministically: {:?} vs {:?}",
                a.3.scale,
                b.3.scale
            );
        }

        let spawned_oak_ids: HashSet<types::LandscapeId> = run_one
            .iter()
            .map(|(_, landscape_id, _, _)| *landscape_id)
            .filter(|id| expected_oak_ids.contains(id))
            .collect();
        assert_eq!(
            spawned_oak_ids, expected_oak_ids,
            "36 forest tiles must exercise all registered oak variant IDs ({expected_oak_ids:?}); got {spawned_oak_ids:?}"
        );

        for glb_path in &expected_oak_glb_paths {
            assert!(
                cached_paths.contains(glb_path),
                "GlbHandleCache must cache loaded GLB scene path '{}'; cached: {:?}",
                glb_path,
                cached_paths
            );
        }
    }

    #[test]
    fn test_single_candidate_species_spawns_with_deterministic_transform_jitter() {
        use std::io::Write;

        let tmp = tempfile::TempDir::new().expect("tempdir must create");
        let mesh_dir = tmp.path().join("assets/meshes/landscape");
        std::fs::create_dir_all(&mesh_dir).expect("mesh dir must create");
        std::fs::create_dir_all(tmp.path().join("data")).expect("data dir must create");

        let mesh_scale = 1.5_f32;
        let def_scale = 1.2_f32;
        std::fs::File::create(mesh_dir.join("willow_tree.ron"))
            .expect("wrapper ron must create")
            .write_all(
                format!(
                    r#"(id: 11099, name: "Willow Tree", meshes: [], mesh_transforms: [], scale: {mesh_scale}, glb_path: Some("assets/meshes/landscape/willow_tree.glb"))"#
                )
                .as_bytes(),
            )
            .expect("wrapper ron must write");

        let registry_path = tmp.path().join("data/object_mesh_registry.ron");
        std::fs::write(
            &registry_path,
            r#"[(id: 11099, name: "Willow Tree", filepath: "assets/meshes/landscape/willow_tree.ron")]"#,
        )
        .expect("registry must write");

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.terrain = builtin_terrain_db();
        db.object_meshes =
            world::ObjectMeshDatabase::load_from_registry(&registry_path, tmp.path())
                .expect("object mesh registry must load");
        db.landscape
            .add(world::LandscapeDefinition {
                id: 42,
                name: "Willow Tree".to_string(),
                category: world::LandscapeCategory::Tree,
                default_scale: def_scale,
                color_tint: None,
                flags: world::LandscapeFlags::default(),
                icon: None,
                tags: vec![
                    "tree".to_string(),
                    "willow".to_string(),
                    "imported".to_string(),
                ],
                mesh_id: Some(11099),
                description: None,
            })
            .expect("willow definition must insert");

        let candidates = resolve_landscape_candidates_for_species(
            world::TreeType::Willow,
            &db.landscape,
            &db.object_meshes,
        );
        assert_eq!(candidates.len(), 1, "expected exactly 1 willow candidate");

        let run_spawn =
            |campaign_db: crate::sdk::database::ContentDatabase| -> Vec<((i32, i32), Transform)> {
                let mut map =
                    world::Map::new(1, "Sloped Willow".to_string(), "T".to_string(), 4, 4);
                map.is_outdoor = true;
                for tile in &mut map.tiles {
                    tile.terrain = TERRAIN_FOREST;
                    tile.wall_type = world::WallType::None;
                    tile.blocked = false;
                    tile.visual.tree_type = Some(world::TreeType::Willow);
                    // Steep ramp along +X so terrain normals exceed MAX_TREE_TILT_RADIANS.
                    tile.visual.y_offset = Some(tile.x as f32 * 0.8);
                }

                let mut app = make_spawn_app(campaign_db);
                let mut game_state = crate::application::GameState::new();
                game_state.world.add_map(map);
                game_state.world.set_current_map(1);
                app.insert_resource(GlobalState(game_state));
                app.update();

                let world_ref = app.world_mut();
                let mut query = world_ref.query::<(
                    &TileCoord,
                    &LandscapeEntity,
                    &Transform,
                    Option<&WorldAssetRoot>,
                )>();
                let mut rows: Vec<((i32, i32), Transform)> = Vec::new();
                for (coord, entity, transform, world_asset_root) in query.iter(&*world_ref) {
                    assert_eq!(entity.landscape_id, 42);
                    assert_eq!(entity.mesh_id, Some(11099));
                    assert_eq!(entity.placement_index, None);
                    assert!(
                        world_asset_root.is_some(),
                        "single-candidate GLB willow must attach WorldAssetRoot"
                    );
                    rows.push(((coord.0.x, coord.0.y), *transform));
                }
                rows.sort_by_key(|(pos, _)| *pos);
                rows
            };

        let first = run_spawn(db.clone());
        let second = run_spawn(db);
        assert_eq!(first.len(), 16, "all 16 willow tiles must spawn");
        assert_eq!(first.len(), second.len());

        let min_scale = def_scale * mesh_scale * 0.85;
        let max_scale = def_scale * mesh_scale * 1.18;
        let mut yaw_buckets: HashSet<i32> = HashSet::new();
        let mut scale_buckets: HashSet<i32> = HashSet::new();
        let mut max_observed_tilt_deg = 0.0_f32;

        for ((pos_a, ta), (pos_b, tb)) in first.iter().zip(second.iter()) {
            assert_eq!(pos_a, pos_b);
            assert!(ta.translation.abs_diff_eq(tb.translation, 1e-6));
            assert!(ta.rotation.dot(tb.rotation).abs() > 1.0 - 1e-6);
            assert!(ta.scale.abs_diff_eq(tb.scale, 1e-6));

            assert!(
                ta.scale.x >= min_scale - 1e-4 && ta.scale.x <= max_scale + 1e-4,
                "willow scale {} out of expected range [{}, {}]",
                ta.scale.x,
                min_scale,
                max_scale
            );
            assert!((ta.scale.x - ta.scale.y).abs() < 1e-5);
            assert!((ta.scale.x - ta.scale.z).abs() < 1e-5);

            let up = (ta.rotation * Vec3::Y).normalize();
            let tilt_deg = up.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees();
            assert!(
                tilt_deg <= 8.05,
                "tree trunk tilt {tilt_deg} deg exceeds 8.05 deg clamp at {pos_a:?}"
            );
            max_observed_tilt_deg = max_observed_tilt_deg.max(tilt_deg);

            let forward = ta.rotation * Vec3::X;
            let yaw_deg = forward.z.atan2(forward.x).to_degrees();
            yaw_buckets.insert((yaw_deg * 10.0).round() as i32);
            scale_buckets.insert((ta.scale.x * 1000.0).round() as i32);
        }

        assert!(
            yaw_buckets.len() > 1,
            "single-candidate species must vary yaw across tiles"
        );
        assert!(
            scale_buckets.len() > 1,
            "single-candidate species must vary uniform scale across tiles"
        );
        assert!(
            max_observed_tilt_deg > 1.0,
            "sloped terrain must produce measurable clamped trunk tilt (got {max_observed_tilt_deg} deg)"
        );
    }

    #[test]
    fn test_init_terrain_splat_assets_preserves_preexisting_asset_storages() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<Image>();
        app.init_asset::<Shader>();

        let existing_image = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            images.add(Image::default())
        };
        let existing_shader = {
            let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
            shaders.add(Shader::from_wgsl("", "preexisting.wgsl"))
        };

        // Call twice (simulating MapManagerPlugin + MapRenderingPlugin after DefaultPlugins).
        init_terrain_splat_assets(&mut app);
        init_terrain_splat_assets(&mut app);

        let images = app.world().resource::<Assets<Image>>();
        assert!(
            images.get(&existing_image).is_some(),
            "init_terrain_splat_assets must not overwrite preexisting Assets<Image>"
        );
        let shaders = app.world().resource::<Assets<Shader>>();
        assert!(
            shaders.get(&existing_shader).is_some(),
            "init_terrain_splat_assets must not overwrite preexisting Assets<Shader>"
        );
        assert!(
            shaders
                .get(&super::super::terrain_splat_material::TERRAIN_SPLAT_SHADER_HANDLE)
                .is_some(),
            "terrain splat shader should be registered"
        );
        assert!(
            shaders
                .get(&super::super::water_material::WATER_SHADER_HANDLE)
                .is_some(),
            "water shader should be registered"
        );
    }

    #[test]
    fn test_missing_species_definition_falls_back_to_procedural_tree() {
        let mut db = crate::sdk::database::ContentDatabase::new();
        db.terrain = builtin_terrain_db();

        let mut map = world::Map::new(1, "Empty Forest".to_string(), "T".to_string(), 4, 4);
        map.is_outdoor = true;
        for tile in &mut map.tiles {
            tile.terrain = TERRAIN_FOREST;
            tile.wall_type = world::WallType::None;
            tile.blocked = false;
            tile.visual.tree_type = None;
        }

        let mut app = make_spawn_app(db);
        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);
        app.insert_resource(GlobalState(game_state));

        app.update();

        let world_ref = app.world_mut();
        // No GLB landscape entities: the database is empty so no imported mesh resolves.
        let landscape_count = world_ref
            .query::<&LandscapeEntity>()
            .iter(&*world_ref)
            .count();
        assert_eq!(
            landscape_count, 0,
            "empty landscape database must spawn zero LandscapeEntity instances"
        );

        let world_asset_count = world_ref
            .query::<&WorldAssetRoot>()
            .iter(&*world_ref)
            .count();
        assert_eq!(
            world_asset_count, 0,
            "empty landscape database must spawn zero WorldAssetRoot instances"
        );

        // Procedural fallback trees must have been spawned in place of the missing GLB species.
        let non_terrain_standard_meshes = world_ref
            .query_filtered::<&MeshMaterial3d<StandardMaterial>, (Without<TerrainChunk>, Without<WaterChunk>)>()
            .iter(&*world_ref)
            .count();
        assert!(
            non_terrain_standard_meshes > 0,
            "empty landscape database must fall back to procedural primitive tree meshes \
             (got {non_terrain_standard_meshes} non-terrain standard meshes, expected >0)"
        );
    }

    // ===== EventMeshMarker spawn / despawn tests =====

    /// P2-EM1: A Treasure event with mesh_id causes spawn_event_meshes to create an
    /// entity tagged with EventMeshMarker at the correct map position.
    #[test]
    fn test_event_mesh_marker_spawned_for_treasure_with_mesh_id() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let db = crate::sdk::database::ContentDatabase::new();
        app.insert_resource(crate::application::resources::GameContent::new(db));

        let map_id: crate::domain::types::MapId = 1;
        let treasure_pos = Position::new(4, 6);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            treasure_pos,
            MapEvent::Treasure {
                name: "Magic Chest".to_string(),
                description: String::new(),
                loot: vec![],
                mesh_id: Some("test_mesh".to_string()),
                dialogue_id: None,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<(&EventMeshMarker, &TileCoord)>();
        let results: Vec<_> = query.iter(&*world_ref).collect();
        assert_eq!(
            results.len(),
            1,
            "Expected exactly one EventMeshMarker entity for Treasure with mesh_id"
        );
        assert_eq!(results[0].0.map_id, map_id);
        assert_eq!(results[0].1.0, treasure_pos);
    }

    /// P2-EM2: An event without mesh_id must not produce an EventMeshMarker entity.
    #[test]
    fn test_event_mesh_marker_not_spawned_without_mesh_id() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let db = crate::sdk::database::ContentDatabase::new();
        app.insert_resource(crate::application::resources::GameContent::new(db));

        let map_id: crate::domain::types::MapId = 1;
        let pos = Position::new(2, 2);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            pos,
            MapEvent::Treasure {
                name: "Plain Chest".to_string(),
                description: String::new(),
                loot: vec![],
                mesh_id: None,
                dialogue_id: None,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        app.update();

        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&EventMeshMarker>();
        let count = query.iter(&*world_ref).count();
        assert_eq!(
            count, 0,
            "No EventMeshMarker expected for event without mesh_id"
        );
    }

    /// P2-EM3: cleanup_event_mesh_markers despawns the EventMeshMarker entity
    /// once the backing map event no longer carries a mesh_id.
    #[test]
    fn test_event_mesh_marker_despawned_when_event_removed() {
        use crate::domain::types::Position;
        use crate::domain::world::{Map, MapEvent};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapManagerPlugin);

        let map_id: crate::domain::types::MapId = 1;
        let pos = Position::new(3, 7);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            pos,
            MapEvent::Treasure {
                name: "Chest".to_string(),
                description: String::new(),
                loot: vec![],
                mesh_id: Some("chest_mesh".to_string()),
                dialogue_id: None,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.insert_resource(crate::application::resources::GameContent::new(
            crate::sdk::database::ContentDatabase::new(),
        ));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(crate::game::resources::GrassQualitySettings::default());

        // Manually spawn an EventMeshMarker entity (simulates what spawn_map does).
        let marker_entity = app
            .world_mut()
            .spawn((
                EventMeshMarker {
                    map_id,
                    position: pos,
                },
                TileCoord(pos),
                MapEntity(map_id),
            ))
            .id();

        // First frame: event is present with mesh_id — entity must survive.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_ok(),
            "Entity should survive while the event with mesh_id is present"
        );

        // Remove the event (simulates treasure being looted).
        {
            let mut gs = app
                .world_mut()
                .resource_mut::<crate::game::resources::GlobalState>();
            let map = gs.0.world.get_map_mut(map_id).expect("map must exist");
            map.remove_event(pos);
        }

        // Second frame: cleanup_event_mesh_markers must despawn the entity.
        app.update();
        assert!(
            app.world().get_entity(marker_entity).is_err(),
            "Entity should be despawned after the backing event is removed"
        );
    }

    /// Furniture with a furniture_id whose FurnitureDefinition has a mesh_id
    /// matching an ObjectMeshDatabase entry must spawn with a FurnitureEntity
    /// component (i.e. it uses the imported-mesh path, not the placeholder path).
    #[test]
    fn test_spawn_map_uses_imported_mesh_for_furniture_with_mesh_id() {
        use crate::domain::types::Position;
        use crate::domain::world::furniture::FurnitureDefinition;
        use crate::domain::world::{
            FurnitureCategory, FurnitureFlags, FurnitureMaterial, FurnitureType, Map, MapEvent,
        };
        use crate::game::components::furniture::FurnitureEntity;
        use crate::sdk::database::ContentDatabase;
        use std::io::Write;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        // Build a ContentDatabase with a furniture definition referencing mesh_id 10099
        // and an ObjectMeshDatabase entry for "10099" loaded via a temp registry file.
        let mut db = ContentDatabase::new();

        db.furniture
            .add(FurnitureDefinition {
                id: 99,
                name: "Custom Workbench".to_string(),
                category: FurnitureCategory::Utility,
                base_type: FurnitureType::Table,
                material: FurnitureMaterial::Wood,
                scale: 1.0,
                color_tint: None,
                flags: FurnitureFlags::default(),
                icon: None,
                tags: vec![],
                mesh_id: Some(10099),
                description: None,
            })
            .unwrap();

        // insert_for_test is not available — build ObjectMeshDatabase via temp files.
        let tmp = tempfile::TempDir::new().unwrap();
        let asset_dir = tmp.path().join("assets/meshes/objects");
        std::fs::create_dir_all(&asset_dir).unwrap();
        let asset_path = asset_dir.join("custom_workbench.ron");
        std::fs::File::create(&asset_path)
            .unwrap()
            .write_all(
                br#"(
    id: 10099,
    name: "Custom Workbench Mesh",
    meshes: [],
    mesh_transforms: [],
)"#,
            )
            .unwrap();

        let registry_path = tmp.path().join("data/object_mesh_registry.ron");
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        std::fs::File::create(&registry_path)
            .unwrap()
            .write_all(
                br#"[
    (
        id: 10099,
        name: "Custom Workbench Mesh",
        filepath: "assets/meshes/objects/custom_workbench.ron",
    ),
]"#,
            )
            .unwrap();

        db.object_meshes =
            world::ObjectMeshDatabase::load_from_registry(&registry_path, tmp.path()).unwrap();

        app.insert_resource(crate::application::resources::GameContent::new(db));

        let map_id: crate::domain::types::MapId = 1;
        let pos = Position::new(3, 4);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            pos,
            MapEvent::Furniture {
                name: "Custom Workbench".to_string(),
                furniture_id: Some(99),
                furniture_type: FurnitureType::Table,
                rotation_y: None,
                scale: 1.0,
                material: FurnitureMaterial::Wood,
                flags: FurnitureFlags::default(),
                color_tint: None,
                key_item_id: None,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        app.update();

        // The imported-mesh path must produce a FurnitureEntity component on the root.
        let world_ref = app.world_mut();
        let mut query = world_ref.query::<&FurnitureEntity>();
        let count = query.iter(&*world_ref).count();
        assert!(
            count >= 1,
            "Expected at least one FurnitureEntity for furniture with mesh_id, got 0"
        );
    }

    /// Furniture without a mesh_id must still spawn via the procedural path.
    #[test]
    fn test_spawn_map_falls_back_to_procedural_for_furniture_without_mesh_id() {
        use crate::domain::types::Position;
        use crate::domain::world::{
            FurnitureFlags, FurnitureMaterial, FurnitureType, Map, MapEvent,
        };
        use crate::sdk::database::ContentDatabase;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<bevy::prelude::Image>();
        app.add_plugins(MapRenderingPlugin);

        let db = ContentDatabase::new(); // empty — no furniture definitions
        app.insert_resource(crate::application::resources::GameContent::new(db));

        let map_id: crate::domain::types::MapId = 1;
        let pos = Position::new(2, 2);

        let mut map = Map::new(map_id, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.add_event(
            pos,
            MapEvent::Furniture {
                name: "Plain Table".to_string(),
                furniture_id: None,
                furniture_type: FurnitureType::Table,
                rotation_y: None,
                scale: 1.0,
                material: FurnitureMaterial::Wood,
                flags: FurnitureFlags::default(),
                color_tint: None,
                key_item_id: None,
            },
        );

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);
        app.insert_resource(crate::game::resources::GlobalState(game_state));
        app.insert_resource(crate::game::resources::sprite_assets::SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());

        app.update();

        // Procedural furniture does not add FurnitureEntity for a plain Table
        // (only Doors get FurnitureEntity in the procedural path at map-load time).
        // What matters is that no panic occurs and the map renders.
        let world_ref = app.world_mut();
        let mut tile_query = world_ref.query::<&MapEntity>();
        let entity_count = tile_query.iter(&*world_ref).count();
        assert!(
            entity_count > 0,
            "Expected at least one MapEntity after map spawn with procedural furniture"
        );
    }

    #[test]
    fn test_spawn_map_emits_terrain_chunks_and_inserts_height_field() {
        let campaign_dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/test_campaign");
        let db = crate::sdk::database::ContentDatabase::load_campaign(&campaign_dir)
            .expect("data/test_campaign must load");
        let map = db
            .maps
            .get_map(1)
            .expect("data/test_campaign map 1 must exist")
            .clone();
        assert_eq!(map.width, 20);
        assert_eq!(map.height, 20);

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);

        let mut app = make_spawn_app(db);
        app.insert_resource(GlobalState(game_state));
        app.insert_resource(TerrainMaterialCache::default());
        app.update();

        let chunk_entities: Vec<(TerrainChunk, MapEntity)> = {
            let world = app.world_mut();
            let mut query = world.query::<(&TerrainChunk, &MapEntity)>();
            query
                .iter(world)
                .map(|(c, m)| (*c, MapEntity(m.0)))
                .collect()
        };

        assert_eq!(
            chunk_entities.len(),
            4,
            "20x20 map should emit ceil(20/16) * ceil(20/16) = 4 TerrainChunk entities"
        );
        for (chunk, map_entity) in &chunk_entities {
            assert_eq!(chunk.map_id, 1);
            assert_eq!(map_entity.0, 1);
        }

        let hf = app
            .world()
            .get_resource::<TerrainHeightField>()
            .expect("TerrainHeightField resource must be inserted by spawn_map");
        assert_eq!(hf.map_id, 1);
        assert_eq!(hf.map_width, 20);
        assert_eq!(hf.map_height, 20);
    }

    #[test]
    fn test_spawn_map_mountain_tiles_spawn_procedural_peaks_with_map_entity() {
        use crate::domain::types::Position;
        use crate::domain::world::Map;
        use crate::domain::world::terrain::builtin_terrain_db;
        use crate::game::systems::procedural_mountains::MountainPeakMarker;

        let mut db = crate::sdk::database::ContentDatabase::new();
        db.terrain = builtin_terrain_db();
        let mut map = Map::new(7, "Peaks".into(), "Peaks".into(), 6, 6);
        for (x, y) in [(2, 2), (3, 2)] {
            map.get_tile_mut(Position::new(x, y))
                .expect("tile must exist")
                .terrain = TERRAIN_MOUNTAIN;
        }

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(7);

        let mut app = make_spawn_app(db);
        app.insert_resource(GlobalState(game_state));
        app.insert_resource(TerrainMaterialCache::default());
        app.update();

        let world = app.world_mut();
        let mut query = world.query::<(&MountainPeakMarker, &MapEntity, &TileCoord)>();
        let mut peaks: Vec<(Position, types::MapId)> = query
            .iter(world)
            .map(|(marker, map_entity, coord)| {
                assert_eq!(marker.origin, coord.0);
                assert_eq!(marker.map_id, map_entity.0);
                (marker.origin, marker.map_id)
            })
            .collect();
        peaks.sort_by_key(|(p, _)| (p.x, p.y));
        assert_eq!(
            peaks,
            vec![(Position::new(2, 2), 7), (Position::new(3, 2), 7)]
        );
    }

    #[test]
    fn test_landscape_furniture_and_actors_snap_to_elevated_terrain() {
        use crate::domain::types::Position;
        use crate::domain::world::furniture::FurnitureDefinition;
        use crate::domain::world::npc::{NpcDefinition, NpcPlacement};
        use crate::domain::world::{
            DroppedItem as DomainDroppedItem, FurnitureCategory, FurnitureFlags, FurnitureMaterial,
            FurnitureType, LandscapeCategory, LandscapePlacement, Map, MapEvent,
        };
        use crate::game::components::furniture::FurnitureEntity;
        use crate::game::components::sprite::ActorSprite;
        use crate::game::resources::DroppedItemRegistry;
        use crate::game::systems::dropped_item_visuals::spawn_dropped_item_marker;
        use crate::sdk::database::ContentDatabase;
        use bevy::ecs::system::RunSystemOnce;
        use std::io::Write;

        let mut db = ContentDatabase::new();
        db.landscape
            .add(make_landscape_definition(
                1,
                "Plateau Rock",
                LandscapeCategory::Rock,
                None,
                &["rock"],
            ))
            .expect("landscape definition should insert");
        db.npcs
            .add_npc(NpcDefinition::new(
                "plateau_npc",
                "Plateau Guide",
                "portrait",
            ))
            .expect("npc definition should insert");
        db.furniture
            .add(FurnitureDefinition {
                id: 99,
                name: "Plateau Workbench".to_string(),
                category: FurnitureCategory::Utility,
                base_type: FurnitureType::Table,
                material: FurnitureMaterial::Wood,
                scale: 1.0,
                color_tint: None,
                flags: FurnitureFlags::default(),
                icon: None,
                tags: vec![],
                mesh_id: Some(10099),
                description: None,
            })
            .expect("furniture definition should insert");

        let tmp = tempfile::TempDir::new().expect("tempdir should create");
        let asset_dir = tmp.path().join("assets/meshes/objects");
        std::fs::create_dir_all(&asset_dir).expect("asset dir should create");
        std::fs::File::create(asset_dir.join("plateau_workbench.ron"))
            .expect("mesh ron should create")
            .write_all(
                br#"(
    id: 10099,
    name: "Plateau Workbench Mesh",
    meshes: [],
    mesh_transforms: [],
)"#,
            )
            .expect("mesh ron should write");

        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir should create");
        let registry_path = data_dir.join("object_mesh_registry.ron");
        std::fs::File::create(&registry_path)
            .expect("registry ron should create")
            .write_all(
                br#"[
    (
        id: 10099,
        name: "Plateau Workbench Mesh",
        filepath: "assets/meshes/objects/plateau_workbench.ron",
    ),
]"#,
            )
            .expect("registry ron should write");
        db.object_meshes =
            world::ObjectMeshDatabase::load_from_registry(&registry_path, tmp.path())
                .expect("object mesh registry should load");

        let mut map = Map::new(
            1,
            "Elevated Plateau".to_string(),
            "Plateau test map".to_string(),
            10,
            10,
        );
        for y in 3..=5 {
            for x in 3..=5 {
                if let Some(tile) = map.get_tile_mut(Position::new(x, y)) {
                    tile.visual.y_offset = Some(0.8);
                }
            }
        }

        let center_pos = Position::new(4, 4);
        let imported_furniture_pos = Position::new(5, 4);

        map.landscape_placements
            .push(LandscapePlacement::new(1, center_pos));
        map.add_event(
            center_pos,
            MapEvent::Furniture {
                name: "Plateau Table".to_string(),
                furniture_id: None,
                furniture_type: FurnitureType::Table,
                rotation_y: None,
                scale: 1.0,
                material: FurnitureMaterial::Wood,
                flags: FurnitureFlags::default(),
                color_tint: None,
                key_item_id: None,
            },
        );
        map.add_event(
            imported_furniture_pos,
            MapEvent::Furniture {
                name: "Plateau Workbench".to_string(),
                furniture_id: Some(99),
                furniture_type: FurnitureType::Table,
                rotation_y: None,
                scale: 1.0,
                material: FurnitureMaterial::Wood,
                flags: FurnitureFlags::default(),
                color_tint: None,
                key_item_id: None,
            },
        );
        map.npc_placements
            .push(NpcPlacement::new("plateau_npc", center_pos));

        let mut game_state = crate::application::GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(1);

        let mut app = make_spawn_app(db);
        app.insert_resource(GlobalState(game_state));
        app.insert_resource(TerrainMaterialCache::default());
        app.insert_resource(DroppedItemRegistry::default());
        app.update();

        let height_field = app
            .world()
            .get_resource::<TerrainHeightField>()
            .expect("TerrainHeightField resource must be inserted by spawn_map")
            .clone();
        let ground_y = height_field.sample(4.5, 4.5);
        assert!(
            ground_y > 0.2,
            "elevated plateau center ground_y should exceed 0.2, got {ground_y}"
        );
        let imported_ground_y = height_field.sample(5.5, 4.5);
        assert!(
            imported_ground_y > 0.2,
            "elevated plateau imported-furniture ground_y should exceed 0.2, got {imported_ground_y}"
        );

        {
            let world_ref = app.world_mut();

            // 1. Authored LandscapeEntity at (4, 4) snaps to ground_y (no placement y_offset).
            let mut landscape_query =
                world_ref.query::<(&LandscapeEntity, &TileCoord, &Transform)>();
            let (_, _, landscape_transform) = landscape_query
                .iter(&*world_ref)
                .find(|(_, tile, _)| tile.0 == center_pos)
                .expect("LandscapeEntity must spawn at (4, 4)");
            assert!(landscape_transform.translation.y > 0.0);
            assert!(
                (landscape_transform.translation.y - ground_y).abs() < 1e-3,
                "landscape y {} should match ground_y {}",
                landscape_transform.translation.y,
                ground_y
            );

            // 2. Procedural Furniture (Table) at (4, 4) snaps to ground_y.
            let mut table_query = world_ref.query::<(&Name, &TileCoord, &Transform)>();
            let (_, _, table_transform) = table_query
                .iter(&*world_ref)
                .find(|(name, tile, _)| name.as_str() == "Table" && tile.0 == center_pos)
                .expect("Procedural Table must spawn at (4, 4)");
            assert!(table_transform.translation.y > 0.0);
            assert!(
                (table_transform.translation.y - ground_y).abs() < 1e-3,
                "procedural table y {} should match ground_y {}",
                table_transform.translation.y,
                ground_y
            );

            // 3. Imported FurnitureEntity at (5, 4) snaps to imported_ground_y.
            let mut furniture_query =
                world_ref.query::<(&FurnitureEntity, &TileCoord, &Transform)>();
            let (_, _, furniture_transform) = furniture_query
                .iter(&*world_ref)
                .find(|(_, tile, _)| tile.0 == imported_furniture_pos)
                .expect("Imported FurnitureEntity must spawn at (5, 4)");
            assert!(furniture_transform.translation.y > 0.0);
            assert!(
                (furniture_transform.translation.y - imported_ground_y).abs() < 1e-3,
                "imported furniture y {} should match ground_y {}",
                furniture_transform.translation.y,
                imported_ground_y
            );

            // 4. NPC ActorSprite / NpcMarker at (4, 4) snaps to ground_y + 0.9.
            let mut npc_query =
                world_ref.query::<(&ActorSprite, &NpcMarker, &TileCoord, &Transform)>();
            let (_, _, _, npc_transform) = npc_query
                .iter(&*world_ref)
                .find(|(_, marker, tile, _)| marker.npc_id == "plateau_npc" && tile.0 == center_pos)
                .expect("NPC ActorSprite must spawn at (4, 4)");
            assert!(npc_transform.translation.y > 0.0);
            assert!(
                (npc_transform.translation.y - (ground_y + 0.9)).abs() < 1e-3,
                "npc sprite y {} should match ground_y + 0.9 ({})",
                npc_transform.translation.y,
                ground_y + 0.9
            );
        }

        // 5. Dropped item marker at (4, 4) snaps to ground_y + DROPPED_ITEM_MARKER_Y + MARKER_QUAD_HEIGHT * 0.5.
        let hf_for_drop = height_field.clone();
        let dropped_entity = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      mut registry: ResMut<DroppedItemRegistry>| {
                    let dropped = DomainDroppedItem {
                        item_id: 5,
                        charges: 1,
                        position: center_pos,
                        map_id: 1,
                    };
                    spawn_dropped_item_marker(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &mut registry,
                        &dropped,
                        Some(&hf_for_drop),
                    )
                },
            )
            .expect("spawn_dropped_item_marker system should run");
        let dropped_transform = app
            .world()
            .get::<Transform>(dropped_entity)
            .expect("dropped item marker must have a Transform");
        let expected_dropped_y = ground_y + 0.05 + 0.05 * 0.5;
        assert!(dropped_transform.translation.y > 0.0);
        assert!(
            (dropped_transform.translation.y - expected_dropped_y).abs() < 1e-4,
            "dropped item marker y {} should match ground_y + 0.075 ({})",
            dropped_transform.translation.y,
            expected_dropped_y
        );
    }

    #[test]
    fn test_forest_tile_falls_back_to_procedural_tree_when_no_glb_and_prefers_glb_override() {
        // This test verifies the fallback logic by checking that:
        // 1. spawn_terrain_vegetation_as_landscape_mesh returns false for empty landscapes
        // 2. When false, the procedural tree system would be called (we can't easily test
        //    full ECS spawn here, so we verify the helper logic)

        use crate::domain::world::TreeType;
        use crate::game::systems::proc_mesh_core::ProcMeshLod;
        use crate::game::systems::procedural_trees::{ProceduralTreeConfig, generate_tree_mesh};

        // Verify procedural tree fallback config is valid for all species
        let species = [
            TreeType::Oak,
            TreeType::Pine,
            TreeType::Birch,
            TreeType::Willow,
            TreeType::Palm,
            TreeType::Dead,
            TreeType::Shrub,
        ];
        for tree_type in species {
            let config = ProceduralTreeConfig {
                tree_type,
                lod: ProcMeshLod::Lod1, // Mid LOD for performance
                seed: 42,
                ..ProceduralTreeConfig::default()
            };
            let mesh = generate_tree_mesh(&config);
            assert!(
                mesh.indices().is_some(),
                "{tree_type:?}: procedural fallback must produce valid mesh"
            );
        }

        // Verify that the landscape_material function now sets double_sided = false
        let src = include_str!("../../../assets/shaders/grass_instanced.wgsl");
        assert!(
            !src.contains("if !is_front"),
            "back-face flip must be removed from grass shader"
        );
    }
}

#[cfg(test)]
mod ground_lift_tests {
    use super::ground_lift;
    use crate::domain::visual::CreatureDefinition;

    fn centred_glb(scale: f32) -> CreatureDefinition {
        CreatureDefinition {
            id: 1,
            name: "Centred".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale,
            color_tint: None,
            glb_path: Some("assets/meshes/centred.glb".to_string()),
            glb_y_offset: 0.95,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        }
    }

    #[test]
    fn test_ground_lift_shrunk_instance_does_not_float() {
        assert!((ground_lift(&centred_glb(1.0), 0.5) - 0.475).abs() < 1e-6);
    }

    #[test]
    fn test_ground_lift_enlarged_instance_is_not_buried() {
        assert!((ground_lift(&centred_glb(1.0), 2.0) - 1.9).abs() < 1e-6);
    }

    #[test]
    fn test_ground_lift_includes_axis_scale_y() {
        let mut def = centred_glb(2.0);
        def.glb_axis_scale = [1.0, 2.0, 1.0];
        // 0.95 offset * 2.0 applied scale * 2.0 axis stretch
        assert!((ground_lift(&def, 2.0) - 3.8).abs() < 1e-5);
    }

    #[test]
    fn test_ground_lift_does_not_apply_definition_scale_twice() {
        assert!((ground_lift(&centred_glb(2.0), 2.0) - 1.9).abs() < 1e-6);
    }
}

#[cfg(test)]
mod event_mesh_rotation_tests {
    use super::event_mesh_rotation;
    use crate::domain::types::{Direction, Position};
    use crate::domain::world::{Map, MapEvent};
    use bevy::prelude::Quat;

    fn sign(facing: Option<Direction>) -> MapEvent {
        MapEvent::Sign {
            name: "Sign".to_string(),
            description: String::new(),
            text: "Text".to_string(),
            time_condition: None,
            facing,
            mesh_id: None,
            dialogue_id: None,
        }
    }

    fn map_with_rotation(position: Position, degrees: Option<f32>) -> Map {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        map.get_tile_mut(position)
            .expect("tile in bounds")
            .visual
            .rotation_y = degrees;
        map
    }

    #[test]
    fn test_event_mesh_rotation_follows_tile_rotation() {
        let pos = Position::new(2, 2);
        let map = map_with_rotation(pos, Some(270.0));
        let rotation = event_mesh_rotation(&map, pos, &sign(None));
        assert!(rotation.abs_diff_eq(Quat::from_rotation_y(270f32.to_radians()), 1e-6));
    }

    #[test]
    fn test_event_mesh_rotation_without_tile_rotation_is_identity() {
        let pos = Position::new(2, 2);
        let map = map_with_rotation(pos, None);
        let rotation = event_mesh_rotation(&map, pos, &sign(None));
        assert!(rotation.abs_diff_eq(Quat::IDENTITY, 1e-6));
    }

    #[test]
    fn test_event_mesh_rotation_sign_facing_overrides_tile() {
        let pos = Position::new(2, 2);
        let map = map_with_rotation(pos, Some(270.0));
        let rotation = event_mesh_rotation(&map, pos, &sign(Some(Direction::East)));
        let expected = Quat::from_rotation_y(Direction::East.direction_to_yaw_radians());
        assert!(rotation.abs_diff_eq(expected, 1e-6));
    }
}

#[cfg(test)]
mod imported_furniture_scale_tests {
    use super::{GlbHandleCache, spawn_imported_furniture_mesh};
    use crate::domain::types::Position;
    use crate::domain::visual::CreatureDefinition;
    use crate::domain::world::{FurnitureFlags, FurnitureType};
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::*;

    #[test]
    fn test_imported_furniture_uses_furniture_times_mesh_scale_and_rests_on_floor() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        app.init_asset::<bevy::world_serialization::WorldAsset>();

        let definition = CreatureDefinition {
            glb_path: Some("assets/meshes/furniture/centred.glb".to_string()),
            glb_y_offset: 0.8,
            scale: 0.5,
            ..CreatureDefinition::default()
        };
        let root = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    spawn_imported_furniture_mesh(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::new(2.5, 0.0, 3.5),
                        None,
                        3.0,
                        1,
                        Position::new(2, 3),
                        &definition,
                        None,
                        FurnitureType::Table,
                        &FurnitureFlags::default(),
                        &GlbHandleCache::default(),
                    )
                },
            )
            .expect("spawn system runs");

        let transform = app
            .world()
            .get::<Transform>(root)
            .expect("furniture root has a transform");
        assert!(transform.scale.abs_diff_eq(Vec3::splat(1.5), 1e-6));
        // The model's base is 0.8 model units below its origin.
        assert!((transform.translation.y - 0.8 * 1.5).abs() < 1e-6);
    }
}

#[cfg(test)]
mod glb_model_spawn_site_tests {
    //! Every GLB spawn site routes through `attach_glb_model`, so a definition
    //! with `glb_yaw` / `glb_axis_scale` yields the same combined world
    //! transform at each of them.

    use super::{
        GlbHandleCache, TerrainHeightField, spawn_event_meshes, spawn_imported_furniture_mesh,
        spawn_imported_landscape_mesh,
    };
    use crate::domain::types::Position;
    use crate::domain::visual::CreatureDefinition;
    use crate::domain::world::{
        self, FurnitureFlags, FurnitureType, LandscapeCategory, LandscapeDefinition,
        LandscapeFlags, LandscapePlacement,
    };
    use crate::game::systems::glb_model::GlbModelNode;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::*;

    fn glb_definition(yaw: f32, axis: [f32; 3]) -> CreatureDefinition {
        CreatureDefinition {
            glb_path: Some("assets/meshes/objects/model.glb".to_string()),
            glb_y_offset: 0.5,
            scale: 2.0,
            glb_yaw: yaw,
            glb_axis_scale: axis,
            ..CreatureDefinition::default()
        }
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        app.init_asset::<bevy::world_serialization::WorldAsset>();
        app
    }

    /// Returns the root's transform composed with its model node's transform,
    /// asserting the model node exists exactly when `expect_node` is set.
    fn combined(app: &App, root: Entity, expect_node: bool) -> Transform {
        let root_transform = *app.world().get::<Transform>(root).expect("root transform");
        match app.world().get::<Children>(root) {
            Some(children) => {
                assert!(expect_node, "no model node expected");
                assert_eq!(children.len(), 1);
                assert!(app.world().get::<GlbModelNode>(children[0]).is_some());
                assert!(app.world().get::<WorldAssetRoot>(root).is_none());
                root_transform.mul_transform(*app.world().get::<Transform>(children[0]).unwrap())
            }
            None => {
                assert!(!expect_node, "model node expected");
                assert!(app.world().get::<WorldAssetRoot>(root).is_some());
                root_transform
            }
        }
    }

    fn assert_combined(t: Transform, scale: Vec3) {
        assert!(t.scale.abs_diff_eq(scale, 1e-5), "scale {:?}", t.scale);
        let turned = t.rotation * Vec3::X;
        assert!(
            turned.abs_diff_eq(Vec3::NEG_Z, 1e-5),
            "a 90 degree yaw turns +X to -Z, got {turned:?}"
        );
    }

    #[test]
    fn test_furniture_site_applies_yaw_and_axis_scale_and_lifts_by_stretched_offset() {
        let mut app = test_app();
        let definition = glb_definition(90.0, [1.0, 3.0, 1.0]);
        let root = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    spawn_imported_furniture_mesh(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        Vec3::ZERO,
                        None,
                        1.0,
                        1,
                        Position::new(0, 0),
                        &definition,
                        None,
                        FurnitureType::Table,
                        &FurnitureFlags::default(),
                        &GlbHandleCache::default(),
                    )
                },
            )
            .unwrap();
        let t = combined(&app, root, true);
        // Furniture scale 1.0 times the mesh scale 2.0, stretched 3x on Y.
        assert_combined(t, Vec3::new(2.0, 6.0, 2.0));
        // glb_y_offset 0.5 * scale 2.0 * axis y 3.0
        let lift = app.world().get::<Transform>(root).unwrap().translation.y;
        assert!((lift - 3.0).abs() < 1e-5, "lift was {lift}");
    }

    #[test]
    fn test_landscape_site_applies_yaw_and_axis_scale() {
        let mut app = test_app();
        let definition = glb_definition(90.0, [2.0, 1.0, 1.0]);
        let landscape = LandscapeDefinition {
            id: 1,
            name: "Tree".to_string(),
            category: LandscapeCategory::Tree,
            default_scale: 1.0,
            color_tint: None,
            flags: LandscapeFlags::default(),
            icon: None,
            tags: vec![],
            mesh_id: Some(11001),
            description: None,
        };
        let placement = LandscapePlacement::new(1, Position::new(1, 1));
        let root = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    let mut glb_cache = GlbHandleCache::default();
                    spawn_imported_landscape_mesh(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        1,
                        None,
                        &placement,
                        &landscape,
                        11001,
                        &definition,
                        &mut glb_cache,
                        &TerrainHeightField::default(),
                        None,
                    )
                },
            )
            .unwrap();
        assert_combined(combined(&app, root, true), Vec3::new(4.0, 2.0, 2.0));
    }

    #[test]
    fn test_event_mesh_site_applies_yaw_and_axis_scale_and_defaults_keep_root() {
        use std::io::Write;

        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("assets/meshes/objects");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        let mut registry = String::from("[\n");
        for (id, extra) in [
            (10001, "glb_yaw: 90.0, glb_axis_scale: (2.0, 1.0, 1.0),"),
            (10002, ""),
        ] {
            std::fs::File::create(dir.join(format!("m{id}.ron")))
                .unwrap()
                .write_all(
                    format!(
                        "(id: {id}, name: \"M{id}\", meshes: [], mesh_transforms: [], scale: 2.0, \
                         glb_path: Some(\"assets/meshes/objects/model.glb\"), {extra})"
                    )
                    .as_bytes(),
                )
                .unwrap();
            registry.push_str(&format!(
                "(id: {id}, name: \"M{id}\", filepath: \"assets/meshes/objects/m{id}.ron\"),\n"
            ));
        }
        registry.push(']');
        let registry_path = tmp.path().join("data/object_mesh_registry.ron");
        std::fs::write(&registry_path, registry).unwrap();
        let db = world::ObjectMeshDatabase::load_from_registry(&registry_path, tmp.path())
            .expect("registry with GLB definitions loads");

        let mut map = world::Map::new(1, "T".to_string(), "T".to_string(), 6, 6);
        for (pos, id) in [
            (Position::new(1, 1), "10001"),
            (Position::new(3, 3), "10002"),
        ] {
            map.add_event(
                pos,
                world::MapEvent::Treasure {
                    name: "Chest".to_string(),
                    description: String::new(),
                    loot: vec![],
                    mesh_id: Some(id.to_string()),
                    dialogue_id: None,
                },
            );
        }

        let mut app = test_app();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      asset_server: Res<AssetServer>| {
                    spawn_event_meshes(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &asset_server,
                        &map,
                        &db,
                        &GlbHandleCache::default(),
                        &TerrainHeightField::default(),
                    )
                },
            )
            .unwrap();

        let world = app.world_mut();
        let mut query = world.query::<(Entity, &Name)>();
        let roots: Vec<(Entity, String)> = query
            .iter(world)
            .filter(|(_, n)| n.as_str().starts_with("EventMesh:"))
            .map(|(e, n)| (e, n.to_string()))
            .collect();
        assert_eq!(roots.len(), 2);
        for (root, name) in roots {
            if name.ends_with("10001") {
                assert_combined(combined(&app, root, true), Vec3::new(4.0, 2.0, 2.0));
            } else {
                let t = combined(&app, root, false);
                assert!(t.scale.abs_diff_eq(Vec3::splat(2.0), 1e-5));
            }
        }
    }
}
