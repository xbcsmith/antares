// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Batch GLB migration tool for antares campaigns.
//!
//! Replaces inline RON mesh data (`meshes: [...]`) with GLB-backed definitions
//! (`glb_path: Some("assets/meshes/...")`, `meshes: []`) across all five
//! registry types in a campaign.
//!
//! # Subcommands
//!
//! ## `stems` — deduplicated rename-guide (START HERE)
//!
//! Outputs one row per unique GLB stem across **all** registry types.
//! Use this first to know exactly what filenames your GLB files must have.
//!
//! ```bash
//! # Full table — every stem the campaign expects
//! glb-migrate stems --campaign campaigns/testing_gltf
//!
//! # Only stems that still need a GLB file
//! glb-migrate stems --campaign campaigns/testing_gltf --needs-glb-only
//!
//! # Machine-readable: plain sorted list — pipe into rename/copy scripts
//! glb-migrate stems --campaign campaigns/testing_gltf --needs-glb-only --plain
//! ```
//!
//! Example pipeline — rename a directory of arbitrary GLBs in one shot:
//!
//! ```bash
//! # See what stems need files
//! glb-migrate stems --campaign campaigns/testing_gltf --needs-glb-only --plain
//!
//! # Then migrate once GLBs are named correctly
//! glb-migrate migrate --campaign campaigns/testing_gltf --glb-dir /path/to/glbs
//! ```
//!
//! ## `list` — per-entry table (every registry entry individually)
//!
//! ```bash
//! # Pretty table (default)
//! glb-migrate list --campaign campaigns/testing_gltf
//!
//! # Only entries that still need a GLB
//! glb-migrate list --campaign campaigns/testing_gltf --needs-glb-only
//!
//! # Just stems, one per line — perfect for scripting
//! glb-migrate list --campaign campaigns/testing_gltf --stems-only
//!
//! # Stems that still need a GLB — pipe into a rename/copy loop
//! glb-migrate list --campaign campaigns/testing_gltf --needs-glb-only --stems-only
//!
//! # Only certain registry types
//! glb-migrate list --campaign campaigns/testing_gltf --type creatures,landscape
//! ```
//!
//! Example `--stems-only` pipeline — copy matching source files in one shot:
//!
//! ```bash
//! glb-migrate list --campaign campaigns/testing_gltf --needs-glb-only --stems-only \
//!   | while read stem; do
//!       cp "/path/to/exports/$stem.glb" /tmp/my_glbs/ 2>/dev/null \
//!         || echo "MISSING: $stem.glb"
//!     done
//! ```
//!
//! ## `migrate` — copy GLBs and rewrite RON files
//!
//! ```bash
//! # Dry-run: show what would change without touching files
//! glb-migrate migrate --campaign campaigns/testing_gltf --glb-dir /tmp/my_glbs --dry-run
//!
//! # Live migration
//! glb-migrate migrate --campaign campaigns/testing_gltf --glb-dir /tmp/my_glbs
//!
//! # Only certain registry types
//! glb-migrate migrate --campaign campaigns/testing_gltf --glb-dir /tmp/my_glbs --type creatures
//! ```
//!
//! # Registry types covered
//!
//! | Type      | Registry file                       |
//! |-----------|-------------------------------------|
//! | creatures | `data/creatures.ron`                |
//! | landscape | `data/landscape_mesh_registry.ron`  |
//! | furniture | `data/furniture_mesh_registry.ron`  |
//! | items     | `data/item_mesh_registry.ron`       |
//! | objects   | `data/object_mesh_registry.ron`     |
//!
//! # GLB destination layout
//!
//! | Registry type | RON asset path                             | GLB written to                              |
//! |---------------|--------------------------------------------|---------------------------------------------|
//! | creature      | `assets/creatures/{stem}.ron`              | `assets/meshes/creatures/{stem}.glb`        |
//! | landscape     | `assets/meshes/landscape/{cat}/{stem}.ron` | `assets/meshes/landscape/{cat}/{stem}.glb`  |
//! | furniture     | `assets/furniture/{cat}/{stem}.ron`        | `assets/meshes/furniture/{cat}/{stem}.glb`  |
//! | item          | `assets/items/{cat}/{stem}.ron`            | `assets/meshes/items/{cat}/{stem}.glb`      |
//! | object        | `assets/meshes/objects/{stem}.ron`         | `assets/meshes/objects/{stem}.glb`          |

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use antares::domain::visual::{CreatureDefinition, CreatureReference};
use clap::{Parser, Subcommand, ValueEnum};
use thiserror::Error;

