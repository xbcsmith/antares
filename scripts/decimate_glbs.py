# SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
# SPDX-License-Identifier: Apache-2.0
"""Decimate GLB files using Blender's Collapse decimator.

Works on any directory of GLB files — landscape trees, NPC creatures, props,
or raw photogrammetry scans.  Antares-specific paths are not required.

Fixes two common photogrammetry rendering bugs automatically (disable with
--no-fix-materials):
  1. Primitives with no material assigned → Bevy renders them solid white.
     The script assigns a grey fallback material to any un-materialised mesh.
  2. Single-sided leaf materials → leaves vanish from behind.
     All materials are set to double-sided (doubleSided: true in GLTF output).

━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
USAGE
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

All arguments come after the '--' separator on the Blender command line.

    /Applications/Blender.app/Contents/MacOS/Blender \\
        --background \\
        --python /path/to/decimate_glbs.py \\
        -- \\
        --source-dir /path/to/glbs \\
        [--output-dir /path/to/out] \\
        [--files kira.glb goblin.glb] \\
        [--target-tris 8000] \\
        [--in-place] \\
        [--no-fix-materials] \\
        [--verbose]

━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
FLAGS
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

  --source-dir PATH        Directory containing the GLBs to decimate.
                           Required.

  --output-dir PATH        Directory to write the decimated GLBs.
                           Files are written with their ORIGINAL names
                           (no suffix) so they can drop straight into the
                           campaign asset directory.
                           Cannot be combined with --in-place.
                           When omitted and --in-place is not set, the script
                           writes <stem>_decimated.glb alongside each source
                           file so you can inspect before committing.

  --files F [F ...]        Specific filenames to process (e.g. kira.glb).
                           When omitted, every *.glb file found in
                           --source-dir is processed.

  --target-tris N          Triangle budget per mesh object inside a GLB.
                           Default: 8000.
                           Use a higher value (e.g. 15000) for NPCs that are
                           seen up close; use 4000–6000 for background props.

  --in-place               Overwrite the source files.
                           Cannot be combined with --output-dir.

  --weld                   Merge geometrically co-located vertices before
                           decimating (Blender's "merge by distance").  Breaks
                           through the UV-split hard floor on photogrammetric
                           scans that stall at ~1 % of original tris.
                           Causes slight UV smearing at seams, imperceptible
                           at landscape viewing distances.

  --weld-distance N        Vertex merge threshold in Blender units (default:
                           0.0001).  Only used when --weld is set.

  --no-fix-materials       Skip the material-fix pass.  Use when you want to
                           preserve original material settings exactly.

  --verbose                Print per-object triangle counts.

━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
EXAMPLES
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

# Preview all landscape trees (writes *_decimated.glb alongside originals):
  blender --background --python decimate_glbs.py -- \\
      --source-dir campaigns/testing_gltf/assets/meshes/landscape/tree \\
      --target-tris 8000 --verbose

# Decimate from original 7M-tri scans, writing directly into the campaign:
  blender --background --python decimate_glbs.py -- \\
      --source-dir ~/Downloads/photogrammetry_originals \\
      --output-dir campaigns/testing_gltf/assets/meshes/landscape/tree \\
      --target-tris 8000 --verbose

# Try specific NPCs at a looser budget, write to a staging directory:
  blender --background --python decimate_glbs.py -- \\
      --source-dir campaigns/testing_gltf/assets/meshes/creatures \\
      --output-dir /tmp/creatures_decimated \\
      --files kira.glb goblin.glb bandit.glb \\
      --target-tris 15000 --verbose

# Overwrite trees in-place once you are happy with the preview:
  blender --background --python decimate_glbs.py -- \\
      --source-dir campaigns/testing_gltf/assets/meshes/landscape/tree \\
      --in-place --target-tris 8000
"""

import argparse
import os
import sys

import bpy

# ---------------------------------------------------------------------------
# Low-level Blender helpers
# ---------------------------------------------------------------------------


def _weld_vertices(obj: bpy.types.Object, distance: float, verbose: bool) -> None:
    """Merge geometrically co-located vertices before decimation.

    Photogrammetric scans UV-split every vertex at texture seams.  Blender's
    COLLAPSE decimator cannot merge UV-split vertices, so it stalls at a hard
    floor of ~1 % of the original tri count (e.g. 5.7 M → 72 K in one pass).

    Running "merge by distance" first collapses those duplicate positions into
    single vertices, allowing COLLAPSE to reach the 8 K target in one pass.
    The UV mapping smears very slightly at merged seams, which is imperceptible
    at typical landscape cull distances (15–30 world units).

    Args:
        obj:      The mesh object to weld.
        distance: Merge threshold in Blender units (0.0001 = 0.1 mm is safe
                  for most scans; will not merge geometrically distinct vertices).
        verbose:  Print vertex counts before and after.
    """
    if obj.type != "MESH":
        return

    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)

    before = len(obj.data.vertices)
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.mesh.remove_doubles(threshold=distance)
    bpy.ops.object.mode_set(mode="OBJECT")
    after = len(obj.data.vertices)

    if verbose:
        print(
            f"      [{obj.name}] weld (d={distance}): "
            f"{before:,} → {after:,} verts  "
            f"({(1 - after / before) * 100:.1f}% reduction)"
        )


