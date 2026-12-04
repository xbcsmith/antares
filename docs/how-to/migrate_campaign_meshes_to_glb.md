# How to Migrate Campaign Meshes from RON to GLB

`glb-migrate` is a command-line tool that replaces inline vertex data stored in
RON mesh files (`meshes: [...]`) with GLB-backed definitions
(`glb_path: Some("assets/meshes/...")`, `meshes: []`) across every registry
in a campaign.  Run it whenever you have finished-geometry GLB files and want
to stop shipping inline vertex arrays.

---

## Prerequisites

- The antares repository is checked out and builds cleanly.
- You have one or more `.glb` files ready (exported from Blender, Maya, etc.).
- You know which campaign directory you are migrating
  (e.g. `campaigns/testing_gltf`).

Build the tool once before using it:

```bash
cargo build --bin glb-migrate
```

All examples below use `cargo run --bin glb-migrate --` as the invocation
prefix.  After a full release build you can replace that with just
`glb-migrate`.

---

## The Three-Step Workflow

### Step 1 — Find out what GLB filenames the campaign expects

```bash
cargo run --bin glb-migrate -- stems \
  --campaign campaigns/testing_gltf \
  --needs-glb-only
```

This prints a table grouped by registry type showing:

- **STEM** — the exact filename stem your GLB must have (e.g. `goblin`)
- **GLB FILENAME** — the full filename to create (e.g. `goblin.glb`)
- **STATUS / DESTINATIONS** — where the tool will copy the file once you run
  `migrate`

Example output (truncated):

```
── creatures ──────────────────────────────────────────
  STEM             GLB FILENAME       STATUS / DESTINATIONS
  ---------------  -----------------  -----------------------------------------------
  goblin           goblin.glb         →  assets/meshes/creatures/goblin.glb
  skeleton         skeleton.glb       →  assets/meshes/creatures/skeleton.glb
  ...

── items ──────────────────────────────────────────────
  STEM             GLB FILENAME       STATUS / DESTINATIONS
  ---------------  -----------------  -----------------------------------------------
  short_sword      short_sword.glb    →  2 destinations  (0 done)
                                         assets/meshes/items/weapons/short_sword.glb
                                         assets/meshes/items/sword/short_sword.glb
```

> **Multi-destination stems** (like `short_sword` above) appear once per
> registry type with every destination listed.  You only need **one** GLB file;
> the tool copies it to all required destinations automatically.

For a plain, script-friendly list use `--plain`:

```bash
cargo run --bin glb-migrate -- stems \
  --campaign campaigns/testing_gltf \
  --needs-glb-only --plain
```

Output:

```
# creatures
goblin
skeleton
...
# items
short_sword
sword
...
```

### Step 2 — Rename your GLB files to match the stems

Collect all your source GLB files in a single flat directory — the tool scans
subdirectories recursively, so structure inside `--glb-dir` does not matter.
Rename each file so its stem matches the STEM column from step 1.

If you have many files, use the plain output to drive a shell loop:

```bash
# Print every stem that still needs a file
cargo run --bin glb-migrate -- stems \
  --campaign campaigns/testing_gltf \
  --needs-glb-only --plain \
  > /tmp/stems.txt

# Copy matching files out of an export directory
while IFS= read -r stem; do
  [[ "$stem" == \#* ]] && continue   # skip type-header comment lines
  src="/path/to/exports/${stem}.glb"
  if [ -f "$src" ]; then
    cp "$src" /tmp/my_glbs/
  else
    echo "MISSING: ${stem}.glb"
  fi
done < /tmp/stems.txt
```

### Step 3 — Dry-run, then migrate

Always preview before writing:

```bash
cargo run --bin glb-migrate -- migrate \
  --campaign campaigns/testing_gltf \
  --glb-dir /tmp/my_glbs \
  --dry-run
```

The dry-run output shows exactly what would change without touching any files:

