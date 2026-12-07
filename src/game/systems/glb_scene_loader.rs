// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! GLB scene loader startup system.
//!
//! At startup this system only logs the number of already-cached GLB handles
//! and exits — no bulk loading is performed.  GLBs are loaded on-demand by the
//! spawn functions (`spawn_creature_glb`, `spawn_imported_landscape_mesh`, etc.)
//! the first time each asset is needed on the current map, keeping startup fast
//! regardless of campaign size.

use crate::application::resources::GameContent;
use crate::game::resources::GlbHandleCache;
use bevy::asset::AssetLoadFailedEvent;
use bevy::ecs::message::MessageReader;
use bevy::prelude::WorldAssetRoot;
use bevy::prelude::*;

/// Startup system that logs GLB cache status; no bulk pre-loading is performed.
///
/// Pre-loading all campaign GLBs at startup overwhelmed the `IoTaskPool`:
/// large GLBs (8–30 MB with embedded PNG textures) took 30+ seconds each,
/// meaning only 1 of 89 loaded in the first 33 seconds of play.
///
/// This system now only emits an `info!` log showing how many handles are
/// already present in the cache (e.g. from a prior hot-reload pass) and then
/// exits immediately.  The actual `asset_server.load()` call is deferred to
/// the spawn functions — `spawn_creature_glb`, `spawn_imported_landscape_mesh`,
/// etc. — which load on-demand the first time a GLB is placed on the current
/// map.  This keeps startup fast regardless of campaign size.
///
/// # Registration
///
/// Registered as a `Startup` system in `src/bin/antares.rs` and also placed
/// immediately before `spawn_map_system` in the `MapRenderingPlugin` startup
/// chain to guarantee correct execution order.
///
/// # Examples
///
/// ```ignore
/// // Registered in antares.rs:
/// app.init_resource::<antares::game::resources::GlbHandleCache>();
/// app.add_systems(Startup, antares::game::systems::glb_scene_loader::glb_scene_loader_system);
/// ```
pub fn glb_scene_loader_system(
    _content: Option<Res<GameContent>>,
    _asset_server: Res<AssetServer>,
    cache: Res<GlbHandleCache>,
) {
    // Bulk pre-loading all campaign GLBs at startup overwhelms the IoTaskPool:
    // large GLBs (8–30 MB with embedded PNG textures) take 30+ seconds each.
    // All GLB handles are now loaded on-demand in the spawn functions
    // (spawn_creature_glb, spawn_imported_landscape_mesh, etc.) so only
    // the GLBs actually placed on the current map are loaded.
    info!(
        "GlbHandleCache startup: {} pre-loaded handle(s) present; \
         remaining GLBs will be loaded on-demand at spawn time.",
        cache.scenes.len()
    );
}

/// Diagnostic Update system that monitors GLB handle load states and
/// WorldAssetRoot spawn completion.  Runs every 60 frames for the first
/// 5 minutes; logs `info!` summaries per-entity.
///
/// Since GLBs are now loaded on-demand (not bulk pre-loaded), handle states
/// are read directly from `WorldAssetRoot` components on each entity rather
/// than from `GlbHandleCache` (which is no longer pre-populated).
///
/// Register in [`MapRenderingPlugin`] or a debug plugin:
///
/// ```ignore
/// app.add_systems(Update, glb_spawn_diagnostic_system);
/// ```
pub fn glb_spawn_diagnostic_system(
    mut frame: Local<u32>,
    asset_server: Res<AssetServer>,
    world_asset_roots: Query<(Entity, &WorldAssetRoot, Option<&Children>)>,
) {
    *frame += 1;
    // Check every 60 frames but stop after 18 000 frames (~5 min at 60fps)
    if !(*frame).is_multiple_of(60) || *frame > 18_000 {
        return;
    }

    // ── 1. Asset load states (from WorldAssetRoot handles) ───────────────────
    let mut loaded = 0u32;
    let mut loading = 0u32;
    let mut failed = 0u32;
    let mut not_loaded = 0u32;

    // ── 2. WorldAssetRoot spawn states ───────────────────────────────────────
    let mut with_children = 0u32;
    let mut without_children = 0u32;

    for (_entity, world_asset_root, children) in world_asset_roots.iter() {
        match asset_server.load_state(world_asset_root.0.id()) {
            bevy::asset::LoadState::Loaded => loaded += 1,
            bevy::asset::LoadState::Loading => {
                loading += 1;
            }
            bevy::asset::LoadState::Failed(_) => {
                failed += 1;
                error!(
                    "[GLB diag] WorldAssetRoot {:?} FAILED to load",
                    world_asset_root.0.id()
                );
            }
            bevy::asset::LoadState::NotLoaded => {
                not_loaded += 1;
            }
        }
        match children {
            Some(c) if !c.is_empty() => with_children += 1,
            _ => without_children += 1,
        }
    }

    info!(
        "[GLB diag frame {}] handles: {} loaded / {} loading / {} failed / {} not_loaded  |  \
         WorldAssetRoot entities: {} spawned / {} pending",
        *frame, loaded, loading, failed, not_loaded, with_children, without_children
    );

    if failed > 0 {
        error!(
            "[GLB diag] {} GLB asset(s) failed to load — check file paths and GLB format",
            failed
        );
    }
    if without_children > 0 && loading == 0 && failed == 0 && (loaded + not_loaded) > 0 {
        warn!(
            "[GLB diag] {} WorldAssetRoot entit(ies) have no spawned children even though \
             all assets appear loaded — possible WorldInstanceSpawner issue",
            without_children
        );
    }
}

