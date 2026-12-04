# SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
# SPDX-License-Identifier: Apache-2.0
"""Decimate high-poly landscape GLB files using Blender's Collapse decimator.

Photogrammetry tree meshes often have UV-split vertices that prevent
command-line tools (meshoptimizer / gltf-transform) from reducing triangle
count below ~45% of the original.  Blender's COLLAPSE decimator operates in
3-D position space and can reach 95%+ reduction while preserving enough
visual quality for mid-distance landscape rendering.

This script also fixes two common rendering bugs in photogrammetric scans:
  1. Primitives with no material assigned → Bevy renders them as solid white.
     The script assigns a default opaque material to any un-materialised mesh.
  2. Single-sided leaf materials → leaves vanish from the back.
     All materials are set to double-sided (doubleSided: true in the GLTF)
     so Bevy renders both faces.

Usage (from the Antares project root):

    /Applications/Blender.app/Contents/MacOS/Blender \\
        --background --python scripts/decimate_landscape_glbs.py

Optional arguments after '--':

    ... --python scripts/decimate_landscape_glbs.py -- \\
        --target-tris 8000              \\
        --campaign    campaigns/testing_gltf \\
        --source-dir  /path/to/originals \\
        --in-place                       \\
        --verbose

Flags:
  --target-tris N      Triangle budget per mesh object (default: 8000).
  --campaign    PATH   Path to the campaign root (default: campaigns/testing_gltf).
                       Output is always written here.
  --source-dir  PATH   Directory that contains the ORIGINAL high-poly GLBs.
                       When provided, the script reads each GLB from here
                       instead of from the campaign's asset directory.
                       Use this when you have the raw photogrammetry scans
                       (e.g. 7 M-tri originals) on disk alongside the project.
                       If omitted, the campaign copies are used as input.
  --in-place           Overwrite the campaign GLB files in-place.  Without this
                       flag a '_decimated.glb' copy is written alongside the
                       campaign originals so you can inspect before committing.
  --verbose            Print per-object triangle counts before and after.

Files processed (landscape/tree sub-directory, all high-poly — >50 K tris):
  maple_tree.glb            179 K tris → target ~8 K
  tall_grizzled_oak_tree.glb 152 K tris → target ~8 K
  acacia_tree.glb            120 K tris → target ~8 K  (in current map ×2)
  white_birch_tree.glb       110 K tris → target ~8 K
  cypress_tree.glb            62 K tris → target ~8 K
  ancient_sequoia_tree.glb    57 K tris → target ~8 K

Files intentionally NOT processed (already ≤ 8 K tris):
  dead_tree.glb, palm_tree.glb, short_grizzled_oak_tree.glb,
  willow_tree.glb, pile_of_rocks.glb

Creatures, items, and furniture GLBs are also excluded — they are seen
up-close and must retain full detail.
"""

import argparse
import os
import sys

import bpy

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _tri_count(obj: bpy.types.Object) -> int:
    """Return the triangle count of a mesh object."""
    mesh = obj.data
    return sum(len(p.vertices) - 2 for p in mesh.polygons)


def _clear_scene() -> None:
    """Delete every object from the current Blender scene."""
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete(use_global=True)
    # Also purge orphaned datablocks so memory is clean between imports.
    bpy.ops.outliner.orphans_purge(do_recursive=True)


def _import_glb(path: str) -> list[bpy.types.Object]:
    """Import a GLB and return the list of newly created mesh objects."""
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=path)
    after = set(bpy.data.objects)
    return [o for o in (after - before) if o.type == "MESH"]


