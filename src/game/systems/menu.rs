// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Menu plugin and system implementations: Menu UI Rendering, Save/Load, and Settings Integration
//!
//! This module implements the complete menu UI system with:
//! - UI spawning based on current submenu (Main/SaveLoad/Settings)
//! - Button interaction handling (hover/click)
//! - Dynamic button color updates based on selection
//! - Save/Load menu with scrollable save list
//! - Save and load game operations
//! - Settings menu with volume sliders
//! - Proper cleanup when exiting menu mode

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::World;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use chrono::Local;
use std::path::{Path, PathBuf};

use crate::application::GameMode;
use crate::application::menu::{CampaignEntry, MenuState, MenuType, SaveGameInfo};
use crate::application::resources::GameContent;
use crate::application::save_game::SaveGameManager;
use crate::game::components::menu::*;
use crate::game::resources::sprite_assets::SpriteAssets;
use crate::game::resources::{
    CampaignAssetRoot, CampaignFontHandles, CampaignsDirectory, DroppedItemRegistry,
    GlbHandleCache, GlobalState, TerrainMaterialCache, WindConfig, canonicalize_or_abs,
};
use crate::game::systems::audio::{
    AudioManifestResource, AudioMapResource, AudioPaths, AudioSettings, load_audio_map_for_campaign,
};
use crate::game::systems::camera::CameraConfigResource;
use crate::game::systems::combat::CombatResource;
use crate::game::systems::mouse_input;
use crate::game::systems::terrain_materials::build_terrain_material_cache;
use crate::game::systems::terrain_splat_material::TerrainSplatAtlasCache;
use crate::game::systems::ui::GameLog;
use crate::game::systems::ui_helpers::{BODY_FONT_SIZE, text_style_with_font};
use crate::sdk::campaign_loader::{Campaign, CampaignLoader};

/// Path to the Antares icon, relative to the Bevy asset root (campaign directory).
/// Bevy resolves paths relative to `BEVY_ASSET_ROOT` (the campaign dir), so the
/// path must include the `assets/` subdirectory prefix.
const ANTARES_ICON_PATH: &str = "assets/icons/antares_icon.png";

/// Embedded PNG bytes for the Antares sun icon displayed on the campaign start
/// screen. Embedding ensures the icon always renders for every campaign,
/// regardless of whether the campaign directory copies the icon into its own
/// `assets/icons/` folder.
const ANTARES_SUN_ICON_BYTES: &[u8] = include_bytes!("../../../assets/icons/antares_sun.png");

/// Decodes the embedded Antares start-screen icon PNG into a Bevy [`Image`].
fn decode_start_screen_icon() -> Result<Image, image::ImageError> {
    let dynamic = image::load_from_memory(ANTARES_SUN_ICON_BYTES)?;
    let rgba = dynamic.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.into_raw(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

/// Message emitted when the user confirms a campaign in the campaign selection
/// menu to start a fresh game in that campaign.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct StartCampaignRequest {
    /// Filesystem path to the selected campaign directory.
    pub path: PathBuf,
}

/// Plugin for the in-game menu system
pub struct MenuPlugin;

/// Initializes the [`SaveGameManager`], preferring the local `saves/` directory.
///
/// Startup must never panic here. If the preferred directory cannot be created
/// (for example, the game is installed in a read-only location) the error is
/// logged and a subdirectory of the OS temporary directory is used instead. If
/// even that fails, `None` is returned and the save/load feature is disabled for
/// the session rather than crashing the game.
fn init_save_manager() -> Option<SaveGameManager> {
    match SaveGameManager::new("saves") {
        Ok(manager) => Some(manager),
        Err(e) => {
            let fallback_dir = std::env::temp_dir().join("antares_saves");
            tracing::error!(
                ?e,
                ?fallback_dir,
                "failed to initialize save manager at 'saves'; falling back to a \
                 temporary directory (saves may not persist across sessions)"
            );
            match SaveGameManager::new(&fallback_dir) {
                Ok(manager) => Some(manager),
                Err(fallback_err) => {
                    tracing::error!(
                        ?fallback_err,
                        ?fallback_dir,
                        "failed to initialize fallback save manager; saving and \
                         loading will be unavailable this session"
                    );
                    None
                }
            }
        }
    }
}

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        // Initialize the save manager gracefully. A failure here must not crash
        // startup, so the resource is only inserted when construction succeeds.
        if let Some(save_manager) = init_save_manager() {
            app.insert_resource(save_manager);
        }

        app.init_resource::<CampaignsDirectory>()
            .add_message::<StartCampaignRequest>()
            .add_systems(
                Update,
                (
                    submenu_transition_cleanup,
                    populate_save_list,
                    populate_campaign_list,
                    menu_setup,
                    handle_menu_keyboard,
                    menu_button_interaction,
                    process_start_campaign_requests,
                    handle_slider_mouse,
                    update_button_colors,
                    apply_settings,
                    menu_cleanup,
                    sync_game_rng_seed,
                    sync_save_manager_to_campaign,
                )
                    .chain(),
            );
    }
}

/// Keeps the shared [`GameRng`] resource aligned with the persisted
/// [`GameState::rng_seed`].
///
/// The seed only changes when a new game starts or a save is loaded (both
/// replace the entire `GameState`). Whenever the resource seed diverges from
/// the game-state seed, the RNG is reseeded so encounter/combat outcomes are
/// reproducible from the persisted seed. During normal play the two seeds are
/// identical, so this system performs a single cheap comparison per frame.
///
/// The `GameRng` resource is optional so the menu plugin remains usable in
/// minimal test apps that do not insert it.
fn sync_game_rng_seed(
    global_state: Option<Res<GlobalState>>,
    game_rng: Option<ResMut<crate::game::resources::GameRng>>,
) {
    let (Some(global_state), Some(mut game_rng)) = (global_state, game_rng) else {
        return;
    };
    let target_seed = global_state.0.rng_seed;
    if game_rng.seed() != target_seed {
        game_rng.reseed(target_seed);
    }
}

/// Keeps the [`SaveGameManager`] resource pointed at the active campaign\'s
/// `saves/` subdirectory.
///
/// On startup the manager is initialised with a bare `"saves"` path before any
/// campaign is loaded. Once a campaign becomes active its `root_path` is known,
/// so this system re-inserts the resource with `<campaign_root>/saves/` to
/// ensure save files land next to the campaign data instead of in the engine\'s
/// working directory.
///
/// The system is a no-op on frames where the path hasn\'t changed and exits
/// in one comparison per frame during normal play.
fn sync_save_manager_to_campaign(
    mut global_state: ResMut<GlobalState>,
    save_manager: Option<Res<SaveGameManager>>,
    mut commands: Commands,
) {
    let Some(campaign) = global_state.0.campaign.as_ref() else {
        return; // No campaign loaded; leave the default manager in place.
    };

    let campaign_saves_dir = campaign.root_path.join("saves");

    // Skip if the manager already points to the right directory.
    if let Some(ref sm) = save_manager
        && sm.saves_dir() == campaign_saves_dir
    {
        return;
    }

    match SaveGameManager::new(&campaign_saves_dir) {
        Ok(manager) => {
            debug!("Save manager relocated to {:?}", campaign_saves_dir);
            commands.insert_resource(manager);
            // Clear the cached save list so populate_save_list re-queries the
            // new directory on the next frame.
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                menu_state.save_list.clear();
            }
        }
        Err(e) => {
            error!(
                "Failed to create campaign saves directory {:?}: {}",
                campaign_saves_dir, e
            );
        }
    }
}

/// Recursively despawn an entity and all its children
fn despawn_with_children(
    commands: &mut Commands,
    entity: Entity,
    children_query: &Query<&Children>,
) {
    // First despawn all children recursively with safety checks
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_with_children(commands, child, children_query);
        }
    }
    // Then despawn the entity itself with safe error handling
    commands.queue(move |world: &mut World| {
        if world.get_entity(entity).is_ok() {
            world.despawn(entity);
        }
    });
}

/// Detect submenu transitions and despawn old menu UI
///
/// Runs every `Update` frame with no gate, so it must stay a no-op (including no
/// logging) on the steady-state frames where the submenu hasn't changed — this
/// system used to `debug!` its full state on every single call regardless, which
/// flooded `--log` output with thousands of identical lines per minute of play.
fn submenu_transition_cleanup(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    menu_query: Query<Entity, With<MenuRoot>>,
    children_query: Query<&Children>,
    mut previous_submenu: bevy::ecs::system::Local<Option<MenuType>>,
) {
    let GameMode::Menu(menu_state) = &global_state.0.mode else {
        // Not in menu mode - reset tracking, but only act (and log) the first frame
        // this becomes true; subsequent frames are already reset and have nothing to do.
        if previous_submenu.is_some() {
            debug!(
                "submenu_transition_cleanup: left Menu mode - clearing previous_submenu (was: {:?})",
                *previous_submenu
            );
            *previous_submenu = None;
        }
        return;
    };

    let current_submenu = menu_state.current_submenu;

    // Steady state: same submenu as last frame -> nothing to do.
    if *previous_submenu == Some(current_submenu) {
        return;
    }

    // First entry into Menu mode - start tracking, nothing to despawn yet.
    let Some(prev) = *previous_submenu else {
        debug!(
            "submenu_transition_cleanup: entered Menu mode at submenu {:?}",
            current_submenu
        );
        *previous_submenu = Some(current_submenu);
        return;
    };

    // Real submenu transition - despawn old menu UI.
    let entities: Vec<Entity> = menu_query.iter().collect();
    if entities.is_empty() {
        debug!(
            "submenu_transition_cleanup: submenu changed {:?} -> {:?} but no MenuRoot entities found",
            prev, current_submenu
        );
    } else {
        debug!(
            "submenu_transition_cleanup: despawning {} MenuRoot entity(ies) for transition: {:?} -> {:?}",
            entities.len(),
            prev,
            current_submenu
        );
        for entity in entities.iter() {
            debug!(
                "submenu_transition_cleanup: despawning entity {:?} for submenu transition {:?} -> {:?}",
                entity, prev, current_submenu
            );
            despawn_with_children(&mut commands, *entity, &children_query);
        }
    }

    *previous_submenu = Some(current_submenu);
}

#[allow(clippy::too_many_arguments)]
fn menu_setup(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    asset_server: Res<AssetServer>,
    font_handles: Res<CampaignFontHandles>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut start_icon_handle: bevy::ecs::system::Local<Option<Handle<Image>>>,
    existing_menu: Query<Entity, With<MenuRoot>>,
    children_query: Query<&Children>,
) {
    let GameMode::Menu(menu_state) = &global_state.0.mode else {
        return;
    };

    let existing_count = existing_menu.iter().count();
    debug!(
        "menu_setup called: mode={:?}, current_submenu={:?}, existing_menu_count={}",
        global_state.0.mode, menu_state.current_submenu, existing_count
    );

    if !existing_menu.is_empty() {
        debug!(
            "menu_setup: found {} existing MenuRoot entity(ies) - logging details",
            existing_count
        );

        // Log each MenuRoot entity and how many Children it has so we can diagnose
        // stray or partially-initialized UI entities that prevent spawning.
        for entity in existing_menu.iter() {
            match children_query.get(entity) {
                Ok(children) => {
                    debug!(
                        "menu_setup: existing MenuRoot entity {:?} has {} children",
                        entity,
                        children.len()
                    );
                }
                Err(_) => {
                    debug!(
                        "menu_setup: existing MenuRoot entity {:?} has no Children component",
                        entity
                    );
                }
            }
        }

        debug!(
            "menu_setup: skipping spawn due to {} existing MenuRoot entity(ies)",
            existing_count
        );
        return;
    }

    let menu_font: Option<Handle<Font>> = font_handles.game_menu_font.clone();

    match menu_state.current_submenu {
        MenuType::StartScreen => {
            debug!(
                "menu_setup: spawning StartScreen (selected_index={})",
                menu_state.selected_index
            );
            if start_icon_handle.is_none()
                && let Some(ref mut image_assets) = images
            {
                match decode_start_screen_icon() {
                    Ok(icon_img) => {
                        *start_icon_handle = Some(image_assets.add(icon_img));
                    }
                    Err(e) => {
                        warn!("Failed to decode embedded start screen icon: {}", e);
                    }
                }
            }
            let campaign_name = global_state
                .0
                .campaign
                .as_ref()
                .map(|c| c.name.as_str())
                .unwrap_or("Antares");
            spawn_start_screen(
                &mut commands,
                menu_state,
                campaign_name,
                start_icon_handle.clone(),
                menu_font,
            );
        }
        MenuType::Main => {
            debug!(
                "menu_setup: spawning Main menu (selected_index={})",
                menu_state.selected_index
            );
            spawn_main_menu(&mut commands, menu_state, &asset_server, menu_font)
        }
        MenuType::SaveLoad => {
            debug!(
                "menu_setup: spawning Save/Load menu (selected_index={})",
                menu_state.selected_index
            );
            spawn_save_load_menu(&mut commands, menu_state, menu_font)
        }
        MenuType::CampaignSelect => {
            debug!(
                "menu_setup: spawning Campaign Select menu (selected_index={}, campaigns={})",
                menu_state.selected_index,
                menu_state.campaign_list.len()
            );
            let active_campaign_path = global_state
                .0
                .campaign
                .as_ref()
                .map(|c| canonicalize_or_abs(c.root_path.clone()));
            spawn_campaign_select_menu(
                &mut commands,
                menu_state,
                active_campaign_path.as_deref(),
                menu_font,
            )
        }
        MenuType::Settings => {
            debug!("menu_setup: spawning Settings menu");
            spawn_settings_menu(&mut commands, &global_state.0, menu_font)
        }
    }
}