// ─── CLI ─────────────────────────────────────────────────────────────────────

/// Batch GLB migration tool for antares campaigns.
#[derive(Parser, Debug)]
#[command(name = "glb-migrate", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print a deduplicated rename-guide: one row per unique GLB stem.
    ///
    /// Unlike `list` (which shows every registry entry individually), `stems`
    /// groups all entries by their stem so you can see **exactly which GLB
    /// filenames you need to create** — along with every destination each stem
    /// serves.  Multiple entries can share the same stem; one GLB file satisfies
    /// all of them.
    ///
    /// **Start here** before running `migrate`.
    Stems {
        /// Campaign root directory (e.g. `campaigns/testing_gltf`).
        #[arg(long, value_name = "DIR")]
        campaign: PathBuf,

        /// Print only stems that still need a GLB file.
        #[arg(long)]
        needs_glb_only: bool,

        /// Machine-readable output: one stem per line, sorted and deduplicated.
        ///
        /// Useful for piping into rename/copy shell scripts.
        #[arg(long)]
        plain: bool,
    },

    /// List every RON mesh entry with the GLB filename stem it expects.
    ///
    /// Use this to produce the exact list of names your GLB files must have
    /// before running `migrate`.
    List {
        /// Campaign root directory (e.g. `campaigns/testing_gltf`).
        #[arg(long, value_name = "DIR")]
        campaign: PathBuf,

        /// Registry types to include.  Defaults to all types.
        #[arg(long, value_enum, value_delimiter = ',', default_values_t = RegistryKind::all())]
        r#type: Vec<RegistryKind>,

        /// Print only entries that are NOT yet GLB-backed.
        #[arg(long)]
        needs_glb_only: bool,

        /// Print only the stem names, one per line — no headers or decoration.
        ///
        /// Useful for piping into rename/copy shell scripts.
        /// Combines with `--needs-glb-only`.
        #[arg(long)]
        stems_only: bool,
    },

    /// Replace inline RON mesh data with GLB-backed definitions.
    ///
    /// For each registry entry whose stem matches a `.glb` file in `--glb-dir`,
    /// the tool copies the GLB into the campaign and rewrites the RON to set
    /// `glb_path` and clear `meshes`.
    Migrate {
        /// Campaign root directory (e.g. `campaigns/testing_gltf`).
        #[arg(long, value_name = "DIR")]
        campaign: PathBuf,

        /// Directory containing source GLB files.
        ///
        /// Files are matched by filename stem (case-insensitive); the
        /// subdirectory structure inside `--glb-dir` does not matter.
        #[arg(long, value_name = "DIR")]
        glb_dir: PathBuf,

        /// Registry types to migrate.  Defaults to all types.
        #[arg(long, value_enum, value_delimiter = ',', default_values_t = RegistryKind::all())]
        r#type: Vec<RegistryKind>,

        /// Show planned changes without writing any files or copying GLBs.
        #[arg(long)]
        dry_run: bool,

        /// Show already-GLB-backed entries in the output.
        #[arg(long)]
        verbose: bool,
    },
}

// ─── Registry kind ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum RegistryKind {
    Creatures,
    Landscape,
    Furniture,
    Items,
    Objects,
}

impl RegistryKind {
    /// Returns all registry kinds in canonical order.
    fn all() -> Vec<Self> {
        vec![
            Self::Creatures,
            Self::Landscape,
            Self::Furniture,
            Self::Items,
            Self::Objects,
        ]
    }

    /// Campaign-relative path to the registry RON file for this kind.
    fn registry_path(self) -> &'static str {
        match self {
            Self::Creatures => "data/creatures.ron",
            Self::Landscape => "data/landscape_mesh_registry.ron",
            Self::Furniture => "data/furniture_mesh_registry.ron",
            Self::Items => "data/item_mesh_registry.ron",
            Self::Objects => "data/object_mesh_registry.ron",
        }
    }

    /// Given the campaign-relative `ron_filepath` from a registry entry, returns
    /// the campaign-relative destination path for the GLB file.
    fn glb_destination(self, ron_filepath: &str) -> String {
        let path = Path::new(ron_filepath);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");

        match self {
            Self::Creatures => format!("assets/meshes/creatures/{stem}.glb"),
            Self::Objects | Self::Landscape => {
                // RON already lives under assets/meshes/{objects,landscape}/...;
                // the GLB goes in the same directory.
                let parent = path
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("assets/meshes");
                format!("{parent}/{stem}.glb")
            }
            Self::Furniture => {
                // RON is at assets/furniture/{cat}/{stem}.ron
                // GLB goes to assets/meshes/furniture/{cat}/{stem}.glb
                let cat = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("misc");
                format!("assets/meshes/furniture/{cat}/{stem}.glb")
            }
            Self::Items => {
                // RON is at assets/items/{cat}/{stem}.ron
                // GLB goes to assets/meshes/items/{cat}/{stem}.glb
                let cat = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("misc");
                format!("assets/meshes/items/{cat}/{stem}.glb")
            }
        }
    }
}