def _fix_materials(obj: bpy.types.Object, verbose: bool) -> None:
    """
    Ensure every slot on *obj* has a material and that all materials are
    double-sided.  Fixes two common photogrammetry GLB bugs:

    * Primitives with no material → Bevy renders them as solid white.
    * Single-sided leaf materials → leaves vanish / appear white from behind.
    """
    if obj.type != "MESH":
        return

    # Build a shared fallback material once per call (lazy singleton pattern).
    fallback_name = "_antares_fallback_mat"
    fallback = bpy.data.materials.get(fallback_name)
    if fallback is None:
        fallback = bpy.data.materials.new(name=fallback_name)
        fallback.use_nodes = True
        # Pale grey so it stands out from the default white in-engine.
        bsdf = fallback.node_tree.nodes.get("Principled BSDF")
        if bsdf:
            bsdf.inputs["Base Color"].default_value = (0.6, 0.6, 0.6, 1.0)

    mesh = obj.data

    # Ensure every material slot has a material assigned.
    for i, slot in enumerate(obj.material_slots):
        if slot.material is None:
            obj.material_slots[i].material = fallback
            if verbose:
                print(f"    {obj.name}: slot {i} had no material → assigned fallback")

    # If the mesh has no slots at all, add the fallback so no face is un-materialised.
    if len(obj.material_slots) == 0:
        obj.data.materials.append(fallback)
        if verbose:
            print(f"    {obj.name}: no material slots → appended fallback")

    # Set every material to double-sided (disables back-face culling).
    for slot in obj.material_slots:
        mat = slot.material
        if mat is not None and not mat.use_backface_culling:
            continue  # already double-sided
        if mat is not None:
            mat.use_backface_culling = False
            if verbose:
                print(f"    {obj.name}/{mat.name}: set to double-sided")


def _decimate_object(obj: bpy.types.Object, target_tris: int, verbose: bool) -> int:
    """
    Apply a COLLAPSE Decimate modifier to *obj* targeting *target_tris*.

    Returns the triangle count after decimation.
    """
    current = _tri_count(obj)
    if current == 0:
        return 0

    ratio = max(0.001, min(1.0, target_tris / current))

    if verbose:
        print(f"    {obj.name}: {current:,} tris  →  ratio={ratio:.4f}  (target {target_tris:,})")

    mod = obj.modifiers.new(name="Decimate", type="DECIMATE")
    mod.decimate_type = "COLLAPSE"
    mod.ratio = ratio
    # Triangulate the output so the exported mesh has no quads/ngons.
    mod.use_triangulate = True

    # Apply the modifier.
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)
    bpy.ops.object.modifier_apply(modifier=mod.name)

    return _tri_count(obj)


def _export_glb(out_path: str) -> None:
    """Export all scene objects to *out_path* as a binary GLB."""
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out_path,
        export_format="GLB",
        # Export the full scene (not just selected) so hierarchy is preserved.
        use_active_scene=True,
        # Apply any remaining modifiers before export.
        export_apply=True,
        # Keep PBR materials and textures intact.
        export_materials="EXPORT",
        export_image_format="AUTO",
        # No animations on landscape meshes.
        export_animations=False,
    )


# ---------------------------------------------------------------------------
# Per-file processing
# ---------------------------------------------------------------------------

def process_glb(
    in_path: str,
    out_path: str,
    target_tris: int,
    verbose: bool,
) -> tuple[int, int]:
    """
    Import *in_path*, decimate every mesh to *target_tris*, export to *out_path*.

    Returns (total_tris_before, total_tris_after).
    """
    print(f"\n{'─' * 60}")
    print(f"  Input : {in_path}")
    print(f"  Output: {out_path}")
    print(f"  Target: {target_tris:,} tris per mesh")

    _clear_scene()
    mesh_objects = _import_glb(in_path)

    if not mesh_objects:
        print("  [WARN] No mesh objects found — skipping.")
        return 0, 0

    tris_before = sum(_tri_count(o) for o in mesh_objects)

    tris_after = 0
    for obj in mesh_objects:
        _fix_materials(obj, verbose)
        tris_after += _decimate_object(obj, target_tris, verbose)

    _export_glb(out_path)

    reduction = (1.0 - tris_after / tris_before) * 100 if tris_before else 0.0
    print(
        f"  Result: {tris_before:>9,} → {tris_after:>7,} tris  "
        f"({reduction:.1f}% reduction)"
    )
    in_mb  = os.path.getsize(in_path)  / 1_048_576
    out_mb = os.path.getsize(out_path) / 1_048_576
    print(f"  Size  : {in_mb:.1f} MB → {out_mb:.1f} MB")

    return tris_before, tris_after


# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------