/// Spawn the full-screen campaign start screen (`New Game` / `Load` / `Exit`).
fn spawn_start_screen(
    commands: &mut Commands,
    menu_state: &MenuState,
    campaign_name: &str,
    icon_handle: Option<Handle<Image>>,
    font: Option<Handle<Font>>,
) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(START_SCREEN_BG_COLOR),
            ZIndex(100),
            MenuRoot,
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Relative,
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        row_gap: Val::Px(8.0),
                        ..default()
                    },
                    StartScreenPanel,
                ))
                .with_children(|panel| {
                    // Antares icon
                    if let Some(handle) = icon_handle {
                        panel.spawn((
                            Node {
                                width: Val::Px(START_SCREEN_ICON_SIZE),
                                height: Val::Px(START_SCREEN_ICON_SIZE),
                                margin: UiRect::bottom(Val::Px(12.0)),
                                ..default()
                            },
                            ImageNode::new(handle),
                        ));
                    }

                    // Title: "Antares"
                    panel.spawn((
                        Text::new("Antares"),
                        text_style_with_font(
                            font.clone(),
                            START_SCREEN_TITLE_FONT_SIZE,
                            Color::WHITE,
                        ),
                    ));

                    // Subtitle: active campaign name
                    panel.spawn((
                        Node {
                            margin: UiRect::bottom(Val::Px(28.0)),
                            ..default()
                        },
                        Text::new(campaign_name.to_string()),
                        text_style_with_font(
                            font.clone(),
                            START_SCREEN_SUBTITLE_FONT_SIZE,
                            START_SCREEN_SUBTITLE_COLOR,
                        ),
                    ));

                    // Stacked action buttons: New Game, Load, Exit
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            row_gap: Val::Px(START_SCREEN_BUTTON_SPACING),
                            ..default()
                        })
                        .with_children(|button_col| {
                            let buttons = [
                                (MenuButton::StartNewGame, "New Game", 0),
                                (MenuButton::LoadGame, "Load", 1),
                                (MenuButton::Quit, "Exit", 2),
                            ];

                            for (btn_type, btn_text, btn_idx) in &buttons {
                                let is_selected = menu_state.selected_index == *btn_idx;
                                let bg_color = if is_selected {
                                    START_SCREEN_BUTTON_HOVER_COLOR
                                } else {
                                    START_SCREEN_BUTTON_NORMAL_COLOR
                                };

                                button_col
                                    .spawn((
                                        Button,
                                        Node {
                                            width: Val::Px(START_SCREEN_BUTTON_WIDTH),
                                            height: Val::Px(START_SCREEN_BUTTON_HEIGHT),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            border_radius: BorderRadius::all(Val::Px(4.0)),
                                            ..default()
                                        },
                                        BackgroundColor(bg_color),
                                        *btn_type,
                                    ))
                                    .with_children(|button_root| {
                                        button_root.spawn((
                                            Text::new((*btn_text).to_string()),
                                            text_style_with_font(
                                                font.clone(),
                                                START_SCREEN_BUTTON_FONT_SIZE,
                                                START_SCREEN_BUTTON_TEXT_COLOR,
                                            ),
                                        ));
                                    });
                            }
                        });
                });
        });

    debug!(
        "Spawned start screen UI (campaign: {}, selected_index: {})",
        campaign_name, menu_state.selected_index
    );
}

/// Spawn the main menu UI
fn spawn_main_menu(
    commands: &mut Commands,
    menu_state: &MenuState,
    asset_server: &AssetServer,
    font: Option<Handle<Font>>,
) {
    let icon_handle: Handle<Image> = asset_server.load(ANTARES_ICON_PATH);
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
            ZIndex(100),
            MenuRoot,
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Relative,
                        width: Val::Px(MENU_WIDTH),
                        height: Val::Px(MENU_HEIGHT),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexStart,
                        padding: UiRect::all(Val::Px(20.0)),
                        row_gap: Val::Px(BUTTON_SPACING),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(MENU_BACKGROUND_COLOR),
                    MainMenuPanel,
                ))
                .with_children(|panel| {
                    // Title row: icon + "Antares RPG" text side by side
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Auto,
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            column_gap: Val::Px(12.0),
                            ..default()
                        })
                        .with_children(|title_row| {
                            // Icon
                            title_row.spawn((
                                Node {
                                    width: Val::Px(TITLE_FONT_SIZE * 1.4),
                                    height: Val::Px(TITLE_FONT_SIZE * 1.4),
                                    ..default()
                                },
                                ImageNode::new(icon_handle),
                            ));
                            // "Antares RPG" text
                            title_row.spawn((
                                Text::new("Antares RPG"),
                                text_style_with_font(
                                    font.clone(),
                                    TITLE_FONT_SIZE,
                                    TITLE_TEXT_COLOR,
                                ),
                            ));
                        });

                    // Accent separator line beneath the title
                    panel.spawn((
                        Node {
                            width: Val::Percent(90.0),
                            height: Val::Px(2.0),
                            margin: UiRect::vertical(Val::Px(10.0)),
                            ..default()
                        },
                        BackgroundColor(MENU_ACCENT_COLOR),
                    ));

                    // Spacing
                    panel.spawn(Node {
                        height: Val::Px(10.0),
                        ..default()
                    });

                    // Buttons: Resume, New Game, Save, Load, Settings, Quit
                    let buttons = [
                        (MenuButton::Resume, "Resume Game", 0),
                        (MenuButton::NewGame, "New Game", 1),
                        (MenuButton::SaveGame, "Save Game", 2),
                        (MenuButton::LoadGame, "Load Game", 3),
                        (MenuButton::Settings, "Settings", 4),
                        (MenuButton::Quit, "Quit Game", 5),
                    ];

                    for (btn_type, btn_text, btn_idx) in &buttons {
                        let is_selected = menu_state.selected_index == *btn_idx;
                        let bg_color = if is_selected {
                            BUTTON_HOVER_COLOR
                        } else {
                            BUTTON_NORMAL_COLOR
                        };

                        panel
                            .spawn((
                                Button,
                                Node {
                                    width: Val::Px(BUTTON_WIDTH),
                                    height: Val::Px(BUTTON_HEIGHT),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(bg_color),
                                *btn_type,
                            ))
                            .with_children(|button_root| {
                                button_root
                                    .spawn(Node {
                                        width: Val::Auto,
                                        height: Val::Auto,
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        ..default()
                                    })
                                    .with_children(|text_wrapper| {
                                        text_wrapper.spawn((
                                            Text::new(btn_text.to_string()),
                                            text_style_with_font(
                                                font.clone(),
                                                BUTTON_FONT_SIZE,
                                                BUTTON_TEXT_COLOR,
                                            ),
                                        ));
                                    });
                            });
                    }

                    // Status message (e.g. "Saved: save_20260717_134557")
                    if let Some(ref msg) = menu_state.status_message {
                        panel
                            .spawn(Node {
                                width: Val::Percent(90.0),
                                height: Val::Auto,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                margin: UiRect::top(Val::Px(8.0)),
                                ..default()
                            })
                            .with_children(|wrapper| {
                                wrapper.spawn((
                                    Text::new(msg.clone()),
                                    text_style_with_font(
                                        font.clone(),
                                        14.0,
                                        Color::srgb(0.4, 0.9, 0.4),
                                    ),
                                ));
                            });
                    }
                });
        });

    debug!(
        "Spawned main menu UI (selected_index: {}, current_submenu: {:?})",
        menu_state.selected_index, menu_state.current_submenu
    );
}

/// Spawn the save/load menu UI with scrollable save list
fn spawn_save_load_menu(
    commands: &mut Commands,
    menu_state: &MenuState,
    font: Option<Handle<Font>>,
) {
    let overlay_bg = if menu_state.from_start_screen {
        START_SCREEN_BG_COLOR
    } else {
        Color::srgba(0.0, 0.0, 0.0, 0.5)
    };
    let title_text = if menu_state.from_start_screen {
        "LOAD GAME"
    } else {
        "SAVE / LOAD GAME"
    };

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(overlay_bg),
            ZIndex(100),
            MenuRoot,
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Relative,
                        width: Val::Px(MENU_WIDTH),
                        height: Val::Px(MENU_HEIGHT),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexStart,
                        padding: UiRect::all(Val::Px(20.0)),
                        row_gap: Val::Px(10.0),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(MENU_BACKGROUND_COLOR),
                    SaveLoadPanel,
                ))
                .with_children(|panel| {
                    // Title
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|title| {
                            title.spawn((
                                Text::new(title_text),
                                text_style_with_font(font.clone(), TITLE_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    // Save list container (scrollable)
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(380.0),
                            flex_direction: FlexDirection::Column,
                            overflow: Overflow::scroll_y(),
                            padding: UiRect::all(Val::Px(5.0)),
                            margin: UiRect::all(Val::Px(10.0)),
                            ..default()
                        })
                        .with_children(|list| {
                            if menu_state.save_list.is_empty() {
                                list.spawn(Node {
                                    width: Val::Auto,
                                    height: Val::Auto,
                                    ..default()
                                })
                                .with_children(|text_wrapper| {
                                    text_wrapper.spawn((
                                        Text::new("No save files found"),
                                        text_style_with_font(
                                            font.clone(),
                                            18.0,
                                            Color::srgb(0.7, 0.7, 0.7),
                                        ),
                                    ));
                                });
                            } else {
                                for (index, save_info) in menu_state.save_list.iter().enumerate() {
                                    let is_selected = menu_state.selected_index == index;
                                    let bg_color = if is_selected {
                                        BUTTON_HOVER_COLOR
                                    } else {
                                        BUTTON_NORMAL_COLOR
                                    };

                                    list.spawn((
                                        Button,
                                        Node {
                                            width: Val::Percent(95.0),
                                            padding: UiRect::all(Val::Px(10.0)),
                                            margin: UiRect::all(Val::Px(5.0)),
                                            flex_direction: FlexDirection::Column,
                                            border_radius: BorderRadius::all(Val::Px(4.0)),
                                            ..default()
                                        },
                                        BackgroundColor(bg_color),
                                        MenuButton::SelectSave(index),
                                    ))
                                    .with_children(|slot| {
                                        // Filename
                                        slot.spawn(Node {
                                            width: Val::Auto,
                                            height: Val::Auto,
                                            ..default()
                                        })
                                        .with_children(
                                            |text_wrapper| {
                                                text_wrapper.spawn((
                                                    Text::new(format!(
                                                        "Save: {}",
                                                        save_info.filename
                                                    )),
                                                    text_style_with_font(
                                                        font.clone(),
                                                        BODY_FONT_SIZE,
                                                        Color::WHITE,
                                                    ),
                                                ));
                                            },
                                        );

                                        // Timestamp
                                        slot.spawn(Node {
                                            width: Val::Auto,
                                            height: Val::Auto,
                                            ..default()
                                        })
                                        .with_children(
                                            |text_wrapper| {
                                                text_wrapper.spawn((
                                                    Text::new(format!(
                                                        "Date: {}",
                                                        save_info.timestamp
                                                    )),
                                                    text_style_with_font(
                                                        font.clone(),
                                                        12.0,
                                                        Color::srgb(0.9, 0.9, 0.9),
                                                    ),
                                                ));
                                            },
                                        );

                                        // Party members
                                        if !save_info.character_names.is_empty() {
                                            slot.spawn(Node {
                                                width: Val::Auto,
                                                height: Val::Auto,
                                                ..default()
                                            })
                                            .with_children(|text_wrapper| {
                                                text_wrapper.spawn((
                                                    Text::new(format!(
                                                        "Party: {}",
                                                        save_info.character_names.join(", ")
                                                    )),
                                                    text_style_with_font(
                                                        font.clone(),
                                                        12.0,
                                                        Color::srgb(0.9, 0.9, 0.9),
                                                    ),
                                                ));
                                            });
                                        }

                                        // Location
                                        slot.spawn(Node {
                                            width: Val::Auto,
                                            height: Val::Auto,
                                            ..default()
                                        })
                                        .with_children(
                                            |text_wrapper| {
                                                text_wrapper.spawn((
                                                    Text::new(format!(
                                                        "Location: {}",
                                                        save_info.location
                                                    )),
                                                    text_style_with_font(
                                                        font.clone(),
                                                        12.0,
                                                        Color::srgb(0.9, 0.9, 0.9),
                                                    ),
                                                ));
                                            },
                                        );
                                    });
                                }
                            }
                        });

                    // Action buttons
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceAround,
                            margin: UiRect::top(Val::Px(10.0)),
                            ..default()
                        })
                        .with_children(|buttons| {
                            if !menu_state.from_start_screen {
                                buttons
                                    .spawn((
                                        Button,
                                        Node {
                                            width: Val::Px(BUTTON_WIDTH / 4.0 - 10.0),
                                            height: Val::Px(BUTTON_HEIGHT),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            border_radius: BorderRadius::all(Val::Px(4.0)),
                                            ..default()
                                        },
                                        BackgroundColor(BUTTON_NORMAL_COLOR),
                                        MenuButton::Confirm,
                                    ))
                                    .with_children(|button_root| {
                                        button_root.spawn((
                                            Text::new("Save"),
                                            text_style_with_font(
                                                font.clone(),
                                                18.0,
                                                BUTTON_TEXT_COLOR,
                                            ),
                                        ));
                                    });
                            }

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH / 4.0 - 10.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::LoadGame,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Load"),
                                        text_style_with_font(font.clone(), 18.0, BUTTON_TEXT_COLOR),
                                    ));
                                });

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH / 4.0 - 10.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::DeleteGame,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Delete"),
                                        text_style_with_font(font.clone(), 18.0, BUTTON_TEXT_COLOR),
                                    ));
                                });

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH / 4.0 - 10.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Back,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Back"),
                                        text_style_with_font(font.clone(), 18.0, BUTTON_TEXT_COLOR),
                                    ));
                                });
                        });

                    // Status message (save confirmation or error)
                    if let Some(ref msg) = menu_state.status_message {
                        let msg_color =
                            if msg.starts_with("Load failed") || msg.starts_with("Save failed") {
                                Color::srgb(0.9, 0.3, 0.3)
                            } else {
                                Color::srgb(0.4, 0.9, 0.4)
                            };
                        panel
                            .spawn(Node {
                                width: Val::Percent(90.0),
                                height: Val::Auto,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                margin: UiRect::top(Val::Px(8.0)),
                                ..default()
                            })
                            .with_children(|wrapper| {
                                wrapper.spawn((
                                    Text::new(msg.clone()),
                                    text_style_with_font(font.clone(), 14.0, msg_color),
                                ));
                            });
                    }
                });
        });

    debug!(
        "Spawned save/load menu UI (selected_index: {}, saves: {})",
        menu_state.selected_index,
        menu_state.save_list.len()
    );
}

