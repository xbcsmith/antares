// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Shared UI helper functions and constants for Bevy UI text styling and image
//! creation.
//!
//! These helpers reduce boilerplate across combat, HUD, menu, and game log
//! systems where identical [`TextFont`] / [`TextColor`] patterns are repeated
//! many times, and also provide shared `egui` layout and interaction
//! primitives (`gated_button`, `selectable_row`, `title_bar_with_hints`,
//! `three_column`).
//!
//! # Text Style Helper
//!
//! The [`text_style`] function returns a `(TextFont, TextColor)` tuple that
//! can be placed directly inside a Bevy `spawn((...))` call alongside other
//! components.  Bevy accepts nested tuples as bundles, so the returned pair
//! merges seamlessly:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use antares::game::systems::ui_helpers::{text_style, BODY_FONT_SIZE};
//! # fn example(mut commands: Commands) {
//! commands.spawn((
//!     Text::new("Hello"),
//!     text_style(BODY_FONT_SIZE, Color::WHITE),
//! ));
//! # }
//! ```
//!
//! # Image Helper
//!
//! [`create_blank_rgba_image`] produces a square, fully-transparent RGBA8
//! texture suitable for the mini-map and automap backing images.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_egui::egui;

/// Standard body-text font size (16 px).
///
/// Used across settings labels, combat victory/defeat summaries, turn-order
/// text, and other general-purpose UI text.
pub const BODY_FONT_SIZE: f32 = 16.0;

/// Standard label / small-text font size (14 px).
///
/// Used in automap legend entries, combat enemy-name cards, action-button
/// labels, and the game-log header.
pub const LABEL_FONT_SIZE: f32 = 14.0;

// ===== Font-Size Tiers (combat/HUD text hierarchy) =====
//
// A second family of shared sizes, below `LABEL_FONT_SIZE`/`BODY_FONT_SIZE`,
// covering the compact tiers used inside combat cards and modal panels
// (spell/item/party-target selection). Introduced to close out
// `docs/explanation/next_plans.md`'s "Fonts are using different sizes on the
// same line" report: several sibling text nodes on the same card/row were
// using ad-hoc literals that had silently drifted apart from one another.

/// Hint / keyboard-footer text size (9.5 px) — the smallest tier, used for
/// the "[Enter] confirm — [Esc] cancel"-style footer line at the bottom of
/// modal selection panels (spell, party-target).
pub const UI_FONT_SIZE_XS: f32 = 9.5;

/// Compact numeric/status readout size (10 px) — HP numbers, condition
/// labels, and the enemy inspect strip on combat cards, so a card's stat
/// block reads as one consistent size instead of each line picking its own.
pub const UI_FONT_SIZE_SM: f32 = 10.0;

/// Interactive row / button label size (11 px) — spell, item, and
/// party-target panel row buttons, their Cancel buttons, and empty-state
/// messages shown in place of an empty row list.
pub const UI_FONT_SIZE_MD: f32 = 11.0;

/// Modal panel / section title size (13 px) — the header line of the spell,
/// item, party-target, and group-target-confirm panels.
pub const UI_FONT_SIZE_LG: f32 = 13.0;

/// High-emphasis size (18 px) — floating combat damage/heal numbers at full
/// impact and the defeat-screen headline.
pub const UI_FONT_SIZE_XL: f32 = 18.0;

/// Creates a ([`TextFont`], [`TextColor`]) bundle pair with the given size and
/// color.
///
/// Because Bevy bundles accept nested tuples, the returned pair can be placed
/// directly inside a `spawn((...))` call alongside other components:
///
/// ```no_run
/// # use bevy::prelude::*;
/// # use antares::game::systems::ui_helpers::text_style;
/// # fn example(mut commands: Commands) {
/// commands.spawn((
///     Text::new("hello"),
///     text_style(16.0, Color::WHITE),
/// ));
/// # }
/// ```
///
/// # Arguments
///
/// * `font_size` — Font size in logical pixels.
/// * `color`     — Text color applied via [`TextColor`].
///
/// # Returns
///
/// A `(TextFont, TextColor)` tuple ready for insertion into an entity.
pub fn text_style(font_size: f32, color: Color) -> (TextFont, TextColor) {
    (
        TextFont {
            font_size: FontSize::Px(font_size),
            ..default()
        },
        TextColor(color),
    )
}

/// Creates a ([`TextFont`], [`TextColor`]) bundle pair, optionally applying a
/// custom font handle.
///
/// When `font` is `Some`, the returned [`TextFont`] uses that specific font
/// asset.  When `None`, the Bevy engine default font is used, matching the
/// behavior of [`text_style`].
///
/// # Arguments
///
/// * `font`      — Custom font handle. `None` uses the Bevy engine default.
/// * `font_size` — Font size in logical pixels.
/// * `color`     — Text color.
///
/// # Examples
///
/// ```no_run
/// # use bevy::prelude::*;
/// # use antares::game::systems::ui_helpers::text_style_with_font;
/// # fn example(mut commands: Commands) {
/// commands.spawn((
///     Text::new("Hello"),
///     text_style_with_font(None, 16.0, Color::WHITE),
/// ));
/// # }
/// ```
pub fn text_style_with_font(
    font: Option<Handle<Font>>,
    font_size: f32,
    color: Color,
) -> (TextFont, TextColor) {
    let text_font = match font {
        Some(handle) => TextFont {
            font: FontSource::Handle(handle),
            font_size: FontSize::Px(font_size),
            ..default()
        },
        None => TextFont {
            font_size: FontSize::Px(font_size),
            ..default()
        },
    };
    (text_font, TextColor(color))
}

/// Headless-safe Bevy run condition that returns `true` when `egui` is **not**
/// currently requesting pointer input (or when `EguiPlugin` is absent).
///
/// Use this on Bevy UI click systems (such as HUD portrait clicks or the
/// compact game-log filter buttons) so clicks on full-screen `egui` overlays
/// never bleed through to Bevy UI widgets underneath, while remaining safe in
/// `MinimalPlugins` tests that do not add `EguiPlugin`.
///
/// # Examples
///
/// ```
/// use bevy::prelude::*;
/// use antares::game::systems::ui_helpers::egui_not_using_pointer;
///
/// fn my_hud_click_system() {}
///
/// let mut app = App::new();
/// app.add_systems(Update, my_hud_click_system.run_if(egui_not_using_pointer));
/// app.update();
/// ```
pub fn egui_not_using_pointer(egui_wants: Option<Res<bevy_egui::input::EguiWantsInput>>) -> bool {
    !egui_wants.is_some_and(|w| w.wants_any_pointer_input())
}