```
🔍 DRY RUN — no files will be written

📂 Campaign : campaigns/testing_gltf
📦 GLB dir  : /tmp/my_glbs
📋 Types    : creatures, landscape, furniture, items, objects

🔎 Indexing GLB files...
   Found 45 unique GLB stem(s)

── creatures ──────────────────────────────────────────
  ✅ would migrate  Goblin
     GLB: /tmp/my_glbs/goblin.glb → testing_gltf/assets/meshes/creatures/goblin.glb
     RON: testing_gltf/assets/creatures/goblin.ron  →  glb_path set, meshes cleared
  ⚠  no GLB  Dragon  (assets/creatures/dragon.ron)
...

════════════════════════════════════════════════
  Would migrate : 44
  Already GLB   : 3
  No GLB found  : 1
  Errors        : 0
════════════════════════════════════════════════
```

When the preview looks right, run the live migration:

```bash
cargo run --bin glb-migrate -- migrate \
  --campaign campaigns/testing_gltf \
  --glb-dir /tmp/my_glbs
```

Each migrated entry:
1. Copies the `.glb` from `--glb-dir` into the correct campaign subdirectory.
2. Rewrites the `.ron` file: sets `glb_path`, clears `meshes` and
   `mesh_transforms`, preserves `id`, `name`, `scale`, `color_tint`, and
   `glb_scene_index`.

The operation is **idempotent** — entries that already have `glb_path` set are
silently skipped.  Re-running after adding more GLBs only migrates the new
ones.

---

## Command Reference

### `stems` — deduplicated rename guide

```
glb-migrate stems --campaign <DIR> [--needs-glb-only] [--plain]
```

| Flag | Description |
|---|---|
| `--campaign <DIR>` | Campaign root directory |
| `--needs-glb-only` | Show only stems that still need a GLB file |
| `--plain` | Machine-readable output: `# type` headers + one stem per line |

Output is grouped by registry type (creatures → landscape → furniture → items
→ objects) and sorted alphabetically within each section.

---

### `list` — per-entry table

Shows every registry entry individually.  Useful for auditing the full state of
a campaign or filtering by a specific registry type.

```
glb-migrate list --campaign <DIR> [--type <TYPES>] [--needs-glb-only] [--stems-only]
```

| Flag | Description |
|---|---|
| `--campaign <DIR>` | Campaign root directory |
| `--type <TYPES>` | Comma-separated subset: `creatures`, `landscape`, `furniture`, `items`, `objects` |
| `--needs-glb-only` | Show only entries that still need a GLB |
| `--stems-only` | Print only stems, one per line — no headers (pairs with `--needs-glb-only`) |

Example — show every creature entry:

```bash
cargo run --bin glb-migrate -- list \
  --campaign campaigns/testing_gltf \
  --type creatures
```

Example — get a flat stem list for a specific type:

```bash
cargo run --bin glb-migrate -- list \
  --campaign campaigns/testing_gltf \
  --type items --needs-glb-only --stems-only
```

---

### `migrate` — copy GLBs and rewrite RON files

```
glb-migrate migrate --campaign <DIR> --glb-dir <DIR> [--type <TYPES>] [--dry-run] [--verbose]
```

| Flag | Description |
|---|---|
| `--campaign <DIR>` | Campaign root directory |
| `--glb-dir <DIR>` | Directory containing source `.glb` files (scanned recursively) |
| `--type <TYPES>` | Migrate only these registry types (default: all five) |
| `--dry-run` | Preview changes without writing any files |
| `--verbose` | Also log already-GLB-backed entries in the output |

GLB matching is **case-insensitive by stem**.  A file named `Goblin.glb` will
match the registry entry whose stem is `goblin`.  Subdirectory structure inside
`--glb-dir` is ignored.

---

## Registry Types and GLB Destination Layout

The tool covers all five registry files in a campaign:

