# Antares Turn-Based RPG Architecture Document

## Inspired by Might and Magic 1: The Inner Sanctum

### 1. Executive Summary

This document outlines the current architecture of Antares, a classic turn-based RPG
built in Rust, inspired by Might and Magic 1. The game features party-based
exploration, turn-based combat, character progression, and dungeon crawling in a
tile-based world with a comprehensive content creation SDK.

**Current Status**: The architecture has evolved beyond initial design to include
Bevy ECS integration for rendering, a complete SDK for content creation, and
advanced systems for dialogue, campaigns, and character definitions.

---

### 2. Core Design Principles

- **Separation of Concerns**: Clear boundaries between domain logic, application
  state, rendering, and SDK tools
- **Data-Driven Design**: Game content defined in external RON files with campaign override support
- **Entity-Component Pattern**: Flexible character and monster representation using Bevy ECS
- **Deterministic Gameplay**: Pure functions for game logic, making save/load
  trivial
- **Rust Best Practices**: Ownership, borrowing, and type safety for robustness
- **Modular Architecture**: Layered design with domain, application, game, and SDK layers
- **Content Creation First**: Comprehensive SDK for creating and validating game content

---

### 3. System Architecture

#### 3.1 High-Level Architecture

```text
┌─────────────────────────────────────────────────────────┐
│                    Game Application                     │
│                    (Bevy ECS)                        │
├─────────────────────────────────────────────────────────┤
│  Input Systems  │  Rendering  │  Audio   │  UI Systems │
└────────┬─────────────┬─────────────┬─────────────┬──────┘
         │             │             │             │
    ┌────▼─────────────▼─────────────▼─────────────▼────┐
    │              Application Layer                     │
    │          (Game State Management)                   │
    └────┬─────────────┬─────────────┬─────────────┬────┘
         │             │             │             │
    ┌────▼────┐   ┌────▼────┐   ┌────▼────┐   ┌────▼────┐
    │  World  │   │  Party  │   │  Combat  │   │ Dialogue│
    │ Manager │   │ Manager │   │ System  │   │ System  │
    └────┬────┘   └────┬────┘   └────┬────┘   └────┬────┘
         │             │             │             │
    ┌────▼─────────────▼─────────────▼─────────────▼────┐
    │                Domain Layer                        │
    │   Character │ Items │ Spells │ Magic │ World     │
    │   Systems   │       │       │       │ Systems   │
    └─────────────────────────────────────────────────────┘
         │
    ┌────▼─────────────────────────────────────────────────┐
    │                SDK Layer                            │
    │  Content Editors │ Validation │ Campaign Tools    │
    └───────────────────────────────────────────────────────┘
```

#### 3.2 Module Structure

```text
src/
├── lib.rs                       # Library root (`application`, `domain`, `game`, `sdk`)
├── application/                 # GameState, mode transitions, save/menu/inventory state
│   ├── mod.rs
│   ├── dialogue.rs
│   ├── inventory_state.rs
│   ├── menu.rs
│   ├── quests.rs
│   ├── resources.rs
│   └── save_game.rs
├── domain/                      # Core game logic and data structures
│   ├── mod.rs
│   ├── campaign.rs
│   ├── campaign_loader.rs
│   ├── character.rs
│   ├── character_definition.rs
│   ├── classes.rs
│   ├── combat/
│   ├── conditions.rs
│   ├── database_common.rs       # `impl_ron_database!` macro shared by all domain databases
│   ├── dialogue.rs
│   ├── inventory.rs
│   ├── items/
│   ├── levels.rs                # `LevelDatabase`, `ClassLevelThresholds` — per-class XP tables
│   ├── magic/
│   ├── party_manager.rs
│   ├── proficiency.rs
│   ├── progression.rs
│   ├── quest.rs
│   ├── races.rs
│   ├── resources.rs
│   ├── skill_checks.rs          # `SkillCheckDifficulty`, `SkillCheckRequest`, `SkillCheckResult`, `skill_check_for_character`, `evaluate_party_skill_scope`
│   ├── skill_resolver.rs        # `SkillResolver`, `SkillResolverContext` — effective rank computation
│   ├── skills.rs                # `SkillId`, `SkillRank`, `SkillError`, `SkillCategory`, `SkillScalingMode`, `SkillGrantSource`, `PartySkillScope`, `SkillGrant`, `CharacterSkillRanks`, `SkillBreakdownEntry`, `SkillBreakdown`, `SkillDefinition`, `SkillDatabase`, `rank_for_level`, `rank_for_level_with_bonus`, `validate_skill_id`, `validate_skill_rank`
│   ├── transactions.rs
│   ├── types.rs
│   ├── validation.rs            # `ValidationError` — unified domain validation error type
│   ├── visual/
│   └── world/
│       ├── landscape.rs         # `LandscapeDefinition`, placements, validation, mesh registry wrapper
│       └── wind.rs              # `CampaignWindConfig`, `WindSystemKind` — per-campaign wind settings
├── game/                        # Bevy ECS integration (components/systems/resources)
│   ├── mod.rs
│   ├── components/
│   │   └── terrain.rs           # `TerrainChunk` component tagging 16x16 subdivided terrain chunks
│   ├── resources/
│   │   └── wind_config.rs       # `WindConfig` Bevy resource wrapping `CampaignWindConfig`
│   └── systems/                # combat, map, camera, menu, inventory_ui, inn_ui, sky, skill_training, etc.
│       ├── sky.rs              # SkyPlugin: updates ClearColor per frame from SkyConfig + TimeOfDay
│       ├── advanced_grass.rs   # Blade geometry, wind extension material, GPU instance batching
│       ├── grass_instancing.rs # GPU instancing pipeline: GrassInstancedPipeline, DrawGrassInstanced, GrassRenderMode
│       ├── terrain_height.rs   # `TerrainHeightField` heightfield synthesis, sampling, and clamped surface tilt
│       ├── terrain_chunks.rs   # `build_terrain_chunk_mesh`, `build_water_chunk_mesh` (16x16 chunks)
│       ├── terrain_splat_material.rs # `TerrainSplatMaterial` GPU splatting, triplanar cliffs, stochastic de-tiling
│       └── water_material.rs   # `WaterMaterial` animated dual-wave normal ripples, Fresnel, shoreline foam
├── sdk/                         # Library SDK: loading, validation, packaging, templates
│   ├── mod.rs
│   ├── cache.rs
│   ├── campaign_loader.rs
│   ├── campaign_packager.rs
│   ├── creature_validation.rs
│   ├── database.rs
│   ├── dialogue_editor.rs
│   ├── game_config.rs
│   ├── map_editor.rs
│   ├── name_generator.rs
│   ├── normal_map.rs           # Sobel tangent-space normal + variance-roughness RGBA8 generator
│   ├── quest_editor.rs
│   ├── serialization.rs
│   ├── templates.rs
│   ├── tool_config.rs
│   └── validation.rs
└── bin/                         # CLI binaries
    ├── antares.rs               # The game binary
    ├── antares_sdk.rs           # Unified SDK tool (names, class, race, item, map, campaign, textures)
    ├── generate_normal_map.rs   # Sobel normal+roughness PNG generator CLI
    └── glb_migrate.rs           # Batch GLB migration tool for campaign mesh registries

sdk/campaign_builder/            # Separate workspace member (eframe/egui GUI SDK)
├── Cargo.toml
└── src/
    ├── lib.rs                   # CampaignBuilderApp and editor tabs
    ├── main.rs                  # `campaign-builder` entrypoint
    └── ...                      # assets/maps/items/classes/races/etc. editor modules
```

Runtime campaign content that affects gameplay (`items`, `spells`, `classes`,
`races`, `dialogues`, `NPCs`, `skills`, landscape definitions, authored landscape
placements, and related databases) is loaded through the SDK `ContentDatabase`
path used by `GameState::new_game`. The legacy `src/domain/campaign_loader.rs`
`GameData` type is limited to visual/runtime asset support such as creature
visuals, item meshes, furniture, landscape mesh registries, and level tables; do
not treat it as the authoritative gameplay-content database for skills.

#### 3.3 Layer Architecture Details

**Domain Layer** (`src/domain/`)
_Purpose_: Pure game logic and data structures, independent of infrastructure concerns

- **Character System**: Complete character management with AttributePair pattern for stats
- **Item System**: Comprehensive item types with proficiency-based restrictions
- **Magic System**: Dual spell schools (Cleric/Sorcerer) with contextual casting
- **Combat System**: Turn-based combat engine with positioning and status effects
- **World System**: Map management with events, NPCs, and location tracking
- **Dialogue System**: Node-based dialogue trees with conditional logic
- **Resource Systems**: Party-wide resource management (gold, gems, food, light)

**Application Layer** (`src/application/`)
_Purpose_: Game state management and orchestration between systems

- **GameState**: Main game state container with mode transitions
- **Campaign Loading**: Campaign system with content override support
- **Active Spells**: Party-wide spell effect tracking and duration management
- **Party Management**: Roster vs party operations with character location tracking

**Game Layer** (`src/game/`)
_Purpose_: Bevy ECS components and systems for rendering and interaction

- **Components**: Bevy components for dialogue and game entities
- **Systems**: Audio, camera, dialogue visualization, UI rendering
- **Resources**: Bevy resources for managing game state in ECS world
  - `WindConfig` — wraps the campaign's `CampaignWindConfig`; inserted at map
    load time; drives grass wind shader parameters

**SDK Layer** (`src/sdk/`)
_Purpose_: Content creation, validation, and development tools

- **Content Database**: Unified loading and caching of all game content
- **Validation System**: Cross-reference validation for data integrity
- **Editor Tools**: Complete set of content editors (items, classes, races, maps, quests, dialogue)
- **Campaign Tools**: Campaign packaging, loading, and metadata management
- **Campaign Builder UI Pattern**: `sdk/campaign_builder/src/ui_helpers.rs` defines
  `MetadataBadge`, `StandardListItemConfig`, and `show_standard_list_item` for
  consistent left-panel list rendering and context-menu action handling across
  all Campaign Builder editors

#### 3.4 Key Architectural Patterns

**Bevy ECS Integration**

- Domain logic remains pure functions, separate from ECS
- Game layer provides Bevy component wrappers for domain types
- Systems handle rendering, input, and audio while domain handles game logic
- Clean separation prevents game logic from depending on rendering concerns

**Campaign System**

- Base game data in `data/` directory (items, spells, monsters, etc.)
- Campaigns can override any data file with campaign-specific versions
- Campaign metadata includes configuration and starting conditions
- Support for multiple simultaneous campaigns with different content

**Content Creation SDK**

- All game content defined in RON format for easy editing
- Comprehensive validation tools prevent data corruption
- Editor tools for all major content types
- Template system for rapid content creation

---

### 4. Core Data Structures

#### 4.1 Game State

```rust
pub struct GameState {
    pub campaign: Option<Campaign>,
    pub world: World,
    pub roster: Roster,
    pub party: Party,
    pub active_spells: ActiveSpells,
    pub config: GameConfig,
    pub mode: GameMode,
    pub time: GameTime,
    pub quests: QuestLog,
    pub encountered_characters: HashSet<String>,
    pub npc_runtime: NpcRuntimeStore,
}

pub enum GameMode {
    Exploration,
    Combat(CombatState),
    Inventory(InventoryState),
    Menu(MenuState),
    Dialogue(DialogueState),
    InnManagement(InnManagementState),
}
```

#### 4.2 World

Landscape data is a first-class world concept for static environmental decoration.
`LandscapeDefinition` entries are reusable campaign assets for trees, shrubs,
brush, rocks, ground cover, ruins, and similar non-interactable props.
`LandscapePlacement` entries live directly on a `Map` so multiple decorative
props can share one tile without overloading `TileVisualMetadata` or
`MapEvent`.

Furniture remains the domain for interactable or structure-like content:
chests, doors, chairs, tables, torches, containers, and authored objects that
participate in gameplay, inspection, or object interaction. Landscape remains
static environmental decoration, usually outdoor, usually non-interactable, and
often placed many times per map: trees, shrubs, brush, rocks, grass clumps,
ground cover, and decorative ruin fragments. If an object is a door, container,
seat, inspectable structure, or gameplay object, model it as furniture; if it is
ambient scenery, model it as landscape.

Landscape definitions and placements live in `src/domain/world/landscape.rs`
and are re-exported from `src/domain/world/mod.rs`. `LandscapeId` identifies
campaign-local reusable definitions loaded from `data/landscape.ron`; authored
IDs are allocated from `1..=u32::MAX`, with `0` reserved as an unassigned or
invalid sentinel. `LandscapeMeshId` identifies imported landscape mesh registry
entries loaded from `data/landscape_mesh_registry.ron`; SDK/importer-created
mesh IDs are allocated from `11000..=u32::MAX` so they remain distinct from
creature and furniture visual IDs.

Landscape mesh assets intentionally reuse the existing creature-style
`CreatureDefinition` / `MeshDefinition` RON shape through a small
`LandscapeMeshDatabase` domain wrapper. This phase does not introduce a
separate `LandscapeMeshDefinition` type; the wrapper keeps landscape file paths,
ID aliases, and validation separate while preserving the shared mesh conversion
pipeline. If `mesh_id` is absent, runtime systems may use category markers or
terrain-tied procedural fallback behavior. A persisted species-specific fallback
field is intentionally not part of the current architecture.

```rust
pub struct World {
    pub maps: BTreeMap<MapId, Map>,
    pub current_map: MapId,
    pub party_position: Position,
    pub party_facing: Direction,
}

pub struct SkyConfig {
    pub day_sky_color: [f32; 4],       // default: [0.53, 0.81, 0.98, 1.0]
    pub dusk_dawn_sky_color: [f32; 4], // default: [0.98, 0.60, 0.20, 1.0]
    pub night_sky_color: [f32; 4],     // default: [0.02, 0.02, 0.08, 1.0]
    pub sun_count: u8,                 // default: 1
    pub sun_color: [f32; 4],           // default: [1.0, 0.95, 0.80, 1.0]
    pub sun_size: f32,                 // default: 1.0
    pub star_count: u32,               // default: 2000
    pub star_density: f32,             // default: 0.5
    pub cloud_coverage: f32,           // default: 0.3
    pub cloud_color: [f32; 4],         // default: [0.9, 0.9, 0.9, 0.8]
    pub cloud_density: f32,            // default: 0.5
    pub cloud_speed: f32,              // default: 1.0
}

pub enum LandscapeCategory {
    Tree,
    Shrub,
    Brush,
    Rock,
    Grass,
    GroundCover,
    Ruin,
    Custom,
}

pub struct LandscapeFlags {
    pub blocking: bool,
}

pub struct LandscapeDefinition {
    pub id: LandscapeId,
    pub name: String,
    pub category: LandscapeCategory,
    pub default_scale: f32,
    pub color_tint: Option<[f32; 3]>,
    pub flags: LandscapeFlags,
    pub icon: Option<String>,
    pub tags: Vec<String>,
    pub mesh_id: Option<LandscapeMeshId>,
    pub description: Option<String>,
}

pub struct LandscapePlacement {
    pub landscape_id: LandscapeId,
    pub position: Position,
    /// Optional X/Z sub-tile offset from tile center in world units.
    pub offset: Option<[f32; 2]>,
    /// Optional vertical offset from the ground plane.
    pub y_offset: Option<f32>,
    /// Optional Y-axis rotation in degrees.
    pub rotation_y: Option<f32>,
    /// Optional scale override; absent uses `LandscapeDefinition::default_scale`.
    pub scale: Option<f32>,
    /// Optional RGB tint override applied multiplicatively.
    pub color_tint: Option<[f32; 3]>,
    /// Optional blocking override; absent uses `LandscapeDefinition::flags`.
    pub blocking: Option<bool>,
}

pub struct LandscapeDatabase {
    /// Definitions loaded from `data/landscape.ron`, indexed by `LandscapeId`.
    /// Validates duplicate IDs, definition-to-mesh references, and placement
    /// references/bounds when campaign or map validation supplies map context.
    items: HashMap<LandscapeId, LandscapeDefinition>,
}

pub struct LandscapeMeshDatabase {
    /// Registry loaded from `data/landscape_mesh_registry.ron` using the shared
    /// `CreatureDefinition` / `MeshDefinition` visual asset format.
    ///
    /// Each entry may be one of two forms:
    /// - **Inline mesh**: `meshes` is non-empty, `glb_path` is `None`. Runtime uses
    ///   `mesh_definition_to_bevy()` to build `Mesh3d` / `MeshMaterial3d` components.
    /// - **GLB-backed**: `glb_path` is `Some("assets/meshes/…/foo.glb")`, `meshes` is
    ///   empty. Runtime uses `GlbHandleCache` + Bevy GLTF loader to spawn a `SceneRoot`
    ///   with fragment key `#SceneN` (where N = `glb_scene_index`, default 0).
    ///
    /// `validate()` accepts either form; a `CreatureDefinition` with both
    /// `glb_path: Some(…)` and non-empty `meshes` is rejected as an error.
    /// Validates texture paths relative to the active campaign root for inline entries.
    inner: CreatureDatabase,
}

pub struct Map {
    pub id: MapId,
    pub width: u32,
    pub height: u32,
    pub name: String,
    pub description: String,
    pub tiles: Vec<Tile>,
    pub events: BTreeMap<Position, MapEvent>,
    pub encounter_table: Option<EncounterTable>,
    pub allow_random_encounters: bool,
    pub npc_placements: Vec<NpcPlacement>,
    /// Authored static decoration placements. Missing map RON defaults to an
    /// empty vector, and empty vectors are skipped during serialization.
    pub landscape_placements: Vec<LandscapePlacement>,
    pub dropped_items: Vec<DroppedItem>,
    pub lock_states: HashMap<String, LockState>,
    /// Enables sky rendering and outdoor light behavior when true.
    pub is_outdoor: bool,
    /// Only consulted when `is_outdoor` is true; indoor maps ignore sky config.
    pub sky: Option<SkyConfig>,
}

pub struct Tile {
    /// Numeric terrain identifier; looked up in `TerrainDatabase` at runtime.
    /// Built-in IDs 13000–13011; campaign custom IDs start at 13100.
    pub terrain: TerrainId,
    pub wall_type: WallType,  // None, Normal, Door, Torch
    pub blocked: bool,
    pub is_special: bool,
    pub is_dark: bool,
    pub visited: bool,
    pub x: i32,
    pub y: i32,
    /// Optional visual rendering metadata (dimensions, color, vegetation, etc.)
    /// All fields default to None; runtime uses terrain/wall-type-specific defaults.
    pub visual: TileVisualMetadata,
}

pub enum WallType {
    None,
    Normal,
    Door,
    Torch,
}

pub struct GrassBladeConfig {
    pub length: f32,           // blade length multiplier (0.5–2.0, default 1.0)
    pub width: f32,            // blade width multiplier  (0.5–2.0, default 1.0)
    pub tilt: f32,             // tilt angle in radians   (0.0–0.5,  default 0.3)
    pub curve: f32,            // curvature amount        (0.0–1.0,  default 0.3)
    pub color_variation: f32,  // color variation         (0.0–1.0,  default 0.2)
}
```

#### 4.2.1 Tile Visual Metadata

`TileVisualMetadata` stores per-tile visual overrides and terrain-specific parameters.
All fields are `Option`; when `None` the runtime falls back to terrain/wall-type defaults.
The visual metadata is authored through the Campaign Builder Map Editor inspector and
stored in map RON files. Terrain-driven vegetation (`.glb` trees and shrubs, procedural grass, and rocks) is spawned at runtime
based on `TerrainId` / `TerrainDefinition` (Forest ID 13007 -> `.glb` trees/shrubs, Grass ID 13001 -> procedural grass, Mountain ID 13008 -> procedural rocks) and
optionally refined by the metadata fields below.

```rust
pub struct TileVisualMetadata {
    // ── Visual geometry ──────────────────────────────────────────────────────
    pub height: Option<f32>,        // Y-axis feature height (wall=2.5, tree=2.2, mountain=3.0)
    pub width_x: Option<f32>,       // X-axis width override (default 1.0)
    pub width_z: Option<f32>,       // Z-axis depth override (default 1.0)
    pub scale: Option<f32>,         // Uniform scale multiplier (default 1.0)
    pub y_offset: Option<f32>,      // Vertical offset from ground (default 0.0)
    pub rotation_y: Option<f32>,    // Y-axis rotation in degrees (default 0.0)
    pub color_tint: Option<(f32, f32, f32)>, // RGB multiplicative tint

