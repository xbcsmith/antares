// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
use campaign_builder::creatures_editor::{CreaturesEditorMode, CreaturesEditorState};
use eframe::egui;

fn creature(scale: f32) -> CreatureDefinition {
    CreatureDefinition {
        id: 1,
        name: "Goblin".to_string(),
        meshes: vec![MeshDefinition {
            name: Some("mesh".to_string()),
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 0.0, 0.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        }],
        mesh_transforms: vec![MeshTransform::identity()],
        scale,
        color_tint: None,
        glb_path: None,
        glb_y_offset: 0.0,
        glb_scene_index: 0,
        glb_yaw: 0.0,
        glb_axis_scale: [1.0, 1.0, 1.0],
    }
}

/// Runs frames of the edit screen and returns whether it marked changes.
fn show_edit_screen(definition: &CreatureDefinition) -> (CreaturesEditorState, bool) {
    let mut creatures = vec![definition.clone()];
    let mut state = CreaturesEditorState::new();
    state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");
    let mut unsaved_changes = false;
    let ctx = egui::Context::default();
    for _ in 0..2 {
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = state.show(
                    ui,
                    &mut creatures,
                    &None,
                    "data/creatures.ron",
                    &mut unsaved_changes,
                );
            });
        });
    }
    (state, unsaved_changes)
}

#[test]
fn test_showing_the_edit_screen_changes_nothing() {
    // One value inside the scale field's range and one outside it.
    for scale in [0.47, 250.0] {
        let definition = creature(scale);

        let (state, unsaved_changes) = show_edit_screen(&definition);

        assert_eq!(state.mode, CreaturesEditorMode::Edit);
        assert_eq!(state.edit_buffer, definition);
        assert!(!unsaved_changes);
    }
}

#[test]
fn test_edit_screen_fits_the_window() {
    // Wide enough for two columns, then narrow enough to stack them.
    for size in [egui::vec2(1100.0, 720.0), egui::vec2(560.0, 600.0)] {
        let mut creatures = vec![creature(1.0)];
        let mut state = CreaturesEditorState::new();
        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");
        let mut unsaved_changes = false;
        let ctx = egui::Context::default();
        let mut used = egui::Rect::NOTHING;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = state.show(
                        ui,
                        &mut creatures,
                        &None,
                        "data/creatures.ron",
                        &mut unsaved_changes,
                    );
                    used = ui.min_rect();
                });
            });
        }

        assert!(used.max.y <= size.y, "{used:?} exceeds {size:?}");
        assert!(used.max.x <= size.x, "{used:?} exceeds {size:?}");
    }
}