/// Builds the full-viewport root [`egui::Ui`] for the current frame.
///
/// `egui` 0.35 (`bevy_egui` 0.41) removed the `Context`-based top-level
/// `Panel::show(&Context, ...)` overload; panels can now only be shown
/// inside an existing [`egui::Ui`]. This constructs that root `Ui` from a
/// `bevy_egui` context, matching the pattern used by `bevy_egui`'s own
/// examples.
///
/// `id_source` should be unique per calling system so that systems which
/// may render in the same frame don't share ID-stack state.
pub fn root_ui(ctx: &egui::Context, id_source: &str) -> egui::Ui {
    egui::Ui::new(
        ctx.clone(),
        egui::Id::new(id_source),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    )
}

/// Creates a square RGBA8 image filled with transparent black pixels.
///
/// The returned [`Image`] uses [`TextureFormat::Rgba8UnormSrgb`] and is
/// flagged for all render-asset usages so it can be written to by CPU-side
/// map-painting logic and simultaneously displayed by the GPU.
///
/// This is used by the mini-map and automap initialisation systems to create
/// the backing texture that is later painted by the map rendering logic.
///
/// # Arguments
///
/// * `size` — Width **and** height of the square image in pixels.
///
/// # Returns
///
/// A new [`Image`] of dimensions `size × size` with every pixel set to
/// `[0, 0, 0, 0]`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::ui_helpers::create_blank_rgba_image;
///
/// let img = create_blank_rgba_image(64);
/// assert_eq!(img.width(), 64);
/// assert_eq!(img.height(), 64);
/// let data = img.data.as_ref().expect("image data should be present");
/// assert_eq!(data.len(), 64 * 64 * 4);
/// ```
pub fn create_blank_rgba_image(size: u32) -> Image {
    Image::new_fill(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &vec![0u8; (size * size * 4) as usize],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::all(),
    )
}

// ===== Condition & Turn-State Card Color Scheme =====
//
// Single source of truth for condition-based card tinting, shared by the
// combat enemy cards (`src/game/systems/combat.rs`) and the HUD party cards
// (`src/game/systems/hud.rs`). See `docs/reference/condition_color_scheme.md`
// for the full reference table. All tints use alpha < 1.0 — translucent
// overlays only, never opaque, so the card's icon/text content stays legible.

/// Colour for fatal condition tints ("Dead") — transparent red.
pub const CONDITION_FATAL_COLOR: Color = Color::srgba(0.85, 0.2, 0.2, 0.85);

/// Colour for generic non-fatal condition tints (Paralyzed, Asleep, …) —
/// transparent yellow. The fallback used whenever a more specific tint
/// (poisoned, unconscious) does not apply.
pub const CONDITION_STATUS_COLOR: Color = Color::srgba(0.9, 0.85, 0.3, 0.85);

/// Colour for poisoned/diseased condition tints — transparent green.
pub const CONDITION_POISON_TINT_COLOR: Color = Color::srgba(0.2, 0.7, 0.2, 0.75);

/// Colour for unconscious condition tints — transparent grey. Players only;
/// monsters have no unconscious state (they go straight to `Dead`).
pub const CONDITION_UNCONSCIOUS_TINT_COLOR: Color = Color::srgba(0.5, 0.5, 0.5, 0.75);

/// Which condition category currently applies to a card's owner, used to
/// select a background tint.
///
/// Both HUD party cards (from `Character` condition bitflags) and combat
/// enemy cards (from `MonsterCondition`) reduce their richer, type-specific
/// condition state down to one of these variants before calling
/// [`resolve_card_background`], giving both card kinds one shared mapping to
/// colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardConditionTint {
    /// No active condition — the card keeps its default background.
    #[default]
    None,
    /// Dead, or any other fatal state.
    Fatal,
    /// Poisoned or diseased.
    Poisoned,
    /// Unconscious (players only).
    Unconscious,
    /// Any other non-fatal status condition (paralyzed, asleep, blinded,
    /// silenced, held, webbed, mindless, afraid, …).
    Status,
}

impl CardConditionTint {
    /// Returns the translucent background tint for this condition category,
    /// or `None` when the card should keep its default background.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::ui_helpers::{CardConditionTint, CONDITION_FATAL_COLOR};
    ///
    /// assert_eq!(CardConditionTint::Fatal.color(), Some(CONDITION_FATAL_COLOR));
    /// assert_eq!(CardConditionTint::None.color(), None);
    /// ```
    pub fn color(self) -> Option<Color> {
        match self {
            CardConditionTint::None => None,
            CardConditionTint::Fatal => Some(CONDITION_FATAL_COLOR),
            CardConditionTint::Poisoned => Some(CONDITION_POISON_TINT_COLOR),
            CardConditionTint::Unconscious => Some(CONDITION_UNCONSCIOUS_TINT_COLOR),
            CardConditionTint::Status => Some(CONDITION_STATUS_COLOR),
        }
    }
}

