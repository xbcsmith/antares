# How to Create Dialogue Trees

This guide explains how to author interactive `DialogueTree` entries in RON
(`data/dialogues.ron`), wire them to NPCs, use conditions and actions for
branching, and validate them before testing in-game.

---

## 1. Dialogue Tree Structure

Dialogues are stored in your campaign's `data/dialogues.ron` as a list of
`DialogueTree` structs (defined in `src/domain/dialogue.rs`).

Each `DialogueTree` contains:

- `id`: Unique `DialogueId` (`u16` / integer, e.g., `1004`).
- `name`: Human-readable name for the editor and logs.
- `root_node`: `NodeId` where conversation always begins (commonly `1`).
- `nodes`: `BTreeMap<NodeId, DialogueNode>` mapping node IDs to nodes.
- `speaker_name`: Optional default speaker name (`Some("...")` or `None`).
- `repeatable`: Whether the player can talk through this tree again.
- `associated_quest`: Optional `QuestId` linked to this dialogue.
- `sdk_metadata`: Optional SDK metadata (defaults to empty via `#[serde(default)]`).

Each `DialogueNode` contains:

- `id`: Unique `NodeId` within the tree.
- `text`: Dialogue text spoken by the NPC.
- `speaker_override`: Optional `Some("...")` to override `speaker_name` for this
  node.
- `choices`: List of `DialogueChoice` options presented to the player.
- `conditions`: `Vec<DialogueCondition>` required to display this node.
- `actions`: `Vec<DialogueAction>` executed when this node is entered.
- `is_terminal`: `true` if the node ends the dialogue when reached.

Each `DialogueChoice` contains:

- `text`: Label shown on the player's choice button.
- `target_node`: `Some(node_id)` to jump to another node, or `None` to end.
- `conditions`: `Vec<DialogueCondition>` required to show this choice.
- `actions`: `Vec<DialogueAction>` executed when the player picks this choice.
- `ends_dialogue`: `true` to close dialogue immediately after executing `actions`.

---

## 2. Authoring a Branching Dialogue in RON

Add a new `DialogueTree` entry to `campaigns/<your_campaign>/data/dialogues.ron`:

```ron
    (
        id: 2001,
        name: "Gatekeeper Inquiry",
        root_node: 1,
        nodes: {
            1: (
                id: 1,
                text: "Halt, traveler. None pass the inner gate without the Warden's seal.",
                speaker_override: None,
                choices: [
                    (
                        text: "Here is the Warden's seal.",
                        target_node: Some(2),
                        conditions: [
                            HasItem(
                                item_id: 42,
                                quantity: 1,
                            ),
                        ],
                        actions: [
                            SetFlag(
                                flag_name: "inner_gate_unlocked",
                                value: true,
                            ),
                        ],
                        ends_dialogue: false,
                    ),
                    (
                        text: "Stand aside or face steel.",
                        target_node: Some(3),
                        conditions: [],
                        actions: [
                            SetFlag(
                                flag_name: "gatekeeper_combat_triggered",
                                value: true,
                            ),
                        ],
                        ends_dialogue: false,
                    ),
                    (
                        text: "I will return later.",
                        target_node: None,
                        conditions: [],
                        actions: [],
                        ends_dialogue: true,
                    ),
                ],
                conditions: [],
                actions: [],
                is_terminal: false,
            ),
            2: (
                id: 2,
                text: "The seal is genuine. You may pass.",
                speaker_override: None,
                choices: [],
                conditions: [],
                actions: [],
                is_terminal: true,
            ),
            3: (
                id: 3,
                text: "So be it! Defend yourself!",
                speaker_override: None,
                choices: [],
                conditions: [],
                actions: [],
                is_terminal: true,
            ),
        },
        speaker_name: Some("Gatekeeper"),
        repeatable: true,
        associated_quest: None,
    ),
```

Note on terminal nodes: when `is_terminal: true` and `choices` is empty, the
player sees a closing button to exit the dialogue after reading the final line.
Alternatively, set `ends_dialogue: true` and `target_node: None` on a choice to
exit immediately when that choice is clicked.