    // ── Sprite system ─────────────────────────────────────────────────────────
    pub sprite: Option<SpriteReference>,
    pub sprite_layers: Vec<LayeredSprite>,
    pub sprite_rule: Option<SpriteSelectionRule>,

    // ── Terrain-specific vegetation / geology ─────────────────────────────────
    pub grass_density: Option<GrassDensity>,         // Forest / Grass tiles
    pub tree_type: Option<TreeType>,                 // Forest tiles (Oak, Pine, Dead, Palm, Willow, Birch, Shrub)
    pub rock_variant: Option<RockVariant>,           // Mountain tiles (Smooth, Jagged, Layered, Crystal)
    pub water_flow_direction: Option<WaterFlowDirection>, // Water / Swamp tiles
    pub foliage_density: Option<f32>,                // 0.0–2.0 canopy/understory multiplier
    pub snow_coverage: Option<f32>,                  // 0.0–1.0 snow overlay fraction
    pub grass_blade_config: Option<GrassBladeConfig>,// custom blade geometry
}

pub enum GrassDensity   { None, Low, Medium, High, VeryHigh }
pub enum TreeType       { Oak, Pine, Dead, Palm, Willow, Birch, Shrub }
pub enum RockVariant    { Smooth, Jagged, Layered, Crystal }
pub enum WaterFlowDirection { Still, North, South, East, West }
```

#### 4.2.2 Wind Configuration

`CampaignWindConfig` is loaded from `data/wind.ron` in the active campaign
directory. A missing file silently defaults to `wind_system: None`.

```rust
/// Selects the grass wind animation algorithm.
pub enum WindSystemKind {
    None,    // stationary — no GPU work per frame
    Sine,    // world-coherent sinusoidal sway
    Perlin,  // spatially varying noise-driven gusts
}

/// Per-campaign wind configuration (domain::world::wind).
pub struct CampaignWindConfig {
    pub wind_system:    WindSystemKind,  // default: None
    pub strength:       f32,             // default: 0.04  (world-unit sway amplitude)
    pub frequency:      f32,             // default: 0.65  (cycles per second)
    pub direction:      [f32; 2],        // default: [1.0, 0.0] (normalised XZ)
    pub perlin_scale:   f32,             // default: 100.0 (Perlin only)
    pub perlin_octaves: u32,             // default: 4     (Perlin only, 1–8)
    pub perlin_seed:    u32,             // default: 0     (Perlin only)
}
```

At the game layer, `WindConfig(CampaignWindConfig)` is a Bevy `Resource`
inserted by the campaign loading system so rendering systems can access wind
parameters without traversing `GameState`.

**Inspector terrain-type editing**: the Campaign Builder Map Editor inspector exposes
the tile `terrain` field as an editable `ComboBox` populated from the loaded
`TerrainDatabase` (all built-in `TerrainId` values plus any campaign-defined terrain).
Changing terrain type updates `blocked` automatically (Mountain ID 13008 and Water ID 13002 → blocked),
clears stale terrain-specific visual metadata, and is fully undo/redo-able via `set_tile`.
This is the canonical way to remove terrain-driven forest trees: change the terrain to any non-Forest
ID directly from the inspector.

#### 4.3 Character

> **Note:** For comprehensive stat range documentation, see [stat_ranges.md](stat_ranges.md).

```rust
/// Type alias for race identifiers (data-driven)
pub type RaceId = String;

/// Type alias for class identifiers (data-driven)
pub type ClassId = String;

/// Represents a single character (party member or roster character)
///
/// Characters use data-driven race_id and class_id for lookups in
/// RaceDatabase and ClassDatabase respectively. This allows custom
/// races and classes to be defined in RON data files without code changes.
pub struct Character {
    pub name: String,
    pub race_id: RaceId,                // Data-driven race identifier (e.g., "human", "elf")
    pub class_id: ClassId,              // Data-driven class identifier (e.g., "knight", "sorcerer")
    pub sex: Sex,
    pub alignment: Alignment,           // Current alignment
    pub alignment_initial: Alignment,   // Starting alignment (for tracking changes)
    pub level: u32,
    pub experience: u64,
    pub age: u16,                       // Age in years (starts at 18)
    pub age_days: u32,                  // Day counter for aging
    pub stats: Stats,
    pub hp: AttributePair16,            // Hit points (current/base)
    pub sp: AttributePair16,            // Spell points (current/base)
    pub ac: AttributePair,              // Armor class (higher is better, 0-30 range)
    pub spell_level: AttributePair,     // Max spell level castable
    pub inventory: Inventory,           // Backpack items (max 6)
    pub equipment: Equipment,           // Equipped items (max 6)
    pub spells: SpellBook,              // Known spells
    pub conditions: Condition,          // Active status conditions (bitflags)
    pub active_conditions: Vec<ActiveCondition>, // Data-driven conditions
    pub timed_stat_boosts: Vec<TimedStatBoost>,  // Active consumable attribute boosts (reversed when expired)
    pub resistances: Resistances,       // Damage resistances
    pub quest_flags: QuestFlags,        // Per-character quest/event tracking
    pub portrait_id: String,            // Portrait/avatar ID (string key/path stem)
    pub worthiness: u8,                 // Special quest attribute
    pub gold: u32,                      // Individual gold (0-max)
    pub gems: u32,                      // Individual gems (0-max)
    /// Persistent NPC-trained skill ranks. Auto-derived ranks (class/race/level)
    /// are computed on demand by SkillResolver and are NOT stored here.
    pub skill_ranks: CharacterSkillRanks,
    // Note: food is a party-level resource (Party::food), not stored per-character.
}

/// Core pattern: base value + current temporary value for buffs/debuffs
/// When saving, save base. When loading, restore current = base.
///
/// Valid ranges for u8 AttributePair:
/// - Primary attributes: 3-255 (ATTRIBUTE_MIN to ATTRIBUTE_MAX)
/// - AC: 0-30 (AC_MIN to AC_MAX)
/// - Resistances: 0-100 (percentage)
pub struct AttributePair {
    pub base: u8,      // Permanent value
    pub current: u8,   // Temporary value (includes buffs/debuffs)
}

impl AttributePair {
    /// Reset temporary value to base value
    pub fn reset(&mut self) {
        self.current = self.base;
    }

    /// Apply a temporary modifier (positive or negative)
    pub fn modify(&mut self, amount: i16) {
        self.current = self.current.saturating_add_signed(amount as i8);
    }
}

/// AttributePair for 16-bit values (HP, SP)
///
/// Valid ranges:
/// - HP: 0-9999 (HP_SP_MIN to HP_SP_MAX)
/// - SP: 0-9999 (HP_SP_MIN to HP_SP_MAX)
pub struct AttributePair16 {
    pub base: u16,     // Permanent value
    pub current: u16,  // Temporary value
}

impl AttributePair16 {
    pub fn reset(&mut self) {
        self.current = self.base;
    }
}

// ===== Stat Range Constants =====
//
// These constants define valid ranges for character statistics.
// See docs/reference/stat_ranges.md for detailed documentation.

pub const ATTRIBUTE_MIN: u8 = 3;      // Minimum primary attribute value
pub const ATTRIBUTE_MAX: u8 = 255;    // Maximum primary attribute value
pub const ATTRIBUTE_DEFAULT: u8 = 10; // Default starting attribute value

pub const HP_SP_MIN: u16 = 0;         // Minimum HP/SP value
pub const HP_SP_MAX: u16 = 9999;      // Maximum HP/SP value

pub const AC_MIN: u8 = 0;             // Minimum Armor Class
pub const AC_MAX: u8 = 30;            // Maximum Armor Class
pub const AC_DEFAULT: u8 = 10;        // Default unarmored AC

pub const LEVEL_MIN: u32 = 1;         // Minimum character level
pub const LEVEL_MAX: u32 = 200;       // Maximum character level

pub const SPELL_LEVEL_MIN: u8 = 1;    // Minimum spell level
pub const SPELL_LEVEL_MAX: u8 = 7;    // Maximum spell level

pub const AGE_MIN: u16 = 18;          // Minimum character age
pub const AGE_MAX: u16 = 200;         // Maximum character age

pub const FOOD_MIN: u8 = 0;           // Minimum food units
pub const FOOD_MAX: u8 = 40;          // Maximum food units
pub const FOOD_DEFAULT: u8 = 10;      // Default starting food

pub const RESISTANCE_MIN: u8 = 0;     // Minimum resistance (0%)
pub const RESISTANCE_MAX: u8 = 100;   // Maximum resistance (100%)

pub const PARTY_MAX_SIZE: usize = 6;      // Maximum party members
pub const ROSTER_MAX_SIZE: usize = 18;    // Maximum roster characters
pub const INVENTORY_MAX_SLOTS: usize = 6; // Inventory slots per character
pub const EQUIPMENT_MAX_SLOTS: usize = 6; // Equipment slots per character

pub const ATTRIBUTE_MODIFIER_MIN: i16 = -255; // Min modifier for effects
pub const ATTRIBUTE_MODIFIER_MAX: i16 = 255;  // Max modifier for effects

/// Primary character attributes
pub struct Stats {
    pub might: AttributePair,        // Physical strength, melee damage
    pub intellect: AttributePair,    // Magical power, spell effectiveness
    pub personality: AttributePair,  // Charisma, social interactions
    pub endurance: AttributePair,    // Constitution, HP calculation
    pub speed: AttributePair,        // Initiative, dodging, turn order
    pub accuracy: AttributePair,     // Hit chance, ranged attacks
    pub luck: AttributePair,         // Critical hits, random events, loot
}

/// Resistances to various damage types and effects
pub struct Resistances {
    pub magic: AttributePair,        // Generic magic resistance
    pub fire: AttributePair,         // Fire damage reduction
    pub cold: AttributePair,         // Cold damage reduction
    pub electricity: AttributePair,  // Lightning damage reduction
    pub acid: AttributePair,         // Acid damage reduction
    pub fear: AttributePair,         // Fear effect resistance
    pub poison: AttributePair,       // Poison resistance
    pub psychic: AttributePair,      // Mental attack resistance
}

/// Active party (max 6 characters)
pub struct Party {
    pub members: Vec<Character>,           // 0-6 active characters
    pub gold: u32,                         // Party gold (can be pooled)
    pub gems: u32,                         // Party gems (can be pooled)
    pub food: u32,                         // Party food supply (deprecated - use character food)
    pub position_index: [bool; 6],         // Combat: which positions can attack
    pub light_units: u8,                   // Available light units for dark areas
}

/// Character roster (character pool)
pub struct Roster {
    pub characters: Vec<Character>,              // Up to 18 characters total
    pub character_locations: Vec<CharacterLocation>, // Where each character's location is stored (InParty, AtInn(InnkeeperId), OnMap(MapId))
}

/// Character location tracking used by roster and party management:
///
/// - `InParty` — Character is in the active adventuring party
/// - `AtInn(InnkeeperId)` — Character is stored at the named innkeeper's inn (InnkeeperId is the NPC id string)
/// - `OnMap(MapId)` — Character is placed on a specific map for recruitment encounters
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CharacterLocation {
    /// Character is in the active party
    InParty,

    /// Character is stored at a specific innkeeper's inn
    AtInn(InnkeeperId),

    /// Character is available on a specific map (for recruitment encounters)
    OnMap(MapId),
}

/// Party-wide active spell effects (separate from character conditions)
/// Each field represents duration remaining (0 = not active)
pub struct ActiveSpells {
    pub fear_protection: u8,      // Resistance to fear effects
    pub cold_protection: u8,      // Cold damage reduction
    pub fire_protection: u8,      // Fire damage reduction
    pub poison_protection: u8,    // Poison resistance
    pub acid_protection: u8,      // Acid damage reduction
    pub electricity_protection: u8, // Lightning resistance
    pub magic_protection: u8,     // Magic damage reduction
    pub light: u8,                // Illumination radius
    pub leather_skin: u8,         // AC bonus
    pub levitate: u8,             // Avoid ground traps
    pub walk_on_water: u8,        // Water traversal
    pub guard_dog: u8,            // Alert for ambushes
    pub psychic_protection: u8,   // Mental attack resistance
    pub bless: u8,                // Combat bonus
    pub invisibility: u8,         // Avoid encounters
    pub shield: u8,               // AC bonus
    pub power_shield: u8,         // Greater AC bonus
    pub cursed: u8,               // Negative effects
}

/// Per-character quest and event tracking
pub struct QuestFlags {
    pub flags: Vec<bool>,                      // Indexed flags for game events
    pub named_flags: HashMap<String, bool>,    // Named flags for clarity
}

// ===== Enums =====

// Note: Race and Class are now data-driven using RaceId and ClassId strings.
// See RaceDatabase and ClassDatabase for loading race/class definitions from RON files.
// Standard races: "human", "elf", "dwarf", "gnome", "half_orc", "half_elf"
// Standard classes: "knight", "paladin", "archer", "cleric", "sorcerer", "robber"

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sex {
    Male,
    Female,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    Good,
    Neutral,
    Evil,
}

/// Character conditions (can have multiple via bitflags)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Condition(u8);

impl Condition {
    pub const FINE: u8 = 0;
    pub const ASLEEP: u8 = 1;
    pub const BLINDED: u8 = 2;
    pub const SILENCED: u8 = 4;
    pub const DISEASED: u8 = 8;
    pub const POISONED: u8 = 16;
    pub const PARALYZED: u8 = 32;
    pub const UNCONSCIOUS: u8 = 64;
    pub const DEAD: u8 = 128;
    pub const STONE: u8 = 160;      // Dead + special
    pub const ERADICATED: u8 = 255; // Permanent death

    pub fn is_bad(&self) -> bool {
        self.0 >= Self::PARALYZED
    }

    pub fn is_fatal(&self) -> bool {
        self.0 >= Self::DEAD
    }
}

/// Duration of a data-driven condition (used by `ActiveCondition` and `ConditionDefinition`)
///
/// | Variant          | Expires when…                                    |
/// |------------------|--------------------------------------------------|
/// | `Instant`        | Immediately after being applied (single tick)    |
/// | `Rounds(n)`      | `n` combat rounds have elapsed                  |
/// | `Minutes(n)`     | `n` exploration minutes have elapsed            |
/// | `UntilCombatEnd` | The current combat ends (victory, defeat, flee)  |
/// | `UntilRest`      | The party takes a full rest                      |
/// | `Permanent`      | Never — must be explicitly removed               |
///
/// **Tick routing:**
/// - `tick_round()` / `tick_minute()` drive the `Rounds` and `Minutes` variants.
/// - `tick_combat_end()` fires when combat resolves; handled by
///   `CombatState::clear_combat_end_conditions` inside
///   `sync_combat_to_party_on_exit`.
/// - `tick_rest()` fires after a completed, non-interrupted rest; handled by
///   `handle_rest_complete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConditionDuration {
    Instant,
    Rounds(u16),
    Minutes(u16),
    /// Expires when the current combat ends (victory, defeat, or flee).
    UntilCombatEnd,
    /// Expires when the party takes a full rest.
    UntilRest,
    Permanent,
}

/// An active instance of a condition on a character or monster
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveCondition {
    pub condition_id: ConditionId,
    pub duration: ConditionDuration,
    pub magnitude: f32,
}

/// Static definition of a condition loaded from `conditions.ron`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionDefinition {
    pub id: ConditionId,
    pub name: String,
    pub description: String,
    pub effects: Vec<ConditionEffect>,
    pub default_duration: ConditionDuration,
    pub icon_id: Option<String>,
}

/// Container for items (backpack or equipped)
pub struct Inventory {
    pub items: Vec<InventorySlot>,  // Max 255 items in backpack
}

impl Inventory {
    pub const MAX_ITEMS: usize = 64;

    pub fn is_full(&self) -> bool {
        self.items.len() >= Self::MAX_ITEMS
    }

    pub fn has_space(&self) -> bool {
        self.items.len() < Self::MAX_ITEMS
    }
}

pub struct InventorySlot {
    pub item_id: ItemId,
    pub charges: u8,  // For charged items (0 = useless, must have 1+ to recharge)
}

/// Character's known spells organized by school and level
pub struct SpellBook {
    pub cleric_spells: [Vec<SpellId>; 7],   // Cleric spells by level (1-7)
    pub sorcerer_spells: [Vec<SpellId>; 7], // Sorcerer spells by level (1-7)
}

impl SpellBook {
    /// Returns the appropriate spell list for the character's class
    ///
    /// Uses class_id to look up spell school in ClassDatabase.
    pub fn get_spell_list_for_class(&self, class_id: &str, class_db: &ClassDatabase) -> &[Vec<SpellId>; 7] {
        if let Some(class_def) = class_db.get_class(class_id) {
            match class_def.spell_school {
                Some(SpellSchool::Cleric) => &self.cleric_spells,
                Some(SpellSchool::Sorcerer) => &self.sorcerer_spells,
                None => &self.sorcerer_spells, // Non-casters default
            }
        } else {
            &self.sorcerer_spells // Unknown class defaults
        }
    }

    /// Check if class can cast spells of this school
    pub fn can_cast_school(class_id: &str, school: SpellSchool, class_db: &ClassDatabase) -> bool {
        if let Some(class_def) = class_db.get_class(class_id) {
            class_def.spell_school == Some(school)
        } else {
            false
        }
    }
}

/// Equipped items in specific slots
pub struct Equipment {
    pub weapon: Option<ItemId>,
    pub armor: Option<ItemId>,
    pub shield: Option<ItemId>,
    pub helmet: Option<ItemId>,
    pub boots: Option<ItemId>,
    pub accessory1: Option<ItemId>,
    pub accessory2: Option<ItemId>,
}

impl Equipment {
    pub const MAX_EQUIPPED: usize = 6;

    /// Count currently equipped items
    pub fn equipped_count(&self) -> usize {
        [&self.weapon, &self.armor, &self.shield, &self.helmet,
         &self.boots, &self.accessory1]
            .iter()
            .filter(|slot| slot.is_some())
            .count()
    }
}
```

#### 4.4 Combat

````rust
pub struct CombatState {
    pub participants: Vec<Combatant>,
    pub turn_order: Vec<CombatantId>,
    pub current_turn: usize,
    pub round: u32,
    pub status: CombatStatus,
    pub handicap: Handicap,  // Party advantage, monster advantage, or even
    pub can_flee: bool,
    pub can_surrender: bool,
    pub can_bribe: bool,
    pub monsters_advance: bool,
    pub monsters_regenerate: bool,
}

pub enum Handicap {
    PartyAdvantage,
    MonsterAdvantage,
    Even,
}

pub enum Combatant {
    Player(Character),
    Monster(Monster),
}

pub struct Monster {
    pub name: String,
    pub stats: Stats,
    pub hp: Health,
    pub ac: ArmorClass,
    pub attacks: Vec<Attack>,
    /// Experience awarded for defeating a monster is stored in the monster's loot table:
    /// `loot.experience`.
    pub loot: LootTable,
    pub flee_threshold: u8,
    pub special_attack_threshold: u8,  // Percentage chance
    pub resistances: MonsterResistances,
    pub can_regenerate: bool,
    pub can_advance: bool,
    pub is_undead: bool,
    pub magic_resistance: u8,
    // Runtime combat state
    pub conditions: MonsterCondition,
    pub has_acted: bool,
    /// Optional creature asset binding — links this monster to a `CreatureDefinition`
    /// in the creature registry for 3D map rendering.
    /// Set from `MonsterDefinition.creature_id` via `to_monster()`.
    pub creature_id: Option<CreatureId>,
}

pub struct MonsterResistances {
    pub physical: bool,
    pub fire: bool,
    pub cold: bool,
    pub electricity: bool,
    pub energy: bool,
    pub paralysis: bool,
    pub fear: bool,
    pub sleep: bool,
}

pub enum MonsterCondition {
    Normal,
    Paralyzed,
    Webbed,
    Held,
    Asleep,
    Mindless,
    Silenced,
    Blinded,
    Afraid,
    Dead,
}
#### 4.4.1 CreatureBound Trait

The `CreatureBound` trait provides a unified interface for retrieving the optional
creature asset binding from any definition type. It is implemented by
`MonsterDefinition`, `NpcDefinition`, and `CharacterDefinition`.

```rust
/// Implemented by any definition type that may carry a reference to a
/// `CreatureDefinition` in the creature registry.
pub trait CreatureBound {
    /// Returns the optional `CreatureId` that links this definition to a mesh
    /// asset in the creature registry. Returns `None` when no visual binding
    /// has been set.
    fn creature_id(&self) -> Option<CreatureId>;
}