/// Resolves a card's background colour from the universal precedence rule
/// used across all combat UI: **active-turn highlight > condition tint >
/// default background**. Pure and free of any Bevy `App`/ECS types, so it is
/// directly unit-testable without spinning up a world.
///
/// `active_turn_color` is passed in by the caller (rather than hardcoded)
/// because each card kind defines its own active-turn constant alongside its
/// other card colours (e.g. `hud::ACTIVE_TURN_CARD_COLOR`).
///
/// # Examples
///
/// ```
/// use antares::game::systems::ui_helpers::{
///     resolve_card_background, CardConditionTint, CONDITION_FATAL_COLOR,
/// };
/// use bevy::prelude::Color;
///
/// let default_color = Color::srgba(0.2, 0.2, 0.2, 0.7);
/// let active_color = Color::srgba(0.15, 0.45, 0.15, 0.7);
///
/// // Active turn wins even over a fatal condition.
/// assert_eq!(
///     resolve_card_background(true, active_color, CardConditionTint::Fatal, default_color),
///     active_color
/// );
///
/// // No active turn: condition tint wins over the default background.
/// assert_eq!(
///     resolve_card_background(false, active_color, CardConditionTint::Fatal, default_color),
///     CONDITION_FATAL_COLOR
/// );
///
/// // Neither active turn nor condition: keep the default background.
/// assert_eq!(
///     resolve_card_background(false, active_color, CardConditionTint::None, default_color),
///     default_color
/// );
/// ```
pub fn resolve_card_background(
    is_active_turn: bool,
    active_turn_color: Color,
    condition: CardConditionTint,
    default_color: Color,
) -> Color {
    if is_active_turn {
        active_turn_color
    } else if let Some(tint) = condition.color() {
        tint
    } else {
        default_color
    }
}

// ===== Party-Target Eligibility =====
//
// Single source of truth for "who may this beneficial action target?",
// shared by the combat party-target panel for both item use (from
// `ConsumableEffect`) and spell casting (from `SpellEffectType`). Pure and
// free of Bevy ECS types so it is unit-testable without a world.

/// Which party members a beneficial action (item or spell) may target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TargetEligibility {
    /// Any party member is a valid target.
    #[default]
    Any,
    /// Only living (non-dead) members — heals, cures, restores, boosts.
    LivingOnly,
    /// Only dead members — resurrection effects.
    DeadOnly,
}

impl TargetEligibility {
    /// Returns whether `character` is a valid target under this rule.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::character::{Alignment, Character, Condition, Sex};
    /// use antares::game::systems::ui_helpers::TargetEligibility;
    ///
    /// let mut hero = Character::new(
    ///     "Kira".to_string(),
    ///     "human".to_string(),
    ///     "knight".to_string(),
    ///     Sex::Female,
    ///     Alignment::Good,
    /// );
    /// assert!(TargetEligibility::LivingOnly.is_eligible(&hero));
    /// assert!(!TargetEligibility::DeadOnly.is_eligible(&hero));
    ///
    /// hero.conditions.add(Condition::DEAD);
    /// assert!(!TargetEligibility::LivingOnly.is_eligible(&hero));
    /// assert!(TargetEligibility::DeadOnly.is_eligible(&hero));
    /// assert!(TargetEligibility::Any.is_eligible(&hero));
    /// ```
    pub fn is_eligible(self, character: &crate::domain::character::Character) -> bool {
        match self {
            TargetEligibility::Any => true,
            TargetEligibility::LivingOnly => !character.conditions.is_dead(),
            TargetEligibility::DeadOnly => character.conditions.is_dead(),
        }
    }
}

/// Derives the party-target eligibility rule for a consumable effect.
///
/// `Resurrect` may only target dead members; every other beneficial effect
/// (heal, restore, cure, boost) only living ones. Effects that never reach
/// the party-target panel (`IsFood`, `CastSpell`, `LearnSpell`) return
/// [`TargetEligibility::Any`].
///
/// # Examples
///
/// ```
/// use antares::domain::items::types::ConsumableEffect;
/// use antares::game::systems::ui_helpers::{
///     consumable_target_eligibility, TargetEligibility,
/// };
///
/// assert_eq!(
///     consumable_target_eligibility(&ConsumableEffect::HealHp(20)),
///     TargetEligibility::LivingOnly
/// );
/// assert_eq!(
///     consumable_target_eligibility(&ConsumableEffect::Resurrect(10)),
///     TargetEligibility::DeadOnly
/// );
/// ```
pub fn consumable_target_eligibility(
    effect: &crate::domain::items::types::ConsumableEffect,
) -> TargetEligibility {
    use crate::domain::items::types::ConsumableEffect;
    match effect {
        ConsumableEffect::Resurrect(_) => TargetEligibility::DeadOnly,
        ConsumableEffect::HealHp(_)
        | ConsumableEffect::RestoreSp(_)
        | ConsumableEffect::CureCondition(_)
        | ConsumableEffect::BoostAttribute(_, _)
        | ConsumableEffect::BoostResistance(_, _) => TargetEligibility::LivingOnly,
        ConsumableEffect::IsFood(_)
        | ConsumableEffect::CastSpell(_)
        | ConsumableEffect::LearnSpell(_) => TargetEligibility::Any,
    }
}

/// Derives the party-target eligibility rule for a spell's effect type.
///
/// `Resurrection` may only target dead members; healing, cures, and buffs
/// only living ones. A `Composite` is `DeadOnly` when any part resurrects
/// (the revive must land first), otherwise `LivingOnly`. Effect types that
/// normally never reach the party-target panel (`Damage`, `Debuff`,
/// `Utility`, `DispelMagic`) return [`TargetEligibility::Any`].
///
/// # Examples
///
/// ```
/// use antares::domain::magic::types::SpellEffectType;
/// use antares::domain::types::DiceRoll;
/// use antares::game::systems::ui_helpers::{spell_target_eligibility, TargetEligibility};
///
/// let heal = SpellEffectType::Healing { amount: DiceRoll::new(0, 0, 8) };
/// assert_eq!(spell_target_eligibility(&heal), TargetEligibility::LivingOnly);
/// assert_eq!(
///     spell_target_eligibility(&SpellEffectType::Resurrection),
///     TargetEligibility::DeadOnly
/// );
/// ```
pub fn spell_target_eligibility(
    effect: &crate::domain::magic::types::SpellEffectType,
) -> TargetEligibility {
    use crate::domain::magic::types::SpellEffectType;
    match effect {
        SpellEffectType::Resurrection => TargetEligibility::DeadOnly,
        SpellEffectType::Healing { .. }
        | SpellEffectType::CureCondition { .. }
        | SpellEffectType::Buff { .. } => TargetEligibility::LivingOnly,
        SpellEffectType::Composite(parts) => {
            if parts
                .iter()
                .any(|p| matches!(p, SpellEffectType::Resurrection))
            {
                TargetEligibility::DeadOnly
            } else {
                TargetEligibility::LivingOnly
            }
        }
        SpellEffectType::Damage
        | SpellEffectType::Debuff
        | SpellEffectType::Utility { .. }
        | SpellEffectType::DispelMagic => TargetEligibility::Any,
    }
}

