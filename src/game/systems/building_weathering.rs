// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Building weathering `MaterialExtension` and window emissive glow system.
//!
//! [`BuildingWeatheringMaterial`] extends Bevy's [`StandardMaterial`] with
//! [`BuildingWeatheringExtension`], which applies moss/dirt/sand weathering near
//! ground level, optional snow/dust on upward-facing surfaces, vertex AO, and a
//! multiplicative wall colour tint.
//!
//! The window glow system ([`update_building_window_glow_system`]) drives the
//! emissive colour of glazing meshes tagged with [`BuildingWindowMarker`] based on
//! the current [`TimeOfDay`], producing warm amber light during evening/night and
//! dark glass otherwise.
//!
//! # Architecture
//!
//! Both the vertex and fragment entry points live in the same WGSL file
//! (`assets/shaders/building_weathering.wgsl`), embedded into the binary via
//! `include_str!`.  The shader is registered in [`BuildingMaterialPlugin::build`]
//! under [`BUILDING_WEATHERING_SHADER_HANDLE`] so it is never shadowed by a
//! campaign-local copy on disk.
//!
//! # Example
//!
//! ```
//! use antares::game::systems::building_weathering::{
//!     BuildingMaterialPlugin, BuildingWeatheringExtension, BuildingWeatheringUniform,
//! };
//! use bevy::math::Vec4;
//! use bevy::prelude::App;
//!
//! let ext = BuildingWeatheringExtension {
//!     uniform: BuildingWeatheringUniform {
//!         weather_params: Vec4::new(0.8, 0.9, 0.5, 0.0), // heavy weathering + snow
//!         ..Default::default()
//!     },
//! };
//! assert!((ext.uniform.weather_params.z - 0.5).abs() < 1e-6);
//! ```

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bytemuck::{Pod, Zeroable};

// ── Shader handle ─────────────────────────────────────────────────────────────

/// Embedded WGSL source for the building weathering shader.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::BUILDING_WEATHERING_SHADER_SOURCE;
///
/// assert!(BUILDING_WEATHERING_SHADER_SOURCE.contains("BuildingWeatheringUniform"));
/// ```
pub const BUILDING_WEATHERING_SHADER_SOURCE: &str =
    include_str!("../../../assets/shaders/building_weathering.wgsl");

/// Fixed UUID-backed shader handle for `assets/shaders/building_weathering.wgsl`.
///
/// Embedding the shader via `include_str!` ensures it loads from the compiled
/// binary and cannot be shadowed by a stale campaign-local shader copy.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::{
///     BUILDING_WEATHERING_SHADER_HANDLE, register_building_weathering_shader,
/// };
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_building_weathering_shader(&mut shaders);
/// assert!(shaders.get(&BUILDING_WEATHERING_SHADER_HANDLE).is_some());
/// ```
pub const BUILDING_WEATHERING_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("b719e4a2-82c6-4f31-a905-6d38f2c4e830");

/// Inserts the building weathering shader into `shaders` from the embedded WGSL source.
///
/// Idempotent: does nothing if the handle is already registered.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::{
///     BUILDING_WEATHERING_SHADER_HANDLE, register_building_weathering_shader,
/// };
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_building_weathering_shader(&mut shaders);
/// // Calling twice must not overwrite the first registration.
/// register_building_weathering_shader(&mut shaders);
/// assert!(shaders.get(&BUILDING_WEATHERING_SHADER_HANDLE).is_some());
/// ```
pub fn register_building_weathering_shader(shaders: &mut Assets<Shader>) {
    if shaders.get(&BUILDING_WEATHERING_SHADER_HANDLE).is_none()
        && let Err(err) = shaders.insert(
            BUILDING_WEATHERING_SHADER_HANDLE.id(),
            Shader::from_wgsl(
                BUILDING_WEATHERING_SHADER_SOURCE,
                "assets/shaders/building_weathering.wgsl",
            ),
        )
    {
        tracing::warn!("Failed to register building weathering shader: {}", err);
    }
}

// ── Uniform struct ────────────────────────────────────────────────────────────