| Type | Registry file | Example RON path | GLB written to |
|---|---|---|---|
| `creatures` | `data/creatures.ron` | `assets/creatures/goblin.ron` | `assets/meshes/creatures/goblin.glb` |
| `landscape` | `data/landscape_mesh_registry.ron` | `assets/meshes/landscape/tree/birch_tree.ron` | `assets/meshes/landscape/tree/birch_tree.glb` |
| `furniture` | `data/furniture_mesh_registry.ron` | `assets/furniture/seating/throne.ron` | `assets/meshes/furniture/seating/throne.glb` |
| `items` | `data/item_mesh_registry.ron` | `assets/items/weapons/sword.ron` | `assets/meshes/items/weapons/sword.glb` |
| `objects` | `data/object_mesh_registry.ron` | `assets/meshes/objects/chest.ron` | `assets/meshes/objects/chest.glb` |

---

## Common Scenarios

### Migrate only one registry type

```bash
cargo run --bin glb-migrate -- migrate \
  --campaign campaigns/testing_gltf \
  --glb-dir /tmp/my_glbs \
  --type creatures
```

Useful when you have creature GLBs ready but not item GLBs yet.  Run multiple
times as more assets become available.

### Show already-migrated entries in the migrate output

```bash
cargo run --bin glb-migrate -- migrate \
  --campaign campaigns/testing_gltf \
  --glb-dir /tmp/my_glbs \
  --verbose
```

Without `--verbose`, already-GLB-backed entries are counted in the summary but
not printed line-by-line.

### Check the current migration status at a glance

```bash
# Full campaign status (all types)
cargo run --bin glb-migrate -- stems --campaign campaigns/testing_gltf

# Only what still needs work
cargo run --bin glb-migrate -- stems --campaign campaigns/testing_gltf --needs-glb-only
```

The footer line shows how many unique GLB filenames are still needed:

```
  100 unique GLB files needed across all types.
```

Once every entry is migrated, `stems --needs-glb-only` prints:

```
  ✓  All entries are already GLB-backed.
```

### Overwrite a stub GLB with a real mesh

If you ran `migrate` earlier with a placeholder `.glb` (e.g. a test triangle),
the RON files are already correct.  Simply overwrite the `.glb` file in the
campaign with the real geometry — no re-run of `migrate` is needed because the
RON already points at the right path.

---

## Understanding the Output Symbols

| Symbol | Meaning |
|---|---|
| `✅` | Successfully migrated (or would migrate in dry-run) |
| `✓` | Already GLB-backed — skipped |
| `⚠` | No matching GLB found in `--glb-dir` |
| `❌` | Error reading or writing a file |
| `→` | Needs a GLB; destination path shown |

---

## Troubleshooting

### "No GLB found" for some entries

The `⚠ no GLB` lines in `migrate` output mean no file in `--glb-dir` has a
matching stem.  Get the exact stems that are missing:

```bash
cargo run --bin glb-migrate -- stems \
  --campaign campaigns/testing_gltf \
  --needs-glb-only --plain
```

Rename the corresponding source files to match and re-run `migrate`.

### Duplicate GLB stem warning

```
⚠  Duplicate GLB stem 'sword': 'exports/weapons/sword.glb' will shadow 'exports/sword.glb'
```

Two files in `--glb-dir` have the same stem (case-insensitive).  The last one
found during the recursive scan wins.  Remove the duplicate before migrating.

### RON parse error for a registry entry

```
❌ error   Acacia: cannot read 'assets/meshes/landscape/tree/acacia.ron': No such file or directory
```

The registry references a RON file that does not exist.  Either:

- Add the missing `.ron` file to the campaign, **or**
- Remove the broken entry from the registry file
  (`data/landscape_mesh_registry.ron` in this example).

The tool will continue processing all other entries even when one fails.

### Exit code

`migrate` exits with code `1` if any entry produced an `❌ error` result.
It exits `0` if there were only warnings (`⚠ no GLB`) — missing GLBs are
expected during incremental migration.

---

## See Also

- `docs/how-to/create_creatures.md` — authoring creature RON definitions
- `docs/explanation/gltf_support_implementation_plan.md` — full GLTF 2.0
  implementation plan and design decisions
- `src/bin/glb_migrate.rs` — source code and inline documentation