def _tri_count(obj: bpy.types.Object) -> int:
    """Return the current triangle count of a mesh object."""
    return sum(len(p.vertices) - 2 for p in obj.data.polygons)


def _clear_scene() -> None:
    """Remove all objects and purge orphaned data-blocks from the scene."""
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete(use_global=True)
    bpy.ops.outliner.orphans_purge(do_recursive=True)


def _import_glb(path: str) -> list[bpy.types.Object]:
    """Import *path* and return every new MESH object added to the scene."""
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=path)
    after = set(bpy.data.objects)
    return [o for o in (after - before) if o.type == "MESH"]


def _fix_materials(obj: bpy.types.Object, verbose: bool) -> None:
    """Assign fallback materials and enable double-sided rendering.

    Fixes two common photogrammetry GLB artefacts:

    1. Material slots with no material assigned — Bevy renders these as solid
       white (``StandardMaterial { base_color: WHITE }``).  A pale-grey
       fallback material is inserted so at least something visible appears.

    2. Back-face culling on leaf geometry — single-sided materials cause leaf
       planes to vanish when seen from behind.  Setting
       ``use_backface_culling = False`` maps to ``doubleSided: true`` in the
       exported GLTF, which disables back-face culling in Bevy.
    """
    if obj.type != "MESH":
        return

    # Shared fallback material — created once and reused for every slot/object
    # that has no material, so all un-materialised faces get the same grey.
    fallback_name = "_decimate_fallback_mat"
    fallback = bpy.data.materials.get(fallback_name)
    if fallback is None:
        fallback = bpy.data.materials.new(name=fallback_name)
        # use_nodes is deprecated in Blender 5.x (materials always use nodes);
        # skip setting it to avoid the deprecation warning.
        bsdf = fallback.node_tree.nodes.get("Principled BSDF") if fallback.node_tree else None
        if bsdf:
            # Pale grey: visible in-engine but clearly not a real texture.
            bsdf.inputs["Base Color"].default_value = (0.6, 0.6, 0.6, 1.0)

    # ── 1. Fill empty material slots ──────────────────────────────────────
    for i, slot in enumerate(obj.material_slots):
        if slot.material is None:
            obj.material_slots[i].material = fallback
            if verbose:
                print(f"      [{obj.name}] slot {i}: no material → assigned fallback")

    if len(obj.material_slots) == 0:
        obj.data.materials.append(fallback)
        if verbose:
            print(f"      [{obj.name}] no material slots → appended fallback")

    # ── 2. Set all materials to double-sided ──────────────────────────────
    for slot in obj.material_slots:
        mat = slot.material
        if mat is None:
            continue
        if mat.use_backface_culling:
            mat.use_backface_culling = False
            if verbose:
                print(f"      [{obj.name}/{mat.name}] → double-sided")


def _decimate_object(obj: bpy.types.Object, target_tris: int, verbose: bool) -> int:
    """Apply a COLLAPSE Decimate modifier to *obj* and return the new tri count.

    The modifier ratio is computed as ``target_tris / current_tris`` so the
    output is as close to *target_tris* as Blender's edge-collapse algorithm
    allows.  If the object already has fewer triangles than *target_tris* the
    modifier is applied with ratio=1.0 (no-op) so the mesh is still
    triangulated and re-exported cleanly.
    """
    current = _tri_count(obj)
    if current == 0:
        return 0

    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)

    # A single COLLAPSE pass stalls well above the target on dense scans
    # (e.g. 7.6M -> 115K for a 12K target).  Re-running on the already
    # reduced mesh keeps collapsing, so iterate until the target is met
    # (within 25 %) or a pass stops making meaningful progress.
    max_passes = 6
    for pass_no in range(1, max_passes + 1):
        ratio = max(0.001, min(1.0, target_tris / current))

        if verbose:
            print(
                f"      [{obj.name}] pass {pass_no}: {current:,} tris "
                f"→ ratio {ratio:.4f} (target {target_tris:,})"
            )

        dec = obj.modifiers.new(name="Decimate", type="DECIMATE")
        dec.decimate_type = "COLLAPSE"
        dec.ratio = ratio
        # DecimateModifier.use_triangulate was removed in Blender 5.x.
        # Apply a separate Triangulate modifier instead so the exported mesh
        # has no quads or n-gons regardless of Blender version.
        if hasattr(dec, "use_triangulate"):
            dec.use_triangulate = True
        bpy.ops.object.modifier_apply(modifier=dec.name)

        after = _tri_count(obj)
        done = after <= target_tris * 1.25 or after > current * 0.95
        current = after
        if done:
            break

    tri = obj.modifiers.new(name="Triangulate", type="TRIANGULATE")
    tri.quad_method = "BEAUTY"
    tri.ngon_method = "BEAUTY"
    bpy.ops.object.modifier_apply(modifier=tri.name)

    return _tri_count(obj)