impl std::fmt::Display for RegistryKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Creatures => "creatures",
            Self::Landscape => "landscape",
            Self::Furniture => "furniture",
            Self::Items => "items",
            Self::Objects => "objects",
        })
    }
}

// ─── Errors ──────────────────────────────────────────────────────────────────

#[derive(Error, Debug)]
enum MigrateError {
    #[error("I/O error for '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("RON serialize error: {0}")]
    Serialize(#[from] ron::error::Error),

    #[error("Campaign directory not found: {0}")]
    NoCampaign(String),

    #[error("GLB source directory not found: {0}")]
    NoGlbDir(String),
}

// ─── Shared registry reader ───────────────────────────────────────────────────

/// One parsed row from a `data/*.ron` registry file plus derived metadata.
struct RegistryRow {
    /// Display name from the registry (e.g. `"Birch Tree"`).
    display_name: String,
    /// Campaign-relative path to the RON definition file.
    ron_filepath: String,
    /// Filename stem of the RON file — this is the required GLB filename stem.
    stem: String,
    /// Campaign-relative destination path for the GLB once migrated.
    glb_dst: String,
    /// `true` if the RON definition already has `glb_path` set.
    already_glb: bool,
    /// Error message if the RON could not be read or parsed (otherwise empty).
    error: Option<String>,
}

/// Reads one registry file and returns a `RegistryRow` for every entry.
///
/// Errors in individual entries are captured per-row rather than propagated so
/// that a single bad entry does not abort processing of the whole registry.
fn read_registry(kind: RegistryKind, campaign_root: &Path) -> Vec<RegistryRow> {
    let registry_rel = kind.registry_path();
    let registry_abs = campaign_root.join(registry_rel);

    let registry_text = match std::fs::read_to_string(&registry_abs) {
        Ok(t) => t,
        Err(e) => {
            return vec![RegistryRow {
                display_name: registry_rel.to_string(),
                ron_filepath: registry_rel.to_string(),
                stem: String::new(),
                glb_dst: String::new(),
                already_glb: false,
                error: Some(format!("cannot read registry '{registry_rel}': {e}")),
            }]
        }
    };

    let refs: Vec<CreatureReference> = match ron::from_str(&registry_text) {
        Ok(r) => r,
        Err(e) => {
            return vec![RegistryRow {
                display_name: registry_rel.to_string(),
                ron_filepath: registry_rel.to_string(),
                stem: String::new(),
                glb_dst: String::new(),
                already_glb: false,
                error: Some(format!("cannot parse registry '{registry_rel}': {e}")),
            }]
        }
    };

    let mut rows = Vec::new();

    for cr in &refs {
        let ron_rel = &cr.filepath;
        let stem = Path::new(ron_rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&cr.name)
            .to_string();
        let glb_dst = kind.glb_destination(ron_rel);

        // Try to read the definition to check whether it is already GLB-backed.
        let ron_abs = campaign_root.join(ron_rel);
        let ron_text = match std::fs::read_to_string(&ron_abs) {
            Ok(t) => t,
            Err(e) => {
                rows.push(RegistryRow {
                    display_name: cr.name.clone(),
                    ron_filepath: ron_rel.clone(),
                    stem,
                    glb_dst,
                    already_glb: false,
                    error: Some(format!("cannot read '{ron_rel}': {e}")),
                });
                continue;
            }
        };

        let def: CreatureDefinition = match ron::from_str(&ron_text) {
            Ok(d) => d,
            Err(e) => {
                rows.push(RegistryRow {
                    display_name: cr.name.clone(),
                    ron_filepath: ron_rel.clone(),
                    stem,
                    glb_dst,
                    already_glb: false,
                    error: Some(format!("cannot parse '{ron_rel}': {e}")),
                });
                continue;
            }
        };

        rows.push(RegistryRow {
            display_name: cr.name.clone(),
            ron_filepath: ron_rel.clone(),
            stem,
            glb_dst,
            already_glb: def.glb_path.is_some(),
            error: None,
        });
    }

    rows
}

// ─── `list` command ───────────────────────────────────────────────────────────

// ─── `stems` ─────────────────────────────────────────────────────────────────

/// One deduplicated stem entry within a single registry-type section.
struct StemEntry {
    stem: String,
    /// All GLB destination paths this stem maps to within this registry type.
    dsts: Vec<(String, bool)>, // (glb_dst, already_glb)
}

/// Print a deduplicated rename-guide grouped by registry type.
///
/// Within each type section stems are sorted alphabetically.  Stems that map
/// to multiple destinations within the same type (e.g. `short_sword` appearing
/// in both `weapons/` and `sword/`) are shown with indented sub-rows.
fn run_stems(
    campaign: &Path,
    needs_glb_only: bool,
    plain: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !campaign.is_dir() {
        return Err(MigrateError::NoCampaign(campaign.display().to_string()).into());
    }

    // Build per-kind sections: (RegistryKind, sorted-stem entries).
    // Stems are deduplicated *within* each kind; a stem that appears in two
    // different kinds (e.g. weathered_wooden_hutch in furniture + objects)
    // is listed once per kind so the user can see each destination clearly.
    let sections: Vec<(RegistryKind, Vec<StemEntry>)> = RegistryKind::all()
        .into_iter()
        .map(|kind| {
            // Accumulate destinations per stem for this kind.
            let mut stem_map: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
            for row in read_registry(kind, campaign) {
                if row.error.is_some() {
                    continue;
                }
                stem_map
                    .entry(row.stem)
                    .or_default()
                    .push((row.glb_dst, row.already_glb));
            }
            // Apply --needs-glb-only: drop stems where every destination is done.
            let entries: Vec<StemEntry> = stem_map
                .into_iter()
                .filter(|(_, dsts)| !needs_glb_only || dsts.iter().any(|(_, done)| !done))
                .map(|(stem, dsts)| StemEntry { stem, dsts })
                .collect();
            (kind, entries)
        })
        .collect();

    // Count of unique GLB filenames needed across all types (for footer).
    let mut all_stems: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for (_, entries) in &sections {
        for e in entries {
            all_stems.insert(e.stem.as_str());
        }
    }
    let unique_total = all_stems.len();

    // ── plain (machine-readable) ───────────────────────────────────────────────
    if plain {
        for (kind, entries) in &sections {
            if entries.is_empty() {
                continue;
            }
            println!("# {kind}");
            for e in entries {
                println!("{}", e.stem);
            }
        }
        return Ok(());
    }

    // ── pretty table ──────────────────────────────────────────────────────────
    println!("📂 Campaign : {}", campaign.display());
    println!();

    if unique_total == 0 {
        println!("  ✓  All entries are already GLB-backed.");
        return Ok(());
    }

    for (kind, entries) in &sections {
        if entries.is_empty() {
            continue;
        }

        println!("── {kind} ──────────────────────────────────────────");

        // Column widths computed per section.
        let stem_w = entries
            .iter()
            .map(|e| e.stem.len())
            .max()
            .unwrap_or(4)
            .max(4);
        let file_w = entries
            .iter()
            .map(|e| e.stem.len() + 4) // stem + ".glb"
            .max()
            .unwrap_or(12)
            .max(12);

        println!(
            "  {:<stem_w$}  {:<file_w$}  STATUS / DESTINATIONS",
            "STEM", "GLB FILENAME"
        );
        println!("  {:-<stem_w$}  {:-<file_w$}  {}", "", "", "-".repeat(45));

        for e in entries {
            let glb_file = format!("{}.glb", e.stem);
            let done_count = e.dsts.iter().filter(|(_, done)| *done).count();
            let total = e.dsts.len();
            let all_done = done_count == total;

            let status = if all_done {
                if total == 1 {
                    format!("✓  done  ({})", e.dsts[0].0)
                } else {
                    format!("✓  done  ({total} destinations)")
                }
            } else if total == 1 {
                format!("→  {}", e.dsts[0].0)
            } else {
                format!("→  {total} destinations  ({done_count} done)")
            };

            println!("  {:<stem_w$}  {:<file_w$}  {status}", e.stem, glb_file);

            // Indent sub-rows for multi-destination stems.
            if total > 1 {
                for (dst, done) in &e.dsts {
                    let tick = if *done { "✓" } else { " " };
                    println!("  {:<stem_w$}  {:<file_w$}  {tick}  {dst}", "", "");
                }
            }
        }
        println!();
    }

    println!(
        "  {} unique GLB file{} needed across all types.",
        unique_total,
        if unique_total == 1 { "" } else { "s" }
    );
    println!();
    println!("  Rename your GLB files to match the STEM column, place them in a");
    println!(
        "  directory, then run:  glb-migrate migrate --campaign {} --glb-dir <DIR>",
        campaign.display()
    );

    Ok(())
}

// ─── `list` ───────────────────────────────────────────────────────────────────

fn run_list(
    campaign: &Path,
    types: &[RegistryKind],
    needs_glb_only: bool,
    stems_only: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !campaign.is_dir() {
        return Err(MigrateError::NoCampaign(campaign.display().to_string()).into());
    }

    if !stems_only {
        println!("📂 Campaign : {}", campaign.display());
        println!(
            "📋 Types    : {}",
            types
                .iter()
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!();
    }

    // Column widths are computed per-type block; collect all rows first.
    for kind in types {
        let rows = read_registry(*kind, campaign);

        let filtered: Vec<&RegistryRow> = rows
            .iter()
            .filter(|r| !needs_glb_only || (!r.already_glb && r.error.is_none()))
            .collect();

        if filtered.is_empty() {
            if !stems_only {
                println!("── {} ──  (no entries match filter)\n", kind);
            }
            continue;
        }

        if stems_only {
            // Machine-readable: one stem per line, no decoration.
            for row in &filtered {
                if row.error.is_some() {
                    continue; // silently skip errors in stems-only mode
                }
                println!("{}", row.stem);
            }
            continue;
        }

        // Pretty table header.
        println!("── {} ──────────────────────────────────────────", kind);

        // Compute column widths from this block's data.
        let stem_w = filtered
            .iter()
            .map(|r| r.stem.len())
            .max()
            .unwrap_or(4)
            .max(4); // min "STEM"
        let name_w = filtered
            .iter()
            .map(|r| r.display_name.len())
            .max()
            .unwrap_or(4)
            .max(12); // min "DISPLAY NAME"

        // Header row.
        println!(
            "  {:<stem_w$}  {:<name_w$}  STATUS / GLB DESTINATION",
            "STEM", "DISPLAY NAME"
        );
        println!("  {:-<stem_w$}  {:-<name_w$}  {}", "", "", "-".repeat(40));

        for row in &filtered {
            if let Some(err) = &row.error {
                println!(
                    "  {:<stem_w$}  {:<name_w$}  ❌ {err}",
                    row.stem, row.display_name
                );
                continue;
            }

            if row.already_glb {
                println!(
                    "  {:<stem_w$}  {:<name_w$}  ✓  already GLB-backed",
                    row.stem, row.display_name
                );
            } else {
                println!(
                    "  {:<stem_w$}  {:<name_w$}  →  {}",
                    row.stem, row.display_name, row.glb_dst
                );
            }
        }
        println!();
    }

    Ok(())
}

// ─── GLB index (for `migrate`) ────────────────────────────────────────────────

/// Scans `glb_dir` recursively and builds a lowercase-stem → absolute-path map.
fn build_glb_index(glb_dir: &Path) -> Result<HashMap<String, PathBuf>, MigrateError> {
    let mut index = HashMap::new();
    scan_glb_dir(glb_dir, &mut index)?;
    Ok(index)
}

fn scan_glb_dir(dir: &Path, index: &mut HashMap<String, PathBuf>) -> Result<(), MigrateError> {
    let entries = std::fs::read_dir(dir).map_err(|e| MigrateError::Io {
        path: dir.display().to_string(),
        source: e,
    })?;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_glb_dir(&path, index)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("glb") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                let key = stem.to_lowercase();
                if let Some(existing) = index.get(&key) {
                    eprintln!(
                        "  ⚠  Duplicate GLB stem '{key}': '{}' will shadow '{}'",
                        path.display(),
                        existing.display()
                    );
                }
                index.insert(key, path);
            }
        }
    }
    Ok(())
}