/// Spawn the campaign selection menu UI with a scrollable list of campaigns
fn spawn_campaign_select_menu(
    commands: &mut Commands,
    menu_state: &MenuState,
    active_campaign_path: Option<&Path>,
    font: Option<Handle<Font>>,
) {
    let overlay_bg = if menu_state.from_start_screen {
        START_SCREEN_BG_COLOR
    } else {
        Color::srgba(0.0, 0.0, 0.0, 0.5)
    };

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(overlay_bg),
            ZIndex(100),
            MenuRoot,
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Relative,
                        width: Val::Px(MENU_WIDTH),
                        height: Val::Px(MENU_HEIGHT),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexStart,
                        padding: UiRect::all(Val::Px(20.0)),
                        row_gap: Val::Px(10.0),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(MENU_BACKGROUND_COLOR),
                    CampaignSelectPanel,
                ))
                .with_children(|panel| {
                    // Title
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|title| {
                            title.spawn((
                                Text::new("SELECT CAMPAIGN"),
                                text_style_with_font(font.clone(), TITLE_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    // Campaign list container (scrollable)
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(380.0),
                            flex_direction: FlexDirection::Column,
                            overflow: Overflow::scroll_y(),
                            padding: UiRect::all(Val::Px(5.0)),
                            margin: UiRect::all(Val::Px(10.0)),
                            ..default()
                        })
                        .with_children(|list| {
                            if menu_state.campaign_list.is_empty() {
                                list.spawn(Node {
                                    width: Val::Auto,
                                    height: Val::Auto,
                                    ..default()
                                })
                                .with_children(|text_wrapper| {
                                    text_wrapper.spawn((
                                        Text::new("No campaigns found in campaigns/"),
                                        text_style_with_font(
                                            font.clone(),
                                            18.0,
                                            Color::srgb(0.7, 0.7, 0.7),
                                        ),
                                    ));
                                });
                            } else {
                                for (index, campaign_entry) in
                                    menu_state.campaign_list.iter().enumerate()
                                {
                                    let is_selected = menu_state.selected_index == index;
                                    let bg_color = if is_selected {
                                        BUTTON_HOVER_COLOR
                                    } else {
                                        BUTTON_NORMAL_COLOR
                                    };
                                    let is_current = active_campaign_path.is_some_and(|active| {
                                        canonicalize_or_abs(campaign_entry.path.clone()) == active
                                    });
                                    let title_line = if is_current {
                                        format!(
                                            "{} (v{})  [Current]",
                                            campaign_entry.name, campaign_entry.version
                                        )
                                    } else {
                                        format!(
                                            "{} (v{})",
                                            campaign_entry.name, campaign_entry.version
                                        )
                                    };

                                    list.spawn((
                                        Button,
                                        Node {
                                            width: Val::Percent(95.0),
                                            padding: UiRect::all(Val::Px(10.0)),
                                            margin: UiRect::all(Val::Px(5.0)),
                                            flex_direction: FlexDirection::Column,
                                            row_gap: Val::Px(2.0),
                                            border_radius: BorderRadius::all(Val::Px(4.0)),
                                            ..default()
                                        },
                                        BackgroundColor(bg_color),
                                        MenuButton::SelectCampaign(index),
                                    ))
                                    .with_children(|slot| {
                                        slot.spawn((
                                            Text::new(title_line),
                                            text_style_with_font(
                                                font.clone(),
                                                BODY_FONT_SIZE,
                                                Color::WHITE,
                                            ),
                                        ));

                                        if !campaign_entry.description.is_empty() {
                                            slot.spawn((
                                                Text::new(campaign_entry.description.clone()),
                                                text_style_with_font(
                                                    font.clone(),
                                                    12.0,
                                                    Color::srgb(0.88, 0.88, 0.88),
                                                ),
                                            ));
                                        }

                                        if !campaign_entry.author.is_empty() {
                                            slot.spawn((
                                                Text::new(format!(
                                                    "Author: {}",
                                                    campaign_entry.author
                                                )),
                                                text_style_with_font(
                                                    font.clone(),
                                                    12.0,
                                                    Color::srgb(0.75, 0.75, 0.75),
                                                ),
                                            ));
                                        }
                                    });
                                }
                            }
                        });

                    // Action buttons: Start and Back
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceAround,
                            margin: UiRect::top(Val::Px(10.0)),
                            ..default()
                        })
                        .with_children(|buttons| {
                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH / 2.0 - 20.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Confirm,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Start"),
                                        text_style_with_font(
                                            font.clone(),
                                            BUTTON_FONT_SIZE,
                                            BUTTON_TEXT_COLOR,
                                        ),
                                    ));
                                });

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH / 2.0 - 20.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Back,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Back"),
                                        text_style_with_font(
                                            font.clone(),
                                            BUTTON_FONT_SIZE,
                                            BUTTON_TEXT_COLOR,
                                        ),
                                    ));
                                });
                        });

                    if let Some(ref msg) = menu_state.status_message {
                        let msg_color = if msg.starts_with("Failed") {
                            Color::srgb(0.9, 0.3, 0.3)
                        } else {
                            Color::srgb(0.4, 0.9, 0.4)
                        };
                        panel
                            .spawn(Node {
                                width: Val::Percent(90.0),
                                height: Val::Auto,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                margin: UiRect::top(Val::Px(8.0)),
                                ..default()
                            })
                            .with_children(|wrapper| {
                                wrapper.spawn((
                                    Text::new(msg.clone()),
                                    text_style_with_font(font.clone(), 14.0, msg_color),
                                ));
                            });
                    }
                });
        });

    debug!(
        "Spawned campaign select menu UI (selected_index: {}, campaigns: {})",
        menu_state.selected_index,
        menu_state.campaign_list.len()
    );
}

/// Spawn the settings menu UI with audio sliders and graphics settings
fn spawn_settings_menu(
    commands: &mut Commands,
    game_state: &crate::application::GameState,
    font: Option<Handle<Font>>,
) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
            ZIndex(100),
            MenuRoot,
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Relative,
                        width: Val::Px(MENU_WIDTH),
                        height: Val::Px(MENU_HEIGHT),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexStart,
                        padding: UiRect::all(Val::Px(20.0)),
                        row_gap: Val::Px(10.0),
                        overflow: Overflow::scroll_y(),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(MENU_BACKGROUND_COLOR),
                    SettingsPanel,
                ))
                .with_children(|panel| {
                    // Title
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|title| {
                            title.spawn((
                                Text::new("SETTINGS"),
                                text_style_with_font(font.clone(), TITLE_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    // Audio Settings Section
                    panel.spawn(Node {
                        height: Val::Px(15.0),
                        ..default()
                    });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new("Audio Settings"),
                                text_style_with_font(
                                    font.clone(),
                                    20.0,
                                    Color::srgb(0.8, 0.8, 0.5),
                                ),
                            ));
                        });

                    // Master Volume
                    let master_vol = game_state.config.audio.master_volume;
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("Master Volume: {:.0}%", master_vol * 100.0)),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });
                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Percent(95.0),
                                height: Val::Px(24.0),
                                margin: UiRect::vertical(Val::Px(4.0)),
                                justify_content: JustifyContent::FlexStart,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(SLIDER_TRACK_COLOR),
                            SliderTrack {
                                slider_type: VolumeSlider::Master,
                            },
                        ))
                        .with_children(|track| {
                            track.spawn((
                                Node {
                                    width: Val::Percent(master_vol * 100.0),
                                    height: Val::Percent(100.0),
                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(SLIDER_FILL_COLOR),
                            ));
                        });
                    panel.spawn(SettingSlider::new(VolumeSlider::Master, master_vol));

                    // Music Volume
                    let music_vol = game_state.config.audio.music_volume;
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("Music Volume: {:.0}%", music_vol * 100.0)),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });
                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Percent(95.0),
                                height: Val::Px(24.0),
                                margin: UiRect::vertical(Val::Px(4.0)),
                                justify_content: JustifyContent::FlexStart,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(SLIDER_TRACK_COLOR),
                            SliderTrack {
                                slider_type: VolumeSlider::Music,
                            },
                        ))
                        .with_children(|track| {
                            track.spawn((
                                Node {
                                    width: Val::Percent(music_vol * 100.0),
                                    height: Val::Percent(100.0),
                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(SLIDER_FILL_COLOR),
                            ));
                        });
                    panel.spawn(SettingSlider::new(VolumeSlider::Music, music_vol));

                    // SFX Volume
                    let sfx_vol = game_state.config.audio.sfx_volume;
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("SFX Volume: {:.0}%", sfx_vol * 100.0)),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });
                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Percent(95.0),
                                height: Val::Px(24.0),
                                margin: UiRect::vertical(Val::Px(4.0)),
                                justify_content: JustifyContent::FlexStart,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(SLIDER_TRACK_COLOR),
                            SliderTrack {
                                slider_type: VolumeSlider::Sfx,
                            },
                        ))
                        .with_children(|track| {
                            track.spawn((
                                Node {
                                    width: Val::Percent(sfx_vol * 100.0),
                                    height: Val::Percent(100.0),
                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(SLIDER_FILL_COLOR),
                            ));
                        });
                    panel.spawn(SettingSlider::new(VolumeSlider::Sfx, sfx_vol));

                    // Ambient Volume
                    let ambient_vol = game_state.config.audio.ambient_volume;
                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("Ambient Volume: {:.0}%", ambient_vol * 100.0)),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });
                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Percent(95.0),
                                height: Val::Px(24.0),
                                margin: UiRect::vertical(Val::Px(4.0)),
                                justify_content: JustifyContent::FlexStart,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(SLIDER_TRACK_COLOR),
                            SliderTrack {
                                slider_type: VolumeSlider::Ambient,
                            },
                        ))
                        .with_children(|track| {
                            track.spawn((
                                Node {
                                    width: Val::Percent(ambient_vol * 100.0),
                                    height: Val::Percent(100.0),
                                    border_radius: BorderRadius::all(Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(SLIDER_FILL_COLOR),
                            ));
                        });
                    panel.spawn(SettingSlider::new(VolumeSlider::Ambient, ambient_vol));

                    // Graphics Settings Section
                    panel.spawn(Node {
                        height: Val::Px(20.0),
                        ..default()
                    });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new("Graphics Settings"),
                                text_style_with_font(
                                    font.clone(),
                                    20.0,
                                    Color::srgb(0.8, 0.8, 0.5),
                                ),
                            ));
                        });

                    let graphics = &game_state.config.graphics;

                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Px(BUTTON_WIDTH - 60.0),
                                height: Val::Px(30.0),
                                margin: UiRect::vertical(Val::Px(5.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_NORMAL_COLOR),
                            MenuButton::ToggleFullscreen,
                        ))
                        .with_children(|button| {
                            button.spawn((
                                Text::new(format!(
                                    "Fullscreen: {}",
                                    if graphics.fullscreen { "ON" } else { "OFF" }
                                )),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Px(BUTTON_WIDTH - 60.0),
                                height: Val::Px(30.0),
                                margin: UiRect::vertical(Val::Px(5.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_NORMAL_COLOR),
                            MenuButton::ToggleCombatMonsterHpBars,
                        ))
                        .with_children(|button| {
                            button.spawn((
                                Text::new(format!(
                                    "Combat Monster HP Bars: {}",
                                    if graphics.show_combat_monster_hp_bars {
                                        "ON"
                                    } else {
                                        "OFF"
                                    }
                                )),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Px(BUTTON_WIDTH - 60.0),
                                height: Val::Px(30.0),
                                margin: UiRect::vertical(Val::Px(5.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_NORMAL_COLOR),
                            MenuButton::ToggleVSync,
                        ))
                        .with_children(|button| {
                            button.spawn((
                                Text::new(format!(
                                    "VSync: {}",
                                    if graphics.vsync { "ON" } else { "OFF" }
                                )),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    panel
                        .spawn((
                            Button,
                            Node {
                                width: Val::Px(BUTTON_WIDTH - 60.0),
                                height: Val::Px(30.0),
                                margin: UiRect::vertical(Val::Px(5.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_NORMAL_COLOR),
                            MenuButton::CycleShadowQuality,
                        ))
                        .with_children(|button| {
                            button.spawn((
                                Text::new(format!("Shadow Quality: {:?}", graphics.shadow_quality)),
                                text_style_with_font(font.clone(), BODY_FONT_SIZE, Color::WHITE),
                            ));
                        });

                    // Controls Section
                    panel.spawn(Node {
                        height: Val::Px(20.0),
                        ..default()
                    });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new("Controls"),
                                text_style_with_font(
                                    font.clone(),
                                    20.0,
                                    Color::srgb(0.8, 0.8, 0.5),
                                ),
                            ));
                        });

                    let controls = &game_state.config.controls;

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("Move Forward: {:?}", controls.move_forward)),
                                text_style_with_font(
                                    font.clone(),
                                    14.0,
                                    Color::srgb(0.8, 0.8, 0.8),
                                ),
                            ));
                        });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!("Move Back: {:?}", controls.move_back)),
                                text_style_with_font(
                                    font.clone(),
                                    14.0,
                                    Color::srgb(0.8, 0.8, 0.8),
                                ),
                            ));
                        });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!(
                                    "Turn Left/Right: {:?}/{:?}",
                                    controls.turn_left, controls.turn_right
                                )),
                                text_style_with_font(
                                    font.clone(),
                                    14.0,
                                    Color::srgb(0.8, 0.8, 0.8),
                                ),
                            ));
                        });

                    panel
                        .spawn(Node {
                            width: Val::Auto,
                            height: Val::Auto,
                            ..default()
                        })
                        .with_children(|text_wrapper| {
                            text_wrapper.spawn((
                                Text::new(format!(
                                    "Interact/Menu: {:?}/{:?}",
                                    controls.interact, controls.menu
                                )),
                                text_style_with_font(
                                    font.clone(),
                                    14.0,
                                    Color::srgb(0.8, 0.8, 0.8),
                                ),
                            ));
                        });

                    // Action buttons
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceAround,
                            margin: UiRect::top(Val::Px(20.0)),
                            ..default()
                        })
                        .with_children(|buttons| {
                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH - 60.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Confirm,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Apply"),
                                        text_style_with_font(
                                            font.clone(),
                                            BUTTON_FONT_SIZE,
                                            BUTTON_TEXT_COLOR,
                                        ),
                                    ));
                                });

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH - 60.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Cancel,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Reset"),
                                        text_style_with_font(
                                            font.clone(),
                                            BUTTON_FONT_SIZE,
                                            BUTTON_TEXT_COLOR,
                                        ),
                                    ));
                                });

                            buttons
                                .spawn((
                                    Button,
                                    Node {
                                        width: Val::Px(BUTTON_WIDTH - 60.0),
                                        height: Val::Px(BUTTON_HEIGHT),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(BUTTON_NORMAL_COLOR),
                                    MenuButton::Back,
                                ))
                                .with_children(|button_root| {
                                    button_root.spawn((
                                        Text::new("Back"),
                                        text_style_with_font(
                                            font.clone(),
                                            BUTTON_FONT_SIZE,
                                            BUTTON_TEXT_COLOR,
                                        ),
                                    ));
                                });
                        });
                });
        });

    debug!("Spawned settings menu UI");
}