/// GPU-side weathering uniform matching the WGSL `BuildingWeatheringUniform`
/// struct in `assets/shaders/building_weathering.wgsl`.
///
/// Exactly **48 bytes** (3 × `vec4<f32>`), `#[repr(C)]`, and both [`Pod`] and
/// [`ShaderType`] so it can be uploaded as either a raw byte slice or via Bevy's
/// `AsBindGroup` uniform path.
///
/// | Field                     | Bytes | WGSL mapping      | Description                              |
/// |---------------------------|-------|-------------------|------------------------------------------|
/// | `ground_weathering_color` | 0–15  | `vec4<f32>`       | Linear RGBA moss/dirt/sand blend target  |
/// | `weather_params`          | 16–31 | `vec4<f32>`       | (strength, height_m, snow_coverage, 0)   |
/// | `wall_tint`               | 32–47 | `vec4<f32>`       | Multiplicative RGBA wall colour tint     |
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::BuildingWeatheringUniform;
///
/// let u = BuildingWeatheringUniform::default();
/// assert_eq!(std::mem::size_of_val(&u), 48);
/// // Default: mossy green-grey weathering, 60 cm height, no snow.
/// assert!((u.weather_params.x - 0.6).abs() < 1e-6, "strength");
/// assert!((u.weather_params.y - 0.65).abs() < 1e-6, "height_m");
/// assert!((u.weather_params.z - 0.0).abs() < 1e-6, "no snow by default");
/// ```
#[derive(Clone, Copy, Debug, ShaderType, Pod, Zeroable)]
#[repr(C)]
pub struct BuildingWeatheringUniform {
    /// Linear RGBA moss/dirt/sand colour derived from surrounding terrain.
    pub ground_weathering_color: Vec4,
    /// `(weathering_strength, weathering_height_m, snow_coverage, _pad)`.
    pub weather_params: Vec4,
    /// Multiplicative RGBA wall colour tint.
    pub wall_tint: Vec4,
}

impl Default for BuildingWeatheringUniform {
    fn default() -> Self {
        Self {
            ground_weathering_color: Vec4::new(0.18, 0.22, 0.12, 1.0), // mossy green-grey
            weather_params: Vec4::new(0.6, 0.65, 0.0, 0.0), // strength=0.6, height=0.65 m, no snow
            wall_tint: Vec4::ONE,
        }
    }
}

// ── Material extension ────────────────────────────────────────────────────────

/// `MaterialExtension` binding [`BuildingWeatheringUniform`] at
/// `@group(2) @binding(100)`.
///
/// Both [`vertex_shader`](Self::vertex_shader) and
/// [`fragment_shader`](Self::fragment_shader) point to the same embedded WGSL
/// source so vertex UV_1 passthrough and weathering fragment logic are compiled
/// from a single file.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::{
///     BuildingWeatheringExtension, BuildingWeatheringUniform,
/// };
/// use bevy::math::Vec4;
///
/// let ext = BuildingWeatheringExtension::default();
/// assert_eq!(ext.uniform.wall_tint, Vec4::ONE);
/// ```
#[derive(Clone, Asset, TypePath, AsBindGroup, Default)]
pub struct BuildingWeatheringExtension {
    /// Weathering parameters uploaded to `@group(2) @binding(100)`.
    #[uniform(100)]
    pub uniform: BuildingWeatheringUniform,
}

impl MaterialExtension for BuildingWeatheringExtension {
    /// Vertex stage: passes UV_1 (height-above-ground) through to the fragment.
    fn vertex_shader() -> ShaderRef {
        BUILDING_WEATHERING_SHADER_HANDLE.into()
    }

    /// Fragment stage: applies weathering blending, snow, AO, tint, and Lambert lighting.
    fn fragment_shader() -> ShaderRef {
        BUILDING_WEATHERING_SHADER_HANDLE.into()
    }
}

/// Fully-featured building material: `StandardMaterial` extended with procedural
/// weathering and snow/dust accumulation.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::{
///     BuildingWeatheringExtension, BuildingWeatheringMaterial,
/// };
/// use bevy::pbr::StandardMaterial;
/// use bevy::pbr::ExtendedMaterial;
///
/// let mat: BuildingWeatheringMaterial = ExtendedMaterial {
///     base: StandardMaterial::default(),
///     extension: BuildingWeatheringExtension::default(),
/// };
/// assert_eq!(mat.extension.uniform.wall_tint, bevy::math::Vec4::ONE);
/// ```
pub type BuildingWeatheringMaterial =
    ExtendedMaterial<StandardMaterial, BuildingWeatheringExtension>;

// ── Window glow component ─────────────────────────────────────────────────────

/// Tags a window glazing mesh entity so its emissive can be updated per [`TimeOfDay`].
///
/// The [`update_building_window_glow_system`] queries all entities with this
/// component and adjusts their `StandardMaterial.emissive` colour each frame.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::BuildingWindowMarker;
///
/// let marker = BuildingWindowMarker { map_id: 1 };
/// assert_eq!(marker.map_id, 1);
/// ```
#[derive(Component, Debug, Clone)]
pub struct BuildingWindowMarker {
    /// Map this window belongs to (for cleanup on map unload).
    pub map_id: crate::MapId,
}

// ── Window glow system ────────────────────────────────────────────────────────