// ─── RON rewriter (for `migrate`) ────────────────────────────────────────────

/// Writes a GLB-backed `CreatureDefinition` RON file, preserving `id`, `name`,
/// `scale`, and `color_tint` from the existing definition.
fn write_glb_backed_ron(
    def: &CreatureDefinition,
    glb_path: &str,
    dest: &Path,
) -> Result<(), MigrateError> {
    let updated = CreatureDefinition {
        id: def.id,
        name: def.name.clone(),
        meshes: vec![],
        mesh_transforms: vec![],
        scale: def.scale,
        color_tint: def.color_tint,
        glb_path: Some(glb_path.to_string()),
        glb_y_offset: def.glb_y_offset,
        glb_scene_index: def.glb_scene_index,
        glb_yaw: def.glb_yaw,
        glb_axis_scale: def.glb_axis_scale,
    };

    let pretty = ron::ser::PrettyConfig::new()
        .depth_limit(6)
        .separate_tuple_members(true)
        .enumerate_arrays(false);

    let ron_text = ron::ser::to_string_pretty(&updated, pretty).map_err(MigrateError::Serialize)?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| MigrateError::Io {
            path: parent.display().to_string(),
            source: e,
        })?;
    }

    std::fs::write(dest, ron_text).map_err(|e| MigrateError::Io {
        path: dest.display().to_string(),
        source: e,
    })?;

    Ok(())
}