// ===== Shared egui UI Palette =====
//
// A single source of truth for the light-blue title colour, grey hint-bar
// colour, and lighter-blue section-header colour used across the egui overlay
// screens (character sheet, spell book, skill training). Previously each screen
// re-declared its own private `TITLE_COLOR` / `HINT_COLOR` / `*_HEADER_COLOR`
// constants; these are the canonical values they now share.

/// Title / heading text colour for egui overlay screens (light blue).
///
/// Canonical value for the per-screen `TITLE_COLOR` constants that previously
/// lived in `character_sheet_ui.rs` and `spellbook_ui.rs`.
pub const UI_TITLE_COLOR: egui::Color32 = egui::Color32::from_rgb(204, 217, 255);

/// Hint-bar / secondary text colour for egui overlay screens (muted grey).
///
/// Canonical value for the per-screen `HINT_COLOR` constants that previously
/// lived in `character_sheet_ui.rs`, `spellbook_ui.rs`, and
/// `skill_training_ui.rs`.
pub const UI_HINT_COLOR: egui::Color32 = egui::Color32::from_rgb(140, 140, 166);

/// Section / group-header text colour for egui overlay screens (lighter blue).
///
/// Canonical value for the "Level N" group-header colour that previously lived
/// in `spellbook_ui.rs`.
pub const UI_HEADER_COLOR: egui::Color32 = egui::Color32::from_rgb(179, 204, 255);

/// Renders a screen title heading with a set of keyboard hints right-aligned on
/// the same row, followed by a separator.
///
/// This is the canonical AGENTS.md Rule 6 title-bar pattern: navigation hints
/// live in the title row (never a separate bottom bar) so the column body below
/// owns the full remaining height with no height-reservation arithmetic.
///
/// The hints are laid out right-to-left (the first element of `hints` is the
/// right-most label), matching the existing screens' appearance, with a
/// separator drawn between adjacent hints. Every hint is coloured with
/// [`UI_HINT_COLOR`].
///
/// # Arguments
///
/// * `ui`    — The egui [`Ui`](egui::Ui) to draw into.
/// * `title` — The heading text.
/// * `hints` — Keyboard-hint labels, first element right-most.
///
/// # Examples
///
/// ```no_run
/// # use bevy_egui::egui;
/// # use antares::game::systems::ui_helpers::title_bar_with_hints;
/// # fn ui_example(ui: &mut egui::Ui) {
/// title_bar_with_hints(ui, "\u{1F4DA} Spell Book", &["[ESC] Close", "[C] Cast"]);
/// # }
/// ```
pub fn title_bar_with_hints(ui: &mut egui::Ui, title: impl Into<String>, hints: &[&str]) {
    ui.horizontal(|ui| {
        ui.heading(title.into());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (index, hint) in hints.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                ui.label(egui::RichText::new(*hint).color(UI_HINT_COLOR));
            }
        });
    });
    ui.separator();
}

/// Formats a gold amount with thousands separators (US locale style).
///
/// Groups digits in threes from the right with a comma separator, e.g.
/// `1234` becomes `"1,234"`.
///
/// # Arguments
///
/// * `gold` — The gold amount to format.
///
/// # Examples
///
/// ```
/// use antares::game::systems::ui_helpers::format_gold;
///
/// assert_eq!(format_gold(0), "0");
/// assert_eq!(format_gold(999), "999");
/// assert_eq!(format_gold(1_000), "1,000");
/// assert_eq!(format_gold(1_234), "1,234");
/// assert_eq!(format_gold(1_000_000), "1,000,000");
/// ```
pub fn format_gold(gold: u32) -> String {
    let s = gold.to_string();
    let mut result = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(ch);
    }
    result.chars().rev().collect()
}

/// Visual highlight state for an interactive row in an `egui` list or panel.
///
/// Unites keyboard focus and mouse selection into one consistent colour scheme
/// across inventory, merchant, container, town-service, and spellbook screens.
///
/// # Examples
///
/// ```
/// use antares::game::systems::ui_helpers::RowHighlight;
///
/// assert_ne!(RowHighlight::KeyboardFocused, RowHighlight::None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowHighlight {
    /// Default idle row.
    None,
    /// Active mouse or list selection (warm amber / yellow accent).
    Selected,
    /// Active keyboard focus (green accent).
    KeyboardFocused,
}

/// Renders an `egui::Button` gated on a precondition `gate`.
///
/// When `gate` is `Ok(())`, draws an enabled button and returns `true` if
/// clicked this frame. When `gate` is `Err(reason)`, draws a disabled button
/// carrying `reason` as its disabled hover tooltip and always returns `false`.
///
/// # Arguments
///
/// * `ui` - The parent [`egui::Ui`].
/// * `label` - Button text.
/// * `gate` - `Ok(())` when the action is allowed, or `Err(reason)` explaining
///   why it is currently disabled.
///
/// # Examples
///
/// ```no_run
/// # use bevy_egui::egui;
/// # use antares::game::systems::ui_helpers::gated_button;
/// # fn example(ui: &mut egui::Ui, can_afford: bool) {
/// let gate = if can_afford { Ok(()) } else { Err("Not enough gold") };
/// if gated_button(ui, "Buy", gate) {
///     // execute purchase
/// }
/// # }
/// ```
pub fn gated_button(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    gate: Result<(), &str>,
) -> bool {
    gated_button_selected(ui, label, false, gate)
}