impl CreatureBound for MonsterDefinition { /* self.creature_id */ }
impl CreatureBound for NpcDefinition     { /* self.creature_id */ }
impl CreatureBound for CharacterDefinition { /* self.creature_id */ }
```

All three spawn branches in `spawn_map` (`Encounter`, `NpcDialogue`,
`RecruitableCharacter`) use `def.creature_id()` via this trait rather than
direct field access. The trait is defined in
`src/domain/world/creature_binding.rs` and re-exported as
`antares::domain::world::CreatureBound`.

#### 4.5 Items and Equipment

```rust
/// Item definition
pub struct Item {
    pub id: ItemId,
    pub name: String,
    pub item_type: ItemType,
    pub base_cost: u32,              // Purchase price (in gold pieces)
    pub sell_cost: u32,              // Sell price (typically base_cost / 2)
    pub disablements: Disablement,   // DEPRECATED: Legacy class/alignment restrictions (bitflags)
                                     // Use classification and tags instead
    pub tags: Vec<String>,           // Fine-grained item tags for race restrictions
                                     // Examples: "large_weapon", "heavy_armor", "elven_crafted"
    pub alignment_restriction: Option<AlignmentRestriction>, // Good/Evil/Any alignment requirement
    pub constant_bonus: Option<Bonus>, // Permanent bonus when equipped
    pub temporary_bonus: Option<Bonus>, // Charged/temporary bonus
    pub spell_effect: Option<SpellId>,  // Usable spell
    pub max_charges: u8,             // Max charges for magical items (0 = not rechargeable)
    pub is_cursed: bool,             // Cannot be unequipped
    pub icon_path: Option<String>,   // Optional icon file path
}

impl Item {
    /// Returns true if the item is magical (for Detect Magic spell)
    pub fn is_magical(&self) -> bool {
        self.constant_bonus.is_some()
            || self.temporary_bonus.is_some()
            || self.spell_effect.is_some()
            || self.max_charges > 0
            || self.is_cursed
    }

    /// Returns true if the item has usable charges
    pub fn has_charges(&self) -> bool {
        self.max_charges > 0
    }

    /// Returns true if the item can be used (has effect and charges > 0)
    pub fn can_use(&self, current_charges: u8) -> bool {
        (self.spell_effect.is_some() || self.temporary_bonus.is_some())
            && current_charges > 0
    }

    /// Returns true if the item can be recharged (has 1+ charges remaining)
    pub fn can_recharge(&self, current_charges: u8) -> bool {
        self.max_charges > 0 && current_charges > 0
    }

    /// Returns true if item is useless (has max charges but current is 0)
    pub fn is_useless(&self, current_charges: u8) -> bool {
        self.max_charges > 0 && current_charges == 0
    }

    /// Get the sell price (typically half of base cost)
    pub fn get_sell_price(&self) -> u32 {
        self.sell_cost
    }

    /// Returns the required proficiency for this item based on its classification
    /// Returns None if item has no proficiency requirement
    pub fn required_proficiency(&self) -> Option<String> {
        match &self.item_type {
            ItemType::Weapon(data) => data.classification.map(|c| c.to_proficiency_id()),
            ItemType::Armor(data) => data.classification.map(|c| c.to_proficiency_id()),
            ItemType::Accessory(data) => data.classification.map(|c| c.to_proficiency_id()),
            _ => None,
        }
    }

    /// Returns true if the item can be used by the specified alignment
    pub fn can_use_alignment(&self, alignment: Alignment) -> bool {
        match self.alignment_restriction {
            None => true, // No restriction
            Some(AlignmentRestriction::GoodOnly) => alignment == Alignment::Good,
            Some(AlignmentRestriction::EvilOnly) => alignment == Alignment::Evil,
        }
    }
}

/// Alignment restrictions for items
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentRestriction {
    GoodOnly,  // Can only be used by Good characters
    EvilOnly,  // Can only be used by Evil characters
}

/// Item categories
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemType {
    Weapon(WeaponData),
    Armor(ArmorData),
    Accessory(AccessoryData),
    Consumable(ConsumableData),
    Ammo(AmmoData),
    Quest(QuestData),          // Quest items
}

pub struct WeaponData {
    pub damage: DiceRoll,      // Base damage (e.g., 1d8)
    pub bonus: i8,             // Bonus to-hit AND damage
    pub hands_required: u8,    // 1 or 2
    pub classification: Option<WeaponClassification>, // Weapon type for proficiency
}

pub struct ArmorData {
    pub ac_bonus: u8,          // AC improvement
    pub weight: u8,            // Weight in pounds
    pub classification: Option<ArmorClassification>, // Armor type for proficiency
}

pub struct AccessoryData {
    pub slot: AccessorySlot,   // Which slot it goes in (Ring, Amulet, etc.)
    pub classification: Option<MagicItemClassification>, // Magic item type
}

pub struct ConsumableData {
    pub effect: ConsumableEffect,      // What the consumable does
    pub is_combat_usable: bool,        // Can be used during combat
    pub duration_minutes: Option<u16>, // None = permanent; Some(n) = expires after n minutes
}

pub struct AmmoData {
    pub ammo_type: AmmoType,   // Arrow, Bolt, etc.
    pub quantity: u16,         // Number of projectiles
}

pub struct QuestData {
    pub quest_id: String,
    pub is_key_item: bool,     // Required for quest progression
}

/// Dice roll for damage, healing, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiceRoll {
    pub dice: u8,              // Number of dice
    pub sides: u8,             // Sides per die
    pub bonus: i16,            // Flat bonus added to roll (not modifier)
}

/// Item bonuses (stat modifications)
#[derive(Debug, Clone, Copy)]
pub struct Bonus {
    pub attribute: BonusAttribute,
    pub value: i8,             // Can be negative for cursed items
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BonusAttribute {
    Might,
    Intellect,
    Personality,
    Endurance,
    Speed,
    Accuracy,
    Luck,
    AC,
    HP,
    SP,
    Level,
    ResistMagic,
    ResistFire,
    ResistCold,
    ResistElectricity,
    ResistAcid,
    ResistFear,
    ResistPoison,
    ResistPsychic,
}


/// Consumable effect variants (parameterized)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsumableEffect {
    HealHp(u16),                           // Restore N hit points
    RestoreSp(u16),                        // Restore N spell points
    CureCondition(u8),                     // Remove condition by bit flag
    BoostAttribute(AttributeType, i8),     // Stat modifier; timed if duration_minutes is Some
    BoostResistance(ResistanceType, i8),   // Resistance modifier; timed (exploration) or permanent (combat)
    IsFood(u8),                            // Consumed by rest system; ration_value = characters fed
}

// Timed vs. permanent behaviour is controlled by ConsumableData::duration_minutes:
//   None or Some(0)  → permanent (directly mutates character stats / resistances)
//   Some(n)          → timed:
//     BoostAttribute  → registers a TimedStatBoost; reversed after n in-game minutes
//     BoostResistance → writes n (clamped to u8) into ActiveSpells.<field> during
//                       exploration; expires via GameState::advance_time ticks

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeType {
    Might,
    Intellect,
    Personality,
    Endurance,
    Speed,
    Accuracy,
    Luck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmmoType {
    Arrow,
    Bolt,
    Stone,
}
```

#### 4.5.1 Item Classifications

Item classifications determine proficiency requirements and provide type-safe categorization.

```rust
/// Weapon classifications map to proficiency requirements
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponClassification {
    Simple,         // Simple weapons (daggers, clubs) → "simple_weapon"
    MartialMelee,   // Martial melee weapons (swords, axes) → "martial_melee"
    MartialRanged,  // Martial ranged weapons (longbows, crossbows) → "martial_ranged"
    Blunt,          // Blunt weapons (maces, flails) → "blunt_weapon"
    Unarmed,        // Unarmed combat → "unarmed"
}

impl WeaponClassification {
    pub fn to_proficiency_id(&self) -> String {
        match self {
            WeaponClassification::Simple => "simple_weapon".to_string(),
            WeaponClassification::MartialMelee => "martial_melee".to_string(),
            WeaponClassification::MartialRanged => "martial_ranged".to_string(),
            WeaponClassification::Blunt => "blunt_weapon".to_string(),
            WeaponClassification::Unarmed => "unarmed".to_string(),
        }
    }
}

/// Armor classifications map to proficiency requirements
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmorClassification {
    Light,   // Light armor (leather, padded) → "light_armor"
    Medium,  // Medium armor (chainmail, scale) → "medium_armor"
    Heavy,   // Heavy armor (plate, full plate) → "heavy_armor"
    Shield,  // Shields → "shield"
}

impl ArmorClassification {
    pub fn to_proficiency_id(&self) -> String {
        match self {
            ArmorClassification::Light => "light_armor".to_string(),
            ArmorClassification::Medium => "medium_armor".to_string(),
            ArmorClassification::Heavy => "heavy_armor".to_string(),
            ArmorClassification::Shield => "shield".to_string(),
        }
    }
}

/// Magic item classifications for accessories
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagicItemClassification {
    Arcane,     // Arcane magic items (wands, staves) → "arcane_item"
    Divine,     // Divine magic items (holy symbols, relics) → "divine_item"
    Elemental,  // Elemental magic items → "elemental_item"
}

impl MagicItemClassification {
    pub fn to_proficiency_id(&self) -> String {
        match self {
            MagicItemClassification::Arcane => "arcane_item".to_string(),
            MagicItemClassification::Divine => "divine_item".to_string(),
            MagicItemClassification::Elemental => "elemental_item".to_string(),
        }
    }
}

/// Accessory equipment slots
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessorySlot {
    Ring,    // Ring slot
    Amulet,  // Amulet/necklace slot
    Belt,    // Belt slot
    Cloak,   // Cloak/cape slot
}
```

**Standard Item Tags:**

Tags provide fine-grained item restrictions that races can declare incompatible:

- `large_weapon` - Large/oversized weapons (restricted for small races)
- `two_handed` - Two-handed weapons
- `heavy_armor` - Heavy armor pieces
- `elven_crafted` - Elven-crafted items
- `dwarven_crafted` - Dwarven-crafted items
- `requires_strength` - Items requiring high strength

**Standard Proficiency IDs:**

- Weapons: `simple_weapon`, `martial_melee`, `martial_ranged`, `blunt_weapon`, `unarmed`
- Armor: `light_armor`, `medium_armor`, `heavy_armor`, `shield`
- Magic Items: `arcane_item`, `divine_item`
````

#### 4.6 Supporting Types

```rust
/// Type aliases for clarity
pub type ItemId = u8;        // Valid range: 0-255
pub type SpellId = u16;      // High byte = school, low byte = spell number
pub type MonsterId = u8;
pub type MapId = u16;
pub type CharacterId = usize;
pub type LandscapeId = u32;      // Campaign-local reusable landscape definition ID; allocate 1..=u32::MAX, reserve 0
pub type LandscapeMeshId = u32;  // Imported landscape mesh registry ID; SDK/importer allocation range 11000..=u32::MAX
/// Innkeeper NPC identifier (references `NpcId` for NPCs that are marked as innkeepers)
///
/// Semantics:
/// - Used for `CharacterLocation::AtInn(InnkeeperId)` to record where roster characters are stored
/// - Referenced by map events such as `EnterInn { innkeeper_id: NpcId, ... }` to open inn management
/// - Campaign metadata uses `starting_innkeeper: String` to indicate the default innkeeper for premade non-party characters
///
/// Validation:
/// - Validators should ensure the referenced NPC exists in `npcs.ron` and has `is_innkeeper == true`
pub type InnkeeperId = String;
pub type EventId = u16;
pub type CharacterDefinitionId = String;
pub type RaceId = String;
pub type ClassId = String;

/// 2D position on a map
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}
```

#### 4.6.1 Class and Race Definitions - Proficiency System

Classes and races now use the proficiency system for item restrictions:

```rust
/// Class definition with proficiency support
pub struct ClassDefinition {
    pub id: ClassId,
    pub display_name: String,
    pub hp_die: u8,
    pub spell_access: SpellAccess,
    pub proficiencies: Vec<String>,           // NEW: List of proficiency IDs
    pub disablement_bit_index: Option<u8>,    // DEPRECATED: Legacy field
    // ... other fields
}

impl ClassDefinition {
    /// Check if class has specific proficiency
    pub fn has_proficiency(&self, proficiency_id: &str) -> bool {
        self.proficiencies.iter().any(|p| p == proficiency_id)
    }
}

/// Race definition with proficiency and tag restrictions
pub struct RaceDefinition {
    pub id: RaceId,
    pub display_name: String,
    pub size_category: SizeCategory,
    pub proficiencies: Vec<String>,           // NEW: List of proficiency IDs
    pub incompatible_item_tags: Vec<String>,  // NEW: Tags this race cannot use
    pub disablement_bit_index: Option<u8>,    // DEPRECATED: Legacy field
    // ... other fields
}

impl RaceDefinition {
    /// Check if race can use an item (no incompatible tags)
    pub fn can_use_item(&self, item: &Item) -> bool {
        !item.tags.iter().any(|tag| self.incompatible_item_tags.contains(tag))
    }
}
```

**Migration Notes:**

- Old data files without `proficiencies` field will default to empty vector via `#[serde(default)]`
- Legacy `disablement_bit_index` preserved for backward compatibility
- New system uses proficiency IDs and tags instead of bit flags

#### 4.6.2 Skill System

Skills are numeric, level-scaled character capabilities implemented in
`src/domain/skills.rs`, `src/domain/skill_resolver.rs`, and
`src/domain/skill_checks.rs`. They are distinct from proficiencies:
proficiencies remain binary item-use permissions, while skills represent
ranked capabilities such as perception, disarm traps, item lore, and diplomacy.

**Status**: Fully implemented including domain definitions, effective-rank
resolver, deterministic skill checks, character sheet display, Campaign Builder
Skills Editor, NPC skill training (domain + service + GameMode + UI), and full
validation coverage.

```rust
// ── src/domain/skills.rs ────────────────────────────────────────────────────

pub type SkillId   = String;   // lowercase snake_case (e.g. "disarm_traps")
pub type SkillRank = u16;      // 0 = untrained; capped at SkillDefinition::max_rank

pub enum SkillError {
    SkillNotFound(String),
    LoadError(String),
    ParseError(String),
    ValidationError(String),
    DuplicateId(String),
    ClassNotFound(String),
    RaceNotFound(String),
    InvalidSkillReference(String),
}

pub enum SkillCategory { Combat, Exploration, Knowledge, Social, Utility }

pub enum SkillScalingMode {
    Flat,
    Linear { base: SkillRank, per_level: u16 },
    Step   { base: SkillRank, per_levels: u16, amount: u16 },
    Table  { ranks_by_level: Vec<SkillRank> },
}

/// Identifies which system contributed a rank to a SkillBreakdown entry.
pub enum SkillGrantSource { Class, Race, Character, Training, Temporary }

/// Determines which party members are evaluated for a dialogue SkillCheck.
pub enum PartySkillScope { AnyMember, ActiveSpeaker, PartyAverage, PartyTotal }

pub struct SkillGrant {
    pub skill_id: SkillId,
    pub flat_bonus: i16,
    pub per_level_bonus: i16,
    pub minimum_rank: Option<SkillRank>,
    pub maximum_rank_override: Option<SkillRank>,
}

pub struct SkillBreakdownEntry {
    pub source: SkillGrantSource,
    pub contribution: SkillRank,
}

pub struct SkillBreakdown {
    pub skill_id: SkillId,
    pub effective_rank: SkillRank,
    pub entries: Vec<SkillBreakdownEntry>,
}

pub struct CharacterSkillRanks(pub HashMap<SkillId, SkillRank>);

pub struct SkillDefinition {
    pub id: SkillId,
    pub name: String,
    pub category: SkillCategory,
    pub description: String,
    pub scaling: SkillScalingMode,
    pub max_rank: SkillRank,
    pub is_trainable: bool,
}

pub struct SkillDatabase {
    skills: HashMap<SkillId, SkillDefinition>,
}

// Helper free functions
pub fn rank_for_level(scaling: &SkillScalingMode, level: u32) -> SkillRank;
pub fn rank_for_level_with_bonus(scaling: &SkillScalingMode, level: u32, bonus: i16) -> SkillRank;
pub fn validate_skill_id(id: &str) -> Result<(), SkillError>;
pub fn validate_skill_rank(rank: SkillRank, max: SkillRank) -> Result<(), SkillError>;

// ── src/domain/skill_resolver.rs ────────────────────────────────────────────

/// Context passed to SkillResolver: character level + class/race grant sources.
pub struct SkillResolverContext<'a> {
    pub level: u32,
    pub class_grants: &'a [SkillGrant],
    pub race_grants: &'a [SkillGrant],
    pub persistent_ranks: &'a CharacterSkillRanks,
    pub skill_db: &'a SkillDatabase,
}

/// Resolves a character's effective skill rank from all contributing sources.
pub struct SkillResolver;
impl SkillResolver {
    pub fn effective_rank(ctx: &SkillResolverContext, skill_id: &str) -> SkillRank;
    pub fn breakdown(ctx: &SkillResolverContext, skill_id: &str) -> SkillBreakdown;
    pub fn all_effective_ranks(ctx: &SkillResolverContext) -> HashMap<SkillId, SkillRank>;
}

// ── src/domain/skill_checks.rs ──────────────────────────────────────────────

pub enum SkillCheckDifficulty { Trivial, Easy, Normal, Hard, Heroic, Legendary }

pub struct SkillCheckRequest {
    pub skill_id: SkillId,
    pub difficulty: SkillCheckDifficulty,
    pub scope: PartySkillScope,
}

pub struct SkillCheckResult {
    pub passed: bool,
    pub effective_rank: SkillRank,
    pub threshold: SkillRank,
}

pub fn skill_check_for_character(request: &SkillCheckRequest, rank: SkillRank) -> SkillCheckResult;
pub fn evaluate_party_skill_scope(...) -> SkillCheckResult;
```

**Skill grants** on classes and races: both `ClassDefinition` and `RaceDefinition`
carry a `skill_grants: Vec<SkillGrant>` field. Characters store only their persistent
NPC-trained ranks in `Character::skill_ranks: CharacterSkillRanks`; auto-scaled ranks
and class/race grants are resolved on demand by `SkillResolver`.

**NPC Skill Training**: an NPC marked as a skill trainer (`npc.skill_trainer` fields)
offers skills for sale through the `OpenSkillTraining` dialogue action, which triggers
`GameMode::SkillTraining`. The training service checks affordability, applies a rank
to `Character::skill_ranks`, and deducts the gold fee. The full flow mirrors the
existing level-up trainer route.

**Dialogue integration**: `DialogueCondition::SkillCheck` accepts a `SkillCheckRequest`
and uses `PartySkillScope` to evaluate which party members qualify. Deterministic skill
checks (rank vs. threshold) are fully implemented; randomized checks are deferred.

**Campaign Builder**: a dedicated Skills Editor tab covers definition CRUD, scaling
configuration, and tag/category filtering. Class and Race editors expose `skill_grants`
editing with skill-ID autocomplete. All skill references are cross-validated.

#### 4.7 Character Definition (Data-Driven Templates)

Character definitions are data-driven templates stored in RON files that can be
instantiated into runtime `Character` objects. This separates character templates
(campaign data) from character instances (runtime state).