/// Updates window glazing emissive colour based on the current time of day.
///
/// Windows emit a warm amber glow (`LinearRgba::new(1.0, 0.65, 0.2, 1.0)`)
/// during [`TimeOfDay::Evening`], [`TimeOfDay::Night`], and [`TimeOfDay::Dusk`];
/// they appear as dark glass at all other times.
///
/// The system is intentionally lenient: absent [`GlobalState`] or
/// [`Assets<StandardMaterial>`] (e.g. in headless tests) cause an early return
/// rather than a panic.
///
/// # Examples
///
/// ```
/// // System is registered automatically by BuildingMaterialPlugin.
/// use antares::game::systems::building_weathering::update_building_window_glow_system;
/// ```
pub fn update_building_window_glow_system(
    global_state: Option<Res<crate::game::resources::GlobalState>>,
    query: Query<(&BuildingWindowMarker, &MeshMaterial3d<StandardMaterial>)>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(state) = global_state else {
        return;
    };
    let Some(mut mats) = materials else {
        return;
    };

    use crate::domain::types::TimeOfDay;
    let time_of_day = state.0.time_of_day();

    // Warm amber glow during Evening/Night/Dusk; dark glass otherwise.
    let (emissive, emissive_exposure_weight): (LinearRgba, f32) = match time_of_day {
        TimeOfDay::Evening | TimeOfDay::Night | TimeOfDay::Dusk => {
            (LinearRgba::new(1.0, 0.65, 0.2, 1.0), 1.0)
        }
        _ => (LinearRgba::BLACK, 0.0),
    };

    for (_marker, mat_handle) in query.iter() {
        if let Some(mut mat) = mats.get_mut(mat_handle.id()) {
            mat.emissive = emissive;
            mat.emissive_exposure_weight = emissive_exposure_weight;
        }
    }
}

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Registers the building weathering shader, material asset type, and window
/// glow system with the Bevy [`App`].
///
/// Add this plugin before the render world starts so the shader is available
/// when the material pipeline is first compiled.
///
/// # Examples
///
/// ```
/// use antares::game::systems::building_weathering::BuildingMaterialPlugin;
/// use bevy::prelude::App;
///
/// // Typically added in the main app builder alongside other render plugins.
/// // let mut app = App::new();
/// // app.add_plugins(BuildingMaterialPlugin);
/// ```
pub struct BuildingMaterialPlugin;

impl Plugin for BuildingMaterialPlugin {
    fn build(&self, app: &mut App) {
        // Ensure Assets<Shader> exists without overwriting pre-loaded shaders.
        super::map::ensure_asset_registered::<Shader>(app);
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            register_building_weathering_shader(&mut shaders);
        }

        // Ensure Assets<BuildingWeatheringMaterial> exists before MaterialPlugin
        // runs (guards headless test environments where MaterialPlugin may not
        // fully initialise the asset storage).
        super::map::ensure_asset_registered::<BuildingWeatheringMaterial>(app);
        app.add_plugins(bevy::pbr::MaterialPlugin::<BuildingWeatheringMaterial>::default());

        // Drive window emissive glow per time of day.
        app.add_systems(Update, update_building_window_glow_system);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the uniform struct is exactly 48 bytes and that the WGSL source
    /// references the required symbols expected by the shader test assertions.
    #[test]
    fn test_building_weathering_uniform_size_and_wgsl_imports_wind_common() {
        assert_eq!(std::mem::size_of::<BuildingWeatheringUniform>(), 48);
        let src = include_str!("../../../assets/shaders/building_weathering.wgsl");
        assert!(
            src.contains("antares::wind_common"),
            "shader must import wind_common"
        );
        assert!(
            src.contains("wind_hash21"),
            "shader must use wind_hash21 for noise variation"
        );
        assert!(
            src.contains("BuildingWeatheringUniform"),
            "shader must define uniform struct"
        );
    }

    #[test]
    fn test_building_weathering_uniform_default_values() {
        let u = BuildingWeatheringUniform::default();
        // Mossy green-grey: low R, slightly higher G, low B.
        assert!((u.ground_weathering_color.x - 0.18).abs() < 1e-6, "R");
        assert!((u.ground_weathering_color.y - 0.22).abs() < 1e-6, "G");
        assert!((u.ground_weathering_color.z - 0.12).abs() < 1e-6, "B");
        // 60 % weathering strength, 0.65 m height band, no snow.
        assert!((u.weather_params.x - 0.6).abs() < 1e-6, "strength");
        assert!((u.weather_params.y - 0.65).abs() < 1e-6, "height_m");
        assert!((u.weather_params.z - 0.0).abs() < 1e-6, "snow_coverage");
        // Wall tint defaults to no-op white.
        assert_eq!(u.wall_tint, Vec4::ONE);
    }

    #[test]
    fn test_building_weathering_shader_handle_is_stable() {
        // The same UUID must be used in the WGSL source comment and the Rust handle.
        let src = include_str!("../../../assets/shaders/building_weathering.wgsl");
        assert!(
            src.contains("b719e4a2-82c6-4f31-a905-6d38f2c4e830"),
            "WGSL source must document the UUID that matches BUILDING_WEATHERING_SHADER_HANDLE"
        );
    }

    #[test]
    fn test_register_building_weathering_shader_is_idempotent() {
        let mut shaders = Assets::<Shader>::default();
        register_building_weathering_shader(&mut shaders);
        register_building_weathering_shader(&mut shaders);
        assert!(
            shaders.get(&BUILDING_WEATHERING_SHADER_HANDLE).is_some(),
            "shader must be present after registration"
        );
    }
}