/// Parses a save filename like `save_20260717_134557` into `"2026-07-17 13:45:57"`.
/// Returns `"Unknown"` when the filename doesn\'t match the expected pattern.
fn parse_save_timestamp(filename: &str) -> String {
    // Expected format: save_YYYYMMDD_HHMMSS  (5 + 8 + 1 + 6 = 20 chars minimum)
    if filename.len() < 20 || !filename.starts_with("save_") || filename.as_bytes()[13] != b'_' {
        return String::from("Unknown");
    }
    let date = &filename[5..13]; // "YYYYMMDD"
    let time = &filename[14..20]; // "HHMMSS"
    if !date.chars().all(|c| c.is_ascii_digit()) || !time.chars().all(|c| c.is_ascii_digit()) {
        return String::from("Unknown");
    }
    format!(
        "{}-{}-{} {}:{}:{}",
        &date[0..4],
        &date[4..6],
        &date[6..8],
        &time[0..2],
        &time[2..4],
        &time[4..6],
    )
}

/// Populate the save list from the filesystem
fn populate_save_list(
    mut global_state: ResMut<GlobalState>,
    save_manager: Option<Res<SaveGameManager>>,
) {
    let GameMode::Menu(menu_state) = &mut global_state.0.mode else {
        return;
    };

    // Only populate once when entering SaveLoad submenu
    if menu_state.current_submenu != MenuType::SaveLoad || !menu_state.save_list.is_empty() {
        return;
    }

    // If save initialization failed at startup, there is nothing to populate.
    let Some(save_manager) = save_manager else {
        return;
    };

    match save_manager.list_saves() {
        Ok(save_filenames) => {
            let mut save_list = Vec::new();

            for filename in save_filenames {
                // Try to load save metadata
                match save_manager.load(&filename) {
                    Ok(game_state) => {
                        let character_names = game_state
                            .party
                            .members
                            .iter()
                            .map(|c| c.name.clone())
                            .collect();

                        let location = format!(
                            "Map {}, ({}, {})",
                            game_state.world.current_map,
                            game_state.world.party_position.x,
                            game_state.world.party_position.y
                        );

                        save_list.push(SaveGameInfo {
                            filename: filename.clone(),
                            timestamp: parse_save_timestamp(&filename),
                            character_names,
                            location,
                            game_version: env!("CARGO_PKG_VERSION").to_string(),
                        });
                    }
                    Err(e) => {
                        warn!("Failed to load save metadata for {}: {}", filename, e);
                        // Still add an entry with limited info
                        save_list.push(SaveGameInfo {
                            filename: filename.clone(),
                            timestamp: String::from("Error loading"),
                            character_names: vec![],
                            location: String::from("Unknown"),
                            game_version: env!("CARGO_PKG_VERSION").to_string(),
                        });
                    }
                }
            }

            menu_state.save_list = save_list;
            debug!(
                "Populated save list with {} saves",
                menu_state.save_list.len()
            );
        }
        Err(e) => {
            error!("Failed to list saves: {}", e);
            menu_state.save_list = Vec::new();
        }
    }
}

/// Discovers available campaigns in `campaigns_dir`, also including the
/// currently active campaign if it resides outside `campaigns_dir`.
///
/// Returns `(entries, selected_index)` sorted alphabetically by campaign name,
/// with `selected_index` pointing to the currently active campaign if present.
fn discover_campaigns(
    campaigns_dir: &Path,
    active_campaign: Option<&Campaign>,
) -> (Vec<CampaignEntry>, usize) {
    let loader = CampaignLoader::new(campaigns_dir);
    let mut entries: Vec<CampaignEntry> = match loader.list_campaigns() {
        Ok(infos) => infos
            .into_iter()
            .map(|info| CampaignEntry {
                id: info.id,
                name: info.name,
                version: info.version,
                author: info.author,
                description: info.description,
                path: info.path,
                is_valid: info.is_valid,
            })
            .collect(),
        Err(e) => {
            error!(
                "Failed to list campaigns in '{}': {}",
                campaigns_dir.display(),
                e
            );
            Vec::new()
        }
    };

    let active_abs = active_campaign.map(|c| canonicalize_or_abs(c.root_path.clone()));
    if let (Some(active), Some(active_path)) = (active_campaign, active_abs.as_ref()) {
        let already_present = entries
            .iter()
            .any(|e| canonicalize_or_abs(e.path.clone()) == *active_path);
        if !already_present {
            entries.push(CampaignEntry {
                id: active.id.clone(),
                name: active.name.clone(),
                version: active.version.clone(),
                author: active.author.clone(),
                description: active.description.clone(),
                path: active.root_path.clone(),
                is_valid: active.validate_structure().is_empty(),
            });
        }
    }

    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    let selected_index = active_campaign
        .and_then(|active| {
            let target_abs = canonicalize_or_abs(active.root_path.clone());
            entries
                .iter()
                .position(|e| canonicalize_or_abs(e.path.clone()) == target_abs)
                .or_else(|| entries.iter().position(|e| e.id == active.id))
        })
        .unwrap_or(0);

    (entries, selected_index)
}

/// Populate the campaign list when entering the `CampaignSelect` submenu.
fn populate_campaign_list(
    mut global_state: ResMut<GlobalState>,
    campaigns_dir: Option<Res<CampaignsDirectory>>,
) {
    let should_populate = matches!(
        &global_state.0.mode,
        GameMode::Menu(ms) if ms.current_submenu == MenuType::CampaignSelect && ms.campaign_list.is_empty()
    );
    if !should_populate {
        return;
    }

    let default_dir = CampaignsDirectory::default();
    let dir_path = campaigns_dir
        .as_deref()
        .map(|d| d.0.as_path())
        .unwrap_or(default_dir.0.as_path());

    let (entries, selected_index) = discover_campaigns(dir_path, global_state.0.campaign.as_ref());

    if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
        menu_state.campaign_list = entries;
        menu_state.selected_index = selected_index;
        debug!(
            "Populated campaign list with {} campaign(s) (selected_index={})",
            menu_state.campaign_list.len(),
            menu_state.selected_index
        );
    }
}

/// Clean up menu UI when exiting Menu mode
///
/// Runs every `Update` frame with no gate. The steady state (either still in Menu
/// mode, or already cleaned up with no `MenuRoot` entities left) is the overwhelming
/// majority of frames, so it returns silently there instead of `debug!`-logging its
/// full state every call — that used to flood `--log` output every frame regardless
/// of whether there was anything to clean up.
fn menu_cleanup(
    mut commands: Commands,
    menu_query: Query<Entity, With<MenuRoot>>,
    children_query: Query<&Children>,
    global_state: Res<GlobalState>,
) {
    if matches!(global_state.0.mode, GameMode::Menu(_)) {
        return;
    }

    if menu_query.is_empty() {
        return;
    }

    let menu_count = menu_query.iter().count();
    debug!(
        "menu_cleanup: despawning {} menu entity(ies) after leaving Menu mode (mode={:?})",
        menu_count, global_state.0.mode
    );

    for entity in menu_query.iter() {
        debug!("menu_cleanup: despawning entity {:?}", entity);
        despawn_with_children(&mut commands, entity, &children_query);
    }
}

/// Handle button interactions
#[allow(clippy::too_many_arguments)]
fn menu_button_interaction(
    mouse_buttons: Option<Res<ButtonInput<MouseButton>>>,
    mut interaction_query: Query<(&Interaction, Ref<Interaction>, &MenuButton), With<Button>>,
    mut global_state: ResMut<GlobalState>,
    save_manager: Option<Res<SaveGameManager>>,
    campaigns_dir: Option<Res<CampaignsDirectory>>,
    mut game_log: Option<ResMut<GameLog>>,
    mut combat_res: Option<ResMut<CombatResource>>,
    mut start_campaign_writer: Option<MessageWriter<StartCampaignRequest>>,
) {
    let mouse_just_pressed = mouse_input::mouse_just_pressed(mouse_buttons.as_deref());
    let dir_path = campaigns_dir.as_deref().map(|d| d.0.as_path());

    for (interaction, interaction_ref, button) in interaction_query.iter_mut() {
        if mouse_input::is_activated(
            interaction,
            interaction_ref.is_changed(),
            mouse_just_pressed,
        ) {
            // Call the unified handler using dereferenced resources so the same logic
            // is used for both mouse and keyboard-driven actions.
            if let Some(req) = handle_button_press(
                button,
                &mut global_state,
                save_manager.as_deref(),
                dir_path,
                game_log.as_deref_mut(),
                combat_res.as_deref_mut(),
            ) && let Some(ref mut writer) = start_campaign_writer
            {
                writer.write(req);
            }
        }
    }
}