```rust
/// Starting equipment specification for character definitions
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StartingEquipment {
    pub weapon: Option<ItemId>,
    pub armor: Option<ItemId>,
    pub shield: Option<ItemId>,
    pub helmet: Option<ItemId>,
    pub boots: Option<ItemId>,
    pub accessory1: Option<ItemId>,
    pub accessory2: Option<ItemId>,
}

impl StartingEquipment {
    pub fn is_empty(&self) -> bool {
        self.weapon.is_none() && self.armor.is_none() && self.shield.is_none()
            && self.helmet.is_none() && self.boots.is_none()
            && self.accessory1.is_none() && self.accessory2.is_none()
    }

    pub fn equipped_count(&self) -> usize {
        [&self.weapon, &self.armor, &self.shield, &self.helmet,
         &self.boots, &self.accessory1, &self.accessory2]
            .iter()
            .filter(|slot| slot.is_some())
            .count()
    }

    pub fn all_item_ids(&self) -> Vec<ItemId> {
        [self.weapon, self.armor, self.shield, self.helmet,
         self.boots, self.accessory1, self.accessory2]
            .iter()
            .filter_map(|&id| id)
            .collect()
    }
}

/// Data-driven character template for premade characters and NPCs
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CharacterDefinition {
    pub id: CharacterDefinitionId,
    pub name: String,
    pub race_id: RaceId,
    pub class_id: ClassId,
    pub sex: Sex,
    pub alignment: Alignment,
    /// Base statistics with AttributePair support (base and current values)
    ///
    /// Supports backward-compatible simple format (numbers) and full format
    /// with explicit base/current pairs. See `Stats` documentation.
    pub base_stats: Stats,
    /// Optional HP override (base and current)
    ///
    /// When present, overrides calculated starting HP. Supports both
    /// simple format (`Some(50)`) and full format with AttributePair16.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hp_override: Option<AttributePair16>,
    #[serde(default)]
    pub portrait_id: String,
    #[serde(default)]
    pub starting_gold: u32,
    #[serde(default)]
    pub starting_gems: u32,
    #[serde(default = "default_starting_food")]
    pub starting_food: u32,
    #[serde(default)]
    pub starting_items: Vec<ItemId>,
    #[serde(default)]
    pub starting_equipment: StartingEquipment,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_premade: bool,
    /// Optional creature asset binding for 3D map rendering
    /// `#[serde(default)]` — `None` = sprite fallback
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creature_id: Option<CreatureId>,
}

fn default_starting_food() -> u32 { 10 }

impl CharacterDefinition {
    /// Creates a runtime Character from this definition
    pub fn instantiate(
        &self,
        races: &RaceDatabase,
        classes: &ClassDatabase,
        items: &ItemDatabase,
    ) -> Result<Character, CharacterDefinitionError> {
        // 1. Validate references exist
        // 2. Convert race_id/class_id to enums
        // 3. Apply race stat modifiers to base_stats (AttributePair base values)
        // 4. Calculate starting HP from hp_override or class HP die + endurance
        // 5. Calculate starting SP (based on class spell_stat from stats)
        // 6. Apply race resistances
        // 7. Populate inventory with starting_items
        // 8. Create equipment from starting_equipment
        // 9. Return fully initialized Character
    }
}

/// Database of character definitions loaded from RON files
pub struct CharacterDatabase {
    characters: HashMap<CharacterDefinitionId, CharacterDefinition>,
}

impl CharacterDatabase {
    pub fn load_from_file(path: &str) -> Result<Self, CharacterDefinitionError>;
    pub fn load_from_string(ron: &str) -> Result<Self, CharacterDefinitionError>;
    pub fn get_character(&self, id: &str) -> Option<&CharacterDefinition>;
    pub fn all_characters(&self) -> impl Iterator<Item = &CharacterDefinition>;
    pub fn premade_characters(&self) -> impl Iterator<Item = &CharacterDefinition>;
    pub fn template_characters(&self) -> impl Iterator<Item = &CharacterDefinition>;
    pub fn validate(&self) -> Result<(), CharacterDefinitionError>;
}

/// Errors for character definition operations
#[derive(Debug, Error)]
pub enum CharacterDefinitionError {
    #[error("Character not found: {0}")]
    CharacterNotFound(String),
    #[error("Failed to load character definitions: {0}")]
    LoadError(String),
    #[error("Failed to parse RON: {0}")]
    ParseError(String),
    #[error("Validation error: {0}")]
    ValidationError(String),
    #[error("Duplicate character ID: {0}")]
    DuplicateId(String),
    #[error("Invalid race ID '{race_id}' for character '{character_id}'")]
    InvalidRaceId { character_id: String, race_id: String },
    #[error("Invalid class ID '{class_id}' for character '{character_id}'")]
    InvalidClassId { character_id: String, class_id: String },
    #[error("Invalid item ID '{item_id}' for character '{character_id}'")]
    InvalidItemId { character_id: String, item_id: ItemId },
    #[error("Instantiation error for '{character_id}': {message}")]
    InstantiationError { character_id: String, message: String },
    #[error("Inventory full for '{character_id}' when adding item {item_id}")]
    InventoryFull { character_id: String, item_id: ItemId },
}
```

**Instantiation Flow:**

The `CharacterDefinition::instantiate()` method bridges data-driven templates
with runtime Character instances:

1. **Validation**: Verify race_id, class_id, and all item IDs exist in databases
2. **Enum Conversion**: Convert string IDs to Race/Class enums
3. **Stat Application**: Apply race modifiers to base_stats AttributePair base values (clamped to 3-25)
4. **HP Calculation**: Use hp_override if present, else max roll of class HP die + (endurance - 10) / 2, minimum 1
5. **SP Calculation**: Based on class spell_stat (Intellect or Personality) from stats.base values
6. **Resistance Setup**: Copy race resistances to character
7. **Inventory Population**: Add starting_items to inventory
8. **Equipment Setup**: Map starting_equipment slots to equipment slots
9. **Return**: Fully initialized Character ready for gameplay

```rust
// Example: Instantiate a premade character
let races = RaceDatabase::load_from_file("data/races.ron")?;
let classes = ClassDatabase::load_from_file("data/classes.ron")?;
let items = ItemDatabase::load_from_file("data/items.ron")?;
let characters = CharacterDatabase::load_from_file("data/characters.ron")?;

let knight_def = characters.get_character("pregen_human_knight").unwrap();
let knight = knight_def.instantiate(&races, &classes, &items)?;

assert_eq!(knight.name, "Sir Galahad");
assert_eq!(knight.race, Race::Human);
assert_eq!(knight.class, Class::Knight);
}
```

#### 4.8 Dialogue System

The dialogue system provides a node-based conversation engine with conditional logic:

```rust
/// Dialogue node representing a single conversation step
pub struct DialogueNode {
    pub id: String,
    pub speaker: Option<String>,           // NPC name or identifier
    pub text: String,                    // Dialogue text displayed to player
    pub choices: Vec<DialogueChoice>,     // Player response options
    pub conditions: Vec<Condition>,        // Requirements for this node
    pub actions: Vec<DialogueAction>,     // Effects when this node is completed
    pub next_node: Option<String>,        // Default next node
}

/// Player choice in dialogue
pub struct DialogueChoice {
    pub text: String,                    // Choice text displayed to player
    pub requirements: Vec<Condition>,     // Conditions for choice availability
    pub actions: Vec<DialogueAction>,     // Actions when choice selected
    pub next_node: Option<String>,        // Next node for this choice
    pub is_exit: bool,                   // True if choice ends dialogue
}

/// Dialogue actions and effects
pub enum DialogueAction {
    GiveItem { item_id: ItemId, quantity: u16 },
    TakeItem { item_id: ItemId, quantity: u16 },
    GiveGold { amount: u32 },
    TakeGold { amount: u32 },
    SetQuestFlag { flag: String, value: bool },
    StartCombat { monster_group: String },
    Teleport { map_id: MapId, position: Position },
    JoinParty { character_id: CharacterId },
    LeaveParty { character_id: CharacterId },
    LearnSpell { spell_id: SpellId },
    HealParty,
    RestParty,
    OpenTraining { npc_id: String },
    OpenSkillTraining { npc_id: String },
}

/// Dialogue conditions for conditional logic
pub enum Condition {
    HasItem { item_id: ItemId, quantity: u16 },
    HasGold { amount: u32 },
    HasQuestFlag { flag: String, value: bool },
    CharacterInParty { character_id: CharacterId },
    CharacterClass { character_id: CharacterId, class: ClassId },
    CharacterLevel { character_id: CharacterId, level: u32 },
    CharacterAlignment { character_id: CharacterId, alignment: Alignment },
    RandomChance { percentage: u8 },
    SkillCheck {
        skill_id: SkillId,
        minimum_rank: SkillRank,
        scope: PartySkillScope,
    },
    And(Vec<Condition>),
    Or(Vec<Condition>),
    Not(Box<Condition>),
}

/// Active dialogue state
pub struct DialogueState {
    pub current_node: String,
    pub dialogue_id: String,
    pub history: Vec<String>,           // Visited node IDs for preventing loops
    pub available_choices: Vec<usize>,   // Indices of available choices
}
```

**Dialogue Features:**

- **Conditional Logic**: Complex conditions for node availability and choice visibility
- **Quest Integration**: Direct integration with quest flags and character progression
- **Party Management**: Recruit/dismiss characters through dialogue
- **Dynamic Content**: Choices and nodes can change based on game state
- **Loop Prevention**: History tracking prevents infinite dialogue loops
- **Visual Integration**: Bevy systems handle dialogue rendering and input

#### 4.9 Campaign System

The campaign system provides modular content packaging with override support:

```rust
/// Complete campaign definition
pub struct Campaign {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub starting_map: MapId,
    pub starting_position: Position,
    pub starting_facing: Direction,
    pub starting_innkeeper: Option<String>,
    pub required_data_version: String,
    pub dependencies: Vec<String>,        // Other campaigns required
    pub content_overrides: HashMap<String, String>, // file -> override path
}

/// Campaign metadata and configuration
pub struct CampaignConfig {
    pub max_party_level: Option<u32>,
    pub difficulty_multiplier: f32,
    pub experience_rate: f32,
    pub gold_rate: f32,
    pub random_encounter_rate: f32,
    pub rest_healing_rate: f32,
    pub custom_rules: HashMap<String, String>,
}

/// Campaign loader with override support
pub struct CampaignLoader {
    base_data_path: PathBuf,
    campaign_path: PathBuf,
    content_cache: HashMap<String, CachedContent>,
}

impl CampaignLoader {
    /// Load campaign with all overrides applied
    pub fn load_campaign(&mut self, campaign: &Campaign) -> Result<GameData, CampaignError> {
        // 1. Load base game data from data/ directory
        // 2. Apply campaign-specific overrides from campaign/data/
        // 3. Validate all cross-references and dependencies
        // 4. Return unified GameData structure
    }

    /// Load data file with override support
    fn load_with_override<T>(&self, base_file: &str, override_file: Option<&str>) -> Result<T, LoadError>
    where
        T: DeserializeOwned + Clone,
    {
        // Load base file, then apply override if present
    }
}

/// Complete game data for a campaign
pub struct GameData {
    pub items: ItemDatabase,
    pub spells: SpellDatabase,
    pub monsters: MonsterDatabase,
    pub characters: CharacterDatabase,
    pub classes: ClassDatabase,
    pub races: RaceDatabase,
    pub maps: MapDatabase,
    pub dialogues: DialogueDatabase,
    pub quests: QuestDatabase,
    pub conditions: ConditionDatabase,
    pub proficiencies: ProficiencyDatabase,
    pub landscape: LandscapeDatabase,
    pub landscape_meshes: LandscapeMeshDatabase,
    pub skills: SkillDatabase,
}

/// Campaign validation errors
#[derive(Debug, Error)]
pub enum CampaignError {
    #[error("Campaign not found: {0}")]
    NotFound(String),

    #[error("Invalid campaign format: {0}")]
    InvalidFormat(String),

    #[error("Missing dependency: {0}")]
    MissingDependency(String),

    #[error("Data version mismatch: expected {expected}, found {found}")]
    VersionMismatch { expected: String, found: String },

    #[error("Validation failed: {0}")]
    ValidationFailed(String),
}
```

**Campaign Features:**

- **Content Override**: Campaigns can override any base data file
- **Dependency Management**: Campaigns can depend on other campaigns
- **Version Control**: Data version compatibility checking
- **Validation**: Comprehensive validation before campaign loading
- **Caching**: Content caching for performance
- **Mod Support**: Easy mod creation and distribution

**Campaign Structure:**

```
campaigns/
└── tutorial/
    ├── campaign.ron           # Campaign metadata
    ├── config.ron             # Campaign configuration
    ├── data/                 # Campaign-specific data
    │   ├── items.ron        # Override base items
    │   ├── maps/            # Campaign-specific maps
    │   └── dialogues.ron    # Campaign dialogues
    ├── assets/              # Campaign assets
    │   ├── textures/        # Custom textures
    │   ├── audio/           # Custom audio
    │   └── portraits/       # Character portraits
    └── README.md            # Campaign documentation
```

```rust
/// Cardinal directions #[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
North,
East,
South,
West,
}

impl Direction {
pub fn turn_left(&self) -> Direction {
match self {
Direction::North => Direction::West,
Direction::West => Direction::South,
Direction::South => Direction::East,
Direction::East => Direction::North,
}
}

    pub fn turn_right(&self) -> Direction {
        match self {
            Direction::North => Direction::East,
            Direction::East => Direction::South,
            Direction::South => Direction::West,
            Direction::West => Direction::North,
        }
    }

    pub fn forward(&self, pos: Position) -> Position {
        match self {
            Direction::North => Position { x: pos.x, y: pos.y - 1 },
            Direction::East => Position { x: pos.x + 1, y: pos.y },
            Direction::South => Position { x: pos.x, y: pos.y + 1 },
            Direction::West => Position { x: pos.x - 1, y: pos.y },
        }
    }

}

/// Dice roll specification (e.g., 2d6+3) #[derive(Debug, Clone, Copy)]
pub struct DiceRoll {
pub count: u8, // Number of dice
pub sides: u8, // Die size (d4, d6, d8, d10, d12, d20)
pub bonus: i8, // Fixed bonus/penalty
}

impl DiceRoll {
pub fn new(count: u8, sides: u8, bonus: i8) -> Self {
Self { count, sides, bonus }
}

    pub fn roll(&self, rng: &mut impl rand::Rng) -> i32 {
        let mut total = self.bonus as i32;
        for _ in 0..self.count {
            total += rng.gen_range(1..=self.sides as i32);
        }
        total.max(0)
    }

}

/// Calendar constants for the game's 12-month, 30-day-per-month calendar.
pub const MONTHS_PER_YEAR: u32 = 12;
pub const DAYS_PER_MONTH: u32 = 30;
pub const DAYS_PER_YEAR: u32 = MONTHS_PER_YEAR \* DAYS_PER_MONTH; // 360

/// Game time tracking — full calendar date plus time of day.
///
/// # Field semantics
///
/// | Field | Range | Meaning |
/// |----------|--------|--------------------------------------|
/// | `year` | ≥ 1 | Calendar year (1-based) |
/// | `month` | 1–12 | Month within the year (1-based) |
/// | `day` | 1–30 | Day within the month (1-based) |
/// | `hour` | 0–23 | Hour of day |
/// | `minute` | 0–59 | Minute of hour |
///
/// `year` and `month` use `#[serde(default)]` returning `1` so that existing
/// save files and RON data that contain only `day/hour/minute` continue to
/// deserialize correctly with `year = 1, month = 1`.
///
/// Use `total_days()` whenever you need a monotonically increasing day counter
/// (e.g. for comparing elapsed game time). Do NOT use the `day` field directly
/// for that purpose — it resets to 1 on every month rollover.
pub struct GameTime { #[serde(default = "default_year")]
pub year: u32, #[serde(default = "default_month")]
pub month: u32,
pub day: u32,
pub hour: u8, // 0–23
pub minute: u8, // 0–59
}

impl GameTime {
/// Backward-compatible three-argument constructor.
/// Sets `year = 1` and `month = 1`; use `new_full` to specify all fields.
pub fn new(day: u32, hour: u8, minute: u8) -> Self {
Self { year: 1, month: 1, day, hour, minute }
}

    /// Five-argument constructor — specify all calendar fields explicitly.
    pub fn new_full(year: u32, month: u32, day: u32, hour: u8, minute: u8) -> Self {
        Self { year, month, day, hour, minute }
    }

    /// Cumulative days elapsed since the very start of the calendar
    /// (Year 1, Month 1, Day 1 = total_days 1).
    ///
    /// Formula: `(year - 1) * DAYS_PER_YEAR + (month - 1) * DAYS_PER_MONTH + day`
    ///
    /// Use this instead of `day` whenever code needs a monotonically increasing
    /// counter (NPC restock tracking, TimeCondition::AfterDay / BeforeDay, etc.).
    pub fn total_days(&self) -> u32 {
        (self.year - 1) * DAYS_PER_YEAR + (self.month - 1) * DAYS_PER_MONTH + self.day
    }

    /// Advance time by `minutes` minutes, rolling over hour → day → month → year
    /// as necessary.
    pub fn advance_minutes(&mut self, minutes: u32) {
        self.minute += (minutes % 60) as u8;
        let hours = minutes / 60 + (self.minute / 60) as u32;
        self.minute %= 60;

        self.hour += (hours % 24) as u8;
        let days = hours / 24 + (self.hour / 24) as u32;
        self.hour %= 24;

        self.day += days;
        self.apply_day_rollover();
    }

    /// Advance time by `days` whole days, rolling over month → year as necessary.
    pub fn advance_days(&mut self, days: u32) {
        self.day += days;
        self.apply_day_rollover();
    }

    /// Internal helper: roll day → month and month → year after any increment
    /// to `self.day`.
    fn apply_day_rollover(&mut self) {
        while self.day > DAYS_PER_MONTH {
            self.day -= DAYS_PER_MONTH;
            self.month += 1;
        }
        while self.month > MONTHS_PER_YEAR {
            self.month -= MONTHS_PER_YEAR;
            self.year += 1;
        }
    }

    /// Returns the broad time-of-day period (Dawn / Morning / Afternoon / Dusk /
    /// Evening / Night) based on the current hour.
    pub fn time_of_day(&self) -> TimeOfDay { /* … */ }

    pub fn is_day(&self) -> bool { /* … */ }
    pub fn is_night(&self) -> bool { /* … */ }

}

/// Broad time-of-day periods returned by `GameTime::time_of_day()`.
pub enum TimeOfDay {
Dawn, // 05:00–06:59
Morning, // 07:00–11:59
Afternoon, // 12:00–16:59
Dusk, // 17:00–18:59
Evening, // 19:00–21:59
Night, // 22:00–04:59
}

/// Map-event conditions that gate whether a scripted event fires.
///
/// Evaluated at event-trigger time against the current `GameTime`.
/// The `AfterDay` and `BeforeDay` variants compare against `GameTime::total_days()`
/// (cumulative elapsed days) so that existing RON data continues to work correctly
/// after the `day` field was narrowed to mean "day within month".
///
/// # Variants
///
/// | Variant | Fires when … |
/// |----------------------------------|---------------------------------------------------|
/// | `DuringPeriods(Vec<TimeOfDay>)` | current `time_of_day()` is in the list |
/// | `AfterDay(u32)` | `total_days() > threshold` |
/// | `BeforeDay(u32)` | `total_days() < threshold` |
/// | `BetweenHours { from, to }` | `from <= hour <= to` |
/// | `DuringMonths(Vec<u32>)` | `month` is in the list (e.g. `[11, 12, 1]`) |
/// | `AfterYear(u32)` | `year > threshold` |
/// | `BeforeYear(u32)` | `year < threshold` |
/// | `BetweenYears { from, to }` | `from <= year <= to` |
///
/// # RON examples
///
/// `ron
/// // Fires only at night
/// DuringPeriods([Night])
///
/// // Fires after 10 total in-game days have passed
/// AfterDay(10)
///
/// // Fires only in winter months (November, December, January)
/// DuringMonths([11, 12, 1])
///
/// // Fires from Year 2 onward
/// AfterYear(1)
///
/// // Fires during the first three in-game years
/// BetweenYears(from: 1, to: 3)
/// `
pub enum TimeCondition {
DuringPeriods(Vec<TimeOfDay>),
AfterDay(u32),
BeforeDay(u32),
BetweenHours { from: u8, to: u8 },
// ── Month / year variants (added in Phase 2B) ──────────────────────────
DuringMonths(Vec<u32>),
AfterYear(u32),
BeforeYear(u32),
BetweenYears { from: u32, to: u32 },
}