---

## 3. Available Conditions (`DialogueCondition`)

Use conditions on nodes or choices to gate dialogue based on game state:

| Variant | Purpose |
| --- | --- |
| `HasQuest(quest_id: ...)` | Party currently has the quest active |
| `CompletedQuest(quest_id: ...)` | Party has completed the quest |
| `QuestStage(quest_id: ..., stage_number: ...)` | Party is on a specific quest stage |
| `HasItem(item_id: ..., quantity: ...)` | Party holds at least `quantity` of `item_id` |
| `HasGold(amount: ...)` | Party has at least `amount` gold |
| `MinLevel(level: ...)` | Party meets minimum level |
| `FlagSet(flag_name: "...", value: true/false)` | Global flag equals `value` |
| `ReputationThreshold(faction: "...", threshold: ...)` | Faction reputation >= `threshold` |
| `SkillCheck(skill_id: ..., minimum_rank: ..., party_scope: ...)` | Party meets skill rank |
| `And([...])`, `Or([...])`, `Not(...)` | Boolean combinators |

---

## 4. Available Actions (`DialogueAction`)

Actions can run when a node is displayed (`node.actions`) or when a choice is
selected (`choice.actions`):

| Variant | Effect |
| --- | --- |
| `StartQuest(quest_id: ...)` | Starts a quest |
| `CompleteQuestStage(quest_id: ..., stage_number: ...)` | Completes a quest stage |
| `GiveItems(items: [(id, qty)])` / `TakeItems(items: [(id, qty)])` | Adds or removes items |
| `GiveGold(amount: ...)` / `TakeGold(amount: ...)` | Adds or removes gold |
| `SetFlag(flag_name: "...", value: true/false)` | Sets a flag in `GlobalFlags` |
| `ChangeReputation(faction: "...", change: ...)` | Modifies faction reputation |
| `GrantExperience(amount: ...)` | Grants party XP |
| `TriggerEvent(event_name: "...")` | Fires a named custom event |
| `RecruitToParty(character_id: "...")` | Adds character to active party |
| `RecruitToInn(character_id: "...", innkeeper_id: "...")` | Sends character to inn |
| `OpenMerchant(npc_id: "...")` | Opens merchant shop UI |
| `OpenInnManagement(innkeeper_id: "...")` | Opens inn management UI |
| `OpenTraining(npc_id: "...")` / `OpenSkillTraining(npc_id: "...")` | Opens trainer UI |
| `ConsumeService(service_id: "...", target_character_ids: [...])` | Uses priest/inn service |
| `LearnSpell(spell_id: ..., target_character_id: ...)` | Teaches a spell |

---

## 5. Linking a Dialogue Tree to an NPC

Reference the dialogue ID in `data/npcs.ron`:

```ron
    (
        id: "gatekeeper_npc",
        name: "Gatekeeper",
        description: "A stern guard watching the inner gate.",
        portrait_id: "gatekeeper",
        dialogue_id: Some(2001),
        // ...remaining NpcDefinition fields...
    ),
```

Then place the NPC on a map via `MapEvent::NpcDialogue` or the map's NPC
placement list.

---

## 6. Validating Dialogue Trees

You can validate dialogue trees programmatically with the SDK validator in
`antares::sdk::dialogue_editor::validate_dialogue`:

```rust
use antares::sdk::database::ContentDatabase;
use antares::sdk::dialogue_editor::validate_dialogue;

let db = ContentDatabase::load_campaign("campaigns/my_campaign")?;
for dialogue in db.dialogues.iter() {
    let errors = validate_dialogue(dialogue, &db);
    assert!(errors.is_empty(), "Dialogue {} errors: {:?}", dialogue.id, errors);
}
```

The validator checks that:

- `root_node` exists in `nodes`.
- Every choice `target_node` points to an existing node ID.
- All referenced quest IDs, item IDs, and skill IDs exist in the database.
- Non-terminal nodes have reachable paths or exit choices.

For programmatic Rust builders and quest-editor workflows, see
[Using Quest and Dialogue Tools](using_quest_and_dialogue_tools.md).
