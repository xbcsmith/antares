# How to Create Character Portraits

This guide explains how to create, format, name, and wire up character
portraits in an Antares campaign. Antares supports two portrait types:

1. **HUD (head-and-shoulders) portraits** — shown in the party HUD bar at the
   bottom/side of the screen (rendered at `40 × 40` logical pixels via
   `PORTRAIT_SIZE = 40.0`).
2. **Full-length portraits** — shown in the left column of the **Character
   Sheet** screen (`P` key or clicking a HUD portrait; rendered at `170 × 280`
   logical pixels).

Both portrait types are optional. When a portrait file is missing, the engine
renders a colored placeholder with the character's initials.

---

## 1. Directory Layout

Place portrait files inside your campaign's `assets/portraits/` directory:

```text
<campaign_root>/
  assets/
    portraits/          <- HUD (head) portraits (64x64 px)
      aldric.png
      kira.png
    portraits/full/     <- Full-length Character Sheet portraits (340x560 px)
      aldric.png
      kira.png
```

For example, in the tutorial campaign:

- HUD portraits: `campaigns/tutorial/assets/portraits/`
- Full-length portraits: `campaigns/tutorial/assets/portraits/full/`

---

## 2. File Naming and Matching Rules

At runtime, `ensure_portraits_loaded` and `ensure_full_portraits_loaded` in
`src/game/systems/hud.rs` scan the portrait directories and index each image by
its **normalized filename stem**:

- Lowercased
- Spaces replaced with underscores (`_`)
- Accepted extensions: `.png`, `.jpg`, `.jpeg` (PNG strongly recommended)

When resolving a portrait for a character:

1. If `portrait_id` is non-empty, the engine normalizes `portrait_id` (lowercase,
   spaces to `_`) and looks up that key first.
2. If `portrait_id` is empty (or not found), the engine falls back to the
   character's `name` field, normalized the same way.

| Character `portrait_id` | Fallback `name` | Expected Filename |
| --- | --- | --- |
| `"aldric"` | `"Aldric"` | `aldric.png` |
| `"Old Gareth"` | `"Gareth"` | `old_gareth.png` |
| `""` (empty) | `"Mira Windwhisper"` | `mira_windwhisper.png` |
| `"10"` | `"Rogue"` | `10.png` |

Rules to follow:

- Always use lowercase filenames with underscores instead of spaces.
- Use the same stem in `assets/portraits/` and `assets/portraits/full/` so both
  HUD and Character Sheet views match automatically.

---

## 3. Specifications by Portrait Type

### HUD Portraits (`assets/portraits/`)

| Property | Value |
| --- | --- |
| **Base size (1x)** | `64 × 64` px |
| **HiDPI size (2x)** | `128 × 128` px (`<name>@2x.png`) |
| **Rendered size** | `40 × 40` logical px (`PORTRAIT_SIZE = 40.0`) |
| **Format** | PNG-24 (RGBA), 8 bits per channel, sRGB (`IEC 61966-2.1`) |
| **Composition** | Head-and-shoulders only; face clearly visible; no full helmets |

For sprite-sheet layouts (`336 × 268` px, 5x4 grid of `64 × 64` cells with 4 px
gutters) and export commands, see
[Portrait Export Checklist](portrait_export_checklist.md).

### Full-Length Portraits (`assets/portraits/full/`)

| Property | Value |
| --- | --- |
| **Recommended source size** | `340 × 560` px (2x for HiDPI sharpness) |
| **Rendered size** | `170 × 280` logical px |
| **Aspect ratio** | ~`0.607 : 1` (approx. 3:5) |
| **Format** | PNG-24 (RGBA), 8 bits per channel, sRGB (`IEC 61966-2.1`) |
| **Background** | Transparent alpha or opaque dark background |
| **Composition** | Full figure crown-to-feet, centered, 5-8% margin on all sides |

For detailed framing, pose, and shorter-race scaling guidelines, see
[How to Create Full-Length Character Portraits](create_full_length_portraits.md).

---

## 4. Wiring Portraits in `characters.ron`

Set `portrait_id` on each character definition in your campaign's
`data/characters.ron`:

```ron
(
    id: "aldric",
    name: "Aldric",
    race_id: "human",
    class_id: "knight",
    sex: Male,
    alignment: Good,
    // Matches assets/portraits/aldric.png and assets/portraits/full/aldric.png
    portrait_id: "aldric",
    // ...remaining character fields...
)
```

For NPCs in `data/npcs.ron`, set `portrait_id` to the portrait stem used in
`assets/portraits/` as well.

---

## 5. Verifying Portraits In-Game

1. Launch your campaign and add or load the character into the active party.
2. Check the **HUD party bar**: confirm the `40 × 40` portrait appears instead
   of the colored initials placeholder.
3. Press `P` (or click the HUD portrait) to open the **Character Sheet** and
   confirm the full-length portrait renders cleanly in the left column without
   clipping.
4. Check `RUST_LOG=debug` logs if a portrait fails to load; `update_portraits`
   logs the normalized `portrait_key` and `name_key` it searched for.