impl TimeCondition {
pub fn is_met(&self, game_time: &GameTime) -> bool {
match self {
TimeCondition::DuringPeriods(periods) => {
periods.contains(&game_time.time_of_day())
}
// AfterDay / BeforeDay use total_days() so thresholds mean cumulative
// elapsed days, not day-within-month.
TimeCondition::AfterDay(threshold) => game_time.total_days() > *threshold,
TimeCondition::BeforeDay(threshold) => game_time.total_days() < *threshold,
TimeCondition::BetweenHours { from, to } => {
game_time.hour >= *from && game_time.hour <= *to
}
TimeCondition::DuringMonths(months) => months.contains(&game_time.month),
TimeCondition::AfterYear(threshold) => game_time.year > *threshold,
TimeCondition::BeforeYear(threshold) => game_time.year < *threshold,
TimeCondition::BetweenYears { from, to } => {
game_time.year >= *from && game_time.year <= *to
}
}
}
}

/// Quest log tracking
pub struct QuestLog {
pub active_quests: Vec<Quest>,
pub completed_quests: Vec<QuestId>,
}

pub struct Quest {
pub id: QuestId,
pub name: String,
pub description: String,
pub objectives: Vec<QuestObjective>,
}

pub struct QuestObjective {
pub description: String,
pub completed: bool,
}

pub type QuestId = String;

/// Loot table for monsters
pub struct LootTable {
pub gold: (u32, u32), // Min/max gold
pub gems: Option<(u8, u8)>, // Min/max gems (if any)
pub items: Vec<(f32, ItemId)>, // (probability, item_id)
pub experience: u32, // Base XP value
}

/// Attack definition for monsters
pub struct Attack {
pub damage: DiceRoll,
pub attack_type: AttackType,
pub special_effect: Option<SpecialEffect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackType {
Physical,
Fire,
Cold,
Electricity,
Acid,
Poison,
Energy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialEffect {
Poison,
Disease,
Paralysis,
Sleep,
Drain, // Level/stat drain
Stone,
Death,
}

/// Spell school identifier #[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellSchool {
Cleric, // Divine magic, healing, protection
Sorcerer, // Arcane magic, offense, utility
}

/// Complete spell definition
pub struct Spell {
pub id: SpellId,
pub name: String,
pub school: SpellSchool,
pub level: u8, // 1-7
pub sp_cost: u16, // Base SP cost
pub gem_cost: u16, // Gem cost (0 if none)
pub context: SpellContext, // When/where castable
pub target: SpellTarget, // Who/what it affects
pub description: String,
}

/// Spell casting context restrictions #[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellContext {
Anytime, // Can cast in or out of combat
CombatOnly, // Only during combat
NonCombatOnly, // Only outside combat
OutdoorOnly, // Only in outdoor areas
IndoorOnly, // Only in indoor areas
OutdoorCombat, // Combat in outdoor areas only
}

/// Spell target type #[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellTarget {
Self\_, // Caster only
SingleCharacter, // One party member
AllCharacters, // Entire party
SingleMonster, // One enemy
MonsterGroup, // Multiple enemies (up to N)
AllMonsters, // All enemies
SpecificMonsters, // Subset based on type (e.g., undead)
}

/// Spell casting result
pub struct SpellResult {
pub success: bool,
pub effect_message: String,
pub damage: Option<i32>, // For damage spells
pub healing: Option<i32>, // For healing spells
pub affected_targets: Vec<usize>, // Indices of affected targets
}

```

---

### 5. Key Systems

#### 5.1 Turn-Based Combat System

**Flow:**

1. **Encounter Initiation**: Random encounters or scripted battles
2. **Initiative Roll**: Determine turn order based on Speed stat
3. **Turn Execution**: Each combatant takes action in order
4. **Action Resolution**: Calculate hit/miss, damage, effects
5. **Round End**: Check for combat end conditions
6. **Victory/Defeat**: Distribute XP and loot or handle party death

**Combat Actions:**

- Attack (melee/ranged)
- Cast Spell
- Use Item
- Defend (increase AC)
- Flee (chance-based)

#### 5.2 Character Progression

**Experience System:**

- Kill monsters → gain XP
- XP thresholds for leveling (exponential curve)
- Level up → improve stats, gain HP/SP, learn spells

**Class System:**

- Fighter, Paladin, Archer, Cleric, Sorcerer, Theif
- Class determines: weapon/armor restrictions, spell access, stat growth

#### 5.3 Magic System

**Dual Spell Schools:**

MM1 features two completely separate spell systems:

1. **Cleric Spells** (Divine Magic)

   - 47 spells across 7 levels
   - Cast by: Clerics, Paladins (at higher levels)
   - SP based on: Personality attribute
   - Focus: Healing, protection, support, turn undead

2. **Sorcerer Spells** (Arcane Magic)
   - 47 spells across 7 levels
   - Cast by: Sorcerers, Archers (at higher levels)
   - SP based on: Intellect attribute
   - Focus: Damage, debuffs, utility, transformation

**Spell Point Calculation:**

```rust
pub fn calculate_spell_points(character: &Character) -> u16 {
    match character.class {
        Class::Cleric | Class::Paladin => {
            // SP based on Personality
            calculate_sp_from_stat(character.stats.personality.base, character.level)
        }
        Class::Sorcerer | Class::Archer => {
            // SP based on Intellect
            calculate_sp_from_stat(character.stats.intellect.base, character.level)
        }
        _ => 0, // Non-spellcasting classes
    }
}

fn calculate_sp_from_stat(stat: u8, level: u32) -> u16 {
    // Base SP increases with both stat and level
    // Formula: (stat - 10) * level + base_per_level
    let stat_bonus = (stat as i16 - 10).max(0) as u16;
    let base_sp = level as u16 * 2; // 2 SP per level minimum
    base_sp + (stat_bonus * level as u16 / 2)
}
```

**Spell Access by Level:**

- Level 1: Can cast level 1 spells
- Level 3: Can cast level 2 spells
- Level 5: Can cast level 3 spells
- Level 7: Can cast level 4 spells
- Level 9: Can cast level 5 spells
- Level 11: Can cast level 6 spells
- Level 13+: Can cast level 7 spells

**Delayed Spell Access:**

- **Paladins**: Gain Cleric spell access at higher experience levels
- **Archers**: Gain Sorcerer spell access at higher experience levels
- Pure casters (Cleric/Sorcerer) start with immediate spell access

**Class-Specific Spell Restrictions:**

```rust
pub fn can_cast_spell(character: &Character, spell: &Spell) -> bool {
    // Check spell school matches character class
    match (character.class, spell.school) {
        (Class::Cleric, SpellSchool::Cleric) => true,
        (Class::Paladin, SpellSchool::Cleric) => {
            // Paladins need higher level for spell access
            character.level >= 3
        }
        (Class::Sorcerer, SpellSchool::Sorcerer) => true,
        (Class::Archer, SpellSchool::Sorcerer) => {
            // Archers need higher level for spell access
            character.level >= 3
        }
        _ => false,
    }
}
```

**Spell Costs:**

- Base cost usually equals spell level (Level 1 = 1 SP, Level 2 = 2 SP, etc.)
- Power spells cost: caster level + gems
- High-level spells often require gems in addition to SP
- Example costs:
  - Level 1 spells: 1 SP
  - Level 4 spells: 4 SP + 2 gems (typical)
  - Level 7 spells: 7 SP + 5-10 gems (typical)

**Spell Casting:**

- Can fizzle based on caster's primary stat (Intellect/Personality)
- Context restrictions enforced (combat-only, outdoor-only, etc.)
- Some monsters resist or reflect spells
- Dispel Magic cancels all active spells

**Spell Validation:**

```rust
pub enum SpellState {
    Ok,
    NotEnoughSP,
    NotEnoughGems,
    WrongClass,          // Class cannot cast this spell school
    LevelTooLow,         // Character level insufficient
    CombatOnly,
    NonCombatOnly,
    DoesntWork,
    OutdoorsOnly,
    IndoorOnly,
    MagicForbidden,
}

pub struct SpellCast {
    pub spell_id: SpellId,
    pub spell_school: SpellSchool,
    pub caster: CharacterId,
    pub target: Option<TargetId>,
    pub sp_cost: u16,
    pub gem_cost: u16,
    pub state: SpellState,
}
```

**Spell Categories:**

_Cleric Spells:_

- Healing (First Aid, Cure Wounds, Resurrect)
- Protection (Protection From X, Bless)
- Status Cure (Cure Poison, Cure Disease, Cure Paralysis)
- Combat Support (Turn Undead, Holy Word)
- Utility (Create Food, Light, Surface, Town Portal)

_Sorcerer Spells:_

- Direct Damage (Flame Arrow, Fireball, Lightning Bolt)
- Area Effects (Meteor Shower, Acid Rain)
- Debuffs (Sleep, Slow, Weaken, Web)
- Buffs (Power, Quickness, Shield)
- Utility (Location, Fly, Teleport, Detect Magic)

#### 5.4 Map and Movement

**First-Person Perspective:**

- Party occupies single tile
- Faces one of four cardinal directions
- Turn left/right, move forward/backward
- Strafe left/right

**Map Types:**

- Outdoor (wilderness, roads)
- Towns (shops, inns, temples)
- Dungeons (multi-level, dangerous)

**Events:**

- Encounters (monsters)
- NPCs (quests, dialogue)
- Treasures (chests, loot)
- Traps (damage, status effects)
- Teleporters
- Doors (locked/unlocked)

#### 5.5 Saving and Loading

**Serialization Strategy:**

- Use `serde` + `ron` save-file serialization
- Save entire GameState (including Roster + Party + ActiveSpells)
- Include version number for compatibility
- Save AttributePair base values, restore to current on load
- Auto-save on location change
- Manual save at inns

**Note:** When loading, reset all temporary attribute values to base values.

#### 5.6 Menu System

The menu system provides in-game access to save/load, settings, and game controls via the ESC key.

**Key Components:**

- **MenuState** (`src/application/menu.rs`): Tracks current submenu, previous game mode, and save file list
- **MenuPlugin** (`src/game/systems/menu.rs`): Bevy plugin managing UI rendering and interaction
- **GameConfig** (`src/sdk/game_config.rs`): Configuration stored in save files for per-playthrough settings

**Menu Types:**

- **Main Menu**: Resume, Save Game, Load Game, Settings, Quit
- **Save/Load Menu**: Browsable save file list with metadata (timestamp, party, location)
- **Settings Menu**: Audio (Master, Music, SFX, Ambient), Graphics (read-only), Controls (read-only)

**Integration Points:**

- ESC key toggles menu via `GameAction::Menu` (defined in input system)
- Menu preserves previous mode for Resume functionality (Mode becomes `Menu(MenuState)`)
- Settings changes persist in save files via `GameState.config`
- Keyboard navigation: Arrow Keys, Enter/Space to confirm, Backspace to go back

**State Management:**

- MenuState stored in GameMode enum as `Menu(MenuState)`
- Allows pausing any game mode (Exploration, Combat, Dialogue, InnManagement)
- Supports Resume functionality by preserving previous mode
- Thread-safe resource access via Bevy ECS

**Backward Compatibility:**

- `GameConfig` field uses `#[serde(default)]` to load old saves with default settings
- MenuState serialization/deserialization for save file persistence
- No breaking changes to existing game state

---

### 6. Technology Stack

#### 6.1 Core Libraries (Current Implementation)

- **Game Engine**: **Bevy ECS** for entity-component-system architecture
- **Rendering**: Bevy's built-in renderer with 2D sprite support
- **Window/Input**: Bevy's window and input systems
- **Audio**: Bevy's audio system with `kira` backend
- **Serialization**: `serde` + `ron` for all data files
- **Random Numbers**: `rand` crate integrated with Bevy
- **Error Handling**: `thiserror` for comprehensive error types
- **CLI Tools**: `clap` for command-line argument parsing in SDK tools
- **Validation**: Custom validation framework with detailed error reporting

#### 6.2 Rendering Architecture

**Current Choice: Bevy-Based 3D Rendering**

- **Component-Based**: All game entities are Bevy components
- **System-Based**: Rendering logic in Bevy systems
- **ECS Integration**: Clean separation from domain logic
- **Future-Ready**: Easy to add visual upgrades via GLB assets and KTX2 textures

**Advantages of Bevy ECS:**

- Performance-oriented architecture with parallel systems
- Clear separation of data (components) and behavior (systems)
- Built-in asset management and loading
- Extensive ecosystem and active development
- Rust-first design with excellent ergonomics

**Imported Mesh Rendering Paths**

Spawning any registered mesh (creature, landscape, furniture, item, object) follows
one of two branches determined by the `CreatureDefinition.glb_path` field:

| Field state          | Rendering path | Components spawned                                          |
| -------------------- | -------------- | ----------------------------------------------------------- |
| `glb_path.is_none()` | Inline mesh    | `Mesh3d` + `MeshMaterial3d` via `mesh_definition_to_bevy()` |
| `glb_path.is_some()` | GLB scene      | `SceneRoot` loaded by Bevy's GLTF loader                    |

**GLB rendering path details:**

1. `glb_scene_loader_system` runs every frame and populates `GlbHandleCache`
   with `Handle<WorldAsset>` entries for each unique GLB path in the scene.
2. The asset key uses GLTF scene-fragment syntax:
   `GltfAssetLabel::Scene(scene_index).from_asset(glb_path)` where
   `scene_index` = `CreatureDefinition.glb_scene_index` (default 0).
3. Spawn functions (`spawn_creature()`, `spawn_landscape_mesh()`,
   `spawn_dropped_item_system()`, and map mesh spawners) check
   `GlbHandleCache.scenes.get(glb_path)` and, when the handle is ready,
   insert a `SceneRoot` component. PBR materials and animations within the
   GLB are owned by Bevy's GLTF scene hierarchy; no manual material
   construction is needed.
4. KTX2-encoded textures embedded in GLB files are supported natively when
   Bevy is compiled with `features = ["ktx2", "zstd_rust"]`. `ktx2` enables
   GPU-native compression (BC7/ASTC); `zstd_rust` adds Zstandard decompression
   for supercompressed KTX2 payloads. This reduces VRAM usage and load times.

**GLB rotation and per-axis scale**

`CreatureDefinition` carries two optional corrections for GLB models. Both
default to the identity, so existing RON files need no edits. Inline meshes
ignore them; they use `mesh_transforms`.

| Field            | Type       | Default           | Meaning                                              |
| ---------------- | ---------- | ----------------- | ---------------------------------------------------- |
| `glb_yaw`        | `f32`      | `0.0`             | Degrees about Y, relative to the placement rotation  |
| `glb_axis_scale` | `[f32; 3]` | `[1.0, 1.0, 1.0]` | Model-space multiplier applied together with `scale` |

`validate` requires `glb_yaw` to be finite and every `glb_axis_scale` component
to be finite and positive. `foot_ground_offset()` multiplies `glb_y_offset` by
`glb_axis_scale[1]`, so stretched models still rest on the floor; the furniture,
landscape and dropped-item lifts are derived from it.

Facing, billboard and door systems overwrite the rotation of the placement
root, so the correction never lives there. `attach_glb_model`
(`src/game/systems/glb_model.rs`) is the single place that attaches a GLB to a
spawned root, for creatures, event meshes, furniture, landscape and dropped
items:

- With default values it inserts `WorldAssetRoot` on the root, as before.
- Otherwise it spawns a child marked `GlbModelNode` with the local transform
  `rotation_y(glb_yaw) * scale(glb_axis_scale)` and puts `WorldAssetRoot` on
  that child.

`animation_playback_system` addresses the children of the `GlbModelNode` when
one exists, so keyframes cannot overwrite the correction.

**`GlbHandleCache` resource** (`src/game/resources/glb_assets.rs`):

```rust
pub struct GlbHandleCache {
    /// Maps campaign-relative GLB path → Bevy Handle<WorldAsset>.
    /// Keys match the raw `glb_path` string from `CreatureDefinition`
    /// (e.g. `"assets/meshes/landscape/tree/acacia.glb"`).
    pub scenes: HashMap<String, Handle<WorldAsset>>,
}
```

The resource is inserted by `antares.rs` during app startup and updated by
`glb_scene_loader_system` as assets are discovered.

#### 6.3 SDK Tooling

- **Library SDK (`src/sdk`)**: Reusable loading/validation/packaging APIs
- **CLI SDK Tools (`src/bin/antares_sdk.rs`)**: Unified `antares-sdk` binary with subcommands for validation and content editing (`campaign validate`, `class`, `item`, `race`, `map`, etc.)
- **GUI Campaign Builder (`sdk/campaign_builder`)**: eframe/egui visual editor with multi-tab campaign editing workflow
- **Validation Frameworks**: Both runtime SDK validation (`src/sdk/validation.rs`) and builder-side validation categories/results
- **Campaign Management**: Campaign metadata loading, content database assembly, and packaging support

---

### 7. Data-Driven Content

#### 7.1 External Data Files

```text
data/                                    # Base game data
├── monsters.ron                    # Monster definitions and stats
├── items.ron                      # Item database with classifications
├── spells.ron                     # Spell definitions for both schools
├── characters.ron                 # Character definition templates (premade, NPCs)
├── classes.ron                    # Class definitions with proficiencies
├── races.ron                      # Race definitions with stat modifiers
├── conditions.ron                 # Status condition definitions
├── proficiencies.ron              # Proficiency system definitions
├── skills.ron                     # Numeric skill definitions and scaling rules
├── npcs.ron                        # NPC definitions
├── npc_stock_templates.ron         # Merchant stock templates
├── creatures.ron                   # Creature visual registry
├── landscape.ron                   # Reusable static landscape definitions
├── landscape_mesh_registry.ron     # Imported landscape mesh registry
├── dialogues.ron                  # NPC dialogue trees
├── quests.ron                     # Quest definitions and objectives
└── maps/                          # Map data directory
    ├── tutorial.ron
    ├── town_sorpigal.ron
    ├── dungeon_1.ron
    └── overworld.ron

campaigns/                            # Campaign-specific content
└── tutorial/
    ├── campaign.ron                 # Campaign metadata
    ├── README.md                    # Campaign documentation
    ├── data/                        # Campaign-specific overrides
    │   ├── characters.ron           # Override base characters
    │   ├── items.ron               # Override base items
    │   ├── npcs.ron                # Campaign NPC overrides
    │   ├── creatures.ron           # Campaign creature registry override
    │   ├── landscape.ron           # Campaign landscape definitions
    │   ├── landscape_mesh_registry.ron # Campaign landscape mesh registry
    │   ├── skills.ron              # Campaign skill definitions
    │   ├── maps/                   # Campaign-specific maps
    │   │   └── tutorial_dungeon.ron
    │   └── dialogues.ron          # Campaign dialogues
    └── assets/                      # Campaign assets
        ├── meshes/landscape/        # Landscape .glb models and thin .ron wrappers
        │   ├── tree/                # Tree category GLBs + wrappers (e.g. short_grizzled_oak_tree.glb)
        │   ├── rock/                # Rock category GLBs + wrappers
        │   └── brush/               # Brush/shrub category GLBs + wrappers
        ├── meshes/furniture/        # Furniture mesh files (.ron or .glb)
        ├── meshes/items/            # Item mesh files (.ron or .glb)
        ├── meshes/objects/          # Object mesh files (.ron or .glb)
        ├── textures/landscape/      # Optional textures for non-GLB landscape imports
        ├── textures/                # Custom textures
        ├── audio/                   # Custom audio
        └── portraits/               # Character portraits
```

**Data File Format:**

- **All data files use RON format** (Rusty Object Notation)
- **Consistent structure** across all content types
- **Schema validation** through the SDK validation tools
- **Cross-reference validation** ensures data integrity
- **Campaign overrides** allow flexible content modification

**GLB Asset Files:**

- **Binary GLTF format** (`.glb`) for 3D mesh and texture assets
- **KTX2-encoded textures** within GLB files reduce VRAM and load times
- **Registry entries** in RON files reference GLB assets via `glb_path` field
- **Validation** checks that `glb_path` starts with `"assets/"` and is mutually
  exclusive with inline `meshes`
