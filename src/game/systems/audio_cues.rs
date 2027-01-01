// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Exploration and interface audio cues.
//!
//! Watches game state and messages and turns them into sounds, so gameplay
//! systems do not need to know about audio. A cue plays only when the campaign
//! maps its ID in `data/audio.ron` or `audio.ron`.
//!
//! Area music and looping ambience are chosen per map by the optional
//! `data/audio_scenes.ron` file:
//!
//! ```text
//! (
//!     maps: {
//!         1: (music: Some("meadow_theme"), ambience: Some("meadow_wind")),
//!     },
//! )
//! ```
//!
//! Maps without a `music` entry use `exploration_theme` when it is mapped.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use bevy::audio::Volume;
use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;
use serde::Deserialize;

use crate::application::GameMode;
use crate::domain::types::{MapId, Position};
use crate::domain::world::{MapEvent, WallType};
use crate::game::components::furniture::DoorState;
use crate::game::resources::GlobalState;
use crate::game::systems::audio::{
    AudioManifestResource, AudioMapResource, AudioPaths, AudioSettings, CurrentMusicTrack,
    PlayMusic, PlaySfx, resolve_audio_path,
};
use crate::game::systems::events::MapEventTriggered;
use crate::game::systems::item_world_events::ItemPickedUpEvent;

/// Campaign-relative path of the per-map music and ambience file.
const AUDIO_SCENES_PATH: &str = "data/audio_scenes.ron";
const DEFAULT_MUSIC_ID: &str = "exploration_theme";
/// Minimum seconds between two "blocked" sounds while a movement key is held.
const BLOCKED_REPEAT_SECONDS: f32 = 0.5;

/// Written when the party tries to step and cannot.
#[derive(Message, Clone, Copy, Debug)]
pub struct MovementBlocked;

/// Music and ambience for one map.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct MapAudio {
    /// Music track ID.
    #[serde(default)]
    pub music: Option<String>,
    /// Looping ambience sound ID.
    #[serde(default)]
    pub ambience: Option<String>,
}

/// Contents of `data/audio_scenes.ron`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::audio_cues::AudioScenes;
///
/// let scenes: AudioScenes =
///     ron::from_str(r#"(maps: { 1: (music: Some("meadow_theme")) })"#).unwrap();
/// assert!(scenes.maps[&1].ambience.is_none());
/// ```
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct AudioScenes {
    /// Audio for each map.
    #[serde(default)]
    pub maps: BTreeMap<MapId, MapAudio>,
}

/// The parts of the game state that cues are derived from.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    map: MapId,
    position: Position,
    door_ahead: Option<Position>,
    exploring: bool,
    in_combat: bool,
    in_container: bool,
    /// Screen and focused character, on screens that have one.
    focus: Option<(u8, usize)>,
}

impl Snapshot {
    fn capture(state: &crate::application::GameState) -> Self {
        let map = state.world.get_current_map();
        let is_door = |p: &Position| {
            map.and_then(|m| m.get_tile(*p))
                .is_some_and(|t| t.wall_type == WallType::Door)
        };
        let focus = match &state.mode {
            GameMode::CharacterSheet(s) => Some((0, s.focused_index)),
            GameMode::SpellBook(s) => Some((1, s.character_index)),
            GameMode::ContainerInventory(s) => Some((2, s.active_character_index)),
            GameMode::MerchantInventory(s) => Some((3, s.active_character_index)),
            GameMode::Inventory(s) => Some((4, s.focused_index)),
            _ => None,
        };

        Self {
            map: state.world.current_map,
            position: state.world.party_position,
            door_ahead: Some(state.world.position_ahead()).filter(is_door),
            exploring: matches!(state.mode, GameMode::Exploration),
            in_combat: matches!(state.mode, GameMode::Combat(_)),
            in_container: matches!(state.mode, GameMode::ContainerInventory(_)),
            focus,
        }
    }
}

/// Returns the sound IDs for the change from `before` to `after`.
///
/// `door_still_there` reports whether the door seen ahead last frame remains.
fn state_cues(before: &Snapshot, after: &Snapshot, door_still_there: bool) -> Vec<&'static str> {
    let mut cues = Vec::new();
    let same_map = before.map == after.map;
    let step =
        before.position.x.abs_diff(after.position.x) + before.position.y.abs_diff(after.position.y);

    if same_map && step == 1 {
        cues.push("footstep");
    }
    if same_map && before.door_ahead.is_some() && !door_still_there {
        cues.push("interact_door");
    }
    if !before.in_combat && after.in_combat {
        cues.push("interact_monster");
    }
    if !before.in_container && after.in_container {
        cues.push("interact_container");
    }
    if let (Some((screen_a, who_a)), Some((screen_b, who_b))) = (before.focus, after.focus)
        && screen_a == screen_b
        && who_a != who_b
    {
        cues.push("lead_switch");
    }
    cues
}