/// Update system that logs `AssetLoadFailedEvent<WorldAsset>` immediately when they fire.
///
/// Registered alongside [`glb_spawn_diagnostic_system`] in [`MapRenderingPlugin`].
pub fn glb_load_error_system(
    mut events: Option<MessageReader<AssetLoadFailedEvent<WorldAsset>>>,
    cache: Option<Res<GlbHandleCache>>,
) {
    let Some(ref mut events) = events else {
        return;
    };
    for ev in events.read() {
        // Reverse-lookup the campaign-relative path from the cache for a better error message.
        let path_hint = cache
            .as_ref()
            .and_then(|c| {
                c.scenes
                    .iter()
                    .find(|(_, h)| h.id() == ev.id)
                    .map(|(p, _)| p.clone())
            })
            .unwrap_or_else(|| format!("<unknown id {:?}>", ev.id));

        error!(
            "[GLB load] FAILED to load WorldAsset for '{}': {:?}",
            path_hint, ev.error
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::visual::CreatureDefinition;
    use crate::sdk::database::ContentDatabase;

    /// Builds a minimal `ContentDatabase` with one GLB entry in each of the
    /// three databases queried by `glb_scene_loader_system`: `creatures`,
    /// `object_meshes`, and `item_meshes`.
    ///
    /// `object_meshes` and `item_meshes` are populated from the stable
    /// `data/test_campaign` fixture files (which already carry a
    /// `test_triangle_glb` entry each).  `creatures` is populated inline so
    /// the path is deterministic across fixture changes.
    fn make_db_with_glb_entries() -> ContentDatabase {
        use crate::domain::items::database::ItemMeshDatabase;
        use crate::domain::world::object_mesh::ObjectMeshDatabase;
        use std::path::PathBuf;

        let mut db = ContentDatabase::new();

        // ── Creature GLB entry (inline) ───────────────────────────────────
        let creature_def = CreatureDefinition {
            id: 9001,
            name: "GlbCreature".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/creatures/test_creature.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        db.creatures
            .add_creature(creature_def)
            .expect("add GLB creature");

        // ── Object-mesh GLB entry (from data/test_campaign fixtures) ──────
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let campaign_root = manifest_dir.join("data/test_campaign");

        db.object_meshes = ObjectMeshDatabase::load_from_registry(
            &campaign_root.join("data/object_mesh_registry.ron"),
            &campaign_root,
        )
        .expect("load object_mesh_registry fixture");

        // ── Item-mesh GLB entry (from data/test_campaign fixtures) ────────
        db.item_meshes = ItemMeshDatabase::load_from_registry(
            &campaign_root.join("data/item_mesh_registry.ron"),
            &campaign_root,
        )
        .expect("load item_mesh_registry fixture");

        db
    }

    /// Confirms that `glb_scene_loader_system` does NOT populate the cache,
    /// even when `GameContent` contains GLB entries in all three databases.
    ///
    /// GLBs are now loaded on-demand at spawn time; the startup system is
    /// intentionally a no-op with respect to asset loading.
    ///
    /// Uses a headless Bevy App with `MinimalPlugins` + `AssetPlugin`.
    #[test]
    fn test_glb_scene_loader_system_does_not_preload() {
        use crate::application::resources::GameContent;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<WorldAsset>();

        // Build a ContentDatabase with GLB entries in all three databases so
        // the old system *would* have inserted handles, proving the new system
        // deliberately skips loading.
        let db = make_db_with_glb_entries();
        app.insert_resource(GameContent::new(db));
        app.init_resource::<GlbHandleCache>();

        // Run the system manually.
        app.add_systems(Startup, glb_scene_loader_system);
        app.update();

        let cache = app.world().resource::<GlbHandleCache>();
        assert!(
            cache.scenes.is_empty(),
            "glb_scene_loader_system must not pre-load any GLBs; \
             on-demand loading at spawn time handles this"
        );
    }

    /// When `GameContent` is not available, the system warns and returns early
    /// without panicking — cache remains empty.
    #[test]
    fn test_glb_scene_loader_no_content_does_not_panic() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        // Do NOT insert GameContent
        app.init_resource::<GlbHandleCache>();
        app.add_systems(Startup, glb_scene_loader_system);
        app.update();

        let cache = app.world().resource::<GlbHandleCache>();
        assert!(
            cache.scenes.is_empty(),
            "cache must be empty when no content"
        );
    }
}