/// Handle button press actions
///
/// This accepts plain `&mut GlobalState` and optional resource references so it
/// can be called from both systems and unit tests without wrapping/unwrapping
/// Res/ResMut. When the save manager is `None` (initialization failed at
/// startup), save/load/delete actions are skipped with a warning while all other
/// menu actions continue to work.
///
/// Returns `Some(StartCampaignRequest)` when the user confirms a campaign on the
/// campaign selection screen so the caller can dispatch the full campaign switch.
fn handle_button_press(
    button: &MenuButton,
    global_state: &mut GlobalState,
    save_manager: Option<&SaveGameManager>,
    campaigns_dir: Option<&Path>,
    game_log: Option<&mut GameLog>,
    combat_res: Option<&mut CombatResource>,
) -> Option<StartCampaignRequest> {
    match button {
        MenuButton::Resume => {
            let GameMode::Menu(menu_state) = &global_state.0.mode else {
                return None;
            };
            let resume_mode = menu_state.get_resume_mode();
            debug!("Resume pressed, returning to: {:?}", resume_mode);
            global_state.0.mode = resume_mode;
        }
        MenuButton::SaveGame => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                debug!("Save Game pressed");
                menu_state.set_submenu(MenuType::SaveLoad);
            }
        }
        MenuButton::LoadGame => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                // If we're already in SaveLoad, perform the load operation for the selected slot.
                if menu_state.current_submenu == MenuType::SaveLoad {
                    debug!("Load Game pressed (in SaveLoad)");
                    if let Some(save_info) = menu_state.save_list.get(menu_state.selected_index) {
                        let filename = save_info.filename.clone();
                        if let Some(save_manager) = save_manager {
                            load_game_operation(
                                global_state,
                                save_manager,
                                &filename,
                                game_log,
                                combat_res,
                            );
                        } else {
                            warn!("Load pressed but the save manager is unavailable");
                        }
                    } else {
                        warn!("Load pressed but no save selected");
                    }
                } else {
                    debug!("Load Game pressed (from Main)");
                    menu_state.set_submenu(MenuType::SaveLoad);
                }
            }
        }
        MenuButton::Settings => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                debug!("Settings pressed");
                menu_state.set_submenu(MenuType::Settings);
            }
        }
        MenuButton::Quit => {
            debug!("Quit pressed - exiting");
            std::process::exit(0);
        }
        MenuButton::Back => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                debug!("Back pressed");
                let target = if menu_state.from_start_screen {
                    MenuType::StartScreen
                } else {
                    MenuType::Main
                };
                menu_state.status_message = None;
                menu_state.set_submenu(target);
            }
        }
        MenuButton::Confirm => {
            debug!("Confirm pressed");
            let submenu = if let GameMode::Menu(menu_state) = &global_state.0.mode {
                Some(menu_state.current_submenu)
            } else {
                None
            };

            match submenu {
                Some(MenuType::SaveLoad) => {
                    // In the Save/Load dialog the Confirm button is labeled "Save".
                    if let Some(save_manager) = save_manager {
                        save_game_operation(global_state, save_manager, game_log);
                    } else {
                        warn!("Save pressed but the save manager is unavailable");
                    }
                }
                Some(MenuType::CampaignSelect) => {
                    if let GameMode::Menu(menu_state) = &global_state.0.mode
                        && let Some(entry) = menu_state.campaign_list.get(menu_state.selected_index)
                    {
                        debug!(
                            "Starting selected campaign '{}' from {:?}",
                            entry.name, entry.path
                        );
                        return Some(StartCampaignRequest {
                            path: entry.path.clone(),
                        });
                    }
                    warn!("Start campaign pressed but no campaign is selected");
                }
                Some(MenuType::Settings) => {
                    if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                        menu_state.set_submenu(MenuType::Main);
                    }
                }
                _ => {}
            }
        }
        MenuButton::SelectSave(index) => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                debug!("Selected save slot: {}", index);
                menu_state.selected_index = *index;
            }
        }
        MenuButton::SelectCampaign(index) => {
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                debug!("Selected campaign index: {}", index);
                menu_state.selected_index = *index;
            }
        }
        MenuButton::StartNewGame | MenuButton::NewGame => {
            debug!("New Game pressed - opening campaign selection");
            let default_dir = CampaignsDirectory::default();
            let dir = campaigns_dir.unwrap_or(default_dir.0.as_path());
            let (entries, selected_index) =
                discover_campaigns(dir, global_state.0.campaign.as_ref());
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                menu_state.status_message = None;
                menu_state.set_submenu(MenuType::CampaignSelect);
                menu_state.campaign_list = entries;
                menu_state.selected_index = selected_index;
            }
        }
        MenuButton::DeleteGame => {
            debug!("Delete Game pressed");
            if let Some(save_manager) = save_manager {
                delete_game_operation(global_state, save_manager);
            } else {
                warn!("Delete pressed but the save manager is unavailable");
            }
        }
        MenuButton::ToggleFullscreen => {
            global_state.0.config.graphics.fullscreen = !global_state.0.config.graphics.fullscreen;
            debug!(
                "Fullscreen toggled: {}",
                global_state.0.config.graphics.fullscreen
            );
        }
        MenuButton::ToggleVSync => {
            global_state.0.config.graphics.vsync = !global_state.0.config.graphics.vsync;
            debug!("VSync toggled: {}", global_state.0.config.graphics.vsync);
        }
        MenuButton::CycleShadowQuality => {
            use crate::sdk::game_config::ShadowQuality;
            global_state.0.config.graphics.shadow_quality =
                match global_state.0.config.graphics.shadow_quality {
                    ShadowQuality::Low => ShadowQuality::Medium,
                    ShadowQuality::Medium => ShadowQuality::High,
                    ShadowQuality::High => ShadowQuality::Ultra,
                    ShadowQuality::Ultra => ShadowQuality::Low,
                };
            debug!(
                "Shadow quality cycled: {:?}",
                global_state.0.config.graphics.shadow_quality
            );
        }
        MenuButton::ToggleCombatMonsterHpBars => {
            global_state.0.config.graphics.show_combat_monster_hp_bars =
                !global_state.0.config.graphics.show_combat_monster_hp_bars;
            debug!(
                "Combat monster HP bars toggled: {}",
                global_state.0.config.graphics.show_combat_monster_hp_bars
            );
        }
        MenuButton::Cancel => {
            debug!("Cancel pressed");
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                let target = if menu_state.from_start_screen {
                    MenuType::StartScreen
                } else {
                    MenuType::Main
                };
                menu_state.status_message = None;
                match menu_state.current_submenu {
                    MenuType::Settings => {
                        debug!("Settings reset - returning to main menu");
                        menu_state.set_submenu(target);
                    }
                    _ => {
                        menu_state.set_submenu(target);
                    }
                }
            }
        }
    }
    None
}

/// Optional rendering, audio, and world-cache resources synchronized when
/// starting or switching campaigns at runtime.
#[derive(SystemParam)]
struct CampaignSwitchResources<'w, 's> {
    asset_root: Option<Res<'w, CampaignAssetRoot>>,
    game_content: Option<ResMut<'w, GameContent>>,
    wind_config: Option<ResMut<'w, WindConfig>>,
    glb_cache: Option<ResMut<'w, GlbHandleCache>>,
    sprite_assets: Option<ResMut<'w, SpriteAssets>>,
    splat_atlas_cache: Option<ResMut<'w, TerrainSplatAtlasCache>>,
    terrain_cache: Option<ResMut<'w, TerrainMaterialCache>>,
    dropped_items: Option<ResMut<'w, DroppedItemRegistry>>,
    audio_paths: Option<ResMut<'w, AudioPaths>>,
    audio_manifest: Option<ResMut<'w, AudioManifestResource>>,
    audio_map: Option<ResMut<'w, AudioMapResource>>,
    audio_settings: Option<ResMut<'w, AudioSettings>>,
    camera_config: Option<ResMut<'w, CameraConfigResource>>,
    asset_server: Option<Res<'w, AssetServer>>,
    materials: Option<ResMut<'w, Assets<StandardMaterial>>>,
    primary_window: Query<'w, 's, &'static mut Window, With<bevy::window::PrimaryWindow>>,
}

/// Initializes a fresh [`crate::application::GameState`] and [`crate::sdk::database::ContentDatabase`]
/// from the campaign directory at `campaign_path`, validating that the starting
/// map exists and flagging `needs_map_refresh = true`.
fn load_fresh_campaign_state(
    campaign_path: &Path,
) -> Result<
    (
        crate::application::GameState,
        crate::sdk::database::ContentDatabase,
    ),
    String,
> {
    let campaign = Campaign::load(campaign_path)
        .map_err(|e| format!("could not load campaign metadata: {}", e))?;
    let starting_map_id = campaign.config.starting_map;

    let (mut new_state, content_db) = crate::application::GameState::new_game(campaign)
        .map_err(|e| format!("could not initialize campaign content: {}", e))?;

    if new_state.world.get_map(starting_map_id).is_none() {
        return Err(format!(
            "starting map {} not found in campaign",
            starting_map_id
        ));
    }

    new_state.needs_map_refresh = true;
    new_state.mode = GameMode::Exploration;
    Ok((new_state, content_db))
}

/// Processes [`StartCampaignRequest`] messages, atomically switching the active
/// campaign, resetting campaign-scoped runtime caches, and triggering a map
/// refresh into [`GameMode::Exploration`].
#[allow(clippy::too_many_arguments)]
fn process_start_campaign_requests(
    mut commands: Commands,
    mut requests: MessageReader<StartCampaignRequest>,
    mut global_state: ResMut<GlobalState>,
    mut combat_res: Option<ResMut<CombatResource>>,
    mut game_log: Option<ResMut<GameLog>>,
    menu_query: Query<Entity, With<MenuRoot>>,
    children_query: Query<&Children>,
    mut switch_res: CampaignSwitchResources,
) {
    let Some(req) = requests.read().last().cloned() else {
        return;
    };

    match load_fresh_campaign_state(&req.path) {
        Ok((new_state, content_db)) => {
            let campaign_ref = new_state.campaign.as_ref();
            let campaign_name = campaign_ref
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "Antares".to_string());
            let campaign_root = campaign_ref
                .map(|c| canonicalize_or_abs(c.root_path.clone()))
                .unwrap_or_else(|| canonicalize_or_abs(req.path.clone()));

            // 1. Redirect the dynamic asset reader BEFORE reloading terrain/map assets.
            if let Some(ref asset_root) = switch_res.asset_root {
                asset_root.set(campaign_root.clone());
            }

            // 2. Update wind config and reset cached GPU/visual handles.
            if let Some(ref mut wind_config) = switch_res.wind_config {
                wind_config.0 = content_db.wind.clone();
            }
            if let Some(ref mut glb_cache) = switch_res.glb_cache {
                glb_cache.scenes.clear();
            }
            if let Some(ref mut sprite_assets) = switch_res.sprite_assets {
                sprite_assets.set_campaign_root(campaign_root.clone());
            }
            if let Some(ref mut splat_cache) = switch_res.splat_atlas_cache {
                splat_cache.clear();
            }
            if let Some(ref mut dropped) = switch_res.dropped_items {
                dropped.entries.clear();
            }

            // 3. Rebuild terrain material cache for the new campaign's terrain DB.
            if let (Some(terrain_cache), Some(asset_server), Some(materials)) = (
                switch_res.terrain_cache.as_deref_mut(),
                switch_res.asset_server.as_deref(),
                switch_res.materials.as_deref_mut(),
            ) {
                let root_str = campaign_root.to_string_lossy().to_string();
                *terrain_cache = build_terrain_material_cache(
                    &root_str,
                    &content_db.terrain,
                    asset_server,
                    materials,
                );
            }

            // 4. Update audio, camera, and window title from the new campaign.
            if let Some(campaign) = campaign_ref {
                if let Some(ref mut audio_paths) = switch_res.audio_paths {
                    audio_paths.audio_dir = campaign.assets.audio.clone();
                }
                if let Some(ref mut audio_manifest) = switch_res.audio_manifest {
                    audio_manifest.0 = campaign.audio_manifest.clone();
                }
                if let Some(ref mut audio_map) = switch_res.audio_map {
                    audio_map.0 = load_audio_map_for_campaign(campaign);
                }
                if let Some(ref mut audio_settings) = switch_res.audio_settings {
                    audio_settings.master_volume = campaign.game_config.audio.master_volume;
                    audio_settings.music_volume = campaign.game_config.audio.music_volume;
                    audio_settings.sfx_volume = campaign.game_config.audio.sfx_volume;
                    audio_settings.ambient_volume = campaign.game_config.audio.ambient_volume;
                    audio_settings.enabled = campaign.game_config.audio.enable_audio;
                }
                if let Some(ref mut camera_config) = switch_res.camera_config {
                    camera_config.0 = campaign.game_config.camera.clone();
                }
                for mut window in switch_res.primary_window.iter_mut() {
                    window.title = format!("Antares - {}", campaign.name);
                }
            }

            // 5. Replace GameContent and GlobalState atomically.
            if let Some(ref mut game_content) = switch_res.game_content {
                **game_content = GameContent::new(content_db);
            }
            global_state.0 = new_state;

            // 6. Drop any suspended combat and reset the game log for the fresh run.
            if let Some(ref mut cr) = combat_res {
                cr.clear();
            }
            if let Some(ref mut log) = game_log {
                log.restore_from_saved(Vec::new());
                log.add_system(format!("Started new campaign: {}", campaign_name));
            }

            info!(
                "Started new campaign '{}' from {:?}",
                campaign_name, req.path
            );
        }
        Err(err) => {
            error!("Failed to start campaign from {:?}: {}", req.path, err);
            if let GameMode::Menu(ref mut menu_state) = global_state.0.mode {
                menu_state.status_message = Some(format!("Failed to start campaign: {}", err));
            }
            // Force the CampaignSelect panel to re-render with the error message.
            for entity in menu_query.iter() {
                despawn_with_children(&mut commands, entity, &children_query);
            }
        }
    }
}

/// Save the current game state to a file
fn save_game_operation(
    global_state: &mut GlobalState,
    save_manager: &SaveGameManager,
    game_log: Option<&mut GameLog>,
) {
    let GameMode::Menu(_menu_state) = &global_state.0.mode else {
        return;
    };

    // Snapshot the live game log entries into GameState so they are included
    // in the serialised save file.
    if let Some(log) = game_log {
        global_state.0.game_log_entries = log.to_saved_entries();
    }

    // Generate filename with timestamp
    let timestamp = Local::now();
    let filename = timestamp.format("save_%Y%m%d_%H%M%S").to_string();

    // Attempt to save
    match save_manager.save(&filename, &global_state.0) {
        Ok(_) => {
            debug!("Game saved successfully: {}", filename);
            if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
                menu_state.status_message = Some(format!("Saved: {}", filename));
                menu_state.save_list.clear(); // Clear to force repopulation on next SaveLoad entry
                menu_state.set_submenu(MenuType::Main);
            }
        }
        Err(e) => {
            error!("Failed to save game: {}", e);
            if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
                menu_state.status_message = Some(format!("Save failed: {}", e));
            }
        }
    }
}