/// Renders an `egui::Button` gated on a precondition `gate` with an optional
/// keyboard-focus `.selected(selected)` highlight.
///
/// When `gate` is `Ok(())`, draws an enabled button (highlighted when
/// `selected` is `true`) and returns `true` if clicked this frame. When `gate`
/// is `Err(reason)`, draws a disabled button carrying `reason` as its disabled
/// hover tooltip and returns `false`.
///
/// # Examples
///
/// ```no_run
/// # use bevy_egui::egui;
/// # use antares::game::systems::ui_helpers::gated_button_selected;
/// # fn example(ui: &mut egui::Ui, focused: bool) {
/// if gated_button_selected(ui, "Pick Lock", focused, Ok(())) {
///     // execute action
/// }
/// # }
/// ```
pub fn gated_button_selected(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    selected: bool,
    gate: Result<(), &str>,
) -> bool {
    match gate {
        Ok(()) => ui
            .add(egui::Button::new(label).selected(selected))
            .clicked(),
        Err(reason) => {
            ui.add_enabled(false, egui::Button::new(label).selected(selected))
                .on_disabled_hover_text(reason);
            false
        }
    }
}

/// Renders a full-width clickable row with unified keyboard/mouse highlight
/// styling, hover outline feedback, and optional scroll-into-view tracking.
///
/// Callers should wrap loop iterations in `ui.push_id(...)` and check
/// `response.clicked()` only when an inner inline button did not already
/// consume the click.
///
/// # Arguments
///
/// * `ui` - The parent [`egui::Ui`].
/// * `highlight` - Current [`RowHighlight`] state for the row.
/// * `scroll_into_view` - When `true`, scrolls the enclosing `ScrollArea` to
///   keep this row visible.
/// * `add_contents` - Closure populating the row contents.
///
/// # Examples
///
/// ```no_run
/// # use bevy_egui::egui;
/// # use antares::game::systems::ui_helpers::{selectable_row, RowHighlight};
/// # fn example(ui: &mut egui::Ui) {
/// let resp = selectable_row(ui, RowHighlight::Selected, false, |ui| {
///     ui.label("Longsword");
/// });
/// if resp.clicked() {
///     // select row
/// }
/// # }
/// ```
pub fn selectable_row(
    ui: &mut egui::Ui,
    highlight: RowHighlight,
    scroll_into_view: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let (fill, stroke) = match highlight {
        RowHighlight::KeyboardFocused => (
            egui::Color32::from_rgba_premultiplied(0, 80, 40, 120),
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(80, 220, 120)),
        ),
        RowHighlight::Selected => (
            egui::Color32::from_rgba_premultiplied(100, 85, 0, 90),
            egui::Stroke::new(1.5_f32, egui::Color32::YELLOW),
        ),
        RowHighlight::None => (
            egui::Color32::from_rgba_premultiplied(26, 26, 30, 180),
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(52)),
        ),
    };

    // IMPORTANT: Register the row's click sense BEFORE rendering child widgets
    // via `scope_builder`, and disable `selectable_labels` inside the row so:
    // 1) Inner buttons sit on top of the row and always receive clicks.
    // 2) Labels do not steal row-body clicks when the user clicks item/member text.
    let response = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            egui::Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(3.0)
                .inner_margin(egui::Margin::symmetric(6, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add_contents(ui);
                });
        })
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if response.hovered() && highlight == RowHighlight::None {
        ui.painter().rect_stroke(
            response.rect,
            3.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(140)),
            egui::StrokeKind::Inside,
        );
    }

    if scroll_into_view {
        response.scroll_to_me(Some(egui::Align::Center));
    }

    response
}