/// Returns the sound ID for an interaction event, if it has one.
fn event_cue(event: &MapEvent) -> Option<&'static str> {
    match event {
        MapEvent::NpcDialogue { .. } | MapEvent::RecruitableCharacter { .. } => {
            Some("interact_npc")
        }
        MapEvent::Treasure { .. } => Some("interact_container"),
        _ => None,
    }
}

/// Sends `sfx_id` only if the campaign maps it.
fn play_if_mapped(
    sfx_id: &str,
    map: &AudioMapResource,
    manifest: &AudioManifestResource,
    writer: &mut MessageWriter<PlaySfx>,
) {
    let mapped = map.0.as_ref().and_then(|m| m.resolve_sfx(sfx_id)).is_some()
        || manifest
            .0
            .as_ref()
            .and_then(|m| m.resolve_sfx(sfx_id))
            .is_some();
    if mapped {
        writer.write(PlaySfx {
            sfx_id: sfx_id.to_string(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn play_state_cues(
    global_state: Res<GlobalState>,
    map: Res<AudioMapResource>,
    manifest: Res<AudioManifestResource>,
    time: Res<Time>,
    mut last_blocked: Local<Option<f32>>,
    mut previous: Local<Option<Snapshot>>,
    mut doors: Local<HashMap<Entity, bool>>,
    door_query: Query<(Entity, &DoorState), Changed<DoorState>>,
    mut events: MessageReader<MapEventTriggered>,
    mut pickups: MessageReader<ItemPickedUpEvent>,
    mut blocked: MessageReader<MovementBlocked>,
    mut writer: MessageWriter<PlaySfx>,
) {
    let now = Snapshot::capture(&global_state.0);
    let mut cues = Vec::new();

    if let Some(before) = previous.as_ref() {
        let door_still_there = before.door_ahead.is_some_and(|p| {
            global_state
                .0
                .world
                .get_current_map()
                .and_then(|m| m.get_tile(p))
                .is_some_and(|t| t.wall_type == WallType::Door)
        });
        cues = state_cues(before, &now, door_still_there);
    }
    *previous = Some(now);

    // Furniture doors: a newly spawned door is recorded silently.
    for (entity, door) in &door_query {
        if doors
            .insert(entity, door.is_open)
            .is_some_and(|was_open| was_open != door.is_open)
        {
            cues.push("interact_door");
        }
    }
    cues.extend(events.read().filter_map(|e| event_cue(&e.event)));
    if pickups.read().count() > 0 {
        cues.push("interact_item");
    }
    let now_seconds = time.elapsed_secs();
    if blocked.read().count() > 0
        && last_blocked.is_none_or(|last| now_seconds - last >= BLOCKED_REPEAT_SECONDS)
    {
        *last_blocked = Some(now_seconds);
        cues.push("blocked");
    }

    for cue in cues {
        play_if_mapped(cue, &map, &manifest, &mut writer);
    }
}

fn play_ui_click(
    buttons: Query<&Interaction, (Changed<Interaction>, With<Button>)>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    egui: Option<Res<EguiWantsInput>>,
    map: Res<AudioMapResource>,
    manifest: Res<AudioManifestResource>,
    mut writer: MessageWriter<PlaySfx>,
) {
    let bevy_click = buttons.iter().any(|i| *i == Interaction::Pressed);
    let egui_click = egui.is_some_and(|e| e.wants_any_pointer_input())
        && mouse.is_some_and(|m| m.just_pressed(MouseButton::Left));
    if bevy_click || egui_click {
        play_if_mapped("ui_click", &map, &manifest, &mut writer);
    }
}

/// Reads the scenes file; a missing file gives no scenes.
fn load_scenes(campaign_root: &std::path::Path) -> AudioScenes {
    let path = campaign_root.join(AUDIO_SCENES_PATH);
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return AudioScenes::default();
    };
    ron::from_str(&contents).unwrap_or_else(|error| {
        warn!("could not parse {}: {}", path.display(), error);
        AudioScenes::default()
    })
}

/// The playing ambience loop and its sound ID.
#[derive(Default)]
struct Ambience(Option<(String, Entity)>);

#[allow(clippy::too_many_arguments)]
fn update_area_audio(
    mut commands: Commands,
    global_state: Res<GlobalState>,
    settings: Res<AudioSettings>,
    paths: Res<AudioPaths>,
    map: Res<AudioMapResource>,
    current_music: Res<CurrentMusicTrack>,
    asset_server: Option<Res<AssetServer>>,
    mut scenes: Local<Option<(PathBuf, AudioScenes)>>,
    mut ambience: Local<Ambience>,
    mut music: MessageWriter<PlayMusic>,
) {
    let state = &global_state.0;
    let Some(campaign) = state.campaign.as_ref() else {
        return;
    };
    if scenes
        .as_ref()
        .is_none_or(|(root, _)| *root != campaign.root_path)
    {
        *scenes = Some((campaign.root_path.clone(), load_scenes(&campaign.root_path)));
    }
    let scene = scenes
        .as_ref()
        .and_then(|(_, s)| s.maps.get(&state.world.current_map));

    // Music changes only while exploring, so combat music is left alone.
    if settings.enabled && matches!(state.mode, GameMode::Exploration) {
        let track = scene
            .and_then(|s| s.music.as_deref())
            .unwrap_or(DEFAULT_MUSIC_ID);
        let mapped = map
            .0
            .as_ref()
            .and_then(|m| m.resolve_music(track))
            .is_some();
        if mapped && current_music.track_id.as_deref() != Some(track) {
            music.write(PlayMusic {
                track_id: track.to_string(),
                looped: true,
            });
        }
    }

    // Ambience keeps playing under overlays but not in combat or menus.
    let silenced = !settings.enabled
        || matches!(
            state.mode,
            GameMode::Combat(_) | GameMode::Menu(_) | GameMode::GameOver
        );
    let wanted = scene
        .and_then(|s| s.ambience.as_deref())
        .filter(|_| !silenced);

    if ambience.0.as_ref().map(|(id, _)| id.as_str()) == wanted {
        return;
    }
    if let Some((_, entity)) = ambience.0.take() {
        commands.entity(entity).despawn();
    }
    let (Some(id), Some(server)) = (wanted, asset_server) else {
        return;
    };
    let Some(file) = map.0.as_ref().and_then(|m| m.resolve_sfx(id)) else {
        return;
    };
    let handle: Handle<AudioSource> = server.load(resolve_audio_path(&paths.audio_dir, file, None));
    let playback =
        PlaybackSettings::LOOP.with_volume(Volume::Linear(settings.effective_ambient_volume()));
    let entity = commands.spawn((AudioPlayer(handle), playback)).id();
    ambience.0 = Some((id.to_string(), entity));
}

/// Plays exploration, interaction, interface and area audio.
///
/// Add after [`crate::game::systems::audio::AudioPlugin`].
pub struct AudioCuesPlugin;

impl Plugin for AudioCuesPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<MovementBlocked>()
            .add_message::<MapEventTriggered>()
            .add_message::<ItemPickedUpEvent>()
            .add_systems(Update, (play_state_cues, play_ui_click, update_area_audio));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            map: 1,
            position: Position::new(5, 5),
            door_ahead: None,
            exploring: true,
            in_combat: false,
            in_container: false,
            focus: None,
        }
    }

    #[test]
    fn test_state_cues_for_state_changes_returns_expected() {
        let before = snapshot();
        let door = Snapshot {
            door_ahead: Some(Position::new(5, 4)),
            ..snapshot()
        };
        let sheet = Snapshot {
            focus: Some((0, 0)),
            ..snapshot()
        };
        let cases: Vec<(&Snapshot, Snapshot, Vec<&str>)> = vec![
            (&before, snapshot(), vec![]),
            (
                &before,
                Snapshot {
                    position: Position::new(5, 4),
                    ..snapshot()
                },
                vec!["footstep"],
            ),
            // Teleports and map changes are silent.
            (
                &before,
                Snapshot {
                    position: Position::new(9, 9),
                    ..snapshot()
                },
                vec![],
            ),
            (
                &before,
                Snapshot {
                    map: 2,
                    position: Position::new(5, 4),
                    ..snapshot()
                },
                vec![],
            ),
            (&door, snapshot(), vec!["interact_door"]),
            (
                &before,
                Snapshot {
                    in_combat: true,
                    ..snapshot()
                },
                vec!["interact_monster"],
            ),
            (
                &sheet,
                Snapshot {
                    focus: Some((0, 2)),
                    ..snapshot()
                },
                vec!["lead_switch"],
            ),
            // Opening another screen is not a character switch.
            (
                &sheet,
                Snapshot {
                    focus: Some((1, 2)),
                    ..snapshot()
                },
                vec![],
            ),
        ];

        for (from, to, expected) in cases {
            assert_eq!(state_cues(from, &to, false), expected, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn test_audio_cues_plugin_step_plays_only_mapped_sound() {
        let mut audio_map = crate::domain::AudioMap::default();
        audio_map
            .sfx
            .insert("footstep".into(), "footstep.wav".into());

        let mut app = App::new();
        app.insert_resource(GlobalState(crate::application::GameState::new()))
            .insert_resource(AudioMapResource(Some(audio_map)))
            .insert_resource(AudioManifestResource(None))
            .insert_resource(AudioSettings::from_config(&Default::default()))
            .insert_resource(AudioPaths {
                audio_dir: "assets/audio".to_string(),
            })
            .init_resource::<CurrentMusicTrack>()
            .init_resource::<Time>()
            .add_message::<PlaySfx>()
            .add_message::<PlayMusic>()
            .add_plugins(AudioCuesPlugin);
        app.update();

        app.world_mut()
            .resource_mut::<GlobalState>()
            .0
            .world
            .party_position
            .x += 1;
        app.world_mut().write_message(MovementBlocked);
        app.update();

        let played: Vec<String> = app
            .world_mut()
            .resource_mut::<Messages<PlaySfx>>()
            .drain()
            .map(|m| m.sfx_id)
            .collect();
        assert_eq!(played, vec!["footstep"]);
    }
}