- **Migration**: existing `.ron` inline mesh entries can be replaced with
  `.glb` entries using the Campaign Builder Raw GLB export mode

**Content Loading:**

1. **Base data** loads from `data/` directory
2. **Campaign data** loads with override priority
3. **Validation** runs automatically with detailed error reporting
4. **Caching** improves loading performance for repeated access

#### 7.2 Example Data Format (RON)

**Skill Definitions:**

```antares/data/skills.ron#L1-80
// skills.ron
[
    (
        id: "perception",
        name: "Perception",
        category: Exploration,
        description: "Notice hidden objects, traps, and threats.",
        scaling: Linear(base: 0, per_level: 1),
        max_rank: 50,
        is_trainable: true,
    ),
    (
        id: "disarm_traps",
        name: "Disarm Traps",
        category: Exploration,
        description: "Safely disarm mechanical and magical traps.",
        scaling: Step(base: 0, per_levels: 2, amount: 1),
        max_rank: 25,
        is_trainable: true,
    ),
    (
        id: "diplomacy",
        name: "Diplomacy",
        category: Social,
        description: "Persuasion and peaceful negotiation.",
        scaling: Flat,
        max_rank: 30,
        is_trainable: true,
    ),
    (
        id: "arcane_lore",
        name: "Arcane Lore",
        category: Knowledge,
        description: "Knowledge of arcane forces and spellcraft.",
        scaling: Table(ranks_by_level: [0, 0, 1, 1, 2, 3, 5, 8]),
        max_rank: 40,
        is_trainable: true,
    ),
]
```

**GLB Landscape Mesh Registry Entry:**

```ron
// landscape_mesh_registry.ron — GLB-backed entry
[
    // GLB-backed entry: glb_path set, meshes empty
    (
        id: 11000,
        name: "Acacia",
        glb_path: Some("assets/meshes/landscape/tree/acacia.glb"),
        glb_scene_index: 0,
        meshes: [],
        mesh_transforms: [],
        scale: 1.0,
        color_tint: None,
    ),
    // Inline-mesh entry: glb_path absent, meshes present
    (
        id: 11006,
        name: "Pile of Rocks",
        meshes: [
            MeshDefinition(
                vertices: [...],
                indices: [...],
                color: [0.6, 0.55, 0.5, 1.0],
            ),
        ],
        mesh_transforms: [
            MeshTransform(
                translation: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                scale: 1.0,
            ),
        ],
        scale: 1.0,
    ),
]
```

**Monster Definition:**

```ron
// monsters.ron
[
    Monster(
        id: "goblin",
        name: "Goblin",
        stats: Stats(
            might: 6,
            intellect: 3,
            endurance: 5,
            speed: 8,
            accuracy: 6,
            luck: 4,
        ),
        hp: 8,
        ac: 10,
        attacks: ["club"],
        xp_value: 10,
        loot: LootTable(
            gold: (1, 10),
            items: [(0.1, "club"), (0.05, "leather_armor")],
        ),
    ),
]
```

**Item Definitions (Examples from MM1):**

```ron
// items.ron - Non-magical items
[
    Item(
        id: 1,
        name: "Club",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 3, 0),  // 1d3 damage
            bonus: 0,                    // No bonus
            hands_required: 1,
        )),
        base_cost: 1,
        sell_cost: 0,
        disablements: Disablement(0xFF),  // All classes can use
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
    ),

    // Simple enhanced item
    Item(
        id: 2,
        name: "Club +1",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 3, 0),
            bonus: 1,                    // +1 to-hit and damage
            hands_required: 1,
        )),
        base_cost: 30,
        sell_cost: 15,
        disablements: Disablement(0xFF),
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
    ),

    // Magical item with equip bonus
    Item(
        id: 3,
        name: "Battle Axe +1",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 8, 0),
            bonus: 1,
            hands_required: 1,
        )),
        base_cost: 300,
        sell_cost: 150,
        disablements: Disablement(0b00111001), // KPAR
        constant_bonus: Some(Bonus(
            attribute: ResistFire,
            value: 20,                   // Fire +20%
        )),
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
    ),

    // Magical item with use power
    Item(
        id: 4,
        name: "Flaming Club",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 3, 0),
            bonus: 3,
            hands_required: 1,
        )),
        base_cost: 500,
        sell_cost: 250,
        disablements: Disablement(0xFF),
        constant_bonus: Some(Bonus(
            attribute: ResistFire,
            value: 20,
        )),
        temporary_bonus: None,
        spell_effect: Some(0x0104),      // S1/4 (Sorcerer L1 #4: Flame Arrow)
        max_charges: 30,
        is_cursed: false,
    ),

    // Complex magical item with both equip and use powers
    Item(
        id: 5,
        name: "Accurate Sword",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 8, 0),
            bonus: 6,                    // 8/6 in MM1 notation
            hands_required: 1,
        )),
        base_cost: 6500,
        sell_cost: 3250,
        disablements: Disablement(0b00101000), // KPA, Good only
        constant_bonus: Some(Bonus(
            attribute: Accuracy,
            value: 6,                    // Accuracy +6 when equipped
        )),
        temporary_bonus: Some(Bonus(
            attribute: Accuracy,
            value: 5,                    // Accuracy (Temp) +5 when used
        )),
        spell_effect: None,
        max_charges: 10,
        is_cursed: false,
    ),

    // Non-magical armor
    Item(
        id: 20,
        name: "Chain Mail",
        item_type: Armor(ArmorData(
            ac_bonus: 5,                 // 0/5 in MM1 notation
            weight: 40,
        )),
        base_cost: 200,
        sell_cost: 100,
        disablements: Disablement(0b00011100), // KPAC
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
    ),

    // Magical armor with resistance
    Item(
        id: 21,
        name: "Chain Mail +1",
        item_type: Armor(ArmorData(
            ac_bonus: 6,
            weight: 40,
        )),
        base_cost: 500,
        sell_cost: 250,
        disablements: Disablement(0b00011100),
        constant_bonus: Some(Bonus(
            attribute: ResistFire,
            value: 5,
        )),
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
    ),

    // Quest item (non-equippable)
    Item(
        id: 100,
        name: "Ruby Whistle",
        item_type: Quest(QuestData(
            quest_id: "brothers_quest",
            is_key_item: true,
        )),
        base_cost: 500,
        sell_cost: 250,
        disablements: Disablement(0x00),  // No one can equip
        constant_bonus: Some(Bonus(
            attribute: Luck,
            value: 2,                    // Carried bonus (not equipped)
        )),
        temporary_bonus: None,
        spell_effect: Some(0x0101),      // C1/1 (Cleric L1 #1: Awaken)
        max_charges: 200,
        is_cursed: false,
    ),

    // Cursed item
    Item(
        id: 101,
        name: "Mace of Undead",
        item_type: Weapon(WeaponData(
            damage: DiceRoll(1, 6, 0),
            bonus: 0,
            hands_required: 1,
        )),
        base_cost: 500,
        sell_cost: 250,
        disablements: Disablement(0b00011100), // KPAC, Good only
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: Some(0x0105),      // C1/5 (Light)
        max_charges: 10,
        is_cursed: true,                 // Cannot unequip!
    ),
]
```

**Item Notation Explained:**

- **Damage/Bonus** (e.g., "8/6"): Base damage 1-8, +6 to-hit and +6 damage
- **AC Bonus** (e.g., "0/9"): +9 to Armor Class
- **Spell Effect** (e.g., "C1/5" or "S3/4"): Cleric/Sorcerer spell, Level/Number
- **Equip Bonus**: Permanent bonus while equipped (constant_bonus)
- **Use Bonus**: Temporary bonus when used, consumes charges (temporary_bonus)
- **Charges**: Number of times magical effect can be used (0 = non-magical)

**Character Definition:**

```ron
// characters.ron - Premade characters and NPC templates
[
    (
        id: "pregen_human_knight",
        name: "Sir Galahad",
        race_id: "human",
        class_id: "knight",
        sex: Male,
        alignment: Good,
        base_stats: (
            might: 14,
            intellect: 8,
            personality: 10,
            endurance: 14,
            speed: 10,
            accuracy: 12,
            luck: 8,
        ),
        portrait_id: "1",
        starting_gold: 100,
        starting_gems: 0,
        starting_food: 10,
        starting_items: [1, 20],        // Club, Chain Mail
        starting_equipment: (
            weapon: Some(1),            // Club equipped
            armor: Some(20),            // Chain Mail equipped
            shield: None,
            helmet: None,
            boots: None,
            accessory1: None,
            accessory2: None,
        ),
        description: "A noble knight seeking glory and honor.",
        is_premade: true,
    ),
    (
        id: "pregen_elf_sorcerer",
        name: "Elindra",
        race_id: "elf",
        class_id: "sorcerer",
        sex: Female,
        alignment: Neutral,
        base_stats: (
            might: 8,
            intellect: 16,
            personality: 12,
            endurance: 8,
            speed: 12,
            accuracy: 10,
            luck: 10,
        ),
        portrait_id: "5",
        starting_gold: 50,
        starting_gems: 5,
        starting_food: 10,
        starting_items: [1],            // Club only
        starting_equipment: (
            weapon: Some(1),
            armor: None,
            shield: None,
            helmet: None,
            boots: None,
            accessory1: None,
            accessory2: None,
        ),
        description: "An elven mage with a talent for arcane arts.",
        is_premade: true,
    ),
    (
        id: "npc_template_guard",
        name: "Town Guard",
        race_id: "human",
        class_id: "knight",
        sex: Male,
        alignment: Good,
        base_stats: (
            might: 12,
            intellect: 8,
            personality: 8,
            endurance: 12,
            speed: 10,
            accuracy: 10,
            luck: 8,
        ),
        portrait_id: "10",
        starting_gold: 20,
        starting_gems: 0,
        starting_food: 5,
        starting_items: [],
        starting_equipment: (
            weapon: Some(2),            // Club +1
            armor: Some(20),            // Chain Mail
            shield: None,
            helmet: None,
            boots: None,
            accessory1: None,
            accessory2: None,
        ),
        description: "A loyal town guard.",
        is_premade: false,              // Template, not premade
    ),
]
```

**Character Definition Fields Explained:**

- **id**: Unique identifier for the character definition (string)
- **race_id/class_id**: References to races.ron and classes.ron entries
- **base_stats**: Starting stats before race modifiers are applied
- **starting_items**: Items added to inventory (by ItemId)
- **starting_equipment**: Items equipped in slots (by ItemId)
- **is_premade**: `true` for player-selectable premade characters, `false` for templates

**Instantiation Process:**

When a `CharacterDefinition` is instantiated:

1. Race stat modifiers are applied to `base_stats`
2. HP is calculated: max(class HP die) + (endurance - 10) / 2
3. SP is calculated based on class `spell_stat` (Intellect or Personality)
4. Race resistances are copied to the character
5. Starting items populate the inventory
6. Starting equipment is placed in equipment slots

---

#### 7.3 Test Coverage

The project includes comprehensive automated and manual testing to ensure data integrity and system correctness.

**Automated Integration Tests:**

Location: `tests/cli_editor_tests.rs` (20 tests, 959 lines)

**Test Categories:**

1. **Class Editor Round-Trip Tests (4 tests)**

   - Proficiency preservation across serialization/deserialization
   - Spellcasting class data integrity
   - Legacy disablement handling
   - Migration path from old to new format

2. **Item Editor Round-Trip Tests (10 tests)**

   - All 6 item types (Weapon, Armor, Accessory, Consumable, Ammo, Quest)
   - All classification enums (WeaponClassification, ArmorClassification, AccessorySlot)
   - All consumable effect variants (HealHp, RestoreSp, CureCondition, BoostAttribute)
   - Field name validation (base_cost, sell_cost, max_charges, is_cursed, tags)

3. **Race Editor Round-Trip Tests (3 tests)**

   - Stat modifiers (all 7 attributes)
   - Resistances (all 8 types)
   - Special abilities preservation
   - Proficiencies and incompatible_item_tags arrays

4. **Legacy Data Compatibility Tests (4 tests)**
   - Classes without proficiencies field
   - Races without proficiencies/incompatible_item_tags
   - Items without tags/classifications
   - Hybrid data with both old and new fields

**Round-Trip Test Pattern:**

All integration tests follow this pattern to ensure data integrity:

```rust
// 1. Create test data structure
let test_item = create_test_weapon();

// 2. Serialize to RON format
let ron_string = ron::ser::to_string_pretty(&test_item, Default::default())?;

// 3. Write to temporary file
std::fs::write(&temp_file, &ron_string)?;

// 4. Read from file
let read_string = std::fs::read_to_string(&temp_file)?;

// 5. Deserialize back
let deserialized: Item = ron::from_str(&read_string)?;

// 6. Assert all fields match original
assert_eq!(test_item, deserialized);
```

**Manual Test Checklist:**

Location: `docs/explanation/phase5_manual_test_checklist.md` (24 test scenarios, 886 lines)

**Test Suites:**

1. **Class Editor - Proficiency System (4 tests)**

   - Standard proficiencies
   - Custom proficiencies with warnings
   - Editing existing proficiencies
   - Empty proficiencies

2. **Race Editor - Proficiencies and Tags (4 tests)**

   - Proficiencies and incompatible tags
   - Custom tags with warnings
   - Editing tags
   - No restrictions

3. **Item Editor - Classifications and Tags (5 tests)**

   - Weapon with classification and tags
   - Armor with classification
   - Alignment restrictions (Good/Evil/Any)
   - Accessory with magic classification
   - Custom tags with warnings

4. **Legacy Data Compatibility (3 tests)**

   - Load legacy class files
   - Load legacy race files
   - Load legacy item files

5. **Integration Testing (2 tests)**

   - Full workflow across all editors
   - Cross-editor data validation

6. **Error Handling (2 tests)**
   - Invalid input handling
   - File I/O error handling

**Test Execution:**

```bash
# Run automated tests
cargo test --all-features

# Manual testing
cargo build --release --bin antares-sdk
# Follow manual test checklist procedures
```

**Test Results:**

- All 307 automated tests pass (287 existing + 20 new integration tests)
- Zero clippy warnings with `-D warnings` flag
- > 80% code coverage for editor data structures
- All quality gates passing (fmt, check, clippy, test)

---

### 8. SDK and Content Creation Tools

#### 8.1 SDK Overview

The Antares SDK is split into two cooperating parts:

1. **Core SDK library (`src/sdk`)** for campaign loading, content databases, validation, formatting, and templates.
2. **Campaign Builder GUI (`sdk/campaign_builder`)** for end-to-end visual content authoring using eframe/egui.

All CLI tools are available via the unified `antares-sdk` binary (`src/bin/antares_sdk.rs`) with subcommands for validation and focused editing workflows.

#### 8.2 Content Editors

**Item Editor** (`cargo run --bin antares-sdk -- item`)

- Create and edit all item types (Weapon, Armor, Accessory, Consumable, Ammo, Quest)
- Set classifications and proficiency requirements
- Define magical bonuses and spell effects
- Manage tags for race restrictions
- Real-time validation with detailed error messages

**Class Editor** (`cargo run --bin antares-sdk -- class`)

- Define character classes with stat growth patterns
- Set proficiency requirements and restrictions
- Configure spell access (Cleric/Sorcerer/None)
- Define special abilities and level progression
- Export/import class definitions

**Race Editor** (`cargo run --bin antares-sdk -- race`)

- Create races with stat modifiers
- Set resistances and special abilities
- Define incompatible item tags
- Configure proficiency bonuses
- Visual validation of racial traits

**Map Builder** (`cargo run --bin antares-sdk -- map build`)

- Visual map editing with live preview
- Place events, NPCs, treasures, and encounters
- Define wall types and special tiles
- Export maps in RON format
- Validate map connectivity and event references

**Dialogue Editor** (`cargo run --bin dialogue_editor`)

- Create node-based dialogue trees
- Set conditional logic and requirements
- Define dialogue actions and consequences
- Test dialogue flow interactively
- Validate dialogue completeness and loops

**Quest Editor** (`cargo run --bin quest_editor`)

- Define quest objectives and prerequisites
- Set quest flags and completion conditions
- Link quests to NPCs and events
- Visual quest dependency graphs
- Validate quest progression paths

**Model Importer** (Campaign Builder GUI — Importer tab)

- Import `.obj` (Wavefront OBJ + MTL) and `.glb` (binary glTF) 3D model files
- Per-mesh color editing with imported material palette and custom color swatches
- Export as Creature, Item, Furniture, or Landscape RON asset with campaign-relative texture paths
- Landscape exports allocate `LandscapeMeshId` values from `LANDSCAPE_MESH_ID_MIN`, write mesh RON under `assets/meshes/landscape/`, upsert `data/landscape_mesh_registry.ron`, and upsert the configured `landscape_file`
- GLB embedded textures automatically extracted and written to `assets/textures/imported/` for creature/item/furniture assets or `assets/textures/landscape/<asset_stem>/` for landscape assets
- OBJ MTL texture maps copied to the target campaign texture directory on export
- Format-neutral importer state: `ObjImporterState` handles both OBJ and GLB workflows
- User-facing error messages for unsupported GLB features (external URI textures,
  missing POSITION data, unsupported primitive modes, no mesh primitives)
- Informational status messages for non-blocking features (multiple scenes, skinning,
  unsupported PBR channels)

#### 8.3 Validation Framework

**Campaign Validator** (`cargo run --bin antares-sdk -- campaign validate`)

- Comprehensive cross-reference validation
- Check for missing dependencies and broken links
- Validate data integrity across all content types
- Generate detailed validation reports
- Support for campaign-specific content

**Map Validator** (`cargo run --bin antares-sdk -- map validate`)

- Validate map structure and connectivity
- Check event references and NPC placement
- Verify wall and tile consistency
- Test map loading and performance
- Generate visual map validation reports

#### 8.4 Utility Tools

**Name Generator** (`cargo run --bin antares-sdk -- names`)

- Generate character names based on race
- Support for custom name pools
- Export name lists for use in content
- Configurable naming patterns

**Template System**

- Pre-built templates for common content types
- Rapid prototyping of items, characters, and encounters
- Customizable template parameters
- Template inheritance and modification

#### 8.5 SDK Architecture

```rust
/// Base trait for all content editors
pub trait ContentEditor<T> {
    fn create_new(&mut self) -> Result<(), EditorError>;
    fn edit_existing(&mut self, id: &str) -> Result<(), EditorError>;
    fn save(&mut self) -> Result<(), EditorError>;
    fn validate(&self) -> Result<Vec<ValidationError>, EditorError>;
    fn export(&self, format: ExportFormat) -> Result<String, EditorError>;
}

/// Validation framework
pub struct Validator {
    databases: GameData,
    error_collector: ErrorCollector,
}

impl Validator {
    pub fn validate_all(&mut self) -> ValidationResult {
        // Cross-reference validation across all content types
        // Check for missing dependencies
        // Validate data ranges and formats
        // Generate comprehensive error reports
    }

    pub fn validate_campaign(&mut self, campaign: &Campaign) -> ValidationResult {
        // Campaign-specific validation
        // Check override compatibility
        // Verify campaign metadata
    }
}

/// Template system for rapid content creation
pub struct TemplateRegistry {
    item_templates: HashMap<String, ItemTemplate>,
    character_templates: HashMap<String, CharacterTemplate>,
    encounter_templates: HashMap<String, EncounterTemplate>,
}
```

#### 8.6 Content Creation Workflow

1. **Planning**: Use templates to create initial content drafts
2. **Creation**: Use specialized editors to create detailed content
3. **Validation**: Run validation tools to ensure data integrity
4. **Testing**: Use campaign validator to test integration
5. **Packaging**: Bundle content into campaigns with metadata
6. **Distribution**: Share campaigns with override support

#### 8.7 Quality Assurance

**Automated Testing**

- Round-trip serialization tests for all data types
- Integration tests across all editors
- Performance benchmarks for content loading
- Memory usage validation

**Manual Testing**

- Editor usability testing workflows
- Content creation walkthroughs
- Cross-editor compatibility testing
- Error message clarity and usefulness

---

### 9. Testing Strategy

#### 9.1 Automated Tests

