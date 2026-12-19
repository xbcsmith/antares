# Antares egui Mouse Fix and Interactive Screen Modernization Implementation Plan

## Overview

This plan defines a four-phase remediation and modernization of interactive
screens in `antares` (`bevy = "0.19"`, `bevy_egui = "0.41"`, `egui = "0.35"`).
Phase 1 permanently resolves the root cause of completely non-responsive mouse
input on all 13 existing `egui` screens by migrating every `egui` rendering
system from `Update` into `EguiPrimaryContextPass`, scheduling post-UI selection
and action systems in `PostUpdate.after(EguiPostUpdateSet::EndPass)`, enabling
Bevy input absorption to stop click bleed-through onto the HUD and mini game
log, isolating keyboard input out of multi-pass UI systems, and fixing four
widget-level click defects. Phases 2 through 4 preserve Antares's separate
vintage-RPG screen architecture and full keyboard navigation (`Tab`, arrow keys,
`Enter`, `1-6`, `Esc`) while adopting Acrux-style mouse ergonomics (shared
`gated_button` disabled-reason tooltips, `selectable_row` helpers, inline
one-click row actions replacing brittle manual `painter` +
`ui.new_child(max_rect)` rect slicing) and converting the two remaining
keyboard-only modal overlays (`exploration_spells.rs` and `rest.rs`) to
`EguiPrimaryContextPass`.

| Architectural Decision                              | Specification                                                                                                                                                                                                                                                                                                                                                                                                                           |
| --------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Root-cause schedule fix                             | Register all `egui` UI rendering systems exclusively in `bevy_egui::EguiPrimaryContextPass` (never `Update`). Keep keyboard input systems in `Update`. Run post-UI selection, action, and cleanup systems in `PostUpdate` ordered `.after(bevy_egui::EguiPostUpdateSet::EndPass)` so mouse-emitted messages execute within the exact same frame while preserving headless `app.update()` tests that omit `EguiPlugin`.                  |
| Input absorption & bleed-through prevention         | Set `EguiGlobalSettings::enable_absorb_bevy_input_system = true` immediately after adding `EguiPlugin::default()` in `src/bin/antares.rs`, and gate Bevy UI click handlers (`handle_portrait_click_system`, `handle_game_log_header_click`, `handle_log_filter_buttons`) with `.run_if(not(egui_wants_any_pointer_input))`.                                                                                                             |
| Multi-pass re-entry safety                          | Never read `ButtonInput<KeyCode>::just_pressed(...)` inside `EguiPrimaryContextPass` because `egui::Context::run_ui` may execute multiple layout passes per frame on `ctx.request_discard()`. Split `lock_prompt_ui_system` keyboard handling into `lock_prompt_input_system` in `Update`.                                                                                                                                              |
| Preserve vintage separate screens                   | Keep Inventory, Merchant, Container, Inn, Temple, Training, Skill Training, Character Sheet, Spell Book, Lock Prompt, Trap Notification, Recruitment Dialog, Fullscreen Game Log, Exploration Spell Casting, and Rest Menu as distinct screens (do not merge Inventory and Character Sheet into one window).                                                                                                                            |
| Acrux-style mouse ergonomics + full keyboard parity | Introduce shared `gated_button` (disabled state with hover reason tooltip), `selectable_row`, and `clickable_character_strip` helpers in `ui_helpers.rs` / `inventory_ui_common.rs`. Replace two-step click-row-then-click-bottom-bar workflows with inline one-click row actions while keeping keyboard highlight/focus state synchronized on every mouse click.                                                                       |
| Strict `AGENTS.md` Rule 6 layout compliance         | Every multi-column `egui` screen computes `ui.available_size()` before `ui.horizontal`, assigns explicit `ui.allocate_ui(egui::vec2(col_w, col_h), ...)` rects (via `three_column` or `split_panel`), sets `.auto_shrink([true, false])` on every column `ScrollArea`, embeds hints in the title row via `title_bar_with_hints` (no separate bottom hint bar), and assigns `ui.push_id` in loops plus `.id_salt` on every `ScrollArea`. |
| Scope boundary (stays Bevy UI)                      | In-world HUD (`hud.rs`), compact corner Game Log (`ui.rs`), Combat HUD (`combat.rs`), Dialogue box/choices (`dialogue_visuals.rs`, `dialogue_choices.rs`), and Main/Pause Menu (`menu.rs`) already have working Bevy UI mouse support via `mouse_input.rs` and remain Bevy UI.                                                                                                                                                          |
| No backward compatibility                           | Remove obsolete Bevy UI entity markers/systems (`SpellCastingOverlay`, `SpellCastingContent`, `SpellCastingTitle`, `SpellCastingHint`, `RestMenuRoot`, `RestProgressRoot`, `RestProgressLabel`, `RestHintLabel`, `setup_rest_ui`, `update_rest_ui`) when converted to `egui` in Phase 4, updating affected unit tests directly.                                                                                                         |

## Current State Analysis

### Existing Infrastructure