def _export_glb(out_path: str, export_animations: bool = False) -> None:
    """Export the entire current scene to *out_path* as a binary GLB."""
    os.makedirs(os.path.dirname(out_path) or ".", exist_ok=True)
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out_path,
        export_format="GLB",
        use_active_scene=True,
        export_apply=True,
        export_materials="EXPORT",
        export_image_format="AUTO",
        export_animations=export_animations,
    )


# ---------------------------------------------------------------------------
# Per-file processing
# ---------------------------------------------------------------------------


def process_glb(
    in_path: str,
    out_path: str,
    target_tris: int,
    fix_materials: bool,
    weld: bool,
    weld_distance: float,
    verbose: bool,
) -> tuple[int, int]:
    """Import, decimate, and export a single GLB.

    Args:
        in_path:       Absolute path to the source GLB.
        out_path:      Absolute path for the decimated output GLB.
        target_tris:   Triangle budget per mesh object.
        fix_materials: When True, run ``_fix_materials`` before decimating.
        weld:          When True, merge co-located vertices before decimating
                       to break through the UV-split hard floor.
        weld_distance: Merge threshold in Blender units (only used if ``weld``).
        verbose:       Print per-object triangle counts.

    Returns:
        ``(tris_before, tris_after)`` summed across all mesh objects.
    """
    # Capture the input file size BEFORE we potentially overwrite it (in-place).
    in_bytes = os.path.getsize(in_path)

    print(f"\n{'─' * 60}")
    print(f"  In    : {in_path}")
    print(f"  Out   : {out_path}")
    print(f"  Target: {target_tris:,} tris per mesh")

    _clear_scene()
    mesh_objects = _import_glb(in_path)

    if not mesh_objects:
        print("  [WARN] No mesh objects found — skipping.")
        return 0, 0

    tris_before = sum(_tri_count(o) for o in mesh_objects)

    tris_after = 0
    for obj in mesh_objects:
        if weld:
            _weld_vertices(obj, weld_distance, verbose)
        if fix_materials:
            _fix_materials(obj, verbose)
        tris_after += _decimate_object(obj, target_tris, verbose)

    _export_glb(out_path)

    out_bytes = os.path.getsize(out_path)
    reduction = (1.0 - tris_after / tris_before) * 100 if tris_before else 0.0

    print(
        f"  Tris  : {tris_before:>9,} → {tris_after:>7,}  ({reduction:.1f}% reduction)"
    )
    print(
        f"  Size  : {in_bytes / 1_048_576:.1f} MB → {out_bytes / 1_048_576:.1f} MB"
    )

    return tris_before, tris_after


# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------


