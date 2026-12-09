// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! `antares-sdk map build` — Interactive map builder REPL.
//!
//! Migrated from `src/bin/map_builder.rs`. The `npc` subcommand has been
//! removed (it only printed a deprecation notice). Use the campaign builder
//! and NPC database system for NPC placement instead.
//!
//! # Entry Point
//!
//! Call [`run_build`] to start the interactive REPL.
//!
//! # Commands
//!
//! - `new <id> <width> <height>` — Create new map
//! - `load <path>` — Load existing map RON file
//! - `set <x> <y> <terrain> [wall]` — Set single tile
//! - `fill <x1> <y1> <x2> <y2> <terrain> [wall]` — Fill rectangular region
//! - `bulk <terrain_csv> <wall> <blocked>` — Bulk-update tiles by terrain
//! - `event <x> <y> <type> <data>` — Add event
//! - `show` — Display map (ASCII art)
//! - `info` — Show map dimensions and event count
//! - `auto [on|off]` — Toggle auto-show after edits
//! - `save <path>` — Save map to RON file
//! - `help` — Show help
//! - `quit` / `exit` — Exit builder

use crate::domain::types::{MapId, Position, TerrainId};
use crate::domain::world::terrain::{
    builtin_terrain_db, TerrainDatabase, TERRAIN_DIRT, TERRAIN_FOREST, TERRAIN_GRASS,
    TERRAIN_GROUND, TERRAIN_ICE, TERRAIN_LAVA, TERRAIN_MOUNTAIN, TERRAIN_SAND, TERRAIN_SNOW,
    TERRAIN_STONE, TERRAIN_SWAMP, TERRAIN_WATER,
};
use crate::domain::world::{Map, MapEvent, Tile, WallType};
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use std::fs;
use std::io;

// ──────────────────────────────────────────────────────────────────────────────
// Map builder context
// ──────────────────────────────────────────────────────────────────────────────

/// Interactive map builder state.
///
/// Holds an optional in-progress [`Map`], the auto-show flag, and a
/// [`TerrainDatabase`] pre-loaded with all built-in terrain definitions for
/// tile construction.
pub struct MapBuilder {
    map: Option<Map>,
    auto_show: bool,
    /// Terrain database for seeding tile blocked flags in [`Tile::new`].
    terrain_db: TerrainDatabase,
}

impl MapBuilder {
    /// Creates a new map builder with no map loaded and auto-show enabled.
    pub fn new() -> Self {
        Self {
            map: None,
            auto_show: true,
            terrain_db: builtin_terrain_db(),
        }
    }

    /// Creates a new map with the specified dimensions.
    pub fn create_map(&mut self, id: MapId, width: u32, height: u32) {
        if width == 0 || height == 0 {
            println!("❌ Error: Width and height must be greater than 0");
            return;
        }

        if width > 255 || height > 255 {
            println!("⚠️  Warning: Large maps (>255 tiles) may have performance issues");
        }

        self.map = Some(Map::new(
            id,
            format!("Map {}", id),
            String::new(),
            width,
            height,
        ));
        println!("✅ Created {}x{} map with ID {}", width, height, id);

        if self.auto_show {
            self.show_map();
        }
    }