- **Unit Tests**: Combat math, stat calculations, dice rolling, character
  creation
- **Integration Tests**: Save/load, map transitions, combat flow, rest/food
  system
- **SDK Tests**: Editor round-trip tests, validation framework tests
- **Content Tests**: Data integrity, cross-reference validation

#### 9.2 Manual Testing

- **Editor Workflows**: Complete content creation workflows
- **Campaign Loading**: Campaign validation and loading tests
- **Content Integration**: Cross-editor compatibility testing
- **Playtesting**: Balance, difficulty curve, fun factor, progression curve

#### 9.3 Test Coverage

- **307 automated tests** covering core game logic
- **20 SDK integration tests** for editor functionality
- **24 manual test scenarios** for content creation workflows
- **>80% code coverage** for all critical systems

---

### 10. Future Enhancements

#### 10.1 Missing Core Features

**Save/Load Enhancements** (Priority: High)

- Additional save UX improvements and recovery tooling
- Save metadata/history management improvements
- Expanded compatibility/migration workflows
- Auto-save policy tuning and controls

**Procedural Content Generation** (Priority: Medium)

- Random dungeon generation algorithms
- Procedural quest generation
- Dynamic encounter creation
- Terrain generation utilities

#### 10.2 Advanced Features

**Multiplayer Party Management**

- Network-based multiplayer support
- Shared campaign experiences
- Cooperative gameplay mechanics

**Advanced AI Behaviors**

- Sophisticated monster AI patterns
- Dynamic difficulty adjustment
- Learning AI behaviors

**Audio and Visual Enhancements**

- Voice acting support
- Advanced visual effects
- Particle systems
- Environmental audio

**Platform Support**

- Controller support for consoles
- Mobile platform compatibility
- Web-based deployment options

#### 10.3 Content Expansion

**Modding Framework**

- Plugin architecture for custom content
- Lua scripting support
- Custom content loading mechanisms

**Advanced Campaign Features**

- Campaign branching and choices
- Dynamic world events
- Persistent world changes

**Extended Systems**

- Housing and base building
- Crafting system
- Economy simulation
- Reputation systems

---

### 11. Additional Systems Details

#### 11.1 Combat Positioning System

Party members are arranged in a 2x3 grid:

```text
[0] [1]
[2] [3]
[4] [5]
```

Combat positioning affects:

- Who can attack in melee (front row: 0,1,2,3)
- Wall blocking (left wall blocks position 2, right wall blocks position 3)
- Ranged attacks available to all
- Monster targeting preferences
- Spell effectiveness

#### 11.2 Character Age System

Characters age over time:

- Age tracked in years + day counter
- Aging affects stats after certain thresholds
- Death from old age possible
- Age acceleration from certain events/spells

#### 11.3 Resource Sharing

Party can share resources:

- Gold can be pooled or individual
- Food is party-wide
- Gems can be pooled or individual
- Items must be explicitly traded

Trade system returns:

- Success
- SourceHasNoItem
- TargetInventoryFull

#### 11.4 Map Special Events

Each map implements special event handlers:

```rust
pub trait MapSpecials {
    fn check_special(&mut self, position: Position, facing: Direction) -> EventResult;
    fn trigger_event(&mut self, event_id: EventId) -> EventResult;
}
```

Events can:

- Modify party state
- Change conditions
- Grant items/gold
- Teleport party
- Start combat
- Show dialogue
- Set quest flags

### 12. Additional Game Systems

#### 12.1 Character Creation System

**Stat Generation:**

- Each of 7 stats randomly rolled 3-18
- Player can reroll until satisfied
- Class eligibility determined by stat values
- Prime statistics must meet minimum thresholds

**Creation Flow:**

1. Generate random stats (3-18 for each)
2. Show eligible classes based on stats
3. Player selects class
4. Player selects race (may modify stats)
5. Player selects alignment (no stat effect)
6. Player selects sex (no stat effect)
7. Player enters name (max 15 characters)
8. Character saved to roster

**Starting Values:**

- Age: 18 years
- Level: 1
- HP: Maximum for class (modified by endurance)
- SP: Based on prime statistic
- Gold: 0
- Gems: 0
- Food: 10 units
- Experience: 0

#### 12.2 Food System

**Food Mechanics:**

- Each character carries individual food supply
- Maximum 40 food units per character
- 1 food unit = 1 day's supply
- Rest requires 1 food unit per character
- Rest fails if character has no food
- Create Food spell adds 6 units to caster's supply
- Food can be shared/traded between party members

#### 12.3 Rest System

**Rest Effects:**

- Restores all HP to maximum (unless inhibited)
- Restores all SP to maximum (unless inhibited)
- Consumes 1 food unit per character
- All party-wide protection spells expire
- Advances time by ~8 hours (via `GameState::advance_time`)
- Ages character by 1 day counter
- Triggers NPC merchant restock check (daily restock uses `GameTime::total_days()`)

**Rest Restrictions:**

- Cannot rest if too dangerous (map-dependent)
- Cannot rest without food
- May encounter monsters during rest (some wake asleep)
- Characters age 80+ may die from old age during rest

**Rest Locations:**

- Wilderness: possible but risky
- Dungeons: often too dangerous
- Towns/Inns: safest option

#### 12.4 Light System

**Light Mechanics:**

- Dark areas require light units to navigate
- 1 light unit consumed per dark square entered
- Light spell grants 1 light unit
- Lasting Light spell grants 20 light units
- Party tracks total light units available
- Without light, party must "feel" through darkness

**Light Display:**

- Protect command shows active light units
- Format: "Light (X)" where X = available units

#### 12.5 Training and Leveling

**Experience Requirements:**

- Level 1→2: ~2000 XP
- Each subsequent level approximately doubles
- Dead/stone/eradicated characters gain no XP

**Level Up Process:**

1. Accumulate required experience points
2. Visit training grounds in town
3. Pay training fee (gold cost increases with level)
4. Character advances one level
5. Gain HP (roll class-specific die, modified by endurance)
6. Possibly gain spell access (every other level)
7. Possibly gain special abilities (class-specific)

**HP Gain Per Level:**

```rust
pub enum HpGainDie {
    Knight => 1d12,      // 1-12 HP per level
    Paladin => 1d10,     // 1-10 HP per level
    Archer => 1d10,      // 1-10 HP per level
    Cleric => 1d8,       // 1-8 HP per level
    Robber => 1d8,       // 1-8 HP per level
    Sorcerer => 1d6,     // 1-6 HP per level
}
// Modified by Endurance attribute
```

**Spell Access:**

- Spell casters gain spells every other level
- Access to spell level = (character level + 1) / 2
- Level 1: Access to level 1 spells
- Level 3: Access to level 2 spells
- Level 5: Access to level 3 spells, etc.

**Class Spell Access:**

```rust
pub fn max_spell_level(character_level: u32, class: Class) -> u8 {
    let base_level = (character_level + 1) / 2;

    match class {
        Class::Cleric | Class::Sorcerer => {
            // Full casters get immediate access
            base_level.min(7) as u8
        }
        Class::Paladin | Class::Archer => {
            // Hybrid classes get delayed access
            if character_level < 3 {
                0 // No spells at levels 1-2
            } else {
                ((character_level - 2) / 2).min(7) as u8
            }
        }
        _ => 0, // Non-spellcasting classes
    }
}
```

**Special Abilities:**

- Knights: Multiple attacks per round at higher levels
- Paladins: Cleric spell access starting at level 3
- Archers: Sorcerer spell access starting at level 3
- Robbers: Improved lock picking and trap disarming
- Clerics: Full divine magic access from level 1
- Sorcerers: Full arcane magic access from level 1

#### 12.5.1 NPC Skill Training

NPC trainers offer skill rank increases for a gold fee, mirroring the NPC
level-up trainer flow. The full path is implemented:

1. **Authoring**: an NPC definition carries `skill_trainer` metadata (list of
   trainable skill IDs, fee formula, and optional level requirements).
2. **Dialogue action**: `DialogueAction::OpenSkillTraining { npc_id }` triggers
   `GameMode::SkillTraining` with the selected NPC's trainer data loaded.
3. **Service**: `SkillTrainingService::train_skill(character, skill_id, fee)` —
   validates affordability and rank cap, writes the new rank to
   `Character::skill_ranks`, deducts gold.
4. **UI**: `SkillTrainingScreen` shows available skills with current/next rank,
   gold cost, and a Buy button; mirrors the level-up trainer UX.
5. **SDK Authoring**: the Campaign Builder NPC editor exposes skill-trainer fields
   with skill-ID autocomplete and fee configuration.
6. **Validation**: the SDK validator cross-references all trainable skill IDs
   against the active skill database.

Auto-scaled skill ranks (from class/race grants and level scaling) are computed
on demand by `SkillResolver` and are **not** stored in `Character::skill_ranks`.
Only ranks paid for through NPC training are persisted.

#### 12.6 Item Charge System

**Charge Mechanics:**

- Many magical items have limited charges
- Detect Magic spell reveals remaining charges
- Items with 0 charges become useless
- Useless items cannot be recharged
- Recharge Item spell requires 1+ charges remaining

**Recharging:**

- Costs: 6 SP + 4 gems (Level 6 Sorcerer spell)
- Restores 1-4 charges to item
- Risk of spell failure (destroys item)
- Can only recharge items in caster's backpack

**Charge Consumption:**

- 1 charge consumed per spell cast from item
- Automatic depletion when item used
- No warning before last charge

#### 12.6a HUD Clock

The in-game HUD displays the current calendar date and time in the clock panel.

**Components:**

- `ClockTimeText` — Bevy marker component for the `"HH:MM"` time string.
- `ClockDateText` — Bevy marker component for the full calendar date string.

**Format:**

```text
HH:MM          ← ClockTimeText  (e.g. "08:00")
Y1 M3 D15      ← ClockDateText  (e.g. year 1, month 3, day 15)
```

The date string is produced by `format_clock_date(year, month, day)` in
`src/game/systems/hud.rs`, which returns `"Y{year} M{month} D{day}"`.

**Update system:**

`update_clock()` runs every frame, reads `GlobalState.time`, and writes both
text components:

```rust
// src/game/systems/hud.rs
fn update_clock(
    global_state: Res<GlobalState>,
    mut time_query:  Query<(&mut Text, &mut TextColor), (With<ClockTimeText>,  Without<ClockDateText>)>,
    mut date_query:  Query<(&mut Text, &mut TextColor), (With<ClockDateText>,  Without<ClockTimeText>)>,
) {
    let t = &global_state.0.time;
    for (mut text, _) in &mut time_query {
        **text = format_clock_time(t.hour, t.minute);
    }
    for (mut text, _) in &mut date_query {
        **text = format_clock_date(t.year, t.month, t.day);
    }
}
```

#### 12.7 Inn and Save System

**Inn Mechanics:**

- Inns are represented by innkeeper NPCs and referenced by string IDs (`InnkeeperId` / `NpcId`), not numeric town IDs
- Entering an `EnterInn` map event (which references an `innkeeper_id`) prompts the player to sign in and manage the party
- Party must sign in to save progress
- Answering "Yes" saves all character data to disk
- Characters are saved with current stats/conditions and a location (e.g., `CharacterLocation::AtInn(InnkeeperId)`)

**Save Data:**

- All character statistics
- Current location (e.g., `CharacterLocation::AtInn(InnkeeperId)` or a map ID)
- Inventory and equipment
- Quest progress and flags
- Party composition

**Loading:**

- Resume from the last innkeeper's inn where the party signed in
- Can form a different party from the roster on load
- Each inn (identified by its innkeeper ID) tracks which characters last visited and these locations are restored when loading

**Legacy / Migration Notes:**

- Older saves or campaign data that referenced numeric `TownId` values should be migrated to string `InnkeeperId` references (map `inn_id: 1` → `innkeeper_id: "tutorial_innkeeper_town"`). Tooling or migration helpers can be used to map legacy numeric inn references to canonical innkeeper NPC IDs so loads remain consistent with the new `CharacterLocation::AtInn(InnkeeperId)` format.

#### 12.8 Resource Management Commands

**Gather Command:**

- Transfers all gold/gems/food from party to one character
- Limited by character's maximum capacity
- Gold: unlimited capacity
- Gems: unlimited capacity
- Food: 40 unit maximum

**Share Command:**

- Evenly distributes gold/gems/food among all party members
- Rounds down if not evenly divisible
- Remainder stays with original holder

**Trade Command:**

- Transfer specific amounts or items between characters
- Source must have item/amount
- Destination must have capacity
- Returns: Success, NoItem, InventoryFull

#### 12.9 Search Mechanics

**Search Command:**

- Searches current square for hidden items/treasure
- Always search after defeating monsters
- Can search any square anytime
- Don't need to search immediately after combat
- May find: gold, gems, items, secret passages

**Search Results:**

- Success: Item/treasure found
- Failure: "You find nothing"
- Some squares have guaranteed finds
- Most treasure is random

#### 12.10 Unlock and Bash Mechanics

**Unlock (Pick Lock):**

- Allows character to attempt lock picking
- Robbers have best success chance
- Success: Door unlocked, traps disarmed, party can advance
- Failure: Door remains locked, may trigger trap
- Can retry, but each failure increases trap chance

**Bash:**

- Attempt to break down door with force
- Success: Door destroyed, party moves through
- Failure: Door remains, party doesn't move
- Either outcome may trigger traps
- No class restrictions

**Trap System:**

- Locked doors may be trapped
- Traps trigger on: failed unlock, any bash attempt
- Trap effects: damage, status conditions, teleport
- Successful unlock disarms traps

#### 12.11 Item System Details

**Item Classification:**

MM1 features over 200 unique items ranging from simple non-magical equipment to
complex magical artifacts with multiple powers.

**1. Non-Magical Items**

Basic equipment with no special properties:

- Simple weapons (Club, Dagger, Mace)
- Basic armor (Padded Armor, Leather Armor, Chain Mail)
- Standard shields (Small Shield, Large Shield)
- No bonuses, no charges, no magical effects
- Lowest cost, available in shops
- Cannot be detected by Detect Magic spell

**2. Enhanced Items (+1, +2, +3)**

Improved versions of basic equipment:

- Better damage/AC bonus
- Still non-magical (no special powers)
- Example: Club +1 (3/1), Dagger +2 (4/2)
- Higher cost, sometimes found as loot

**3. Magical Items with Equip Bonuses**

Items that grant permanent bonuses while equipped:

- Stat bonuses (Accuracy +6, Might +5)
- Resistances (Fire +20%, Cold +40%)
- Bonuses apply continuously when equipped
- No charges required
- Example: Battle Axe +1 with Fire +20%
- Detected by Detect Magic spell

**4. Magical Items with Use Powers**

Items with activated abilities:

- Cast spells (S1/4, C3/6)
- Grant temporary stat boosts
- Require charges to use
- Charges deplete with each use
- Example: Flaming Club (30 charges, casts Flame Arrow)
- Items with 0 charges become useless

**5. Complex Magical Items**

Items with both equip bonuses AND use powers:

- Permanent bonus when equipped
- Additional temporary effect when used
- Require charges for activated effect
- Example: Accurate Sword
  - Equip: Accuracy +6 (permanent)
  - Use: Accuracy +5 temporary (10 charges)

**6. Quest Items**

Special items for quest progression:

- Cannot be equipped (No Equip flag)
- May have magical properties
- May grant bonuses just by carrying
- Example: Ruby Whistle (Luck +2, 200 charges)

**7. Cursed Items**

Dangerous magical items:

- Cannot be unequipped without Remove Curse spell
- May have negative effects
- Example: Bag of Garbage, Mace of Undead
- Detected by Detect Magic spell

**Charge Mechanics:**

```rust
// Charge management
pub struct ChargeState {
    pub max_charges: u8,      // Maximum charges item can hold
    pub current_charges: u8,  // Charges remaining
}

impl ChargeState {
    pub fn use_charge(&mut self) -> bool {
        if self.current_charges > 0 {
            self.current_charges -= 1;
            true
        } else {
            false // Item is useless
        }
    }

    pub fn is_useless(&self) -> bool {
        self.max_charges > 0 && self.current_charges == 0
    }

    pub fn can_recharge(&self) -> bool {
        self.max_charges > 0 && self.current_charges > 0
    }
}
```

**Charge Rules:**

- Items with 0 current charges cannot be used
- Items with 0 charges cannot be recharged
- Recharge Item spell requires 1+ charges remaining
- Recharge restores 1-4 charges (risk of destroying item)
- Detect Magic spell reveals remaining charges

**Item Bonuses:**

**Permanent (Equip) Bonuses:**

- Applied when item is equipped
- Removed when item is unequipped
- Stored in `constant_bonus` field
- Examples: Accuracy +6, Fire +20%, Might +5

**Temporary (Use) Bonuses:**

- Applied when item is used
- Last for limited duration (combat or time-based)
- Consume one charge per use
- Stored in `temporary_bonus` field
- Examples: Might (Temp) +5, Speed (Temp) +5

**Spell Effects:**

- Items that cast spells when used
- Stored in `spell_effect` field
- Format: School + Level + Number (e.g., C1/5, S3/4)
- Consume charges like temporary bonuses

**Item Notation (MM1 Style):**

- **Weapon Damage**: "8/6" = 1-8 base damage, +6 to-hit and +6 damage
- **Armor AC**: "0/9" = +9 to Armor Class
- **Spell Reference**: "C1/5" = Cleric Level 1, Spell #5
- **Spell Reference**: "S3/4" = Sorcerer Level 3, Spell #4
- **Charges**: Number of uses remaining (shown by Detect Magic)

**Detection and Identification:**

- Detect Magic (S1/2): Reveals if item is magical
- Shows remaining charges for charged items
- Does not reveal specific bonuses or effects
- Essential for charge management

### 13. Architecture Evolution and Current Status

#### 13.1 Architectural Evolution

The Antares architecture has evolved significantly from its initial design:

**Phase 1: Foundation (Initial Architecture)**

- Basic layered design with domain, application, and utility layers
- Simple data-driven design with JSON/YAML formats
- Traditional game loop without ECS

**Phase 2: Content Creation (SDK Addition)**

- Comprehensive SDK layer added for content creation
- RON format adopted for all data files
- Validation framework and editor tools implemented
- Campaign system with override support

**Phase 3: Rendering Modernization (Bevy Integration)**

- Bevy ECS adopted for rendering and game loop
- Component-based architecture for visual systems
- Clean separation maintained between domain logic and presentation
- Future-proofed for advanced rendering features

**Phase 4: Advanced Systems (Dialogue & Campaigns)**

- Node-based dialogue system implemented
- Advanced campaign system with metadata and validation
- Character definition system for data-driven templates
- Proficiency system replacing legacy bit flags

**Phase 5: Calendar Time System (Months & Years)**

- `GameTime` extended from `{ day, hour, minute }` to `{ year, month, day, hour, minute }`
- Calendar constants `MONTHS_PER_YEAR = 12`, `DAYS_PER_MONTH = 30`, `DAYS_PER_YEAR = 360`
- `advance_minutes()` and `advance_days()` now roll day → month → year automatically
- `total_days()` added for cumulative-day arithmetic (NPC restock, event conditions)
- `GameTime::new_full(year, month, day, hour, minute)` constructor added alongside
  the backward-compatible `new(day, hour, minute)` (sets year=1, month=1)
- Serde backward compatibility: `year` and `month` default to `1` so existing save
  files and RON campaign data deserialize without modification
- `TimeCondition` extended with four new variants: `DuringMonths`, `AfterYear`,
  `BeforeYear`, `BetweenYears` — enabling seasonal and yearly event gating in RON
- `AfterDay` / `BeforeDay` updated to compare against `total_days()` (not raw `day`)
  preserving semantics of existing campaign data
- HUD clock renamed `ClockDayText` → `ClockDateText`, now shows `"Y{y} M{m} D{d}"`
- Campaign Builder SDK: `CampaignMetadataEditBuffer` gains `starting_year` and
  `starting_month` spinners; `apply_to()` uses `GameTime::new_full` with clamping
- NPC restock (`tick_restock`) updated to use `total_days()` for day-change detection,
  preventing incorrect multiple restocks per year on month rollover

**Phase 6: Sky System**