def main() -> None:
    # --- Parse arguments that come after '--' on the Blender command line ---
    argv = sys.argv
    if "--" in argv:
        argv = argv[argv.index("--") + 1:]
    else:
        argv = []

    parser = argparse.ArgumentParser(
        description="Decimate landscape GLB files using Blender's Collapse decimator."
    )
    parser.add_argument(
        "--target-tris",
        type=int,
        default=8_000,
        metavar="N",
        help="Triangle budget per mesh object (default: 8000).",
    )
    parser.add_argument(
        "--campaign",
        default="campaigns/testing_gltf",
        metavar="PATH",
        help="Path to the campaign root (default: campaigns/testing_gltf). Output is always written here.",
    )
    parser.add_argument(
        "--source-dir",
        default=None,
        metavar="PATH",
        help=(
            "Directory containing the original high-poly GLBs to use as INPUT. "
            "When provided, GLBs are read from here instead of the campaign asset "
            "directory.  Use this when you have the raw photogrammetry scans "
            "(e.g. 7 M-tri originals) available alongside the project. "
            "The decimated results are always written to the campaign asset directory."
        ),
    )
    parser.add_argument(
        "--in-place",
        action="store_true",
        help=(
            "Overwrite the original GLB files.  Without this flag a "
            "'_decimated.glb' copy is written alongside the original."
        ),
    )
    parser.add_argument(
        "--verbose",
        action="store_true",
        help="Print per-object triangle counts.",
    )
    args = parser.parse_args(argv)

    campaign    = args.campaign
    target      = args.target_tris
    source_dir  = args.source_dir

    # Resolve paths relative to the script's directory (project root).
    script_dir   = os.path.dirname(os.path.abspath(__file__))
    project_root = os.path.dirname(script_dir)
    tree_dir     = os.path.join(project_root, campaign, "assets", "meshes", "landscape", "tree")

    # Input directory: originals if --source-dir supplied, otherwise campaign copies.
    if source_dir:
        # Allow both absolute paths and paths relative to the project root.
        in_dir = source_dir if os.path.isabs(source_dir) else os.path.join(project_root, source_dir)
        print(f"\n  Source  : {in_dir}  (original high-poly GLBs)")
    else:
        in_dir = tree_dir
        print(f"\n  Source  : {in_dir}  (campaign copies — consider --source-dir for originals)")
    print(f"  Output  : {tree_dir}")

    # All high-poly landscape trees (>50 K tris in the campaign copies).
    # Low-poly landscape meshes and all creature/item/furniture GLBs are excluded.
    files: list[tuple[str, str]] = [
        ("maple_tree.glb",             "maple_tree"),            # 179 K tris
        ("tall_grizzled_oak_tree.glb", "tall_grizzled_oak_tree"), # 152 K tris
        ("acacia_tree.glb",            "acacia_tree"),            # 120 K tris — in current map
        ("white_birch_tree.glb",       "white_birch_tree"),       # 110 K tris
        ("cypress_tree.glb",           "cypress_tree"),           #  62 K tris
        ("ancient_sequoia_tree.glb",   "ancient_sequoia_tree"),   #  57 K tris
    ]

    grand_before = grand_after = 0

    for in_name, stem in files:
        in_path = os.path.join(in_dir, in_name)

        if not os.path.exists(in_path):
            # Try the campaign directory as fallback if source_dir was specified
            # but this particular file is missing there.
            fallback = os.path.join(tree_dir, in_name)
            if source_dir and os.path.exists(fallback):
                print(f"\n[WARN] {in_path} not found in source-dir; falling back to campaign copy.")
                in_path = fallback
            else:
                print(f"\n[SKIP] {in_path} not found.")
                continue

        if args.in_place:
            out_path = in_path
        else:
            out_path = os.path.join(tree_dir, f"{stem}_decimated.glb")

        b, a = process_glb(in_path, out_path, target, args.verbose)
        grand_before += b
        grand_after  += a

    reduction = (1.0 - grand_after / grand_before) * 100 if grand_before else 0.0
    print(f"\n{'═' * 60}")
    print(f"  TOTAL {grand_before:,} → {grand_after:,} tris  ({reduction:.1f}% reduction)")

    if not args.in_place:
        print(
            "\n  Decimated files written to campaign directory (*_decimated.glb).\n"
            "  Inspect visually, then replace originals if satisfied:\n\n"
            "    cd "
            + tree_dir
            + "\n"
            "    for f in *_decimated.glb; do mv \"$f\" \"${f/_decimated/}\"; done"
        )
    print()


if __name__ == "__main__":
    main()