    /// Loads a map from a RON file.
    pub fn load_map(&mut self, path: &str) -> io::Result<()> {
        let contents = fs::read_to_string(path)?;
        let map: Map = ron::from_str(&contents).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("RON parse error: {}", e),
            )
        })?;

        self.map = Some(map);
        println!("✅ Loaded map from {}", path);

        if self.auto_show {
            self.show_map();
        }

        Ok(())
    }

    /// Sets a single tile at the given coordinates.
    pub fn set_tile(&mut self, x: i32, y: i32, terrain: TerrainId, wall: WallType) {
        let Some(ref mut map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        let pos = Position::new(x, y);
        if !map.is_valid_position(pos) {
            println!("❌ Error: Position ({}, {}) is out of bounds", x, y);
            return;
        }

        if let Some(tile) = map.get_tile_mut(pos) {
            *tile = Tile::new(x, y, terrain, wall, &self.terrain_db);
            println!("✅ Set tile at ({}, {}) to {}/{:?}", x, y, terrain, wall);

            if self.auto_show {
                self.show_map();
            }
        }
    }

    /// Fills a rectangular region with the specified terrain and wall type.
    pub fn fill_tiles(
        &mut self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        terrain: TerrainId,
        wall: WallType,
    ) {
        let Some(ref mut map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        let min_x = x1.min(x2);
        let max_x = x1.max(x2);
        let min_y = y1.min(y2);
        let max_y = y1.max(y2);

        let mut count = 0;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let pos = Position::new(x, y);
                if map.is_valid_position(pos) {
                    if let Some(tile) = map.get_tile_mut(pos) {
                        *tile = Tile::new(x, y, terrain, wall, &self.terrain_db);
                        count += 1;
                    }
                }
            }
        }

        println!("✅ Filled {} tiles with {}/{:?}", count, terrain, wall);

        if self.auto_show {
            self.show_map();
        }
    }

    /// Bulk-updates tiles whose current terrain is in `terrains_csv`.
    ///
    /// `terrains_csv` is a comma-separated list of terrain names or numeric IDs
    /// (case-insensitive). All matching tiles have their `wall_type` and
    /// `blocked` flag overwritten with the given values.
    ///
    /// # Example command
    ///
    /// ```text
    /// bulk Ground,Grass,Forest None false
    /// ```
    pub fn bulk_set_for_terrains(&mut self, terrains_csv: &str, wall: WallType, blocked: bool) {
        let Some(ref mut map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        let db = &self.terrain_db;
        let terrains: Vec<TerrainId> = terrains_csv
            .split(',')
            .map(|s| parse_terrain(s.trim(), db))
            .collect();

        let mut count = 0;
        for y in 0..map.height {
            for x in 0..map.width {
                let pos = Position::new(x as i32, y as i32);
                if let Some(tile) = map.get_tile_mut(pos) {
                    if terrains.contains(&tile.terrain) {
                        tile.wall_type = wall;
                        tile.blocked = blocked;
                        count += 1;
                    }
                }
            }
        }

        println!(
            "✅ Bulk updated {} tiles (terrains: {}, wall: {:?}, blocked: {})",
            count, terrains_csv, wall, blocked
        );

        if self.auto_show {
            self.show_map();
        }
    }

    /// Adds an event at the specified position.
    pub fn add_event(&mut self, x: i32, y: i32, event: MapEvent) {
        let Some(ref mut map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        let pos = Position::new(x, y);
        if !map.is_valid_position(pos) {
            println!("❌ Error: Position ({}, {}) is out of bounds", x, y);
            return;
        }

        map.add_event(pos, event);
        println!("✅ Added event at ({}, {})", x, y);

        if self.auto_show {
            self.show_map();
        }
    }

    /// Displays the current map as ASCII art.
    pub fn show_map(&self) {
        let Some(ref map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        println!("\n╔═══ Map {} ({}x{}) ═══╗", map.id, map.width, map.height);
        println!("     X-AXIS →");

        print!("   ");
        for x in 0..map.width {
            print!("{}", (x % 10));
        }
        println!();

        for y in 0..map.height {
            print!("{:2} ", y);
            for x in 0..map.width {
                let pos = Position::new(x as i32, y as i32);
                let Some(tile) = map.get_tile(pos) else {
                    // Defensive: get_tile only returns None for out-of-bounds
                    // positions, which shouldn't occur while iterating the map's
                    // own dimensions. Render a placeholder instead of panicking.
                    print!("?");
                    continue;
                };

                let c = if tile.wall_type != WallType::None {
                    match tile.wall_type {
                        WallType::Normal => '#',
                        WallType::Door => '+',
                        WallType::Torch => '*',
                        WallType::None => unreachable!(),
                    }
                } else if map.events.contains_key(&pos) {
                    '!'
                } else {
                    builtin_glyph(tile.terrain).unwrap_or('?')
                };
                print!("{}", c);
            }
            println!();
        }

        println!("↑");
        println!("Y");
        println!("A");
        println!("X");
        println!("I");
        println!("S");
        println!();
    }

    /// Shows map dimensions and event count.
    pub fn show_info(&self) {
        let Some(ref map) = self.map else {
            println!("❌ Error: No map loaded. Use 'new' or 'load' first.");
            return;
        };

        println!("\n╔═══ Map Information ═══╗");
        println!("ID: {}", map.id);
        println!("Dimensions: {}x{}", map.width, map.height);
        println!("Total tiles: {}", map.width * map.height);
        println!("Events: {}", map.events.len());
        println!("NPC Placements: {}", map.npc_placements.len());
        println!();
    }

    /// Saves the current map to a RON file.
    pub fn save_map(&self, path: &str) -> io::Result<()> {
        let Some(ref map) = self.map else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "No map loaded"));
        };

        let ron_string = ron::ser::to_string_pretty(map, ron::ser::PrettyConfig::default())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("RON error: {}", e)))?;

        fs::write(path, ron_string)?;
        println!("✅ Saved map to {}", path);
        Ok(())
    }

    /// Processes a REPL command line.
    ///
    /// Returns `true` if the REPL should continue, `false` if the user
    /// requested to quit.
    pub fn process_command(&mut self, line: &str) -> bool {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            return true;
        }

        match parts[0] {
            "new" => {
                if parts.len() != 4 {
                    println!("Usage: new <id> <width> <height>");
                    return true;
                }

                let id: MapId = match parts[1].parse() {
                    Ok(id) => id,
                    Err(_) => {
                        println!("❌ Error: Invalid map ID (must be a number)");
                        return true;
                    }
                };
                let width: u32 = match parts[2].parse() {
                    Ok(w) => w,
                    Err(_) => {
                        println!("❌ Error: Invalid width (must be a number)");
                        return true;
                    }
                };
                let height: u32 = match parts[3].parse() {
                    Ok(h) => h,
                    Err(_) => {
                        println!("❌ Error: Invalid height (must be a number)");
                        return true;
                    }
                };
                self.create_map(id, width, height);
            }
            "load" => {
                if parts.len() != 2 {
                    println!("Usage: load <path>");
                    return true;
                }
                if let Err(e) = self.load_map(parts[1]) {
                    println!("❌ Error: {}", e);
                }
            }
            "set" => {
                if parts.len() < 4 || parts.len() > 5 {
                    println!("Usage: set <x> <y> <terrain> [wall]");
                    return true;
                }
                let x: i32 = match parts[1].parse() {
                    Ok(x) => x,
                    Err(_) => {
                        println!("❌ Error: Invalid X coordinate");
                        return true;
                    }
                };
                let y: i32 = match parts[2].parse() {
                    Ok(y) => y,
                    Err(_) => {
                        println!("❌ Error: Invalid Y coordinate");
                        return true;
                    }
                };
                let terrain = parse_terrain(parts[3], &self.terrain_db);
                let wall = if parts.len() == 5 {
                    parse_wall(parts[4])
                } else {
                    WallType::None
                };
                self.set_tile(x, y, terrain, wall);
            }
            "fill" => {
                if parts.len() < 6 || parts.len() > 7 {
                    println!("Usage: fill <x1> <y1> <x2> <y2> <terrain> [wall]");
                    return true;
                }
                let x1: i32 = match parts[1].parse() {
                    Ok(x) => x,
                    Err(_) => {
                        println!("❌ Error: Invalid X1 coordinate");
                        return true;
                    }
                };
                let y1: i32 = match parts[2].parse() {
                    Ok(y) => y,
                    Err(_) => {
                        println!("❌ Error: Invalid Y1 coordinate");
                        return true;
                    }
                };
                let x2: i32 = match parts[3].parse() {
                    Ok(x) => x,
                    Err(_) => {
                        println!("❌ Error: Invalid X2 coordinate");
                        return true;
                    }
                };
                let y2: i32 = match parts[4].parse() {
                    Ok(y) => y,
                    Err(_) => {
                        println!("❌ Error: Invalid Y2 coordinate");
                        return true;
                    }
                };
                let terrain = parse_terrain(parts[5], &self.terrain_db);
                let wall = if parts.len() == 7 {
                    parse_wall(parts[6])
                } else {
                    WallType::None
                };
                self.fill_tiles(x1, y1, x2, y2, terrain, wall);
            }
            "bulk" => {
                if parts.len() != 4 {
                    println!("Usage: bulk <terrain_csv> <wall> <blocked>");
                    return true;
                }
                let terrains_csv = parts[1];
                let wall = parse_wall(parts[2]);
                let blocked = match parts[3].to_lowercase().as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        println!("❌ Error: blocked must be 'true' or 'false'");
                        return true;
                    }
                };
                self.bulk_set_for_terrains(terrains_csv, wall, blocked);
            }
            "event" => {
                if parts.len() < 5 {
                    println!("Usage: event <x> <y> <type> <data>");
                    return true;
                }
                let x: i32 = match parts[1].parse() {
                    Ok(v) => v,
                    Err(_) => {
                        println!("❌ Error: Invalid x coordinate");
                        return true;
                    }
                };
                let y: i32 = match parts[2].parse() {
                    Ok(v) => v,
                    Err(_) => {
                        println!("❌ Error: Invalid y coordinate");
                        return true;
                    }
                };
                let event_type = parts[3];
                let data = parts[4..].join(" ");

                let event = match event_type {
                    "encounter" => MapEvent::Encounter {
                        name: format!("Encounter at ({}, {})", x, y),
                        description: data,
                        monster_group: vec![],
                        time_condition: None,
                        facing: None,
                        proximity_facing: false,
                        rotation_speed: None,
                        combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
                    },
                    "treasure" => MapEvent::Treasure {
                        name: format!("Treasure at ({}, {})", x, y),
                        description: data,
                        loot: vec![],
                        mesh_id: None,
                        dialogue_id: None,
                    },
                    "sign" => MapEvent::Sign {
                        name: format!("Sign at ({}, {})", x, y),
                        description: String::new(),
                        text: data,
                        time_condition: None,
                        facing: None,
                        mesh_id: None,
                        dialogue_id: None,
                    },
                    "trap" => MapEvent::Trap {
                        name: format!("Trap at ({}, {})", x, y),
                        description: data,
                        damage: 10,
                        effect: None,
                    },
                    _ => {
                        println!(
                            "❌ Error: Unknown event type. Use: encounter, treasure, sign, trap"
                        );
                        return true;
                    }
                };

                self.add_event(x, y, event);
            }
            "show" => {
                self.show_map();
            }
            "auto" => {
                if parts.len() != 2 {
                    println!("Usage: auto [on|off]");
                    println!("Current: {}", if self.auto_show { "ON" } else { "OFF" });
                    return true;
                }
                match parts[1] {
                    "on" => {
                        self.auto_show = true;
                        println!("✅ Auto-show enabled");
                    }
                    "off" => {
                        self.auto_show = false;
                        println!("✅ Auto-show disabled");
                    }
                    _ => println!("Usage: auto [on|off]"),
                }
            }
            "info" => {
                self.show_info();
            }
            "save" => {
                if parts.len() != 2 {
                    println!("Usage: save <path>");
                    return true;
                }
                if let Err(e) = self.save_map(parts[1]) {
                    println!("❌ Error: {}", e);
                }
            }
            "help" => {
                print_help();
            }
            "quit" | "exit" => {
                println!("Goodbye!");
                return false;
            }
            _ => {
                println!(
                    "Unknown command: {}. Type 'help' for available commands.",
                    parts[0]
                );
            }
        }

        true
    }
}