| Subsystem                     | Location                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Current State                                                                                                                                                                                                                                               |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| App & `EguiPlugin` wiring     | [antares.rs](../../src/bin/antares.rs#L234-L256), [antares.rs](../../src/bin/antares.rs#L514-L575)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Adds `EguiPlugin::default()` (`enable_multipass_for_primary_context: true` in `bevy_egui 0.41.1`) without setting `EguiGlobalSettings::enable_absorb_bevy_input_system`. Registers all 13 `egui` UI plugins plus `ExplorationSpellPlugin` and `RestPlugin`. |
| Primary camera                | [camera.rs](../../src/game/systems/camera.rs#L134-L180)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Spawns a single `Camera3d` (`MainCamera`); `bevy_egui`'s `setup_primary_egui_context_system` automatically attaches `(EguiContext, PrimaryEguiContext)` and `EguiMultipassSchedule(EguiPrimaryContextPass)`.                                                |
| Shared `egui` helpers         | [ui_helpers.rs](../../src/game/systems/ui_helpers.rs#L162-L180), [ui_helpers.rs](../../src/game/systems/ui_helpers.rs#L501-L664)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | `root_ui` constructs a viewport-sized `egui::Ui` on `LayerId::background()` (matches upstream `bevy_egui 0.41` examples and `egui 0.35` `run_ui`). Provides `title_bar_with_hints`, `three_column`, `format_gold`, and palette constants.                   |
| Shared inventory helpers      | [inventory_ui_common.rs](../../src/game/systems/inventory_ui_common.rs#L18-L179)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Shared layout constants, `NavigationPhase` (`SlotNavigation` / `ActionNavigation`), `SLOT_NAV_HINT`, `render_character_strip`, and `split_panel`.                                                                                                           |
| 13 existing `egui` UI plugins | [inventory_ui.rs](../../src/game/systems/inventory_ui.rs#L168-L187), [merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs#L118-L135), [container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs#L94-L119), [inn_ui.rs](../../src/game/systems/inn_ui.rs#L41-L66), [temple_ui.rs](../../src/game/systems/temple_ui.rs#L64-L82), [training_ui.rs](../../src/game/systems/training_ui.rs#L88-L107), [skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L207-L227), [character_sheet_ui.rs](../../src/game/systems/character_sheet_ui.rs#L188-L201), [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L104-L111), [lock_ui.rs](../../src/game/systems/lock_ui.rs#L43-L49), [trap_notification_ui.rs](../../src/game/systems/trap_notification_ui.rs#L34-L41), [recruitment_dialog.rs](../../src/game/systems/recruitment_dialog.rs#L13-L22), [ui.rs](../../src/game/systems/ui.rs#L28-L49) | All 13 register their `egui` UI rendering system in `Update` alongside keyboard input and action systems; zero systems exist in `EguiPrimaryContextPass`.                                                                                                   |
| Exploration input gating      | [input.rs](../../src/game/systems/input.rs#L132-L147)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `handle_exploration_input_interact` and `handle_exploration_input_movement` already use `.run_if(not(egui_wants_any_pointer_input)).run_if(not(egui_wants_any_keyboard_input))`.                                                                            |
| Bevy UI HUD & mini Game Log   | [hud.rs](../../src/game/systems/hud.rs#L476), [hud.rs](../../src/game/systems/hud.rs#L878-L930), [ui.rs](../../src/game/systems/ui.rs#L40-L44), [ui.rs](../../src/game/systems/ui.rs#L749-L797)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | `handle_portrait_click_system`, `handle_game_log_header_click`, and `handle_log_filter_buttons` run in `Update` with no `egui_wants_any_pointer_input` guard; `portrait_click_allowed` returns `true` even during `Inventory`, `SpellBook`, and `GameLog`.  |
| Keyboard-only modal overlays  | [exploration_spells.rs](../../src/game/systems/exploration_spells.rs#L121-L320), [rest.rs](../../src/game/systems/rest.rs#L307-L641)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | `ExplorationSpellPlugin` uses Bevy UI and despawns/respawns all row children every frame with zero `Button` or `Interaction` components; `RestPlugin` spawns a keyboard-only (`1`/`2`/`3`/`Esc`) Bevy UI `RestMenuRoot` and `RestProgressRoot`.             |

### Identified Issues

1. **Primary Root Cause — Schedule Mismatch in `bevy_egui 0.41` Multi-Pass
   Mode**: `EguiPlugin::default()` enables multi-pass mode
   (`EguiMultipassSchedule(EguiPrimaryContextPass)`), so `begin_pass_system` in
   `PreUpdate` skips the primary context (`Without<EguiMultipassSchedule>`). All
   13 Antares `egui` UI systems run in `Update` before `begin_pass()` is called,
   registering widget hit-rects into `viewport.this_pass.widgets` and painting
   shapes into `viewport.graphics`. In `PostUpdate`
   (`EguiPostUpdateSet::EndPass`), `run_egui_context_pass_loop_system` invokes
   `ctx.run_ui(input.take(), |_| world.try_run_schedule(EguiPrimaryContextPass))`.
   Inside `begin_pass()`, `egui 0.35` clears `viewport.this_pass.widgets` before
   hit-testing against `viewport.prev_pass.widgets` (which is permanently empty
   because `EguiPrimaryContextPass` has zero systems). Shapes painted in
   `Update` survive `begin_pass()` and render visually in `end_pass()`, while
   every `.hovered()`, `.clicked()`, `ScrollArea` scroll, and
   `egui_wants_pointer_input()` check sees zero widgets and fails silently.
2. **Missing Bevy Input Absorption & HUD/GameLog Click Bleed-Through**:
   `EguiGlobalSettings::enable_absorb_bevy_input_system` remains `false`, and
   `handle_portrait_click_system`
   ([hud.rs](../../src/game/systems/hud.rs#L902-L930)),
   `handle_game_log_header_click`
   ([ui.rs](../../src/game/systems/ui.rs#L749-L765)), and
   `handle_log_filter_buttons` ([ui.rs](../../src/game/systems/ui.rs#L767-L797))
   have no `not(egui_wants_any_pointer_input)` run condition, allowing clicks on
   full-screen `egui` panels to pass through to HUD portraits or game-log
   buttons behind them.
3. **Multi-Pass Re-Entry Hazard in `lock_prompt_ui_system`**:
   [lock_ui.rs](../../src/game/systems/lock_ui.rs#L199-L272) reads
   `ButtonInput<KeyCode>::just_pressed(...)` inside the `egui` rendering system.
   Moving it verbatim into `EguiPrimaryContextPass` causes single keypresses
   (`Tab`, `ArrowUp`, `ArrowDown`, `Enter`) to execute twice whenever `egui`
   runs a two-pass layout frame.
4. **Widget-Level Broken or Missing Click Handlers in Four Screens**:
   - [skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L470-L495)
     and
     [skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L565-L580):
     `render_member_column` and `render_skill_column` check
     `frame.show(ui, ...).response.clicked()`, which is always `false` because
     `egui::Frame::show` allocates `Sense::hover()` only.
   - [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L215-L288),
     [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L348-L384), and
     [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L487-L497):
     `spellbook_ui_system` borrows `GlobalState` immutably, renders character
     tabs and spell rows as plain `ui.label` widgets with zero click handling,
     and provides no clickable Cast button.
   - [inventory_ui_common.rs](../../src/game/systems/inventory_ui_common.rs#L116-L144):
     `render_character_strip` renders `[n] Name` via `let _ = ui.button(label);`
     and discards click responses, breaking character switching by mouse in both
     Merchant and Container screens.
   - [inn_ui.rs](../../src/game/systems/inn_ui.rs#L176-L234) and
     [inn_ui.rs](../../src/game/systems/inn_ui.rs#L263-L338):
     `render_party_member_card` and `render_roster_member_card` draw an
     invisible full-card `egui::Button` beneath a child `Ui` containing
     `Dismiss` / `Recruit` / `Swap` buttons on the exact same rect, causing
     competing hover/click focus.
5. **Fragile Manual Rect-Slicing & Two-Step Mouse Friction in Inventory/Service
   Screens**:
   [inventory_ui.rs](../../src/game/systems/inventory_ui.rs#L1486-L1981),
   [merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs#L674-L1200),
   and
   [container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs#L870-L1530)
   manually slice pixel rects via `ui.painter()` and
   `ui.new_child(UiBuilder::new().max_rect(...))` and require mouse users to
   click an item row and then move to a separate bottom strip to click
   `Equip`/`Use`/`Drop`/`Buy`/`Sell`/`Take`/`Stash`. Similarly,
   [temple_ui.rs](../../src/game/systems/temple_ui.rs#L297-L318) and
   [training_ui.rs](../../src/game/systems/training_ui.rs#L350-L372) disable
   `Resurrect` / `Train` until the user first clicks a separate `Select` button.
6. **Keyboard-Only Exploration Overlays**:
   [exploration_spells.rs](../../src/game/systems/exploration_spells.rs#L248-L320)
   (`GameMode::SpellCasting`) has zero mouse support and despawns/respawns all
   UI child entities every frame;
   [rest.rs](../../src/game/systems/rest.rs#L387-L585) (`GameMode::RestMenu`)
   accepts only `1`/`2`/`3`/`Esc` with non-clickable text rows.

## Implementation Phases

### Phase 1: Core `bevy_egui` Schedule Migration, Input Absorption, and Broken Click Fixes

#### 1.1 Foundation Work — App-Level Input Absorption and Bevy UI Guards

1. In [antares.rs](../../src/bin/antares.rs#L48) and
   [antares.rs](../../src/bin/antares.rs#L234), import
   `bevy_egui::EguiGlobalSettings` and immediately after
   `.add_plugins(EguiPlugin::default())` enable input absorption:

   ```rust
   app.world_mut()
       .resource_mut::<EguiGlobalSettings>()
       .enable_absorb_bevy_input_system = true;
   ```

2. In [hud.rs](../../src/game/systems/hud.rs#L476), gate
   `handle_portrait_click_system` with
   `.run_if(not(bevy_egui::input::egui_wants_any_pointer_input))` using
   `bevy::ecs::schedule::common_conditions::not`. Confirm that when
   `EguiWantsInput` is absent in headless tests without `EguiPlugin`, either
   `HudPlugin` checks `Option<Res<EguiWantsInput>>` via a small local run
   condition
   `egui_not_using_pointer(egui_wants: Option<Res<EguiWantsInput>>) -> bool`
   (returning `!egui_wants.is_some_and(|w| w.wants_any_pointer_input())`) so
   headless `MinimalPlugins` tests that add `HudPlugin` without `EguiPlugin`
   never panic on a missing resource.
3. Add that same reusable `egui_not_using_pointer` run condition to
   [ui_helpers.rs](../../src/game/systems/ui_helpers.rs) (with full `///` doc
   comment and runnable example):

   ```rust
   pub fn egui_not_using_pointer(
       egui_wants: Option<Res<bevy_egui::input::EguiWantsInput>>,
   ) -> bool
   ```

   and apply `.run_if(egui_not_using_pointer)` to:
   - `handle_portrait_click_system` in
     [hud.rs](../../src/game/systems/hud.rs#L476)
   - `handle_game_log_header_click` and `handle_log_filter_buttons` in
     [ui.rs](../../src/game/systems/ui.rs#L40-L44)

#### 1.2 Migrate All 13 Existing `egui` UI Systems to `EguiPrimaryContextPass`

Migrate every plugin in the table below from `Update` to the three-stage
pattern: keyboard input in `Update`, `egui` rendering in
`bevy_egui::EguiPrimaryContextPass`, and post-UI selection/action/cleanup in
`PostUpdate` ordered `.after(bevy_egui::EguiPostUpdateSet::EndPass)`.

| File & Plugin                                                                                                       | `Update` Schedule                                                                                     | `EguiPrimaryContextPass` Schedule | `PostUpdate` Schedule (`.after(EguiPostUpdateSet::EndPass)`)                                             |
| ------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | --------------------------------- | -------------------------------------------------------------------------------------------------------- |
| [inventory_ui.rs](../../src/game/systems/inventory_ui.rs#L168-L187) (`InventoryPlugin`)                             | `inventory_input_system`                                                                              | `inventory_ui_system`             | `(inventory_action_system, handle_use_item_action_exploration).chain()`                                  |
| [merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs#L118-L135) (`MerchantInventoryPlugin`)   | `merchant_inventory_input_system`                                                                     | `merchant_inventory_ui_system`    | `merchant_inventory_action_system`                                                                       |
| [container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs#L94-L119) (`ContainerInventoryPlugin`) | `container_inventory_input_system.after(GlobalInputSet::GlobalToggles)`                               | `container_inventory_ui_system`   | `container_inventory_action_system`                                                                      |
| [inn_ui.rs](../../src/game/systems/inn_ui.rs#L41-L66) (`InnUiPlugin`)                                               | `(inn_input_system, inn_selection_system).chain()`                                                    | `inn_ui_system`                   | `(inn_selection_system, inn_action_system).chain()`                                                      |
| [temple_ui.rs](../../src/game/systems/temple_ui.rs#L64-L82) (`TemplePlugin`)                                        | `(temple_input_system, temple_selection_system).chain()`                                              | `temple_ui_system`                | `(temple_selection_system, temple_action_system).chain()`                                                |
| [training_ui.rs](../../src/game/systems/training_ui.rs#L88-L107) (`TrainingPlugin`)                                 | `(training_input_system, training_selection_system).chain()`                                          | `training_ui_system`              | `(training_selection_system, training_action_system, training_cleanup_system).chain()`                   |
| [skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L207-L227) (`SkillTrainingPlugin`)               | `(skill_training_input_system, skill_training_selection_system).chain()`                              | `skill_training_ui_system`        | `(skill_training_selection_system, skill_training_action_system, skill_training_cleanup_system).chain()` |
| [character_sheet_ui.rs](../../src/game/systems/character_sheet_ui.rs#L188-L201) (`CharacterSheetPlugin`)            | `character_sheet_input_system.run_if(in_character_sheet_mode)`                                        | `character_sheet_ui_system`       | `character_sheet_cleanup_system`                                                                         |
| [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L104-L111) (`SpellBookPlugin`)                             | `spellbook_input_system`                                                                              | `spellbook_ui_system`             | None                                                                                                     |
| [lock_ui.rs](../../src/game/systems/lock_ui.rs#L43-L49) (`LockUiPlugin`)                                            | `lock_prompt_input_system` (extracted from `lock_prompt_ui_system`)                                   | `lock_prompt_ui_system`           | `lock_action_system`                                                                                     |
| [trap_notification_ui.rs](../../src/game/systems/trap_notification_ui.rs#L34-L41) (`TrapNotificationPlugin`)        | `trap_notification_input_system`                                                                      | `trap_notification_ui_system`     | None                                                                                                     |
| [recruitment_dialog.rs](../../src/game/systems/recruitment_dialog.rs#L13-L22) (`RecruitmentDialogPlugin`)           | `capture_recruitment_dialog_messages` (optional) or keep `MessageReader` in `show_recruitment_dialog` | `show_recruitment_dialog`         | `process_recruitment_responses`                                                                          |
| [ui.rs](../../src/game/systems/ui.rs#L28-L49) (`UiPlugin`)                                                          | Existing Bevy UI systems (with `egui_not_using_pointer` on click handlers)                            | `fullscreen_game_log_ui_system`   | None                                                                                                     |

Note on `inventory_ui.rs`, `merchant_inventory_ui.rs`,
`container_inventory_ui.rs`, `inn_ui.rs`, `temple_ui.rs`, `training_ui.rs`,
`skill_training_ui.rs`, and `lock_ui.rs`: Because `PostUpdate` executes after
`Update` inside the same `app.update()` tick even when `EguiPlugin` is absent,
existing headless tests that write keyboard inputs or action messages and call
`app.update()` continue to process actions in a single frame.

#### 1.3 Fix Multi-Pass Input Split and Four Broken Widget Click Sites

1. **Split `lock_prompt_input_system`**
   ([lock_ui.rs](../../src/game/systems/lock_ui.rs#L166-L273)):
   - Extract lines 199-272 (`Escape`, `Digit1..6`, `Tab`, `ArrowUp`,
     `ArrowDown`, `Enter`/`Space` handling) into
     `pub fn lock_prompt_input_system` scheduled in `Update`.
   - Remove the `keyboard: Option<Res<ButtonInput<KeyCode>>>` parameter from
     `lock_prompt_ui_system` so `lock_prompt_ui_system` handles `egui` rendering
     and mouse clicks exclusively in `EguiPrimaryContextPass`.
2. **Fix `Frame::show().response.clicked()` in Skill Training**
   ([skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L470-L495)
   and
   [skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L565-L580)):
   - In both `render_member_column` and `render_skill_column`, chain
     `.interact(egui::Sense::click())` onto `frame.show(ui, ...).response` so
     row clicks register and hover cursor changes to a clickable hand.
3. **Wire Clickable Character Tabs, Spell Rows, and Cast Button in Spell Book**
   ([spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L215-L288),
   [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L348-L384),
   [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L398-L502),
   [spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L560-L640)):
   - Change `spellbook_ui_system`'s `global_state` parameter from
     `Res<GlobalState>` to `ResMut<GlobalState>`.
   - Make `render_char_tabs` return `Option<usize>` (using
     `frame.show(...).response.interact(egui::Sense::click())`) and update
     `sb.character_index`, reset `sb.selected_row = 0`, and refresh
     `sb.selected_spell_id` when clicked.
   - Make `render_spell_list` return `Option<(usize, SpellId)>` (using
     `Sense::click()` on every spell row) and update `sb.selected_row` and
     `sb.selected_spell_id` when clicked.
   - Add a clickable `Cast Spell` button in `render_detail_panel` (returning
     `bool`) that invokes the exact same cast-entry transition as pressing
     `KeyCode::KeyC` in `spellbook_input_system`.
4. **Wire Clickable Character Strip for Merchant & Container**
   ([inventory_ui_common.rs](../../src/game/systems/inventory_ui_common.rs#L116-L144),
   [merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs#L570-L640),
   [container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs#L650-L720)):
   - Change `render_character_strip` to return `Option<usize>` whenever a
     `[n] Name` button is clicked (removing
     `#[allow(clippy::let_underscore_must_use)] let _ = ui.button(label);`).
   - Add `SwitchMerchantCharacterAction { character_index: usize }` to
     `MerchantInventoryPlugin` (or apply directly to `MerchantInventoryState` +
     `MerchantNavState` in `merchant_inventory_action_system`) and
     `SwitchContainerCharacterAction { character_index: usize }` to
     `ContainerInventoryPlugin` so clicking any party member switches
     `active_character_index` and resets slot selection identically to pressing
     `1`-`6`.
5. **Fix Overlapping Card Button in Inn UI**
   ([inn_ui.rs](../../src/game/systems/inn_ui.rs#L157-L340)):
   - Replace the full-card dummy
     `egui::Button::new("").frame(false).min_size(size)` + overlapping
     `ui.new_child(UiBuilder::new().max_rect(rect))` in
     `render_party_member_card` and `render_roster_member_card` with a single
     `egui::Frame::group(...)` whose inner layout renders the labels and
     `Dismiss`/`Recruit`/`Swap` buttons, attaching
     `frame_response.interact(egui::Sense::click())` for card selection only
     when no inner action button was clicked.

#### 1.4 Testing Requirements

- Add a unit test for `egui_not_using_pointer` covering `None` resource
  (`true`), `EguiWantsInput::default()` (`true`), and pointer-over-area
  (`false`).
- Add a regression test in `lock_ui.rs` verifying `lock_prompt_input_system`
  advances focus by exactly 1 step per `Tab` keypress in `Update`.
- Add table-driven tests verifying `SwitchMerchantCharacterAction` /
  `SwitchContainerCharacterAction` update `active_character_index` and clear
  stale slot selection, plus bounds-clamping on out-of-range indices.
- Run the full Antares test suite (`cargo nextest run --all-features`) to verify
  zero regressions across all existing plugin/UI tests after the schedule split.

#### 1.5 Deliverables

Rule: As each deliverable is completed and verified, update its checkbox from
`- [ ]` to `- [x]` and append `(completed)`.

- [x] `EguiGlobalSettings::enable_absorb_bevy_input_system = true` configured in
      `src/bin/antares.rs` (completed)
- [x] `egui_not_using_pointer` run condition added in
      `src/game/systems/ui_helpers.rs` and applied to HUD portrait and Game Log
      click handlers (completed)
- [x] All 13 existing `egui` UI systems migrated from `Update` to
      `EguiPrimaryContextPass` with post-UI systems in
      `PostUpdate.after(EguiPostUpdateSet::EndPass)` (completed)
- [x] `lock_prompt_input_system` extracted to `Update` in
      `src/game/systems/lock_ui.rs` (completed)
- [x] `skill_training_ui.rs` member and skill rows interactive via
      `Sense::click()` (completed)
- [x] `spellbook_ui.rs` character tabs, spell rows, and Cast button interactive
      by mouse (completed)
- [x] `inventory_ui_common.rs` `render_character_strip` returns `Option<usize>`
      and switches active character in both `merchant_inventory_ui.rs` and
      `container_inventory_ui.rs` (completed)
- [x] `inn_ui.rs` party and roster cards use non-overlapping `Frame` +
      `Sense::click()` instead of dummy background `Button` (completed)
- [x] Quality gates passing (`cargo fmt --all`,
      `cargo check --all-targets --all-features`,
      `cargo clippy --all-targets --all-features -- -D warnings`,
      `cargo nextest run --all-features`) (completed)

#### 1.6 Success Criteria

- Zero `egui` drawing systems remain registered in `Update`.
- Every one of the 13 existing `egui` screens registers hover, click, and scroll
  events reliably at runtime.
- Clicking anywhere on an open full-screen `egui` overlay never triggers HUD
  portrait clicks or mini Game Log filter clicks underneath.
- Pressing `Tab` or arrow keys on `lock_ui` advances focus once per keypress
  with no double-stepping.
- All four quality gates pass with zero errors and zero warnings.

---

### Phase 2: Shared egui UI Primitives and Inventory-Family Modernization (`Inventory`, `Merchant`, `Container`)

#### 2.1 Foundation Work — Shared Acrux-Style Primitives in `ui_helpers.rs`

Add the following public, documented (`///` + runnable examples) primitives to
[ui_helpers.rs](../../src/game/systems/ui_helpers.rs):

| Symbol           | Signature & Behavior                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `gated_button`   | `pub fn gated_button(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>, gate: Result<(), &str>) -> bool` — renders an enabled `egui::Button` when `gate.is_ok()` and returns `.clicked()`. When `gate` is `Err(reason)`, renders `ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text(reason)` and returns `false`. Mirrors Acrux's [draw_common.rs](../../../antares_acrux/crates/acrux-client/src/screens/draw_common.rs).                |
| `RowHighlight`   | `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum RowHighlight { None, Selected, KeyboardFocused }` — single visual state enum uniting mouse selection and keyboard focus across all screens.                                                                                                                                                                                                                                                                 |
| `selectable_row` | `pub fn selectable_row(ui: &mut egui::Ui, highlight: RowHighlight, scroll_into_view: bool, add_contents: impl FnOnce(&mut egui::Ui)) -> egui::Response` — renders a full-width `egui::Frame` with consistent fill/border for `None` / `Selected` / `KeyboardFocused`, applies `response.interact(egui::Sense::click())`, draws a subtle hover border when hovered, and calls `response.scroll_to_me(Some(egui::Align::Center))` when `scroll_into_view` is `true`. |

#### 2.2 Modernize `inventory_ui.rs` (Keep Multi/Single Views & Keyboard Nav)

Refactor `render_character_panel` in
[inventory_ui.rs](../../src/game/systems/inventory_ui.rs#L1486-L1981) while
keeping all `GameMode::Inventory` state types, messages (`DropItemAction`,
`TransferItemAction`, `UseItemExplorationAction`, `EquipItemAction`,
`UnequipItemAction`), `InventoryViewMode::Multi` / `Single`, and
`inventory_input_system` keyboard behavior intact:

1. **Replace manual rect-slicing with standard `egui` column/frame layout**:
   - Keep explicit outer panel dimensions `(panel_w, panel_h)` computed before
     `ui.horizontal` (honoring `AGENTS.md` Rule 6) via
     `ui.allocate_ui(egui::vec2(panel_w, panel_h), ...)`, and wrap each
     character panel in an `egui::Frame` whose border color reflects
     `is_focused`.
   - Eliminate all `ui.new_child(UiBuilder::new().max_rect(...))` and manual
     `painter.text(...)` coordinate math inside the header, equipment strip,
     item list, and action strip.
2. **Header bar**: Render character name, gold/encumbrance summary, and a
   clickable `Single` / `Multi` view toggle button directly in the top bar
   (matching `[V]` keyboard toggle).
3. **Equipment strip**: Render the 7 equipment slots (`Weapon`, `Armor`,
   `Shield`, `Helmet`, `Boots`, `Ring 1`, `Ring 2`) in a compact `egui::Grid`
   where each filled slot shows the item name plus a one-click `Unequip` button
   (or clicking the slot triggers unequip / keyboard-focuses that slot) with
   hover tooltip showing item stats.
4. **Backpack list with inline 1-click actions**:
   - Inside
     `egui::ScrollArea::vertical().id_salt(...).auto_shrink([true, false])`,
     render each grouped item row with `selectable_row` (preserving `ui.push_id`
     per row).
   - Right-align compact inline action buttons on each row (enabled/disabled
     with clear hover reasons via `gated_button`):
     - `Equip` (shown for equipable items; disabled with reason tooltip if
       class/alignment restricted)
     - `Use` (shown for consumables and charged items with `charges > 0`)
     - `Give` (`ui.menu_button("Give", ...)` listing every other party member,
       disabling members whose inventory is full with tooltip
       `"Inventory is full"` — mirroring Acrux's `draw_inventory.rs:112-124`)
     - `Drop` (disabled with `"Quest items cannot be dropped"` when
       non-discardable)
   - Clicking the row body still selects/focuses the row and syncs
     `InventoryNavigationState` so keyboard users (`Enter` -> `ActionNavigation`
     or arrow keys) and mouse users stay 100% synchronized.
   - Keep the keyboard action-focus highlight visible whenever
     `nav_state.phase == NavigationPhase::ActionNavigation` so keyboard-only
     play remains fully legible without needing the old separate manual-rect
     `action_rect` strip.

#### 2.3 Modernize `merchant_inventory_ui.rs` and `container_inventory_ui.rs`

Refactor the left and right panels in
[merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs#L560-L1230)
and
[container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs#L650-L1550)
using the same standard `egui` widgets and `split_panel`:

1. **Title bar (`AGENTS.md` Rule 6)**: Use `title_bar_with_hints` in both
   screens with right-aligned keyboard hints and a clickable `Close` button
   alongside `[Esc] Close`.
2. **Character selector strip**: Keep `render_character_strip` clickable (from
   Phase 1) and highlight the active character clearly, plus show party gold /
   gems inline.
3. **Merchant screen
   ([merchant_inventory_ui.rs](../../src/game/systems/merchant_inventory_ui.rs))**:
   - Replace manual `painter` + `ui.new_child(max_rect)` in
     `render_character_sell_panel` and `render_merchant_stock_panel` with
     `egui::Frame` + `egui::ScrollArea::vertical().auto_shrink([true, false])`
     inside `split_panel`'s `allocate_ui` rects.
   - Left panel (Character Inventory): each item row shows item name, type tag,
     sell price (`N gp`), and an inline one-click `Sell` button (`gated_button`
     disabling quest/unsellable items with tooltip).
   - Right panel (Merchant Stock): each stock row shows item name, stock
     quantity (`xN` or `[Out of Stock]`), buy price (`N gp`), and an inline
     one-click `Buy` button (`gated_button` disabling with `"Out of stock"`,
     `"Not enough gold"`, or `"Backpack is full"`).
   - Clicking any row body syncs `MerchantInventoryState` and `MerchantNavState`
     so keyboard `Tab`/arrows/`Enter` continues to operate seamlessly.
4. **Container screen
   ([container_inventory_ui.rs](../../src/game/systems/container_inventory_ui.rs))**:
   - Replace manual `painter` + `ui.new_child(max_rect)` in
     `render_character_stash_panel` and `render_container_items_panel` with
     `egui::Frame` + `egui::ScrollArea::vertical().auto_shrink([true, false])`.
   - Left panel (Character Inventory): each row shows item name, type tag, and
     an inline one-click `Stash` button.
   - Right panel (Container): header includes clickable `Take Gold` /
     `Take Gems` / `Take All` buttons (`gated_button` disabling `Take All` when
     container is empty or character backpack is full); each item row shows item
     name, type tag, and an inline one-click `Take` button (`gated_button`
     disabling with `"Backpack is full"`).
   - Clicking any row body syncs `ContainerInventoryState` and
     `ContainerNavState`.

#### 2.4 Testing Requirements

- Add unit tests for `gated_button` / gate evaluation helpers (pure logic:
  verify exact gate error messages for out-of-stock, insufficient gold, full
  backpack, and unsellable/quest items across `inventory_ui.rs`,
  `merchant_inventory_ui.rs`, and `container_inventory_ui.rs`).
- Preserve and pass all existing keyboard navigation and action execution tests
  across `inventory_ui.rs`, `merchant_inventory_ui.rs`, and
  `container_inventory_ui.rs` (update any test that asserts obsolete manual-rect
  layout constants if removed).

#### 2.5 Deliverables

Rule: As each deliverable is completed and verified, update its checkbox from
`- [ ]` to `- [x]` and append `(completed)`.

- [x] `gated_button`, `RowHighlight`, and `selectable_row` added with `///` docs
      and examples in `src/game/systems/ui_helpers.rs` (completed)
- [x] `src/game/systems/inventory_ui.rs` modernized to standard `egui` widgets
      with inline `Equip`/`Use`/`Give`/`Drop`/`Unequip` actions and
      `gated_button` tooltips while preserving Multi/Single views and keyboard
      nav (completed)
- [x] `src/game/systems/merchant_inventory_ui.rs` modernized with inline
      `Buy`/`Sell` buttons, `gated_button` tooltips, and zero manual
      `ui.new_child(max_rect)` rect slicing (completed)
- [x] `src/game/systems/container_inventory_ui.rs` modernized with inline
      `Take`/`Stash` + header `Take All`/`Take Gold`/`Take Gems` buttons and
      zero manual `ui.new_child(max_rect)` rect slicing (completed)
- [x] Quality gates passing (`cargo fmt --all`,
      `cargo check --all-targets --all-features`,
      `cargo clippy --all-targets --all-features -- -D warnings`,
      `cargo nextest run --all-features`) (completed)

#### 2.6 Success Criteria

- Mouse users can equip, unequip, use, give, drop, buy, sell, take, and stash
  any item in a single click with clear disabled-reason tooltips on unavailable
  actions.
- Keyboard users retain 100% of existing `Tab`, arrow-key, `Enter`, `1-6`, `V`,
  and `Esc` flows, and switching between mouse and keyboard keeps selection
  synchronized.
- Zero `ui.new_child(UiBuilder::new().max_rect(...))` calls remain in
  `inventory_ui.rs`, `merchant_inventory_ui.rs`, or `container_inventory_ui.rs`.
- All multi-column panels satisfy `AGENTS.md` Rule 6 (`allocate_ui`,
  `auto_shrink([true, false])`, `title_bar_with_hints`).

---

### Phase 3: Town Services, Character Sheet, Spell Book, and Modal Polish

#### 3.1 Eliminate Two-Step Selection Friction on Town Service Screens

1. **Temple UI**
   ([temple_ui.rs](../../src/game/systems/temple_ui.rs#L244-L505)):
   - Replace `render_dead_member_row`'s separate `Select` button requirement:
     make the entire row clickable via `selectable_row` (syncing
     `SelectTempleMember` and `TempleNavState`), and enable the inline
     `Resurrect` button via `gated_button` whenever `can_afford` is `true`
     (disabled tooltip `"Need X gold and Y gem(s)"` when unaffordable) —
     allowing direct one-click resurrection without clicking `Select` first.
   - Adopt `title_bar_with_hints` in the header and place the `Exit Temple`
     button cleanly alongside status feedback.
2. **Training UI**
   ([training_ui.rs](../../src/game/systems/training_ui.rs#L284-L590)):
   - Make each eligible member row clickable via `selectable_row` (syncing
     `SelectTrainingMember` and `TrainingNavState`), remove the redundant
     `Select` button, and enable the inline `Train` button via `gated_button`
     whenever `can_afford` is `true` (disabled tooltip `"Need N more gold"` when
     unaffordable).
   - Adopt `title_bar_with_hints` in the header.
3. **Skill Training UI**
   ([skill_training_ui.rs](../../src/game/systems/skill_training_ui.rs#L419-L905)):
   - Migrate `render_member_column` and `render_skill_column` onto the shared
     `selectable_row` helper and sync `SkillTrainingNavState` (`focused_list`,
     `focused_member_index`, `focused_skill_index`) whenever a row is clicked
     with the mouse.
   - Use `gated_button` on the `Train` button in `render_detail_column` with
     explicit disabled hover reasons (`"Already at trainer's cap"` or
     `"Need N more gold"`).
4. **Inn UI** ([inn_ui.rs](../../src/game/systems/inn_ui.rs#L157-L560)):
   - Use `title_bar_with_hints` in the header, use `gated_button` for `Recruit`
     (disabled tooltip `"Party is full (6/6)"`) and `Dismiss` (disabled tooltip
     `"Cannot dismiss the last party member"` if party size is 1), and sync
     `InnNavigationState` on card clicks.

#### 3.2 Polish Spell Book, Character Sheet, and Modal Windows

1. **Spell Book**
   ([spellbook_ui.rs](../../src/game/systems/spellbook_ui.rs#L215-L640)):
   - Use `selectable_row` for both character tabs and spell rows, scroll the
     keyboard-selected row into view automatically, and gate the `Cast Spell`
     button in `render_detail_panel` via `gated_button` (disabled tooltip
     `"Not enough SP"`, `"Combat-only spell"`, or `"Select a spell first"`).
   - Add a clickable `Close` button in the title row alongside `[ESC] Close`.
2. **Character Sheet**
   ([character_sheet_ui.rs](../../src/game/systems/character_sheet_ui.rs#L454-L660),
   [character_sheet_ui.rs](../../src/game/systems/character_sheet_ui.rs#L1250-L1442)):
   - Make the entire Party Overview card clickable via `selectable_row` /
     `frame.show(...).response.interact(egui::Sense::click())` (not only the
     tiny `View` button at the bottom of the card) so clicking anywhere on a
     character card opens Single View for that member.
   - Add a clickable `Close` button to the Single View and Party Overview
     headers alongside `[Esc/P] Close`.
3. **Lock Prompt, Trap Notification, Recruitment Dialog, and Fullscreen Game
   Log**:
   - [lock_ui.rs](../../src/game/systems/lock_ui.rs#L288-L355): Use
     `gated_button` for `Pick Lock` (`"No Robber in party"` /
     `"Select a character first"`) and `Bash` (`"Select a character first"`).
   - [trap_notification_ui.rs](../../src/game/systems/trap_notification_ui.rs#L106-L180):
     Ensure consistent title styling and clickable `OK - Continue` button.
   - [recruitment_dialog.rs](../../src/game/systems/recruitment_dialog.rs#L70-L150):
     Add keyboard `Enter`/`Esc` parity in an `Update` input helper or keep mouse
     buttons crisp with clear `Send to inn` vs `Yes, join us!` tooltips.
   - [ui.rs](../../src/game/systems/ui.rs#L858-L918): Replace the separate
     bottom footer hint (`ui.with_layout(bottom_up, ...)`) in
     `fullscreen_game_log_ui_system` with `title_bar_with_hints` + a clickable
     `Close` button (aligning with `AGENTS.md` Rule 6).

#### 3.3 Testing Requirements

- Add focused unit tests for any new pure gate-check helpers (e.g.,
  `spellbook_cast_gate` returning `Ok(())` vs `Err(...)` for insufficient SP /
  combat-only spell, and `inn_dismiss_gate` / `temple_resurrect_gate`).
- Verify all existing tests in `inn_ui.rs`, `temple_ui.rs`, `training_ui.rs`,
  `skill_training_ui.rs`, `spellbook_ui.rs`, `character_sheet_ui.rs`,
  `lock_ui.rs`, `trap_notification_ui.rs`, `recruitment_dialog.rs`, and `ui.rs`
  pass under `cargo nextest run --all-features`.

#### 3.4 Deliverables

Rule: As each deliverable is completed and verified, update its checkbox from
`- [ ]` to `- [x]` and append `(completed)`.

- [x] `temple_ui.rs` and `training_ui.rs` upgraded to one-click rows +
      `gated_button` actions + `title_bar_with_hints` (completed)
- [x] `skill_training_ui.rs` and `inn_ui.rs` upgraded to `selectable_row` /
      `gated_button` with synchronized mouse+keyboard focus (completed)
- [x] `spellbook_ui.rs` upgraded with `selectable_row`, `gated_button` Cast
      Spell action, and `Close` button (completed)
- [x] `character_sheet_ui.rs` Party Overview cards fully clickable + `Close`
      button in header (completed)
- [x] `lock_ui.rs`, `trap_notification_ui.rs`, `recruitment_dialog.rs`, and
      `ui.rs` fullscreen game log polished with `gated_button` and `AGENTS.md`
      Rule 6 title bars (completed)
- [x] Quality gates passing (`cargo fmt --all`,
      `cargo check --all-targets --all-features`,
      `cargo clippy --all-targets --all-features -- -D warnings`,
      `cargo nextest run --all-features`) (completed)

#### 3.5 Success Criteria

- Every town service screen (`Inn`, `Temple`, `Training`, `SkillTraining`)
  executes its primary action in one click with clear disabled tooltips when
  gold, gems, rank cap, or party capacity blocks the action.
- Clicking any row or card in any `egui` screen updates keyboard focus so
  transitioning between mouse and keyboard never jumps back to a stale cursor
  index.
- Every `egui` screen has both a clickable `Close` / `Exit` / `Leave` / `Cancel`
  button and working `Esc` dismissal.

---

### Phase 4: Convert Keyboard-Only Exploration Overlays (`SpellCasting` and `RestMenu`) to `egui` and Final Verification

#### 4.1 Convert `exploration_spells.rs` (`GameMode::SpellCasting`) from Per-Frame Bevy UI to `egui`

Refactor
[exploration_spells.rs](../../src/game/systems/exploration_spells.rs#L119-L510):

1. **Remove Bevy UI overlay entities and per-frame despawn/respawn churn**:
   - Remove `SpellCastingOverlay`, `SpellCastingContent`, `SpellCastingTitle`,
     `SpellCastingHint`, `setup_spell_casting_ui`, `update_spell_casting_ui`,
     `cleanup_spell_casting_ui`, and the Bevy UI `build_*_rows` helpers.
2. **Introduce `spell_casting_ui_system` in `EguiPrimaryContextPass`**:
   - Renders a centered `egui::Window` (anchor `CENTER_CENTER`, min width
     `420.0`, non-collapsible, non-resizable) whenever `global_state.0.mode` is
     `GameMode::SpellCasting(_)`.
   - Uses `contexts: Option<EguiContexts>` so headless tests without
     `EguiPlugin` degrade cleanly as a no-op.
   - Emits a small `SpellCastingUiAction` message (e.g. `SelectCaster(usize)`,
     `SelectSpell(SpellId)`, `SelectTarget(usize)`, `MoveMapTarget(i32, i32)`,
     `ConfirmMapTarget`, `Dismiss`, `Back`) consumed by a shared
     `apply_spell_casting_action` / `spell_casting_action_system` in
     `PostUpdate.after(EguiPostUpdateSet::EndPass)` — or shares the exact
     step-transition helper functions with `handle_spell_casting_input` (which
     remains in `Update`).
   - Supports one-click mouse selection on every step:
     - `SelectCaster`: clickable party member rows (`selectable_row`, disabling
       dead/non-caster members with tooltip) + `Cancel` button.
     - `SelectSpell`: scrollable (`auto_shrink([true, false])`) clickable spell
       rows showing spell name, SP/gem cost, and target type, gated with
       `gated_button` / click handling when SP or gems are insufficient, plus
       `Back` and `Cancel` buttons.
     - `SelectTarget`: clickable living party member rows showing current/max
       HP + `Back` / `Cancel` buttons.
     - `SelectMapTarget` (`Jump` spell): displays current target coordinates
       `(x, y)` with clickable `N` / `S` / `E` / `W` step buttons, `Jump Here`
       confirm button, and `Back` / `Cancel` buttons.
     - `ShowResult`: displays cast outcome text and a clickable `OK` button.
3. **Plugin schedule**:
   - `Update`: `handle_spell_casting_input` (preserves all arrow-key, `Enter`,
     and `Esc` bindings).
   - `EguiPrimaryContextPass`: `spell_casting_ui_system`.
   - `PostUpdate.after(EguiPostUpdateSet::EndPass)`:
     `spell_casting_action_system`.

#### 4.2 Convert `rest.rs` (`GameMode::RestMenu` & `GameMode::Resting`) from Bevy UI to `egui`

Refactor [rest.rs](../../src/game/systems/rest.rs#L213-L641):

1. **Remove Bevy UI overlay entities**:
   - Remove `RestMenuRoot`, `RestProgressRoot`, `RestProgressLabel`,
     `RestHintLabel`, `setup_rest_ui`, and `update_rest_ui`.
2. **Add `rest_ui_system` in `EguiPrimaryContextPass`**:
   - Uses `contexts: Option<EguiContexts>` for headless safety.
   - When `GameMode::RestMenu`: renders a centered `egui::Window` titled
     `"Rest - Choose Duration"` displaying current party food count vs food
     required (`count_food_in_party` / `food_needed_to_rest`), party HP/SP
     summary, three clickable duration buttons (`[1] 4 hours - 50% HP/SP`,
     `[2] 8 hours - 75% HP/SP`, `[3] 12 hours - 100% HP/SP`) gated with
     `gated_button` when the party has insufficient food
     (`"Not enough food rations"`), and a clickable `Cancel` button (`[Esc]`).
     Clicking a duration returns mode to `Exploration` and writes
     `InitiateRestEvent::from_duration(duration)` — identical to
     `handle_rest_menu_input`.
   - When `GameMode::Resting(rs)`: renders a centered `egui::Window` titled
     `"Resting..."` showing an `egui::ProgressBar`, `"Hour X / Y"`, the cycling
     flavour message from `REST_FLAVOUR_MESSAGES`, and
     `"(encounter may interrupt)"`.
3. **Plugin schedule**:
   - `Update`:
     `(handle_rest_menu_input, process_rest, handle_rest_complete).chain()`.
   - `EguiPrimaryContextPass`: `rest_ui_system`.
   - `PostUpdate.after(EguiPostUpdateSet::EndPass)`:
     `(process_rest, handle_rest_complete).chain()` (or keep `process_rest` +
     `handle_rest_complete` once in
     `PostUpdate.after(EguiPostUpdateSet::EndPass)` so both keyboard-emitted
     `InitiateRestEvent` from `Update` and mouse-emitted `InitiateRestEvent`
     from `EguiPrimaryContextPass` start resting on the exact same frame without
     double-ticking `RestTickTimer`!).
   - Important constraint: `process_rest` MUST run **only once per frame**
     (never duplicated in both `Update` and `PostUpdate`) so `RestTickTimer`
     ticks once per frame. Moving
     `(process_rest, handle_rest_complete).chain().after(EguiPostUpdateSet::EndPass)`
     to `PostUpdate` guarantees single-tick timing AND same-frame handling for
     both keyboard (`Update`) and mouse (`EguiPrimaryContextPass`) rest
     selections, while keeping all headless `RestPlugin` tests passing in a
     single `app.update()`.

#### 4.3 Documentation Updates

1. Update [docs/explanation/implementations.md](implementations.md) with a
   concise summary of the `EguiPrimaryContextPass` migration, input absorption
   fix, shared `egui` primitives, inventory/town/sheet screen modernization, and
   `exploration_spells`/`rest` migrations.
2. Update any stale doc comments in the modified `.rs` files (e.g., doc comments
   stating a system runs in `Update` when it now runs in
   `EguiPrimaryContextPass`, or referencing removed Bevy UI overlay components).

#### 4.4 Testing Requirements

- Update unit tests in `exploration_spells.rs` and `rest.rs` that previously
  asserted on removed Bevy UI components (`SpellCastingOverlay`, `RestMenuRoot`,
  `RestProgressRoot`), replacing them with focused logic tests verifying
  `SpellCastingUiAction` transitions and `RestPlugin` single-frame
  `InitiateRestEvent` -> `GameMode::Resting` execution in `PostUpdate`.
- Ensure zero tests reference `campaigns/tutorial` (`AGENTS.md` Rule 5); use
  `data/test_campaign` or in-memory fixtures only.
- Run all four mandatory quality gates in order:
  1. `cargo fmt --all`
  2. `cargo check --all-targets --all-features`
  3. `cargo clippy --all-targets --all-features -- -D warnings`
  4. `cargo nextest run --all-features`

#### 4.5 Deliverables

Rule: As each deliverable is completed and verified, update its checkbox from
`- [ ]` to `- [x]` and append `(completed)`.

- [x] `src/game/systems/exploration_spells.rs` converted to
      `EguiPrimaryContextPass` with full mouse + keyboard parity and zero
      per-frame Bevy UI entity churn (completed)
- [x] `src/game/systems/rest.rs` converted to `EguiPrimaryContextPass` with
      clickable duration choices, food gating, progress bar, and single-tick
      `process_rest` in `PostUpdate` (completed)
- [x] Obsolete Bevy UI overlay components and stale tests removed/updated in
      `exploration_spells.rs` and `rest.rs` (completed)
- [x] `docs/explanation/implementations.md` updated with implementation summary
      (completed)
- [x] All four Antares quality gates passing with zero errors and zero warnings
      (completed)

#### 4.6 Success Criteria

- Every interactive modal and management screen in Antares (all 15 `egui`
  screens: the 13 migrated screens plus `exploration_spells` and `rest`) runs in
  `EguiPrimaryContextPass` and supports both full mouse interaction and full
  keyboard navigation.
- `RestTickTimer` ticks exactly once per frame and starts resting on the same
  frame for both `1`/`2`/`3` keypresses and mouse button clicks.
- `cargo fmt --all`, `cargo check --all-targets --all-features`,
  `cargo clippy --all-targets --all-features -- -D warnings`, and
  `cargo nextest run --all-features` all succeed cleanly.