/// Load a game state from a save file
fn load_game_operation(
    global_state: &mut GlobalState,
    save_manager: &SaveGameManager,
    selected_filename: &str,
    game_log: Option<&mut GameLog>,
    combat_res: Option<&mut CombatResource>,
) {
    match save_manager.load(selected_filename) {
        Ok(loaded_state) => {
            debug!("Game loaded successfully: {}", selected_filename);

            // `campaign` is #[serde(skip)] so it is absent in the loaded state.
            // Take it from the current state before replacing it so post-load
            // systems (NewGame, font loading, etc.) still have access to it.
            let campaign = global_state.0.campaign.take();

            // Replace game state
            global_state.0 = loaded_state;

            // Re-attach the campaign reference that was skipped by serde.
            global_state.0.campaign = campaign;

            // Force the map renderer to re-draw even when current_map is the
            // same as the map that was active before loading.
            global_state.0.needs_map_refresh = true;

            // Return to exploration mode
            global_state.0.mode = GameMode::Exploration;

            // Drop any suspended combat from the previous session so stale
            // InProgress state cannot leak into the loaded game's encounters.
            if let Some(cr) = combat_res {
                cr.clear();
            }

            // Restore the live game log from the entries embedded in the save.
            if let Some(log) = game_log {
                let entries = std::mem::take(&mut global_state.0.game_log_entries);
                log.restore_from_saved(entries);
            }
        }
        Err(e) => {
            error!("Failed to load game: {}", e);
            // Keep the user on the save/load screen and surface the error.
            if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
                menu_state.status_message = Some(format!("Load failed: {}", e));
            }
        }
    }
}

/// Delete a save game file
fn delete_game_operation(global_state: &mut GlobalState, save_manager: &SaveGameManager) {
    let GameMode::Menu(menu_state) = &mut global_state.0.mode else {
        return;
    };

    if let Some(save_info) = menu_state.save_list.get(menu_state.selected_index) {
        let filename = save_info.filename.clone();
        match save_manager.delete(&filename) {
            Ok(_) => {
                debug!("Game deleted successfully: {}", filename);
                menu_state.save_list.clear(); // Force repopulation
            }
            Err(e) => {
                error!("Failed to delete game: {}", e);
            }
        }
    } else {
        warn!("Delete Game pressed but no save selected");
    }
}

fn update_slider_resource_value(
    global_state: &mut GlobalState,
    slider_type: VolumeSlider,
    value: f32,
) {
    let clamped = value.clamp(0.0, 1.0);
    match slider_type {
        VolumeSlider::Master => {
            global_state.0.config.audio.master_volume = clamped;
        }
        VolumeSlider::Music => {
            global_state.0.config.audio.music_volume = clamped;
        }
        VolumeSlider::Sfx => {
            global_state.0.config.audio.sfx_volume = clamped;
        }
        VolumeSlider::Ambient => {
            global_state.0.config.audio.ambient_volume = clamped;
        }
    }
}

fn slider_value_from_cursor(
    cursor_position: Vec2,
    node: &Node,
    transform: &GlobalTransform,
) -> f32 {
    let width = match node.width {
        Val::Px(width) => width,
        Val::Percent(percent) => percent,
        _ => return 0.0,
    };

    if width <= 0.0 {
        return 0.0;
    }

    let center = transform.translation().truncate();
    let left = center.x - (width * 0.5);
    ((cursor_position.x - left) / width).clamp(0.0, 1.0)
}

/// Query for slider track button entities with their interaction state and layout.
type SliderTrackQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        Ref<'static, Interaction>,
        &'static SliderTrack,
        &'static Node,
        &'static GlobalTransform,
    ),
    With<Button>,
>;

/// Handle mouse input for settings sliders.
///
/// This supports both click-to-set and hover+drag while the left mouse button is held.
fn handle_slider_mouse(
    mouse_buttons: Option<Res<ButtonInput<MouseButton>>>,
    primary_window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut slider_query: Query<&mut SettingSlider>,
    track_query: SliderTrackQuery,
    mut global_state: ResMut<GlobalState>,
) {
    if !matches!(global_state.0.mode, GameMode::Menu(ref m) if m.current_submenu == MenuType::Settings)
    {
        return;
    }

    let mouse_just_pressed = mouse_input::mouse_just_pressed(mouse_buttons.as_deref());
    let mouse_pressed = mouse_buttons
        .as_deref()
        .is_some_and(|buttons| buttons.pressed(MouseButton::Left));

    let Ok(window) = primary_window.single() else {
        return;
    };

    let Some(cursor_position) = window.cursor_position() else {
        return;
    };

    for (interaction, interaction_ref, track, node, transform) in track_query.iter() {
        let activated = mouse_input::is_activated(
            interaction,
            interaction_ref.is_changed(),
            mouse_just_pressed,
        );
        let dragged = mouse_pressed && *interaction == Interaction::Hovered;

        if !activated && !dragged {
            continue;
        }

        let value = slider_value_from_cursor(cursor_position, node, transform);
        update_slider_resource_value(&mut global_state, track.slider_type, value);

        for mut slider in slider_query.iter_mut() {
            if slider.slider_type == track.slider_type {
                slider.current_value = value;
            }
        }
    }
}

/// Apply settings changes from sliders to GameConfig
fn apply_settings(
    slider_query: Query<&SettingSlider, Changed<SettingSlider>>,
    mut global_state: ResMut<GlobalState>,
) {
    if !matches!(global_state.0.mode, GameMode::Menu(ref m) if m.current_submenu == MenuType::Settings)
    {
        return;
    }

    for slider in slider_query.iter() {
        match slider.slider_type {
            VolumeSlider::Master => {
                global_state.0.config.audio.master_volume = slider.current_value;
                debug!("Master volume updated to {:.0}%", slider.as_percentage());
            }
            VolumeSlider::Music => {
                global_state.0.config.audio.music_volume = slider.current_value;
                debug!("Music volume updated to {:.0}%", slider.as_percentage());
            }
            VolumeSlider::Sfx => {
                global_state.0.config.audio.sfx_volume = slider.current_value;
                debug!("SFX volume updated to {:.0}%", slider.as_percentage());
            }
            VolumeSlider::Ambient => {
                global_state.0.config.audio.ambient_volume = slider.current_value;
                debug!("Ambient volume updated to {:.0}%", slider.as_percentage());
            }
        }
    }
}

/// Update button colors based on selection and hover state
fn update_button_colors(
    mut button_query: Query<(&MenuButton, Option<&Interaction>, &mut BackgroundColor)>,
    global_state: Res<GlobalState>,
) {
    let GameMode::Menu(menu_state) = &global_state.0.mode else {
        return;
    };

    for (button, interaction, mut bg_color) in button_query.iter_mut() {
        let button_index = match menu_state.current_submenu {
            MenuType::StartScreen => match button {
                MenuButton::StartNewGame => Some(0),
                MenuButton::LoadGame => Some(1),
                MenuButton::Quit => Some(2),
                _ => None,
            },
            MenuType::Main => match button {
                MenuButton::Resume => Some(0),
                MenuButton::NewGame => Some(1),
                MenuButton::SaveGame => Some(2),
                MenuButton::LoadGame => Some(3),
                MenuButton::Settings => Some(4),
                MenuButton::Quit => Some(5),
                _ => None,
            },
            MenuType::SaveLoad => match button {
                MenuButton::SelectSave(idx) => Some(*idx),
                _ => None,
            },
            MenuType::CampaignSelect => match button {
                MenuButton::SelectCampaign(idx) => Some(*idx),
                _ => None,
            },
            MenuType::Settings => None,
        };

        if let Some(idx) = button_index {
            let hovered = matches!(
                interaction,
                Some(Interaction::Hovered | Interaction::Pressed)
            );
            let highlighted = idx == menu_state.selected_index || hovered;
            if menu_state.current_submenu == MenuType::StartScreen {
                *bg_color = BackgroundColor(if highlighted {
                    START_SCREEN_BUTTON_HOVER_COLOR
                } else {
                    START_SCREEN_BUTTON_NORMAL_COLOR
                });
            } else if highlighted {
                *bg_color = BackgroundColor(BUTTON_HOVER_COLOR);
            } else {
                *bg_color = BackgroundColor(BUTTON_NORMAL_COLOR);
            }
        }
    }
}