/// Lays out three side-by-side columns following AGENTS.md Rule 6.
///
/// This is the canonical multi-column scaffold: it reads
/// [`available_size`](egui::Ui::available_size) **before** entering the
/// horizontal layout, gives each column an explicit
/// `(width, col_h)` rect via [`allocate_ui`](egui::Ui::allocate_ui), and draws a
/// separator between columns. The centre column's width is derived from the
/// remaining space after the two fixed side columns and the two separators.
///
/// Each column closure receives a `&mut Ui` whose allocated rect is exactly
/// `col_h` tall, so any inner [`ScrollArea`](egui::ScrollArea) fills the full
/// column height. Inner scroll areas MUST use `.auto_shrink([true, false])`.
/// The closures run sequentially (left, then centre, then right); their return
/// values are collected into the returned `(left, centre, right)` tuple, which
/// is handy for surfacing click results.
///
/// # Arguments
///
/// * `ui`          — The parent [`Ui`](egui::Ui).
/// * `left_width`  — Fixed width of the left column, in points.
/// * `right_width` — Fixed width of the right column, in points.
/// * `min_center`  — Minimum width of the centre column, in points.
/// * `left` / `center` / `right` — Column body closures.
///
/// # Examples
///
/// ```no_run
/// # use bevy_egui::egui;
/// # use antares::game::systems::ui_helpers::three_column;
/// # fn ui_example(ui: &mut egui::Ui) {
/// let (_l, _c, _r) = three_column(
///     ui,
///     160.0,
///     220.0,
///     200.0,
///     |ui| ui.label("left"),
///     |ui| ui.label("center"),
///     |ui| ui.label("right"),
/// );
/// # }
/// ```
pub fn three_column<L, C, R, LO, CO, RO>(
    ui: &mut egui::Ui,
    left_width: f32,
    right_width: f32,
    min_center: f32,
    left: L,
    center: C,
    right: R,
) -> (LO, CO, RO)
where
    L: FnOnce(&mut egui::Ui) -> LO,
    C: FnOnce(&mut egui::Ui) -> CO,
    R: FnOnce(&mut egui::Ui) -> RO,
{
    // Pre-compute geometry from available_size() BEFORE ui.horizontal so the
    // allocated column height is the full remaining window height.
    let available = ui.available_size();
    let col_h = available.y;
    // Two separators: each is a 1 px line plus item_spacing.x on either side.
    let sep_total = (1.0 + 2.0 * ui.spacing().item_spacing.x) * 2.0;
    let center_width = (available.x - left_width - right_width - sep_total).max(min_center);

    ui.horizontal_top(|ui| {
        let col_layout = egui::Layout::top_down(egui::Align::LEFT);
        let left_out = ui
            .allocate_ui_with_layout(egui::vec2(left_width, col_h), col_layout, left)
            .inner;
        ui.separator();
        let center_out = ui
            .allocate_ui_with_layout(egui::vec2(center_width, col_h), col_layout, center)
            .inner;
        ui.separator();
        let right_out = ui
            .allocate_ui_with_layout(egui::vec2(right_width, col_h), col_layout, right)
            .inner;
        (left_out, center_out, right_out)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_gold_zero() {
        assert_eq!(format_gold(0), "0");
    }

    #[test]
    fn test_format_gold_below_thousand() {
        assert_eq!(format_gold(999), "999");
        assert_eq!(format_gold(1), "1");
        assert_eq!(format_gold(500), "500");
    }

    #[test]
    fn test_format_gold_thousands_separator() {
        assert_eq!(format_gold(1_000), "1,000");
        assert_eq!(format_gold(1_234), "1,234");
        assert_eq!(format_gold(10_000), "10,000");
        assert_eq!(format_gold(999_999), "999,999");
    }

    #[test]
    fn test_format_gold_millions() {
        assert_eq!(format_gold(1_000_000), "1,000,000");
        assert_eq!(format_gold(1_234_567), "1,234,567");
    }

    #[test]
    fn test_ui_palette_values_are_stable() {
        assert_eq!(UI_TITLE_COLOR, egui::Color32::from_rgb(204, 217, 255));
        assert_eq!(UI_HINT_COLOR, egui::Color32::from_rgb(140, 140, 166));
        assert_eq!(UI_HEADER_COLOR, egui::Color32::from_rgb(179, 204, 255));
    }

    #[test]
    fn test_text_style_returns_correct_font_size() {
        let (font, _color) = text_style(20.0, Color::WHITE);
        assert_eq!(font.font_size, FontSize::Px(20.0));
    }

    #[test]
    fn test_text_style_returns_correct_color() {
        let (_font, color) = text_style(14.0, Color::WHITE);
        assert_eq!(color.0, Color::WHITE);
    }

    #[test]
    fn test_text_style_with_font_none_font_size_correct() {
        let (font, _color) = text_style_with_font(None, 20.0, Color::WHITE);
        assert_eq!(font.font_size, FontSize::Px(20.0));
    }

    // ── Condition & turn-state card color scheme ────────────────────────────

    /// Active-turn highlight wins over every condition tint, per the
    /// documented precedence rule.
    #[test]
    fn test_resolve_card_background_active_turn_wins_over_condition() {
        let default_color = Color::srgba(0.2, 0.2, 0.2, 0.7);
        let active_color = Color::srgba(0.15, 0.45, 0.15, 0.7);
        for condition in [
            CardConditionTint::None,
            CardConditionTint::Fatal,
            CardConditionTint::Poisoned,
            CardConditionTint::Unconscious,
            CardConditionTint::Status,
        ] {
            assert_eq!(
                resolve_card_background(true, active_color, condition, default_color),
                active_color,
                "active turn must win over {:?}",
                condition
            );
        }
    }

    /// Without an active turn, a condition tint wins over the default
    /// background.
    #[test]
    fn test_resolve_card_background_condition_wins_over_default() {
        let default_color = Color::srgba(0.2, 0.2, 0.2, 0.7);
        let active_color = Color::srgba(0.15, 0.45, 0.15, 0.7);
        let cases = [
            (CardConditionTint::Fatal, CONDITION_FATAL_COLOR),
            (CardConditionTint::Poisoned, CONDITION_POISON_TINT_COLOR),
            (
                CardConditionTint::Unconscious,
                CONDITION_UNCONSCIOUS_TINT_COLOR,
            ),
            (CardConditionTint::Status, CONDITION_STATUS_COLOR),
        ];
        for (condition, expected) in cases {
            assert_eq!(
                resolve_card_background(false, active_color, condition, default_color),
                expected
            );
        }
    }

    /// With no active turn and no condition, the card keeps its default
    /// background.
    #[test]
    fn test_resolve_card_background_falls_back_to_default() {
        let default_color = Color::srgba(0.2, 0.2, 0.2, 0.7);
        let active_color = Color::srgba(0.15, 0.45, 0.15, 0.7);
        assert_eq!(
            resolve_card_background(false, active_color, CardConditionTint::None, default_color),
            default_color
        );
    }

    /// Every condition tint constant must be translucent (alpha < 1.0) — the
    /// plan mandates translucent overlays only, never opaque high-saturation
    /// colours.
    #[test]
    fn test_condition_tint_colors_are_translucent() {
        for color in [
            CONDITION_FATAL_COLOR,
            CONDITION_STATUS_COLOR,
            CONDITION_POISON_TINT_COLOR,
            CONDITION_UNCONSCIOUS_TINT_COLOR,
        ] {
            let srgba = color.to_srgba();
            assert!(
                srgba.alpha < 1.0,
                "condition tint {:?} must have alpha < 1.0",
                color
            );
        }
    }

    // ── Party-target eligibility ────────────────────────────────────────────

    fn test_character() -> crate::domain::character::Character {
        use crate::domain::character::{Alignment, Character, Sex};
        Character::new(
            "Test".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Neutral,
        )
    }

    /// Every beneficial non-resurrect consumable targets living members only;
    /// resurrect targets dead members only; pass-through effects allow any.
    #[test]
    fn test_consumable_target_eligibility_mapping() {
        use crate::domain::items::types::{AttributeType, ConsumableEffect, ResistanceType};
        let cases = [
            (ConsumableEffect::HealHp(20), TargetEligibility::LivingOnly),
            (
                ConsumableEffect::RestoreSp(10),
                TargetEligibility::LivingOnly,
            ),
            (
                ConsumableEffect::CureCondition(4),
                TargetEligibility::LivingOnly,
            ),
            (
                ConsumableEffect::BoostAttribute(AttributeType::Might, 2),
                TargetEligibility::LivingOnly,
            ),
            (
                ConsumableEffect::BoostResistance(ResistanceType::Fire, 10),
                TargetEligibility::LivingOnly,
            ),
            (ConsumableEffect::Resurrect(10), TargetEligibility::DeadOnly),
            (ConsumableEffect::IsFood(1), TargetEligibility::Any),
            (ConsumableEffect::CastSpell(260), TargetEligibility::Any),
            (ConsumableEffect::LearnSpell(260), TargetEligibility::Any),
        ];
        for (effect, expected) in cases {
            assert_eq!(
                consumable_target_eligibility(&effect),
                expected,
                "wrong eligibility for {:?}",
                effect
            );
        }
    }

    /// Healing/cure/buff spells target living members only; resurrection
    /// (including inside a composite) targets dead members only; offensive
    /// and utility effects allow any target.
    #[test]
    fn test_spell_target_eligibility_mapping() {
        use crate::domain::magic::types::{BuffField, SpellEffectType, UtilityType};
        use crate::domain::types::DiceRoll;
        let heal = SpellEffectType::Healing {
            amount: DiceRoll::new(0, 0, 8),
        };
        let cure = SpellEffectType::CureCondition {
            condition_id: "asleep".to_string(),
        };
        let buff = SpellEffectType::Buff {
            buff_field: BuffField::Bless,
            duration: 10,
        };
        let cases = [
            (heal.clone(), TargetEligibility::LivingOnly),
            (cure, TargetEligibility::LivingOnly),
            (buff, TargetEligibility::LivingOnly),
            (SpellEffectType::Resurrection, TargetEligibility::DeadOnly),
            (
                SpellEffectType::Composite(vec![SpellEffectType::Resurrection, heal.clone()]),
                TargetEligibility::DeadOnly,
            ),
            (
                SpellEffectType::Composite(vec![heal]),
                TargetEligibility::LivingOnly,
            ),
            (SpellEffectType::Damage, TargetEligibility::Any),
            (SpellEffectType::Debuff, TargetEligibility::Any),
            (
                SpellEffectType::Utility {
                    utility_type: UtilityType::Information,
                },
                TargetEligibility::Any,
            ),
            (SpellEffectType::DispelMagic, TargetEligibility::Any),
        ];
        for (effect, expected) in cases {
            assert_eq!(
                spell_target_eligibility(&effect),
                expected,
                "wrong eligibility for {:?}",
                effect
            );
        }
    }

    /// A living character is eligible for `LivingOnly`/`Any` but not
    /// `DeadOnly`; a dead character is the reverse.
    #[test]
    fn test_target_eligibility_is_eligible() {
        use crate::domain::character::Condition;
        let mut ch = test_character();
        assert!(TargetEligibility::Any.is_eligible(&ch));
        assert!(TargetEligibility::LivingOnly.is_eligible(&ch));
        assert!(!TargetEligibility::DeadOnly.is_eligible(&ch));

        ch.conditions.add(Condition::DEAD);
        assert!(TargetEligibility::Any.is_eligible(&ch));
        assert!(!TargetEligibility::LivingOnly.is_eligible(&ch));
        assert!(TargetEligibility::DeadOnly.is_eligible(&ch));
    }

    #[test]
    fn test_text_style_with_font_none_color_correct() {
        let (_font, color) = text_style_with_font(None, 16.0, Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(color.0, Color::srgb(1.0, 0.0, 0.0));
    }

    #[test]
    fn test_text_style_with_font_some_sets_handle() {
        use bevy::text::Font;
        let handle: Handle<Font> = Handle::default();
        let (text_font, _color) = text_style_with_font(Some(handle.clone()), 16.0, Color::WHITE);
        assert_eq!(text_font.font, FontSource::Handle(handle));
    }

    #[test]
    fn test_body_font_size_value() {
        assert!((BODY_FONT_SIZE - 16.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_label_font_size_value() {
        assert!((LABEL_FONT_SIZE - 14.0).abs() < f32::EPSILON);
    }

    /// Every `UI_FONT_SIZE_*` tier must be distinct and strictly ordered
    /// XS < SM < MD < LG, and `LABEL_FONT_SIZE`/`BODY_FONT_SIZE` must sit
    /// above `UI_FONT_SIZE_LG` in the same increasing sequence — otherwise
    /// the tiers don't form a coherent hierarchy and callers can't reason
    /// about "smaller than" / "bigger than" between them.
    #[test]
    fn test_font_size_tiers_are_distinct_and_ordered() {
        let tiers = [
            UI_FONT_SIZE_XS,
            UI_FONT_SIZE_SM,
            UI_FONT_SIZE_MD,
            UI_FONT_SIZE_LG,
            LABEL_FONT_SIZE,
            BODY_FONT_SIZE,
            UI_FONT_SIZE_XL,
        ];
        for window in tiers.windows(2) {
            let [a, b] = window else { unreachable!() };
            assert!(
                a < b,
                "font-size tiers must be strictly increasing: {a} is not < {b}"
            );
        }
    }

    #[test]
    fn test_create_blank_rgba_image_dimensions() {
        let img = create_blank_rgba_image(32);
        assert_eq!(img.width(), 32);
        assert_eq!(img.height(), 32);
    }

    #[test]
    fn test_create_blank_rgba_image_data_length() {
        let img = create_blank_rgba_image(16);
        let data = img.data.as_ref().expect("image data should be present");
        // 16 * 16 pixels * 4 bytes (RGBA)
        assert_eq!(data.len(), 16 * 16 * 4);
    }

    #[test]
    fn test_create_blank_rgba_image_all_zeros() {
        let img = create_blank_rgba_image(8);
        let data = img.data.as_ref().expect("image data should be present");
        assert!(data.iter().all(|&b| b == 0));
    }

    #[test]
    fn test_create_blank_rgba_image_size_one() {
        let img = create_blank_rgba_image(1);
        let data = img.data.as_ref().expect("image data should be present");
        assert_eq!(data.len(), 4);
        assert_eq!(data.as_slice(), &[0u8, 0, 0, 0]);
    }

    #[test]
    fn test_egui_not_using_pointer_absent_or_idle_returns_true() {
        let mut app = App::new();
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran_clone = ran.clone();
        app.add_systems(
            Update,
            (move || {
                ran_clone.store(true, std::sync::atomic::Ordering::SeqCst);
            })
            .run_if(egui_not_using_pointer),
        );
        // Without EguiWantsInput resource -> condition passes.
        app.update();
        assert!(ran.load(std::sync::atomic::Ordering::SeqCst));

        // With default (idle) EguiWantsInput -> condition still passes.
        ran.store(false, std::sync::atomic::Ordering::SeqCst);
        app.init_resource::<bevy_egui::input::EguiWantsInput>();
        app.update();
        assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn test_egui_not_using_pointer_blocks_when_pointer_over_egui_area() {
        let mut app = App::new();
        app.init_resource::<bevy_egui::input::EguiWantsInput>();

        // Drive an egui context with a pointer over a full-screen CentralPanel
        // so `is_pointer_over_egui()` becomes true, then sync `EguiWantsInput`.
        let mut egui_ctx = bevy_egui::EguiContext::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))],
            ..Default::default()
        };
        let _ = egui_ctx.get_mut().run_ui(raw_input.clone(), |ctx| {
            egui::Window::new("Blocking overlay")
                .fixed_pos([0.0, 0.0])
                .show(ctx, |ui| {
                    ui.allocate_space(egui::vec2(300.0, 200.0));
                });
        });
        let _ = egui_ctx.get_mut().run_ui(raw_input, |ctx| {
            egui::Window::new("Blocking overlay")
                .fixed_pos([0.0, 0.0])
                .show(ctx, |ui| {
                    ui.allocate_space(egui::vec2(300.0, 200.0));
                });
        });
        assert!(
            egui_ctx.get_mut().is_pointer_over_egui(),
            "sanity check: pointer at (100, 100) must be over the egui window"
        );
        app.world_mut()
            .spawn((egui_ctx, bevy_egui::PrimaryEguiContext));

        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran_clone = ran.clone();
        app.add_systems(
            Update,
            (
                bevy_egui::input::write_egui_wants_input_system,
                (move || {
                    ran_clone.store(true, std::sync::atomic::Ordering::SeqCst);
                })
                .run_if(egui_not_using_pointer),
            )
                .chain(),
        );

        app.update();
        assert!(
            !ran.load(std::sync::atomic::Ordering::SeqCst),
            "egui_not_using_pointer must return false when pointer is over an egui area"
        );
    }

    #[test]
    fn test_selectable_row_inner_button_and_row_body_both_clickable() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
        let mut btn_rect = egui::Rect::NOTHING;
        let mut row_rect = egui::Rect::NOTHING;

        // Frame 1: measure layout rects.
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = root_ui(ctx, "test_selectable_row_click");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    let row = selectable_row(ui, RowHighlight::None, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Iron Sword");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let b = ui.button("Equip");
                                    btn_rect = b.rect;
                                },
                            );
                        });
                    });
                    row_rect = row.rect;
                });
            },
        );
        assert!(btn_rect.width() > 0.0 && row_rect.width() > btn_rect.width());

        // Helper to simulate a full press + release click at `pos`.
        let click_at = |pos: egui::Pos2| -> (bool, bool) {
            let mut btn_clicked = false;
            let mut row_clicked = false;
            for pressed in [true, false] {
                let raw = egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                };
                let _ = ctx.run_ui(raw, |ctx| {
                    let mut root = root_ui(ctx, "test_selectable_row_click");
                    egui::CentralPanel::default().show(&mut root, |ui| {
                        let row = selectable_row(ui, RowHighlight::None, false, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Iron Sword");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Equip").clicked() {
                                            btn_clicked = true;
                                        }
                                    },
                                );
                            });
                        });
                        if row.clicked() {
                            row_clicked = true;
                        }
                    });
                });
            }
            (btn_clicked, row_clicked)
        };

        // Clicking on the inner "Equip" button MUST trigger the button, NOT get stolen by the row.
        let (btn_hit, row_hit) = click_at(btn_rect.center());
        assert!(btn_hit, "inner Equip button must receive click");
        assert!(
            !row_hit,
            "selectable_row must not steal clicks from its inner button"
        );

        // Clicking on the row body (left side, away from button) MUST trigger the row.
        let body_pos = egui::pos2(row_rect.left() + 12.0, row_rect.center().y);
        let (btn_hit2, row_hit2) = click_at(body_pos);
        assert!(!btn_hit2, "inner button must not fire on row-body click");
        assert!(row_hit2, "selectable_row body must receive click");
    }

    #[test]
    fn test_gated_button_enabled_and_disabled_behavior() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 120.0));
        let mut enabled_clicked = false;
        let mut disabled_clicked = false;

        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = root_ui(ctx, "test_gated_button");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    enabled_clicked = gated_button(ui, "Buy", Ok(()));
                    disabled_clicked = gated_button(ui, "Sell", Err("Quest item"));
                });
            },
        );
        assert!(!enabled_clicked);
        assert!(!disabled_clicked);
    }

    #[test]
    fn test_three_column_uses_top_down_layout_inside_each_column() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let mut rects = [egui::Rect::NOTHING; 6];

        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let mut root = root_ui(ctx, "test_three_column_vertical");
                egui::CentralPanel::default().show(&mut root, |ui| {
                    let ((l1, l2), (c1, c2), (r1, r2)) = three_column(
                        ui,
                        180.0,
                        220.0,
                        200.0,
                        |ui| (ui.label("Left 1").rect, ui.label("Left 2").rect),
                        |ui| (ui.label("Center 1").rect, ui.label("Center 2").rect),
                        |ui| (ui.label("Right 1").rect, ui.label("Right 2").rect),
                    );
                    rects = [l1, l2, c1, c2, r1, r2];
                });
            },
        );

        // Each column must place its first item near the top (not vertically centered)
        // and stack subsequent items vertically beneath it.
        for col in 0..3 {
            let first = rects[col * 2];
            let second = rects[col * 2 + 1];
            assert!(
                first.top() < 60.0,
                "column {col} first item should be near top, got top={}",
                first.top()
            );
            assert!(
                second.top() >= first.bottom(),
                "column {col} items must stack vertically: first={first:?}, second={second:?}"
            );
            assert!(
                (second.left() - first.left()).abs() < 1.0,
                "column {col} items must share left x: first={first:?}, second={second:?}"
            );
        }
        // Columns must sit side by side left-to-right.
        assert!(rects[2].left() > rects[0].right());
        assert!(rects[4].left() > rects[2].right());
    }
}