def _parse_args() -> argparse.Namespace:
    """Parse arguments from the portion of sys.argv that follows '--'."""
    argv = sys.argv
    argv = argv[argv.index("--") + 1:] if "--" in argv else []

    parser = argparse.ArgumentParser(
        prog="decimate_glbs.py",
        description="Decimate GLB files using Blender's Collapse decimator.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )

    parser.add_argument(
        "--source-dir",
        required=True,
        metavar="PATH",
        help="Directory containing the GLB files to decimate.",
    )
    parser.add_argument(
        "--output-dir",
        default=None,
        metavar="PATH",
        help=(
            "Directory to write decimated GLBs with their original filenames. "
            "Cannot be combined with --in-place. "
            "When omitted and --in-place is not set, each file is written as "
            "<stem>_decimated.glb alongside the source file."
        ),
    )
    parser.add_argument(
        "--files",
        nargs="+",
        metavar="FILENAME",
        default=None,
        help=(
            "One or more GLB filenames to process (e.g. kira.glb goblin.glb). "
            "When omitted every *.glb in --source-dir is processed."
        ),
    )
    parser.add_argument(
        "--target-tris",
        type=int,
        default=8_000,
        metavar="N",
        help=(
            "Triangle budget per mesh object (default: 8000). "
            "Use ~15000 for NPCs seen up-close; 4000–8000 for background props."
        ),
    )
    parser.add_argument(
        "--in-place",
        action="store_true",
        help="Overwrite the source files. Cannot be combined with --output-dir.",
    )
    parser.add_argument(
        "--weld",
        action="store_true",
        help=(
            "Merge co-located vertices before decimating. "
            "Breaks the UV-split hard floor on photogrammetric scans "
            "(e.g. stalling at 72 K instead of 8 K in one pass)."
        ),
    )
    parser.add_argument(
        "--weld-distance",
        type=float,
        default=0.0001,
        metavar="N",
        help="Vertex merge threshold in Blender units when --weld is set (default: 0.0001).",
    )
    parser.add_argument(
        "--no-fix-materials",
        action="store_true",
        help=(
            "Skip the material-fix pass. "
            "Use when you want to preserve the original material settings exactly."
        ),
    )
    parser.add_argument(
        "--verbose",
        action="store_true",
        help="Print per-object triangle counts and material changes.",
    )

    args = parser.parse_args(argv)

    if args.in_place and args.output_dir:
        parser.error("--in-place and --output-dir are mutually exclusive.")

    return args


def main() -> None:
    args = _parse_args()

    # ── Resolve source directory ───────────────────────────────────────────
    source_dir = os.path.abspath(args.source_dir)
    if not os.path.isdir(source_dir):
        print(f"[ERROR] --source-dir '{source_dir}' does not exist.", file=sys.stderr)
        sys.exit(1)

    # ── Resolve output strategy ────────────────────────────────────────────
    if args.in_place:
        out_dir = source_dir
        use_suffix = False
        mode_label = "in-place (overwrites source)"
    elif args.output_dir:
        out_dir = os.path.abspath(args.output_dir)
        os.makedirs(out_dir, exist_ok=True)
        use_suffix = False
        mode_label = f"→ {out_dir}"
    else:
        out_dir = source_dir
        use_suffix = True
        mode_label = "preview (writes *_decimated.glb alongside source)"

    # ── Collect filenames to process ───────────────────────────────────────
    if args.files:
        filenames = args.files
    else:
        filenames = sorted(f for f in os.listdir(source_dir) if f.endswith(".glb"))

    if not filenames:
        print(f"[WARN] No GLB files found in {source_dir}.")
        return

    # ── Summary header ─────────────────────────────────────────────────────
    print(f"\n{'═' * 60}")
    print(f"  source-dir  : {source_dir}")
    print(f"  output      : {mode_label}")
    print(f"  files       : {len(filenames)}")
    print(f"  target-tris : {args.target_tris:,} per mesh")
    print(f"  fix-mats    : {'yes' if not args.no_fix_materials else 'no (--no-fix-materials)'}")
    print(f"  weld        : {'yes (d=' + str(args.weld_distance) + ')' if args.weld else 'no  (use --weld for photogrammetry scans)'}")
    print(f"{'═' * 60}")

    # ── Process each file ──────────────────────────────────────────────────
    grand_before = grand_after = 0
    skipped = 0

    for filename in filenames:
        in_path = os.path.join(source_dir, filename)

        if not os.path.exists(in_path):
            print(f"\n[SKIP] {in_path} — file not found.")
            skipped += 1
            continue

        stem, ext = os.path.splitext(filename)
        out_name = f"{stem}_decimated{ext}" if use_suffix else filename
        out_path = os.path.join(out_dir, out_name)

        b, a = process_glb(
            in_path,
            out_path,
            args.target_tris,
            fix_materials=not args.no_fix_materials,
            weld=args.weld,
            weld_distance=args.weld_distance,
            verbose=args.verbose,
        )
        grand_before += b
        grand_after  += a

    # ── Grand total ────────────────────────────────────────────────────────
    processed = len(filenames) - skipped
    reduction = (1.0 - grand_after / grand_before) * 100 if grand_before else 0.0

    print(f"\n{'═' * 60}")
    print(f"  Processed : {processed} file(s)  ({skipped} skipped)")
    print(
        f"  Total     : {grand_before:,} → {grand_after:,} tris  "
        f"({reduction:.1f}% reduction)"
    )

    if use_suffix:
        print(
            f"\n  Preview files written as *_decimated.glb in:\n"
            f"    {out_dir}\n"
            f"\n"
            f"  When satisfied, replace originals with:\n"
            f"    cd '{out_dir}'\n"
            f"    for f in *_decimated.glb; do mv \"$f\" \"${{f/_decimated/}}\"; done"
        )

    print()


if __name__ == "__main__":
    main()