// ─── `migrate` command ────────────────────────────────────────────────────────

/// Per-entry outcome of a migration attempt.
enum EntryResult {
    AlreadyGlb {
        name: String,
        glb_path: String,
    },
    Migrated {
        name: String,
        glb_src: PathBuf,
        glb_dst: String,
        ron_path: String,
    },
    NoGlb {
        name: String,
        ron_path: String,
    },
    Error {
        name: String,
        error: String,
    },
}

/// Migrate one registry type. Returns per-entry results.
fn migrate_registry(
    kind: RegistryKind,
    campaign_root: &Path,
    glb_index: &HashMap<String, PathBuf>,
    dry_run: bool,
) -> Vec<EntryResult> {
    let rows = read_registry(kind, campaign_root);
    let mut results = Vec::new();

    for row in rows {
        if let Some(err) = row.error {
            results.push(EntryResult::Error {
                name: row.display_name,
                error: err,
            });
            continue;
        }

        if row.already_glb {
            // Recover the existing glb_path string for display.
            let existing = campaign_root.join(&row.ron_filepath);
            let glb_path = std::fs::read_to_string(&existing)
                .ok()
                .and_then(|t| ron::from_str::<CreatureDefinition>(&t).ok())
                .and_then(|d| d.glb_path)
                .unwrap_or_else(|| row.glb_dst.clone());
            results.push(EntryResult::AlreadyGlb {
                name: row.display_name,
                glb_path,
            });
            continue;
        }

        let key = row.stem.to_lowercase();
        let Some(glb_src) = glb_index.get(&key) else {
            results.push(EntryResult::NoGlb {
                name: row.display_name,
                ron_path: row.ron_filepath,
            });
            continue;
        };

        let glb_dst_abs = campaign_root.join(&row.glb_dst);
        let ron_abs = campaign_root.join(&row.ron_filepath);

        if !dry_run {
            // Create parent directories.
            if let Some(parent) = glb_dst_abs.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    results.push(EntryResult::Error {
                        name: row.display_name,
                        error: format!("cannot create dir '{}': {e}", parent.display()),
                    });
                    continue;
                }
            }

            // Copy GLB.
            if let Err(e) = std::fs::copy(glb_src, &glb_dst_abs) {
                results.push(EntryResult::Error {
                    name: row.display_name,
                    error: format!(
                        "cannot copy GLB '{}' → '{}': {e}",
                        glb_src.display(),
                        glb_dst_abs.display()
                    ),
                });
                continue;
            }

            // Read the definition to get id/scale/color_tint for the rewrite.
            let ron_text = match std::fs::read_to_string(&ron_abs) {
                Ok(t) => t,
                Err(e) => {
                    results.push(EntryResult::Error {
                        name: row.display_name,
                        error: format!("cannot read '{}': {e}", row.ron_filepath),
                    });
                    continue;
                }
            };
            let def: CreatureDefinition = match ron::from_str(&ron_text) {
                Ok(d) => d,
                Err(e) => {
                    results.push(EntryResult::Error {
                        name: row.display_name,
                        error: format!("cannot parse '{}': {e}", row.ron_filepath),
                    });
                    continue;
                }
            };

            if let Err(e) = write_glb_backed_ron(&def, &row.glb_dst, &ron_abs) {
                results.push(EntryResult::Error {
                    name: row.display_name,
                    error: format!("cannot write updated RON '{}': {e}", row.ron_filepath),
                });
                continue;
            }
        }

        results.push(EntryResult::Migrated {
            name: row.display_name,
            glb_src: glb_src.clone(),
            glb_dst: row.glb_dst,
            ron_path: row.ron_filepath,
        });
    }

    results
}