impl Default for MapBuilder {
    fn default() -> Self {
        Self::new()
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Free-standing helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Returns the ASCII display glyph for a built-in terrain ID, or `None` for
/// custom campaign terrain.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::{TERRAIN_GROUND, TERRAIN_WATER};
/// use antares::sdk::cli::map_builder::builtin_glyph;
///
/// assert_eq!(builtin_glyph(TERRAIN_GROUND), Some('.'));
/// assert_eq!(builtin_glyph(TERRAIN_WATER), Some('~'));
/// assert_eq!(builtin_glyph(99999), None);
/// ```
pub fn builtin_glyph(id: TerrainId) -> Option<char> {
    match id {
        TERRAIN_GROUND => Some('.'),
        TERRAIN_GRASS => Some(','),
        TERRAIN_WATER => Some('~'),
        TERRAIN_LAVA => Some('^'),
        TERRAIN_SWAMP => Some('%'),
        TERRAIN_STONE => Some('░'),
        TERRAIN_DIRT => Some(':'),
        TERRAIN_FOREST => Some('♣'),
        TERRAIN_MOUNTAIN => Some('▲'),
        TERRAIN_SAND => Some('~'),
        TERRAIN_SNOW => Some('*'),
        TERRAIN_ICE => Some('≈'),
        _ => None,
    }
}

/// Parses a terrain name (case-insensitive) or numeric ID into a [`TerrainId`].
///
/// Looks up the name in the provided [`TerrainDatabase`], so campaign-specific
/// terrain types are recognised in addition to all built-in terrain names.
/// Unrecognised names default to [`TERRAIN_GROUND`] with a warning.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GRASS};
/// use antares::sdk::cli::map_builder::parse_terrain;
///
/// let db = builtin_terrain_db();
/// assert_eq!(parse_terrain("grass", &db), TERRAIN_GRASS);
/// assert_eq!(parse_terrain("Grass", &db), TERRAIN_GRASS);
/// ```
pub fn parse_terrain(s: &str, db: &TerrainDatabase) -> TerrainId {
    // Try to parse as a numeric ID first (for custom campaign terrain)
    if let Ok(id) = s.trim().parse::<TerrainId>() {
        return id;
    }
    // Case-insensitive name lookup in the terrain database
    let lower = s.trim().to_lowercase();
    if let Some(def) = db
        .all_definitions()
        .into_iter()
        .find(|d| d.name.to_lowercase() == lower)
    {
        return def.id;
    }
    println!("⚠️  Unknown terrain '{}', using Ground", s);
    TERRAIN_GROUND
}

/// Parses a wall type name (case-insensitive) into a [`WallType`].
///
/// Unrecognised names default to [`WallType::None`] with a warning.
pub fn parse_wall(s: &str) -> WallType {
    match s.to_lowercase().as_str() {
        "none" => WallType::None,
        "normal" | "wall" => WallType::Normal,
        "door" => WallType::Door,
        "torch" => WallType::Torch,
        _ => {
            println!("⚠️  Unknown wall type '{}', using None", s);
            WallType::None
        }
    }
}

/// Prints the interactive help text to stdout.
pub fn print_help() {
    println!("\n╔═══ Map Builder Commands ═══╗");
    println!("bulk <terrains_csv> <wall> <blocked> - Update tiles whose terrain is in comma-separated list");
    println!("\n📋 Map Creation:");
    println!("  new <id> <width> <height>     Create new map (id must be a number)");
    println!("  load <path>                    Load existing map RON file");
    println!("  save <path>                    Save map to RON file");
    println!("\n✏️  Editing:");
    println!("  set <x> <y> <terrain> [wall]  Set single tile");
    println!("  fill <x1> <y1> <x2> <y2> <terrain> [wall]");
    println!("                                 Fill rectangular region");
    println!("\n🎭 Content:");
    println!("  event <x> <y> <type> <data>    Add event");
    println!("    Types: encounter, treasure, sign, trap");
    println!("\n👁️  Viewing:");
    println!("  show                           Display map (ASCII)");
    println!("  info                           Show map details");
    println!("  auto [on|off]                  Toggle auto-show after edits (default: ON)");
    println!("\n⚙️  Other:");
    println!("  help                           Show this help");
    println!("  quit                           Exit builder");
    println!("\n🎨 Terrain Types:");
    println!("  ground, grass, water, lava, swamp, stone, dirt, forest, mountain");
    println!("\n🧱 Wall Types:");
    println!("  none, normal, door, torch");
    println!("\n📝 EXAMPLES:");
    println!("  new 0 16 16                    Create 16x16 map with ID 0");
    println!("  fill 0 0 15 15 grass           Fill entire map with grass");
    println!("  set 8 8 stone normal           Place stone wall at center");
    println!("  set 8 9 stone door             Place door south of wall");
    println!("  event 5 5 sign Welcome!        Add welcome sign");
    println!("  save data/my_map.ron           Save to data directory");
    println!("  auto off                       Disable auto-show");
    println!();
}

// ──────────────────────────────────────────────────────────────────────────────
// Public entry point
// ──────────────────────────────────────────────────────────────────────────────

/// Run the interactive map builder REPL.
///
/// Starts `rustyline` with command history (stored in `data/.map_builder_history`),
/// then loops processing commands until the user types `quit` or `exit`.
///
/// # Errors
///
/// Returns `Err` only if `rustyline` fails to initialise (which is not
/// expected in normal operation).
// Command-history load/save/append are best-effort convenience features; a
// failure (e.g. missing history file on first run) is intentionally ignored so
// the interactive builder still works.
#[allow(clippy::let_underscore_must_use)]
pub fn run_build() -> Result<(), Box<dyn std::error::Error>> {
    println!("╔═══════════════════════════════════════╗");
    println!("║   Antares RPG - Map Builder v1.0     ║");
    println!("╚═══════════════════════════════════════╝");
    println!("\nType 'help' for available commands.");
    println!("Type 'quit' or 'exit' to exit.");
    println!("Use ↑/↓ arrow keys for command history.\n");

    let mut builder = MapBuilder::new();
    let mut rl = DefaultEditor::new()?;

    let history_file = "data/.map_builder_history";
    let _ = rl.load_history(history_file);

    loop {
        match rl.readline("> ") {
            Ok(line) => {
                let line = line.trim();
                if !line.is_empty() {
                    let _ = rl.add_history_entry(line);
                    if !builder.process_command(line) {
                        break;
                    }
                }
            }
            Err(ReadlineError::Interrupted) => {
                println!("^C");
                println!("Use 'quit' or 'exit' to exit.");
            }
            Err(ReadlineError::Eof) => {
                println!("^D");
                break;
            }
            Err(err) => {
                eprintln!("Error reading input: {}", err);
                break;
            }
        }
    }

    let _ = rl.save_history(history_file);
    println!("Goodbye!");
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::terrain::{
        TERRAIN_FOREST, TERRAIN_GRASS, TERRAIN_GROUND, TERRAIN_STONE, TERRAIN_WATER,
    };

    #[test]
    fn test_parse_terrain() {
        let db = builtin_terrain_db();
        assert_eq!(parse_terrain("ground", &db), TERRAIN_GROUND);
        assert_eq!(parse_terrain("grass", &db), TERRAIN_GRASS);
        assert_eq!(parse_terrain("water", &db), TERRAIN_WATER);
        assert_eq!(parse_terrain("FOREST", &db), TERRAIN_FOREST);
    }

    #[test]
    fn test_parse_terrain_resolves_custom_campaign_terrain_by_name() {
        use crate::domain::world::terrain::{
            TerrainDefinition, TerrainMeshStyle, TerrainVegetation, DEFAULT_TERRAIN_UV_SCALE,
        };

        let custom_id: TerrainId = 13100;
        let mut db = builtin_terrain_db();
        db.add(TerrainDefinition {
            id: custom_id,
            name: "Volcanic Rock".to_string(),
            texture_path: "assets/textures/terrain/volcanic_rock.png".to_string(),
            roughness: 0.9,
            mesh_style: TerrainMeshStyle::Flat,
            vegetation: TerrainVegetation::None,
            blocked: false,
            height: 0.0,
            color: [0.3, 0.1, 0.1],
            normal_texture_path: None,
            uv_scale: DEFAULT_TERRAIN_UV_SCALE,
        })
        .unwrap();

        assert_eq!(parse_terrain("Volcanic Rock", &db), custom_id);
        assert_eq!(parse_terrain("volcanic rock", &db), custom_id);
        // Unknown name returns TERRAIN_GROUND
        assert_eq!(parse_terrain("nonexistent", &db), TERRAIN_GROUND);
        // Numeric ID passes through
        assert_eq!(parse_terrain("13100", &db), custom_id);
    }

    #[test]
    fn test_parse_wall() {
        assert_eq!(parse_wall("none"), WallType::None);
        assert_eq!(parse_wall("normal"), WallType::Normal);
        assert_eq!(parse_wall("door"), WallType::Door);
        assert_eq!(parse_wall("TORCH"), WallType::Torch);
    }

    #[test]
    fn test_create_map() {
        let mut builder = MapBuilder::new();
        builder.create_map(1, 10, 10);
        assert!(builder.map.is_some());

        let map = builder.map.unwrap();
        assert_eq!(map.id, 1);
        assert_eq!(map.width, 10);
        assert_eq!(map.height, 10);
    }

    #[test]
    fn test_get_tile_out_of_bounds_returns_none_without_panic() {
        // show_map now uses `let Some(tile) = map.get_tile(pos) else { .. }`
        // instead of `.unwrap()`. Verify get_tile returns None (rather than
        // panicking) for positions outside the map bounds.
        let mut builder = MapBuilder::new();
        builder.create_map(1, 3, 3);
        let map = builder.map.as_ref().unwrap();

        // In-bounds positions still resolve to a tile.
        assert!(map.get_tile(Position::new(0, 0)).is_some());
        assert!(map.get_tile(Position::new(2, 2)).is_some());

        // Out-of-bounds positions are handled gracefully.
        assert!(map.get_tile(Position::new(3, 0)).is_none());
        assert!(map.get_tile(Position::new(0, 3)).is_none());
        assert!(map.get_tile(Position::new(-1, 0)).is_none());
        assert!(map.get_tile(Position::new(100, 100)).is_none());
    }

    #[test]
    fn test_show_map_does_not_panic() {
        // Regression guard for the show_map tile-rendering change: displaying a
        // freshly created map must not panic.
        let mut builder = MapBuilder::new();
        builder.auto_show = false;
        builder.create_map(1, 4, 4);
        builder.show_map();
    }

    #[test]
    fn test_set_tile() {
        let mut builder = MapBuilder::new();
        builder.create_map(1, 10, 10);
        builder.set_tile(5, 5, TERRAIN_WATER, WallType::None);

        let map = builder.map.as_ref().unwrap();
        let tile = map.get_tile(Position::new(5, 5)).unwrap();
        assert_eq!(tile.terrain, TERRAIN_WATER);
    }

    #[test]
    fn test_add_event() {
        let mut builder = MapBuilder::new();
        builder.create_map(1, 10, 10);

        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: String::new(),
            text: "Test sign".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        builder.add_event(3, 3, event);

        let map = builder.map.as_ref().unwrap();
        assert!(map.get_event(Position::new(3, 3)).is_some());
    }

    #[test]
    fn test_fill_tiles() {
        let mut builder = MapBuilder::new();
        builder.create_map(1, 10, 10);
        builder.fill_tiles(0, 0, 9, 0, TERRAIN_GROUND, WallType::Normal);

        let map = builder.map.as_ref().unwrap();
        for x in 0..10 {
            let tile = map.get_tile(Position::new(x, 0)).unwrap();
            assert_eq!(tile.wall_type, WallType::Normal);
        }
    }

    #[test]
    fn test_bulk_set_for_terrains() {
        let mut builder = MapBuilder::new();
        builder.create_map(1, 5, 5);

        builder.set_tile(1, 1, TERRAIN_FOREST, WallType::Normal);
        if let Some(ref mut map) = builder.map {
            map.get_tile_mut(Position::new(1, 1)).unwrap().blocked = true;
        }

        builder.set_tile(2, 2, TERRAIN_GROUND, WallType::Normal);
        if let Some(ref mut map) = builder.map {
            map.get_tile_mut(Position::new(2, 2)).unwrap().blocked = true;
        }

        builder.set_tile(3, 3, TERRAIN_STONE, WallType::Normal);
        if let Some(ref mut map) = builder.map {
            map.get_tile_mut(Position::new(3, 3)).unwrap().blocked = true;
        }

        builder.bulk_set_for_terrains("Ground,Forest", WallType::None, false);

        let map = builder.map.as_ref().unwrap();
        let t11 = map.get_tile(Position::new(1, 1)).unwrap();
        assert_eq!(t11.wall_type, WallType::None);
        assert!(!t11.blocked);

        let t22 = map.get_tile(Position::new(2, 2)).unwrap();
        assert_eq!(t22.wall_type, WallType::None);
        assert!(!t22.blocked);

        let t33 = map.get_tile(Position::new(3, 3)).unwrap();
        assert_eq!(t33.wall_type, WallType::Normal);
        assert!(t33.blocked);
    }

    #[test]
    fn test_default_builder_has_no_map() {
        let builder = MapBuilder::default();
        assert!(builder.map.is_none());
        assert!(builder.auto_show);
    }
}