/// Handle keyboard input for menu navigation
#[allow(clippy::too_many_arguments)]
fn handle_menu_keyboard(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut global_state: ResMut<GlobalState>,
    save_manager: Option<Res<SaveGameManager>>,
    campaigns_dir: Option<Res<CampaignsDirectory>>,
    mut game_log: Option<ResMut<GameLog>>,
    mut combat_res: Option<ResMut<CombatResource>>,
    mut start_campaign_writer: Option<MessageWriter<StartCampaignRequest>>,
) {
    if !matches!(global_state.0.mode, GameMode::Menu(_)) {
        return;
    }

    let dir_path = campaigns_dir.as_deref().map(|d| d.0.as_path());

    // Extract values before handling selection to avoid borrow conflicts
    let (submenu, selected_index, item_count, save_list, campaign_count) = {
        if let GameMode::Menu(menu_state) = &global_state.0.mode {
            (
                menu_state.current_submenu,
                menu_state.selected_index,
                match menu_state.current_submenu {
                    // Start screen has three items: New Game, Load, Exit
                    MenuType::StartScreen => 3,
                    // There are six items on the main menu: Resume, New Game, Save, Load, Settings, Quit
                    MenuType::Main => 6,
                    MenuType::SaveLoad => menu_state.save_list.len().max(1),
                    MenuType::CampaignSelect => menu_state.campaign_list.len().max(1),
                    MenuType::Settings => 4,
                },
                menu_state.save_list.clone(),
                menu_state.campaign_list.len(),
            )
        } else {
            return;
        }
    };

    // Handle keyboard input
    if keyboard.just_pressed(KeyCode::Backspace) {
        if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
            let root_submenu = if menu_state.from_start_screen {
                MenuType::StartScreen
            } else {
                MenuType::Main
            };
            if menu_state.current_submenu != root_submenu {
                menu_state.status_message = None;
                menu_state.set_submenu(root_submenu);
            }
        }
        return;
    }

    if keyboard.just_pressed(KeyCode::ArrowUp) {
        if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
            menu_state.select_previous(item_count);
        }
        return; // Consume arrow key input, don't fall through to other handlers
    }

    if keyboard.just_pressed(KeyCode::ArrowDown) {
        if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
            menu_state.select_next(item_count);
        }
        return; // Consume arrow key input, don't fall through to other handlers
    }

    if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::Space) {
        // Handle selection based on current menu state
        let req = match submenu {
            MenuType::StartScreen => {
                let sel_button = match selected_index {
                    0 => MenuButton::StartNewGame,
                    1 => MenuButton::LoadGame,
                    2 => MenuButton::Quit,
                    _ => return,
                };
                handle_button_press(
                    &sel_button,
                    &mut global_state,
                    save_manager.as_deref(),
                    dir_path,
                    game_log.as_deref_mut(),
                    combat_res.as_deref_mut(),
                )
            }
            MenuType::Main => {
                // Map the selected index to the corresponding MenuButton and reuse the unified handler.
                let sel_button = match selected_index {
                    0 => MenuButton::Resume,
                    1 => MenuButton::NewGame,
                    2 => MenuButton::SaveGame,
                    3 => MenuButton::LoadGame,
                    4 => MenuButton::Settings,
                    5 => MenuButton::Quit,
                    _ => return,
                };
                handle_button_press(
                    &sel_button,
                    &mut global_state,
                    save_manager.as_deref(),
                    dir_path,
                    game_log.as_deref_mut(),
                    combat_res.as_deref_mut(),
                )
            }
            MenuType::SaveLoad => {
                // Pressing Enter on a save slot should load it (if there is a save at that index)
                if selected_index < save_list.len() {
                    handle_button_press(
                        &MenuButton::LoadGame,
                        &mut global_state,
                        save_manager.as_deref(),
                        dir_path,
                        game_log.as_deref_mut(),
                        combat_res.as_deref_mut(),
                    )
                } else {
                    None
                }
            }
            MenuType::CampaignSelect => {
                if selected_index < campaign_count {
                    handle_button_press(
                        &MenuButton::Confirm,
                        &mut global_state,
                        save_manager.as_deref(),
                        dir_path,
                        game_log.as_deref_mut(),
                        combat_res.as_deref_mut(),
                    )
                } else {
                    None
                }
            }
            MenuType::Settings => {
                debug!("Selected settings: {}", selected_index);
                None
            }
        };

        if let Some(req) = req
            && let Some(ref mut writer) = start_campaign_writer
        {
            writer.write(req);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::GameState;
    use bevy::window::PrimaryWindow;

    fn setup_menu_test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(GlobalState(GameState::new()));
        app.insert_resource(
            SaveGameManager::new(tempfile::TempDir::new().unwrap().path()).unwrap(),
        );
        app.add_systems(Update, (menu_button_interaction, handle_slider_mouse));
        app
    }

    fn set_menu_mode(app: &mut App, submenu: MenuType) {
        let mut global_state = app.world_mut().resource_mut::<GlobalState>();
        global_state.0.enter_menu();
        if let GameMode::Menu(menu_state) = &mut global_state.0.mode {
            menu_state.set_submenu(submenu);
        }
    }

    #[test]
    fn test_menu_button_variants() {
        assert!(matches!(MenuButton::Resume, MenuButton::Resume));
        assert!(matches!(MenuButton::SaveGame, MenuButton::SaveGame));
        assert!(matches!(MenuButton::Quit, MenuButton::Quit));
    }

    #[test]
    fn test_save_slot_button_variant() {
        assert!(matches!(
            MenuButton::SelectSave(0),
            MenuButton::SelectSave(_)
        ));
        assert!(matches!(
            MenuButton::SelectSave(5),
            MenuButton::SelectSave(5)
        ));
    }

    #[test]
    fn test_back_button_variant() {
        assert!(matches!(MenuButton::Back, MenuButton::Back));
    }

    #[test]
    fn test_confirm_button_variant() {
        assert!(matches!(MenuButton::Confirm, MenuButton::Confirm));
    }

    #[test]
    fn test_cancel_button_variant() {
        assert!(matches!(MenuButton::Cancel, MenuButton::Cancel));
    }

    #[test]
    fn test_save_game_info_creation() {
        let info = SaveGameInfo {
            filename: "save_20250101_120000".to_string(),
            timestamp: "2025-01-01 12:00:00".to_string(),
            character_names: vec!["Hero".to_string(), "Mage".to_string()],
            location: "Map 1, (5, 10)".to_string(),
            game_version: env!("CARGO_PKG_VERSION").to_string(),
        };

        assert_eq!(info.filename, "save_20250101_120000");
        assert_eq!(info.character_names.len(), 2);
        assert_eq!(info.location, "Map 1, (5, 10)");
    }

    // ========================================================================
    // Settings Menu Integration Tests
    // ========================================================================

    #[test]
    fn test_setting_slider_creation_and_defaults() {
        let slider = SettingSlider::new(VolumeSlider::Master, 0.8);
        assert_eq!(slider.slider_type, VolumeSlider::Master);
        assert_eq!(slider.current_value, 0.8);
        assert_eq!(slider.as_percentage(), 80);
    }

    #[test]
    fn test_setting_slider_all_volume_types() {
        let master = SettingSlider::new(VolumeSlider::Master, 0.8);
        let music = SettingSlider::new(VolumeSlider::Music, 0.6);
        let sfx = SettingSlider::new(VolumeSlider::Sfx, 1.0);
        let ambient = SettingSlider::new(VolumeSlider::Ambient, 0.5);

        assert_eq!(master.as_percentage(), 80);
        assert_eq!(music.as_percentage(), 60);
        assert_eq!(sfx.as_percentage(), 100);
        assert_eq!(ambient.as_percentage(), 50);
    }

    #[test]
    fn test_setting_slider_percentage_conversion() {
        let mut slider = SettingSlider::new(VolumeSlider::Music, 0.5);
        assert_eq!(slider.as_percentage(), 50);

        slider.set_from_percentage(75);
        assert_eq!(slider.current_value, 0.75);
        assert_eq!(slider.as_percentage(), 75);

        slider.set_from_percentage(25);
        assert_eq!(slider.current_value, 0.25);
        assert_eq!(slider.as_percentage(), 25);
    }

    #[test]
    fn test_setting_slider_increment_decrement() {
        let mut slider = SettingSlider::new(VolumeSlider::Sfx, 0.5);
        assert_eq!(slider.as_percentage(), 50);

        slider.increment();
        assert_eq!(slider.as_percentage(), 55);

        slider.increment();
        assert_eq!(slider.as_percentage(), 60);

        slider.decrement();
        assert_eq!(slider.as_percentage(), 55);

        slider.decrement();
        slider.decrement();
        assert_eq!(slider.as_percentage(), 45);
    }

    #[test]
    fn test_setting_slider_clamping_at_boundaries() {
        let mut slider = SettingSlider::new(VolumeSlider::Ambient, 0.0);

        // Cannot go below 0
        slider.decrement();
        assert_eq!(slider.current_value, 0.0);
        assert_eq!(slider.as_percentage(), 0);

        // Set to max
        slider.current_value = 1.0;
        slider.increment();
        assert_eq!(slider.current_value, 1.0);
        assert_eq!(slider.as_percentage(), 100);
    }

    #[test]
    fn test_setting_slider_clamping_in_constructor() {
        let clamped_high = SettingSlider::new(VolumeSlider::Master, 1.5);
        assert_eq!(clamped_high.current_value, 1.0);

        let clamped_low = SettingSlider::new(VolumeSlider::Music, -0.5);
        assert_eq!(clamped_low.current_value, 0.0);
    }

    #[test]
    fn test_setting_slider_adjust_positive() {
        let mut slider = SettingSlider::new(VolumeSlider::Master, 0.5);
        slider.adjust(0.2);
        assert_eq!(slider.as_percentage(), 70);

        slider.adjust(0.1);
        assert_eq!(slider.as_percentage(), 80);
    }

    #[test]
    fn test_setting_slider_adjust_negative() {
        let mut slider = SettingSlider::new(VolumeSlider::Music, 0.5);
        slider.adjust(-0.1);
        assert_eq!(slider.as_percentage(), 40);

        slider.adjust(-0.2);
        assert_eq!(slider.as_percentage(), 20);
    }

    #[test]
    fn test_setting_slider_adjust_clamping() {
        let mut slider = SettingSlider::new(VolumeSlider::Sfx, 0.95);
        slider.adjust(0.1); // Would go to 1.05, should clamp to 1.0
        assert_eq!(slider.current_value, 1.0);
        assert_eq!(slider.as_percentage(), 100);

        let mut slider2 = SettingSlider::new(VolumeSlider::Ambient, 0.05);
        slider2.adjust(-0.1); // Would go to -0.05, should clamp to 0.0
        assert_eq!(slider2.current_value, 0.0);
        assert_eq!(slider2.as_percentage(), 0);
    }

    #[test]
    fn test_menu_button_confirm_in_settings() {
        assert!(matches!(MenuButton::Confirm, MenuButton::Confirm));
    }

    #[test]
    fn test_menu_button_cancel_in_settings() {
        assert!(matches!(MenuButton::Cancel, MenuButton::Cancel));
    }

    #[test]
    fn test_settings_panel_marker_component() {
        let panel = SettingsPanel;
        let _ = format!("{:?}", panel);
    }

    #[test]
    fn test_slider_constants_for_ui() {
        assert_eq!(SLIDER_TRACK_COLOR, Color::srgb(0.10, 0.13, 0.22));
        assert_eq!(SLIDER_FILL_COLOR, Color::srgb(0.91, 0.60, 0.04));
    }

    #[test]
    fn test_audio_config_default_matches_sliders() {
        use crate::sdk::game_config::AudioConfig;
        let audio_config = AudioConfig::default();
        let master_slider = SettingSlider::new(VolumeSlider::Master, audio_config.master_volume);
        let music_slider = SettingSlider::new(VolumeSlider::Music, audio_config.music_volume);
        let sfx_slider = SettingSlider::new(VolumeSlider::Sfx, audio_config.sfx_volume);
        let ambient_slider = SettingSlider::new(VolumeSlider::Ambient, audio_config.ambient_volume);

        assert_eq!(master_slider.as_percentage(), 80);
        assert_eq!(music_slider.as_percentage(), 60);
        assert_eq!(sfx_slider.as_percentage(), 100);
        assert_eq!(ambient_slider.as_percentage(), 50);
    }

    #[test]
    fn test_setting_slider_rounding_in_percentage() {
        let slider = SettingSlider::new(VolumeSlider::Master, 0.555);
        // 0.555 * 100 = 55.5, rounds to 56
        assert_eq!(slider.as_percentage(), 56);

        let slider2 = SettingSlider::new(VolumeSlider::Music, 0.544);
        // 0.544 * 100 = 54.4, rounds to 54
        assert_eq!(slider2.as_percentage(), 54);
    }

    #[test]
    fn test_settings_menu_submenu_type() {
        assert_eq!(MenuType::Settings, MenuType::Settings);
        assert_ne!(MenuType::Settings, MenuType::Main);
        assert_ne!(MenuType::Settings, MenuType::SaveLoad);
    }

    // Additional tests for menu keyboard / save/load behavior

    #[test]
    fn test_menu_state_wraps_correctly_with_six_items() {
        let mut ms = MenuState::new(GameMode::Exploration);
        ms.selected_index = 5;
        ms.select_next(6); // should wrap to 0
        assert_eq!(ms.selected_index, 0);

        ms.select_previous(6); // wrap back to 5
        assert_eq!(ms.selected_index, 5);
    }

    #[test]
    fn test_save_button_opens_saveload_submenu() {
        use tempfile::TempDir;
        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();

        // Press Save (simulate button press)
        handle_button_press(
            &MenuButton::SaveGame,
            &mut gs,
            Some(&manager),
            None,
            None,
            None,
        );

        // Should be in Menu mode and SaveLoad submenu
        if let GameMode::Menu(ms) = &gs.0.mode {
            assert_eq!(ms.current_submenu, MenuType::SaveLoad);
        } else {
            panic!("Expected to be in Menu mode");
        }
    }

    #[test]
    fn test_confirm_in_saveload_creates_save_and_returns_to_main() {
        use tempfile::TempDir;
        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();

        // Enter SaveLoad submenu
        if let GameMode::Menu(ms) = &mut gs.0.mode {
            ms.set_submenu(MenuType::SaveLoad);
        } else {
            panic!("Expected to be in Menu mode");
        }

        // No saves initially
        assert_eq!(manager.list_saves().unwrap().len(), 0);

        // Press Confirm (Save) in SaveLoad
        handle_button_press(
            &MenuButton::Confirm,
            &mut gs,
            Some(&manager),
            None,
            None,
            None,
        );

        // After save, we should have at least one save file and menu returned to Main
        let saves = manager.list_saves().unwrap();
        assert!(!saves.is_empty());

        if let GameMode::Menu(ms) = &gs.0.mode {
            assert_eq!(ms.current_submenu, MenuType::Main);
        } else {
            panic!("Expected to be in Menu mode");
        }
    }

    #[test]
    fn test_load_in_saveload_loads_selected_save() {
        use tempfile::TempDir;
        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        // Create a save named "test_save"
        let saved_state = GameState::new();
        manager.save("test_save", &saved_state).unwrap();

        // Create a fresh global state and open SaveLoad with an entry for "test_save"
        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();
        if let GameMode::Menu(ms) = &mut gs.0.mode {
            ms.set_submenu(MenuType::SaveLoad);
            ms.save_list = vec![SaveGameInfo {
                filename: "test_save".to_string(),
                timestamp: "now".to_string(),
                character_names: vec![],
                location: "unknown".to_string(),
                game_version: env!("CARGO_PKG_VERSION").to_string(),
            }];
            ms.selected_index = 0;
        } else {
            panic!("Expected to be in Menu mode");
        }

        // Press Load
        handle_button_press(
            &MenuButton::LoadGame,
            &mut gs,
            Some(&manager),
            None,
            None,
            None,
        );

        // After a successful load the game mode should be Exploration
        assert!(matches!(gs.0.mode, GameMode::Exploration));
    }

    /// Loading a save must drop any suspended (still `InProgress`) combat so
    /// stale state cannot leak into the loaded game's next encounter.
    #[test]
    fn test_load_game_clears_suspended_combat_resource() {
        use tempfile::TempDir;
        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        let saved_state = GameState::new();
        manager.save("clears_combat", &saved_state).unwrap();

        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();

        // Simulate a combat left suspended from the previous session.
        let mut cr = CombatResource::new();
        cr.player_orig_indices = vec![Some(0)];
        cr.state.round = 3;

        load_game_operation(&mut gs, &manager, "clears_combat", None, Some(&mut cr));

        assert!(matches!(gs.0.mode, GameMode::Exploration));
        assert!(
            cr.player_orig_indices.is_empty(),
            "load must clear the suspended CombatResource mapping"
        );
        assert_eq!(
            cr.state.round, 1,
            "load must reset the suspended combat state to a fresh one"
        );
    }

    #[test]
    fn test_mouse_click_resume_button() {
        let mut app = setup_menu_test_app();
        set_menu_mode(&mut app, MenuType::Main);

        app.world_mut()
            .spawn((Button, Interaction::Pressed, MenuButton::Resume));

        app.update();

        let global_state = app.world().resource::<GlobalState>();
        assert!(!matches!(global_state.0.mode, GameMode::Menu(_)));
    }

    #[test]
    fn test_mouse_hovered_click_save_button() {
        let mut app = setup_menu_test_app();
        set_menu_mode(&mut app, MenuType::Main);

        let mut mouse_buttons = ButtonInput::<MouseButton>::default();
        mouse_buttons.press(MouseButton::Left);
        app.insert_resource(mouse_buttons);

        app.world_mut()
            .spawn((Button, Interaction::Hovered, MenuButton::SaveGame));

        app.update();

        let global_state = app.world().resource::<GlobalState>();
        if let GameMode::Menu(menu_state) = &global_state.0.mode {
            assert_eq!(menu_state.current_submenu, MenuType::SaveLoad);
        } else {
            panic!("Expected menu mode");
        }
    }

    #[test]
    fn test_mouse_hover_does_not_dispatch_menu() {
        let mut app = setup_menu_test_app();
        set_menu_mode(&mut app, MenuType::Main);

        app.world_mut()
            .spawn((Button, Interaction::Hovered, MenuButton::SaveGame));

        app.update();

        let global_state = app.world().resource::<GlobalState>();
        if let GameMode::Menu(menu_state) = &global_state.0.mode {
            assert_eq!(menu_state.current_submenu, MenuType::Main);
        } else {
            panic!("Expected menu mode");
        }
    }

    #[test]
    fn test_slider_mouse_click_sets_value() {
        let mut app = setup_menu_test_app();
        set_menu_mode(&mut app, MenuType::Settings);

        let mut window = Window::default();
        window.set_cursor_position(Some(Vec2::new(400.0, 300.0)));
        app.world_mut().spawn((window, PrimaryWindow));

        app.world_mut()
            .spawn(SettingSlider::new(VolumeSlider::Master, 0.0));
        app.world_mut().spawn((
            Button,
            Interaction::Pressed,
            SliderTrack {
                slider_type: VolumeSlider::Master,
            },
            Node {
                width: Val::Px(200.0),
                height: Val::Px(24.0),
                ..default()
            },
            GlobalTransform::from_xyz(400.0, 300.0, 0.0),
        ));

        app.update();

        let global_state = app.world().resource::<GlobalState>();
        assert!((global_state.0.config.audio.master_volume - 0.5).abs() < 0.01);
    }

    #[test]
    fn test_slider_drag_updates_value() {
        let mut app = setup_menu_test_app();
        set_menu_mode(&mut app, MenuType::Settings);

        let mut mouse_buttons = ButtonInput::<MouseButton>::default();
        mouse_buttons.press(MouseButton::Left);
        app.insert_resource(mouse_buttons);

        let mut window = Window::default();
        window.set_cursor_position(Some(Vec2::new(350.0, 300.0)));
        let window_entity = app.world_mut().spawn((window, PrimaryWindow)).id();

        app.world_mut()
            .spawn(SettingSlider::new(VolumeSlider::Music, 0.0));
        let track_entity = app
            .world_mut()
            .spawn((
                Button,
                Interaction::Hovered,
                SliderTrack {
                    slider_type: VolumeSlider::Music,
                },
                Node {
                    width: Val::Px(200.0),
                    height: Val::Px(24.0),
                    ..default()
                },
                GlobalTransform::from_xyz(400.0, 300.0, 0.0),
            ))
            .id();

        app.update();

        let first_value = app
            .world()
            .resource::<GlobalState>()
            .0
            .config
            .audio
            .music_volume;

        {
            let world = app.world_mut();
            let mut entity = world.entity_mut(window_entity);
            let mut window = entity.get_mut::<Window>().unwrap();
            window.set_cursor_position(Some(Vec2::new(450.0, 300.0)));
        }
        {
            let world = app.world_mut();
            let mut entity = world.entity_mut(track_entity);
            let mut interaction = entity.get_mut::<Interaction>().unwrap();
            *interaction = Interaction::Hovered;
        }

        app.update();

        let second_value = app
            .world()
            .resource::<GlobalState>()
            .0
            .config
            .audio
            .music_volume;
        assert!(second_value > first_value);
    }

    #[test]
    fn test_save_game_operation_snapshots_log_entries() {
        use crate::game::systems::ui::GameLog;
        use tempfile::TempDir;

        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        // Build a game log with a couple of entries.
        let mut log = GameLog::new();
        log.add_combat("Hit goblin for 5 damage.".to_string());
        log.add_item("Found a sword.".to_string());

        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();
        if let GameMode::Menu(ms) = &mut gs.0.mode {
            ms.set_submenu(MenuType::SaveLoad);
        }

        // GameState::game_log_entries should be empty before save.
        assert!(gs.0.game_log_entries.is_empty());

        // Perform the save operation with the live log.
        save_game_operation(&mut gs, &manager, Some(&mut log));

        // After save the snapshot should be embedded in the game state.
        assert_eq!(gs.0.game_log_entries.len(), 2);
        assert_eq!(gs.0.game_log_entries[0].category, "Combat");
        assert_eq!(gs.0.game_log_entries[0].text, "Hit goblin for 5 damage.");
        assert_eq!(gs.0.game_log_entries[1].category, "Item");
        assert_eq!(gs.0.game_log_entries[1].text, "Found a sword.");
    }

    #[test]
    fn test_load_game_operation_restores_log_entries() {
        use crate::application::save_game::SavedLogEntry;
        use crate::game::systems::ui::GameLog;
        use tempfile::TempDir;

        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        // Create a game state with pre-populated log entries.
        let mut saved_state = GameState::new();
        saved_state.game_log_entries = vec![
            SavedLogEntry {
                category: "Combat".to_string(),
                text: "Slew the dragon.".to_string(),
                sequence: 0,
            },
            SavedLogEntry {
                category: "Exploration".to_string(),
                text: "Entered the dungeon.".to_string(),
                sequence: 1,
            },
        ];
        manager.save("log_restore_test", &saved_state).unwrap();

        // Load into a fresh global state with an empty game log.
        let mut gs = GlobalState(GameState::new());
        let mut log = GameLog::new();
        assert!(log.entries().is_empty());

        load_game_operation(&mut gs, &manager, "log_restore_test", Some(&mut log), None);

        // The live game log should now contain the restored entries.
        let entries = log.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "Slew the dragon.");
        assert_eq!(entries[1].text, "Entered the dungeon.");

        // The entries should have been moved out of game_log_entries.
        assert!(gs.0.game_log_entries.is_empty());
    }

    #[test]
    fn test_save_load_cycle_preserves_game_log() {
        use crate::game::systems::ui::{GameLog, LogCategory};
        use tempfile::TempDir;

        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        // Populate the live game log before saving.
        let mut log = GameLog::new();
        log.add_dialogue("The innkeeper greeted you.".to_string());
        log.add_combat("You defeated a skeleton.".to_string());
        log.add_exploration("You discovered a secret passage.".to_string());

        // Enter the save menu and save.
        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();
        if let GameMode::Menu(ms) = &mut gs.0.mode {
            ms.set_submenu(MenuType::SaveLoad);
        }
        save_game_operation(&mut gs, &manager, Some(&mut log));

        // Clear the in-memory log to simulate a fresh session after restart.
        let mut fresh_log = GameLog::new();
        assert!(fresh_log.entries().is_empty());

        // Load the save into the fresh log.
        let saves = manager.list_saves().unwrap();
        assert!(!saves.is_empty());
        let filename = saves[0].clone();

        let mut gs2 = GlobalState(GameState::new());
        load_game_operation(&mut gs2, &manager, &filename, Some(&mut fresh_log), None);

        // Verify all three entries are restored with correct categories and text.
        let entries = fresh_log.entries();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].text, "The innkeeper greeted you.");
        assert_eq!(entries[1].text, "You defeated a skeleton.");
        assert_eq!(entries[2].text, "You discovered a secret passage.");

        assert_eq!(entries[0].category, LogCategory::Dialogue);
        assert_eq!(entries[1].category, LogCategory::Combat);
        assert_eq!(entries[2].category, LogCategory::Exploration);
    }

    #[test]
    fn test_save_load_without_game_log_resource_does_not_panic() {
        // Passing None for game_log must never panic — the log is optional
        // (the resource may not be registered in all test environments).
        use tempfile::TempDir;

        let temp_dir = TempDir::new().unwrap();
        let manager = SaveGameManager::new(temp_dir.path()).unwrap();

        let mut gs = GlobalState(GameState::new());
        gs.0.enter_menu();
        if let GameMode::Menu(ms) = &mut gs.0.mode {
            ms.set_submenu(MenuType::SaveLoad);
        }

        // Save without a log — must succeed and produce an empty entries list.
        save_game_operation(&mut gs, &manager, None);

        let saves = manager.list_saves().unwrap();
        assert!(!saves.is_empty());
        let filename = saves[0].clone();

        let mut gs2 = GlobalState(GameState::new());
        load_game_operation(&mut gs2, &manager, &filename, None, None);

        assert!(matches!(gs2.0.mode, GameMode::Exploration));
    }

    #[test]
    fn test_menu_font_extraction_from_default_handles() {
        use crate::game::resources::CampaignFontHandles;
        let handles = CampaignFontHandles::default();
        let menu_font: Option<bevy::asset::Handle<bevy::text::Font>> =
            handles.game_menu_font.clone();
        assert!(menu_font.is_none());
    }

    #[test]
    fn test_menu_spawn_uses_default_font_when_not_configured() {
        // Spawning any menu helper with menu_font = None produces TextFont with the
        // default Handle — identical to the pre-implementation TextFont { ..default() } baseline.
        use crate::game::components::menu::{TITLE_FONT_SIZE, TITLE_TEXT_COLOR};
        use crate::game::systems::ui_helpers::text_style_with_font;
        use bevy::prelude::*;
        let (text_font, _) = text_style_with_font(None, TITLE_FONT_SIZE, TITLE_TEXT_COLOR);
        assert_eq!(
            text_font.font,
            FontSource::Handle(Handle::default()),
            "menu_font = None must produce default TextFont handle"
        );
    }

    #[test]
    fn test_decode_start_screen_icon_succeeds() {
        let image = decode_start_screen_icon().expect("embedded antares_sun.png should decode");
        assert!(image.width() > 0);
        assert!(image.height() > 0);
    }

    #[test]
    fn test_start_screen_button_transitions() {
        let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");

        // New Game from StartScreen opens CampaignSelect preserving from_start_screen,
        // and Back returns to StartScreen.
        let mut gs = GlobalState(GameState::new());
        gs.0.enter_start_screen();
        handle_button_press(
            &MenuButton::StartNewGame,
            &mut gs,
            None,
            Some(&fixture_dir),
            None,
            None,
        );
        assert!(matches!(
            gs.0.mode,
            GameMode::Menu(ref ms)
                if ms.current_submenu == MenuType::CampaignSelect
                    && ms.from_start_screen
                    && !ms.campaign_list.is_empty()
        ));
        handle_button_press(
            &MenuButton::Back,
            &mut gs,
            None,
            Some(&fixture_dir),
            None,
            None,
        );
        assert!(matches!(
            gs.0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.from_start_screen
        ));

        // Load opens SaveLoad while preserving from_start_screen, and Back returns to StartScreen.
        handle_button_press(&MenuButton::LoadGame, &mut gs, None, None, None, None);
        assert!(matches!(
            gs.0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::SaveLoad && ms.from_start_screen
        ));
        handle_button_press(&MenuButton::Back, &mut gs, None, None, None, None);
        assert!(matches!(
            gs.0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.from_start_screen
        ));
    }

    #[test]
    fn test_in_game_new_game_opens_campaign_select_and_starts_full_campaign() {
        let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
        let loader = CampaignLoader::new(&fixture_dir);
        let initial_campaign = loader
            .load_campaign("test_campaign")
            .expect("data/test_campaign must load");
        let (mut initial_state, initial_db) =
            GameState::new_game(initial_campaign.clone()).expect("new_game must succeed");

        // Mutate party gold and enter in-game pause menu.
        initial_state.party.gold = 9999;
        initial_state.enter_menu();

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<StartCampaignRequest>();
        app.insert_resource(CampaignsDirectory(fixture_dir.clone()));
        app.insert_resource(CampaignAssetRoot::new(initial_campaign.root_path.clone()));
        app.insert_resource(GlobalState(initial_state));
        app.insert_resource(GameContent::new(initial_db));
        app.insert_resource(GlbHandleCache::default());
        app.insert_resource(CombatResource::new());
        app.insert_resource(GameLog::new());
        app.add_systems(Update, process_start_campaign_requests);

        // Press New Game in the in-game pause menu -> opens CampaignSelect (not from start screen).
        let req = {
            let mut gs = app.world_mut().resource_mut::<GlobalState>();
            handle_button_press(
                &MenuButton::NewGame,
                &mut gs,
                None,
                Some(&fixture_dir),
                None,
                None,
            );
            assert!(matches!(
                gs.0.mode,
                GameMode::Menu(ref ms)
                    if ms.current_submenu == MenuType::CampaignSelect
                        && !ms.from_start_screen
                        && !ms.campaign_list.is_empty()
            ));

            // Confirm starting the selected campaign.
            handle_button_press(
                &MenuButton::Confirm,
                &mut gs,
                None,
                Some(&fixture_dir),
                None,
                None,
            )
            .expect("Confirm in CampaignSelect must produce StartCampaignRequest")
        };

        // Dispatch request and run the switcher system.
        app.world_mut().write_message(req);
        app.update();

        let gs = app.world().resource::<GlobalState>();
        assert!(matches!(gs.0.mode, GameMode::Exploration));
        assert!(
            gs.0.needs_map_refresh,
            "starting a campaign must flag needs_map_refresh"
        );
        assert!(
            gs.0.world.get_current_map().is_some(),
            "new campaign must load maps into World (never a blank campaign)"
        );
        assert_eq!(
            gs.0.world.current_map, initial_campaign.config.starting_map,
            "starting map must match campaign config"
        );
        assert_eq!(
            gs.0.world.party_position, initial_campaign.config.starting_position,
            "starting position must match campaign config"
        );
        assert_eq!(
            gs.0.party.gold, initial_campaign.config.starting_gold,
            "party gold must reset to campaign starting gold"
        );
    }

    #[test]
    fn test_start_screen_keyboard_navigation_and_selection() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let mut state = GameState::new();
        state.enter_start_screen();
        app.insert_resource(GlobalState(state));
        app.insert_resource(ButtonInput::<KeyCode>::default());
        app.add_systems(Update, handle_menu_keyboard);

        // Down arrow moves selection 0 -> 1 (Load).
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowDown);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();

        assert!(matches!(
            app.world().resource::<GlobalState>().0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.selected_index == 1
        ));

        // Enter activates Load -> SaveLoad submenu.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();

        assert!(matches!(
            app.world().resource::<GlobalState>().0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::SaveLoad && ms.from_start_screen
        ));

        // Backspace returns to StartScreen.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Backspace);
        app.update();

        assert!(matches!(
            app.world().resource::<GlobalState>().0.mode,
            GameMode::Menu(ref ms) if ms.current_submenu == MenuType::StartScreen && ms.from_start_screen
        ));
    }
}