- `SkyConfig` struct added to `src/domain/world/types.rs` with twelve fields
  (day/dusk-dawn/night sky colors, sun count/color/size, star count/density,
  cloud coverage/color/density/speed). All fields `#[serde(default)]` for
  backward compatibility with existing map RON files.
- `is_outdoor: bool` and `sky: Option<SkyConfig>` fields added to `Map`; both
  default to `false`/`None` so existing maps load unchanged.
- `SkyConfig` exported from `src/domain/world/mod.rs`.
- `src/game/systems/sky.rs` — `SkyPlugin` registers `update_sky_background`
  (runs after `apply_time_advance`, before `update_ambient_light`):
  - Reads current map's `is_outdoor` flag and `sky: Option<SkyConfig>`.
  - Calls pure function `sky_color_for_time(config, time_of_day)` which
    interpolates between `day_sky_color`, `dusk_dawn_sky_color`, and
    `night_sky_color` using linear blending at Dawn/Dusk transition periods.
  - Writes the result to Bevy's global `ClearColor` resource.
  - Indoor maps use a fixed dark ambient color (`INDOOR_SKY_COLOR`).
- Constants: `INDOOR_SKY_COLOR`, `DEFAULT_OUTDOOR_DAY_SKY_COLOR`,
  `DEFAULT_OUTDOOR_NIGHT_SKY_COLOR`, `DEFAULT_OUTDOOR_DUSK_DAWN_SKY_COLOR`.
- Campaign Builder Map Editor `show_metadata_editor` extended with an
  Outdoor/Indoor toggle and a sky configuration panel (color pickers,
  sliders for sun/star/cloud parameters). `MapMetadata.is_outdoor` and
  `sky_config: Option<SkyConfig>` are persisted to map RON on save.
- Celestial bodies (sun discs, star field), cloud layer animation, and
  dawn/dusk opacity transitions are planned follow-on rendering work.

**Phase 7: Skill System (Level-Scaled Numeric Skills)**

- `src/domain/skills.rs` — `SkillDefinition`, `SkillDatabase`, `SkillScalingMode`
  (Flat/Linear/Step/Table), `SkillGrant`, `SkillGrantSource`, `PartySkillScope`,
  `SkillBreakdown`, `CharacterSkillRanks`, error types, and helper functions.
- `src/domain/skill_resolver.rs` — `SkillResolver` + `SkillResolverContext`:
  computes effective rank from auto-scaling + class/race grants + persistent ranks.
- `src/domain/skill_checks.rs` — `SkillCheckDifficulty`, `SkillCheckRequest`,
  `SkillCheckResult`, and `skill_check_for_character` / `evaluate_party_skill_scope`.
- `Character` gains `skill_ranks: CharacterSkillRanks` for persisted NPC-trained
  ranks. Auto-derived ranks are never stored.
- Classes and races carry `skill_grants: Vec<SkillGrant>` in their definitions.
- `DialogueCondition::SkillCheck` evaluates party skill scope deterministically.
- `DialogueAction::OpenSkillTraining` → `GameMode::SkillTraining` → NPC trainer
  UI → `SkillTrainingService::train_skill()` — full NPC skill training flow.
- Campaign Builder: Skills Editor tab, Class/Race skill-grant editing with
  autocomplete, cross-reference validation across all skill references.
- `skills.ron` present in base data, test campaign fixture, and tutorial campaign.

**Phase 8: Landscape and Vegetation Enhancement**

- `LandscapeDefinition.mesh_id: Option<LandscapeMeshId>` links authored landscape
  definitions to imported mesh registry entries.
- `LandscapeMeshDatabase` wraps `CreatureDatabase` for the mesh registry
  (`data/landscape_mesh_registry.ron`); mesh IDs allocated from `11000..=u32::MAX`.
- `Map.landscape_placements: Vec<LandscapePlacement>` — authored per-map static
  decoration placements; serialized with `skip_serializing_if = "Vec::is_empty"`.
- `TileVisualMetadata` expanded with terrain-specific vegetation fields:
  `tree_type`, `grass_density`, `foliage_density`, `rock_variant`,
  `water_flow_direction`, `snow_coverage`, `grass_blade_config`.
- `GrassBladeConfig` struct — per-tile custom grass blade geometry (length, width,
  tilt, curve, color variation).
- Runtime vegetation generated from `TerrainId` / `TerrainDefinition.vegetation`
  (Forest ID 13007 → procedural trees, Grass ID 13001 → procedural grass,
  Mountain ID 13008 → procedural rocks) and optionally refined by
  `TileVisualMetadata` fields.
- Campaign Builder: Landscape Editor with definition CRUD, mesh assignment ComboBox,
  delete (removes definition and prunes mesh registry entry), and quick-place section
  in the Map Editor inspector for placing imported landscape meshes on tiles.
- SDK validation: `LandscapeDatabase::validate_mesh_references`,
  `validate_placements`, `validate_map_placements` (blocking conflict detection).

**Phase 9: SDK Map Editor Inspector — Terrain Type Editing**

- Map Editor inspector: `Terrain` field changed from a read-only label to an
  editable `ComboBox` populated from `TerrainDatabase` (all built-in `TerrainId`
  values plus campaign-defined terrain). Selecting a new terrain ID calls `set_tile`
  (full undo/redo support), recalculates `tile.blocked`
  (Mountain ID 13008 and Water ID 13002 → blocked), and clears stale terrain-specific visual metadata.
- Clear root cause for "procedural trees cannot be removed": trees are generated by
  `TerrainDefinition.vegetation == Forest` (terrain ID 13007), not by `TileVisualMetadata`.
  The inspector now exposes the terrain type directly; changing to any non-Forest ID
  removes procedural trees.
- **Vegetation Authoring** section in inspector shows a yellow tip on Forest tiles:
  "Procedural trees come from Forest terrain — change terrain type above to remove them."
- `TerrainEditorState` gains `use_terrain_override: bool`; when false, `Apply`
  clears terrain-specific metadata instead of re-writing terrain definition defaults.
- Reset Vegetation / Clear Terrain Properties / Reset to Defaults buttons all
  properly invalidate position caches, preventing stale-state UI glitches.

**Phase 10: Vegetation Visual Improvement (Wind + GPU Instancing)**

- `src/domain/world/wind.rs` — `CampaignWindConfig` (7 fields, all serde-defaulted),
  `WindSystemKind` enum (`None` / `Sine` / `Perlin`), full RON round-trip tests.
  Loaded from `data/wind.ron`; missing file silently defaults to `None`.
- `src/game/resources/wind_config.rs` — `WindConfig(CampaignWindConfig)` Bevy
  resource, inserted by the campaign loader so rendering systems access wind
  parameters without coupling to `GameState`.
- `src/sdk/database.rs` — `ContentDatabase.wind: CampaignWindConfig` field;
  `load_campaign` reads `data/wind.ron` when present; absent file is not an error.
- `assets/shaders/grass.wgsl` — `ExtendedMaterial` vertex shader for Phase-6 grass.
  Wind bind group at `@group(2) @binding(100..102)` (avoids `StandardMaterial`'s
  low-index bindings); `None` / `Sine` / `Perlin` paths; `textureSampleLevel` in
  vertex stage; clip position recomputed after world-space displacement.
- `GrassWindExtension` / `GrassMaterial` (`src/game/systems/advanced_grass.rs`) —
  `ExtendedMaterial<StandardMaterial, GrassWindExtension>` type alias; migrated
  across all grass spawn, cache, and batch sites. `WindNoiseTexture` Bevy resource
  holds the 512×512 Perlin noise image (or 1×1 white placeholder).
- `assets/shaders/grass_instanced.wgsl` — Instanced grass vertex shader. Vertex
  buffer 0: per-vertex blade geometry (position, normal, UV, color). Vertex buffer
  1: per-instance `GrassInstance` struct at `@location(8-12)` (world position, wind
  phase, surface normal, scale, Y-rotation). Wind bind group at `@group(3)`.
  Reproduces Sine/Perlin wind paths and the three-stop vertex-color gradient.
- `src/game/systems/grass_instancing.rs` (new module) — full GPU instancing pipeline:
  `GrassRenderMode` resource (`PerEntity` / `Instanced`, default `Instanced`),
  `GrassInstanceGpu` (48-byte `repr(C)` bytemuck struct), `GrassInstancedPipeline`
  (`SpecializedMeshPipeline` wrapping `MeshPipeline`), `DrawGrassInstanced` render
  command chain, `GrassInstancingPlugin`. Uses `BinnedRenderPhaseType::NonMesh` to
  bypass GPU preprocessing. `GrassRenderWorldAvailable` marker prevents
  `SyncComponentPlugin` hook panic in MinimalPlugins test environments.
- `bytemuck = { version = "1", features = ["derive"] }` added as direct dependency.
- SDK `ContentDatabase.wind` field documents the per-campaign wind config alongside
  the existing content fields.

**Phase 11: Environment Rendering Phase 1 (Continuous Subdivided Terrain Chunks & Heightfield)**

- `src/game/components/terrain.rs` — `TerrainChunk { map_id, chunk_x, chunk_z }` component
  re-exported from `src/game/components/mod.rs`.
- `src/game/systems/terrain_height.rs` — `TerrainHeightField` Bevy resource synthesized
  deterministically from `Map` and `TerrainDatabase` via `TerrainHeightField::from_map`,
  with wall vertex pinning to `0.0`, water bed depression (`-0.15`), `TERRAIN_FOREST`
  flat-ground protection, outdoor `Fbm<Perlin>` micro-relief, smooth radial mountain peaks,
  bilinear `sample`, and central finite-difference `sample_normal`.
- `src/game/systems/terrain_chunks.rs` — `TERRAIN_CHUNK_SIZE = 16`, `build_terrain_chunk_mesh`
  (emitting continuous `TriangleList` meshes with positions, normals, world UVs, bilinear
  vertex colors, and generated tangents), and `build_water_chunk_mesh` for `Water` tiles.
- `src/sdk/game_config.rs` — `GraphicsConfig.terrain_subdivisions: u32` (serde default `4`,
  validated `1..=8`), exposed in `GraphicsConfigResource` (`src/bin/antares.rs`), Campaign
  Builder (`sdk/campaign_builder/src/config_editor.rs`), and campaign `config.ron` files.
- `src/game/systems/map.rs` — `MapRenderingPlugin` and `MapManagerPlugin` initialize
  `TerrainHeightField`; `spawn_map` spawns `ceil(W/16) * ceil(H/16)` `TerrainChunk` entities
  tagged with `MapEntity(map.id)` instead of per-tile floor/mountain/water meshes.

**Phase 12: Environment Rendering Phase 2 (Terrain Splatting, Triplanar Cliffs & Anti-Tiling)**

- `src/domain/world/terrain.rs` — `TerrainDefinition` extended with
  `normal_texture_path: Option<String>` (`#[serde(default)]`) and `uv_scale: f32`
  (`DEFAULT_TERRAIN_UV_SCALE = 1.0`), with built-in and campaign RON defaults.
- `src/sdk/validation.rs` — `CampaignValidationError::TerrainInvalid` (`Severity::Error`)
  and `Validator::validate_terrains()` wired into `Validator::validate_all()`, validating
  `uv_scale` in `(0.0, 32.0]`, `roughness` in `[0.0, 1.0]`, and campaign-relative path
  safety for `texture_path` and `normal_texture_path`.
- `src/game/systems/terrain_splat_material.rs` & `assets/shaders/terrain_splat.wgsl` —
  `TerrainSplatMaterial = ExtendedMaterial<StandardMaterial, TerrainSplatExtension>` bound
  at `@group(#{MATERIAL_BIND_GROUP}) @binding(100..=107)` with UUID-backed embedded shader
  handle `TERRAIN_SPLAT_SHADER_HANDLE`, `512x512xN` 2D array albedo/normal atlas builder
  (`TerrainSplatAtlasCache`), per-map `control_map` (`Rgba8Uint`) + `weight_map`
  (`Rgba8Unorm`), dual-cell stochastic UV de-tiling (`textureSampleGrad`), and triplanar
  steep-slope cliff projection (`world_normal.y < 0.75`).
- `src/sdk/game_config.rs`, `src/bin/antares.rs`, and `sdk/campaign_builder/` —
  `GraphicsConfig.terrain_splatting: bool` toggle (default `true`), Campaign Builder
  terrain editor fields for `normal_texture_path` and `uv_scale`, and `MaterialPlugin`
  registration in `antares.rs` with headless-safe asset init in `map.rs`.

**Phase 13: Environment Rendering Phase 3 (Normal Maps, Roughness Channels & Animated Water Shader)**

- `src/sdk/normal_map.rs` & `src/bin/generate_normal_map.rs` — Reusable wrap-around
  3x3 Sobel normal+roughness RGBA8 generator (`generate_normal_roughness_map`,
  `NormalMapConfig`, `NormalMapError`, `default_terrain_roughness_for_stem`) and
  `clap::Parser` CLI (`--input`/`--output` and `--terrain-dir` batch mode) producing
  all 12 `512x512` `*_n.png` terrain textures in `assets/textures/terrain/` and
  `campaigns/tutorial/assets/textures/terrain/`.
- `assets/shaders/terrain_splat.wgsl`, `src/game/systems/terrain_materials.rs`,
  `src/domain/world/terrain.rs`, and campaign `terrain.ron` files — Active tangent-space
  normal sampling from `normal_array` (TBN planar + Whiteout/UDN triplanar cliff
  normal blending) and per-texel roughness from `tex_n.a`, plus linear `normal_map_texture`
  attachment on `TerrainMaterialCache` for `WallType::Normal` walls.
- `src/game/components/terrain.rs` (`WaterChunk`), `src/game/systems/water_material.rs`
  (`WaterMaterial`, `WaterExtension`, `WaterUniform`, `WATER_SHADER_HANDLE`), and
  `assets/shaders/water.wgsl` — Translucent animated water surface (`y = 0.0`) with
  counter-scrolling dual-layer normal ripples via `globals.time`, Schlick Fresnel color
  blending, shoreline foam from `ATTRIBUTE_COLOR.a`, procedural `64x64` headless fallback,
  and `MaterialPlugin::<WaterMaterial>` registration in `src/bin/antares.rs`.

**Phase 14: Environment Rendering Phase 4 & Phase 5 (Ground-Height Snapping & Multi-Variant `.glb` Landscape Vegetation)**

- `src/game/systems/terrain_height.rs` — Added `MAX_TREE_TILT_RADIANS` (`8.0` degrees),
  `clamped_surface_tilt_quat`, and `clamped_surface_normal` to compute slope-clamped
  surface alignment quaternions and normals from `TerrainHeightField::sample_normal`.
- Ground-height snapping across all world entities — Extended `world::InstanceData` with
  `normal: [f32; 3]`, wired `GrassInstanceGpu` and `assets/shaders/grass_instanced.wgsl`
  (`align_to_normal`) alongside per-entity grass in `src/game/systems/advanced_grass.rs`,
  and snapped landscape/event/procedural props (`map.rs`, `procedural_meshes.rs`,
  `furniture_rendering.rs`, `events.rs`), dropped items (`dropped_item_visuals.rs`,
  `item_world_events.rs`), NPC/monster/recruitable actors, and the player camera +
  `MainLight` (`camera.rs`) to `TerrainHeightField::sample`.
- Legacy primitive tree & tree-PNG retirement — Deleted
  `src/game/systems/advanced_trees.rs`, `src/bin/generate_foliage_textures.rs` (and its
  `Cargo.toml` target), `tests/advanced_trees_integration_test.rs`,
  `tests/foliage_rendering_test.rs`, `tests/foliage_texture_spec_test.rs`, legacy
  `assets/textures/trees/` and `campaigns/tutorial/assets/textures/trees/` PNGs, and
  obsolete root inline-RON tree meshes; removed dead procedural tree/shrub spawn helpers
  and bark/foliage material caches from `procedural_meshes.rs` and `map.rs`, tree texture
  generation from `src/sdk/cli/texture_generator.rs`, and `SDK-TEX-03..=09` tree PNG
  checks from `sdk/campaign_builder/src/{asset_manager.rs,campaign_io.rs}`.
- Deterministic multi-variant `.glb` vegetation spawning — Replaced
  `try_spawn_terrain_tree_as_landscape_mesh` with
  `spawn_terrain_vegetation_as_landscape_mesh` in `src/game/systems/map.rs`, resolving
  all `TreeType` species (`Oak`, `Pine`, `Birch`, `Willow`, `Dead`, `Shrub`, `Palm`)
  through the 3-tier `.glb` landscape registry (`data/landscape.ron` species tags ->
  `data/landscape_mesh_registry.ron` -> thin `CreatureDefinition` `.ron` wrappers with
  `meshes: []` and `glb_path: Some(...)`), selecting variants deterministically via
  `splitmix64_hash`, applying deterministic yaw, `[0.85, 1.18]` scale jitter, and
  slope-clamped trunk tilt, and skipping with a rate-limited warning (zero primitive
  fallback) when a campaign defines no matching species entry.

#### 13.2 Current Architecture Compliance

**✅ Excellent Compliance Areas:**

- **Layer Architecture**: Clear separation between domain, application, game, and SDK layers
- **Data-Driven Design**: All content externalized in RON format with override support
- **Type Safety**: Consistent use of type aliases and strong typing throughout
- **Error Handling**: Comprehensive error types with detailed validation
- **Testing**: Extensive automated and manual test coverage
- **Calendar Time System**: `GameTime` fully extended with year/month; backward-compatible
  serde defaults; `total_days()` used consistently for cumulative-day comparisons
- **Event Conditions**: `TimeCondition` covers all time granularities (period, hour,
  day, month, year) with RON roundtrip support for all variants
- **Sky System**: `SkyConfig` on `Map`; `SkyPlugin` updates `ClearColor` per frame;
  Campaign Builder exposes full sky authoring; all fields backward-compatible via `#[serde(default)]`
- **Skill System**: Full implementation from domain definitions through NPC training UI,
  Campaign Builder authoring, and cross-reference validation; `Character::skill_ranks`
  stores only persisted training ranks; auto-derived ranks resolved on demand
- **Landscape / Vegetation**: `LandscapePlacement` on `Map`; `TileVisualMetadata`
  vegetation fields; mesh registry integration; Campaign Builder landscape editor and
  map inspector quick-place workflow; deterministic multi-variant `.glb` tree/shrub spawning and procedural grass/rock generation from terrain type
- **Wind System**: `domain::world::wind` module (`CampaignWindConfig`, `WindSystemKind`);
  `WindConfig` Bevy resource; `ContentDatabase.wind` SDK field; `grass.wgsl`
  ExtendedMaterial wind shader (Sine + Perlin); `grass_instanced.wgsl` instanced
  pipeline shader; `GrassInstancingPlugin` GPU instancing pipeline reducing entity
  count by ≥90% on grass-dense maps

**🔄 Areas Requiring Updates:**

- **Procedural generation depth**: Additional map/content generation systems remain a future expansion area
- **Celestial body rendering**: Sun disc, star field, cloud layer, and dawn/dusk opacity transitions are planned sky system follow-ons
- **Cross-layer cleanup**: Continue converging legacy examples and newer implementation details in long-form reference sections

#### 13.3 Architectural Strengths

1. **Scalability**: Layered design supports easy feature addition
2. **Maintainability**: Clear separation of concerns and well-documented systems
3. **Content Creation**: Comprehensive SDK enables rapid content development
4. **Future-Proofing**: Bevy ECS provides path to advanced features
5. **Data Integrity**: Validation framework prevents content corruption
6. **Performance**: ECS architecture enables efficient rendering and parallel processing

#### 13.4 Design Philosophy

The current architecture embodies these core principles:

- **Content First**: Easy content creation and validation
- **Developer Experience**: Comprehensive tooling and clear documentation
- **Performance**: Efficient systems without sacrificing clarity
- **Extensibility**: Clean interfaces for future feature addition
- **Reliability**: Robust error handling and validation

### 14. References

- Might and Magic 1 gameplay mechanics
- Might and Magic 1 Game Manual (1987)
- Might and Magic 1 Clue Book
- ScummVM MM1 engine implementation
- Classic CRPG design patterns
- Rust game development best practices
- Bevy ECS documentation and patterns
- RON format specification and best practices
