#!/usr/bin/env python3
"""Extract Y-min from GLB GLTF accessors and patch glb_y_offset into RON creature/mesh files."""
import glob
import json
import os
import re
import struct


def get_glb_y_min(glb_path: str) -> float:
    """Return the minimum Y value across all VEC3 accessors with min[] data in a GLB file."""
    with open(glb_path, "rb") as f:
        data = f.read()

    # GLB header: magic(4) + version(4) + length(4) + chunk0_length(4) + chunk0_type(4)
    if len(data) < 20:
        return 0.0

    chunk0_len = struct.unpack_from("<I", data, 12)[0]
    json_bytes = data[20 : 20 + chunk0_len]
    # Strip null-padding
    json_str = json_bytes.rstrip(b"\x00").decode("utf-8")
    try:
        gltf = json.loads(json_str)
    except json.JSONDecodeError:
        return 0.0

    min_y = float("inf")
    for acc in gltf.get("accessors", []):
        if acc.get("type") == "VEC3" and "min" in acc:
            y = acc["min"][1]
            if y < min_y:
                min_y = y

    if min_y == float("inf"):
        return 0.0
    return min_y


def glb_y_offset(glb_path: str) -> float:
    """Return the amount to lift a GLB model so its lowest vertex sits at Y=0."""
    y_min = get_glb_y_min(glb_path)
    if y_min < 0.0:
        return round(-y_min, 4)
    return 0.0


def patch_ron(ron_path: str, campaign_root: str, dry_run: bool = False) -> str | None:
    """
    Read a RON file, find the glb_path, compute the Y offset, and add glb_y_offset
    before glb_scene_index.  Returns the GLB filename that was patched, or None.
    """
    content = open(ron_path).read()

    # Already patched?
    if "glb_y_offset:" in content:
        return None

    # Find glb_path
    m = re.search(r'glb_path: Some\("([^"]+)"\)', content)
    if not m:
        return None

    glb_rel = m.group(1)  # e.g. "assets/meshes/creatures/town_village_elder.glb"
    glb_full = os.path.join(campaign_root, glb_rel)

    if not os.path.exists(glb_full):
        print(f"  [WARN] GLB not found: {glb_full}")
        return None

    offset = glb_y_offset(glb_full)
    if offset <= 0.0:
        # No lift needed (model base is already at or above Y=0)
        return None

    # Insert glb_y_offset before glb_scene_index
    new_content = content.replace(
        "    glb_scene_index: 0,",
        f"    glb_y_offset: {offset},\n    glb_scene_index: 0,",
        1,
    )
    if new_content == content:
        print(f"  [WARN] Could not find insertion point in {ron_path}")
        return None

    if not dry_run:
        with open(ron_path, "w") as f:
            f.write(new_content)

    return os.path.basename(glb_full)


def main():
    import argparse

    parser = argparse.ArgumentParser(description="Patch glb_y_offset into RON files")
    parser.add_argument(
        "--campaign",
        default="campaigns/testing_gltf",
        help="Path to the campaign root (default: campaigns/testing_gltf)",
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="Print what would change without writing"
    )
    args = parser.parse_args()

    campaign = args.campaign
    dry_run = args.dry_run

    # Collect all RON files under assets/ that may reference GLBs
    patterns = [
        f"{campaign}/assets/creatures/*.ron",
        f"{campaign}/assets/meshes/landscape/**/*.ron",
        f"{campaign}/assets/meshes/furniture/**/*.ron",
        f"{campaign}/assets/meshes/objects/*.ron",
    ]

    all_ron_files = []
    for pat in patterns:
        all_ron_files.extend(glob.glob(pat, recursive=True))

    all_ron_files.sort()
    print(f"Scanning {len(all_ron_files)} RON files in {campaign}...")

    patched = []
    skipped_no_glb = []
    skipped_zero_offset = []

    for ron_path in all_ron_files:
        content = open(ron_path).read()

        if "glb_path: Some" not in content:
            skipped_no_glb.append(ron_path)
            continue

        if "glb_y_offset:" in content:
            print(f"  [SKIP already patched] {os.path.basename(ron_path)}")
            continue

        m = re.search(r'glb_path: Some\("([^"]+)"\)', content)
        if not m:
            skipped_no_glb.append(ron_path)
            continue

        glb_rel = m.group(1)
        glb_full = os.path.join(campaign, glb_rel)

        if not os.path.exists(glb_full):
            print(f"  [WARN] GLB not found: {glb_full}")
            continue

        y_min = get_glb_y_min(glb_full)
        offset = round(-y_min, 4) if y_min < 0.0 else 0.0

        glb_name = os.path.basename(glb_full)

        if offset <= 0.0:
            skipped_zero_offset.append(ron_path)
            print(f"  [SKIP y_min={y_min:.4f}]  {glb_name}  (no lift needed)")
            continue

        # Patch
        new_content = content.replace(
            "    glb_scene_index: 0,",
            f"    glb_y_offset: {offset},\n    glb_scene_index: 0,",
            1,
        )
        if new_content == content:
            print(f"  [WARN] No insertion point in {ron_path}")
            continue

        if dry_run:
            print(f"  [DRY]  {os.path.basename(ron_path)}: glb_y_offset = {offset}  (y_min={y_min:.4f})")
        else:
            with open(ron_path, "w") as f:
                f.write(new_content)
            print(f"  [PATCH] {os.path.basename(ron_path)}: glb_y_offset = {offset}  (y_min={y_min:.4f})")
        patched.append((os.path.basename(ron_path), offset))

    print()
    print(f"Summary: {len(patched)} patched, {len(skipped_zero_offset)} zero-offset, {len(skipped_no_glb)} no GLB")
    if patched:
        print("\nPatched files:")
        for name, offset in patched:
            print(f"  {name}: {offset}")


if __name__ == "__main__":
    main()
