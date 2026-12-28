# How to Implement an NPC Combat Trigger

This guide shows how to make any NPC transition from a peaceful map entity and
dialogue into a combat encounter when a dialogue choice (or other event) sets a
global flag.

The system is completely data-driven using `NpcCombatSwitch` on `NpcDefinition`
(`src/domain/world/npc.rs`) and `DialogueAction::SetFlag`
(`src/domain/dialogue.rs`).

---

## 1. How the NPC Combat Switch Works

At runtime, the exploration systems (`src/game/systems/npc_combat_switch.rs` and
`src/game/systems/map.rs`) handle the full lifecycle:

1. **Trigger**: A `DialogueAction::SetFlag` sets `trigger_flag` to `true` in
   `GlobalFlags`.
2. **Swap**: On the next exploration frame, `npc_combat_switch_system` detects
   that `global_flags.get(&switch.trigger_flag)` is `true`, despawns the NPC
   entity, and writes `PendingNpcCombatResource`.
3. **Combat Start**: `start_npc_combat_system` consumes
   `PendingNpcCombatResource`, builds the encounter from `switch.monster_id`
   and `switch.combat_type`, and transitions to `GameMode::Combat`.
4. **Victory**: When the party wins, `handle_combat_victory` reads
   `CombatResource::defeat_flag` and sets `defeat_flag` to `true` in
   `GlobalFlags` (if `defeat_flag` is `Some(...)`).
5. **Persistence / Spawn Guard**: When the map reloads (or a save is loaded),
   `map.rs` checks `npc_def.combat_switch.trigger_flag` and
   `npc_def.suppress_flag` and skips spawning the NPC if either flag is `true`.

---

## 2. Step 1: Ensure the Monster Exists

Verify or add the monster entry you want the NPC to turn into in
`data/monsters.ron`, and note its `id` (`MonsterId`).

For example, suppose monster ID `42` is defined in `data/monsters.ron`.

---

## 3. Step 2: Configure `combat_switch` on the NPC

In `data/npcs.ron`, add a `combat_switch` block to the NPC's `NpcDefinition`:

```ron
    (
        id: "traitor_captain",
        name: "Captain Vane",
        description: "A guard captain whose loyalty lies elsewhere.",
        portrait_id: "captain_vane",
        dialogue_id: Some(1500),
        creature_id: Some(1010),
        sprite: None,
        quest_ids: [],
        faction: None,
        is_merchant: false,
        is_innkeeper: false,
        is_priest: false,
        stock_template: None,
        service_catalog: None,
        economy: None,
        is_trainer: false,
        training_fee_base: None,
        training_fee_multiplier: None,
        is_skill_trainer: false,
        trainable_skill_ids: [],
        skill_training_fee_base: None,
        skill_training_fee_multiplier: None,
        skill_training_max_rank: None,
        combat_switch: Some((
            trigger_flag: "vane_combat_triggered",
            monster_id: 42,
            defeat_flag: Some("vane_defeated"),
            combat_type: Boss,
        )),
        suppress_flag: Some("vane_spared"),
    ),
```

### `NpcCombatSwitch` Fields

| Field | Type | Description |
| --- | --- | --- |
| `trigger_flag` | `String` | `GlobalFlags` key that triggers the NPC-to-monster swap when `true`. |
| `monster_id` | `MonsterId` | Monster ID from `data/monsters.ron` to spawn into combat. |
| `defeat_flag` | `Option<String>` | Optional `GlobalFlags` key set to `true` automatically after party victory. Defaults to `None`. |
| `combat_type` | `CombatEventType` | Encounter type: `Normal` (default), `Ambush`, `Ranged`, `Magic`, or `Boss`. |

### Optional `suppress_flag`

If your dialogue also has a peaceful resolution where the NPC leaves without
fighting, set `suppress_flag: Some("vane_spared")` on `NpcDefinition` and set
that flag in the peaceful dialogue branch. On map reload, the NPC will stay
gone without triggering combat.

---

## 4. Step 3: Set `trigger_flag` in the Dialogue Tree

In `data/dialogues.ron`, add `SetFlag` to the combat choice (or node) of the
NPC's dialogue tree:

```ron
                    (
                        text: "I will not let you pass. Draw your weapon!",
                        target_node: Some(5),
                        conditions: [],
                        actions: [
                            SetFlag(
                                flag_name: "vane_combat_triggered",
                                value: true,
                            ),
                        ],
                        ends_dialogue: false,
                    ),
```

When the player picks this choice and exits the dialogue (for example at
terminal node `5`), the game returns to `GameMode::Exploration`, where
`npc_combat_switch_system` immediately triggers the encounter.

---

## 5. Step 4: React to `defeat_flag` (Optional)

Because `defeat_flag` is written to `GlobalFlags` when the party wins, you can
use it to unlock follow-up dialogue or quest branches elsewhere in
`data/dialogues.ron`:

```ron
conditions: [
    FlagSet(
        flag_name: "vane_defeated",
        value: true,
    ),
],
```

---

## 6. Verification Checklist

1. Start the campaign and walk up to the NPC on the map.
2. Trigger the dialogue and select the combat branch.
3. Confirm that as soon as dialogue closes:
   - The NPC entity disappears from the map.
   - Combat starts against `monster_id` with the configured `combat_type`.
4. Win the combat and confirm:
   - The party returns to exploration.
   - The NPC does not respawn on the tile.
   - Saving and reloading (or leaving and re-entering the map) keeps the NPC
     suppressed.
5. Check any follow-up dialogue gated by `defeat_flag` to confirm it unlocks.