/// Runs the `migrate` subcommand.
fn run_migrate(
    campaign: &Path,
    glb_dir: &Path,
    types: &[RegistryKind],
    dry_run: bool,
    verbose: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !campaign.is_dir() {
        return Err(MigrateError::NoCampaign(campaign.display().to_string()).into());
    }
    if !glb_dir.is_dir() {
        return Err(MigrateError::NoGlbDir(glb_dir.display().to_string()).into());
    }

    let campaign_name = campaign
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("campaign");

    if dry_run {
        println!("🔍 DRY RUN — no files will be written\n");
    }

    println!("📂 Campaign : {}", campaign.display());
    println!("📦 GLB dir  : {}", glb_dir.display());
    println!(
        "📋 Types    : {}",
        types
            .iter()
            .map(|t| t.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!();

    println!("🔎 Indexing GLB files...");
    let glb_index = build_glb_index(glb_dir)?;
    println!("   Found {} unique GLB stem(s)\n", glb_index.len());

    let mut total_migrated = 0usize;
    let mut total_skipped = 0usize;
    let mut total_no_glb = 0usize;
    let mut total_errors = 0usize;

    for kind in types {
        println!("── {} ──────────────────────────────────────────", kind);
        let results = migrate_registry(*kind, campaign, &glb_index, dry_run);

        for result in &results {
            match result {
                EntryResult::AlreadyGlb { name, glb_path } => {
                    total_skipped += 1;
                    if verbose {
                        println!("  ✓  {name}  (already GLB: {glb_path})");
                    }
                }
                EntryResult::Migrated {
                    name,
                    glb_src,
                    glb_dst,
                    ron_path,
                } => {
                    total_migrated += 1;
                    let verb = if dry_run { "would migrate" } else { "migrated" };
                    println!("  ✅ {verb}  {name}");
                    println!(
                        "     GLB: {} → {campaign_name}/{glb_dst}",
                        glb_src.display()
                    );
                    println!(
                        "     RON: {campaign_name}/{ron_path}  →  glb_path set, meshes cleared"
                    );
                }
                EntryResult::NoGlb { name, ron_path } => {
                    total_no_glb += 1;
                    println!("  ⚠  no GLB  {name}  ({ron_path})");
                }
                EntryResult::Error { name, error } => {
                    total_errors += 1;
                    eprintln!("  ❌ error   {name}: {error}");
                }
            }
        }
        println!();
    }

    println!("════════════════════════════════════════════════");
    if dry_run {
        println!("  Would migrate : {total_migrated}");
    } else {
        println!("  Migrated      : {total_migrated}");
    }
    println!("  Already GLB   : {total_skipped}");
    println!("  No GLB found  : {total_no_glb}");
    println!("  Errors        : {total_errors}");
    println!("════════════════════════════════════════════════");

    if total_no_glb > 0 {
        println!();
        println!("ℹ  {total_no_glb} entries have no matching GLB.");
        println!("   Run `glb-migrate list --needs-glb-only --stems-only` to get the");
        println!("   exact list of stems, then rename your GLBs to match and re-run.");
    }

    if total_errors > 0 {
        std::process::exit(1);
    }

    Ok(())
}

// ─── Entry point ─────────────────────────────────────────────────────────────

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match cli.command {
        Command::Stems {
            campaign,
            needs_glb_only,
            plain,
        } => run_stems(&campaign, needs_glb_only, plain),

        Command::List {
            campaign,
            r#type,
            needs_glb_only,
            stems_only,
        } => run_list(&campaign, &r#type, needs_glb_only, stems_only),

        Command::Migrate {
            campaign,
            glb_dir,
            r#type,
            dry_run,
            verbose,
        } => run_migrate(&campaign, &glb_dir, &r#type, dry_run, verbose),
    }
}
