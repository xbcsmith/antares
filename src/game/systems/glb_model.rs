// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Placement of a GLB model on a spawned root entity.
//!
//! Every spawn site that renders a [`CreatureDefinition`] with a `glb_path`
//! (creatures, event meshes, furniture, landscape and dropped items) attaches
//! the model through [`attach_glb_model`].
//!
//! `glb_yaw` and `glb_axis_scale` cannot live on the placement root: facing,
//! billboard and door systems overwrite the root's rotation every frame. When
//! either field is not at its default, the model is attached to a child entity
//! marked [`GlbModelNode`] that carries the correction. With default values no
//! child is created and `WorldAssetRoot` stays on the root, so existing
//! hierarchies are unchanged.

use crate::domain::visual::{CreatureDefinition, DEFAULT_GLB_AXIS_SCALE};
use bevy::prelude::*;

/// Marks the child entity that carries `glb_yaw` and `glb_axis_scale`.
///
/// The `WorldAssetRoot` of the model sits on this entity, so the model's own
/// nodes are the children of this entity, not of the placement root.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlbModelNode;

/// Returns the local transform of the [`GlbModelNode`] for `definition`, or
/// `None` when both fields hold their defaults.
///
/// The transform scales by `glb_axis_scale` in model space first, then turns
/// by `glb_yaw`, so the placement root's rotation and uniform scale apply on
/// top of both.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use antares::game::systems::glb_model::glb_model_transform;
///
/// let mut def = CreatureDefinition::default();
/// assert!(glb_model_transform(&def).is_none());
///
/// def.glb_yaw = 90.0;
/// def.glb_axis_scale = [1.0, 2.0, 1.0];
/// let transform = glb_model_transform(&def).expect("non-default values");
/// assert_eq!(transform.scale.y, 2.0);
/// ```
pub fn glb_model_transform(definition: &CreatureDefinition) -> Option<Transform> {
    if definition.glb_yaw == 0.0 && definition.glb_axis_scale == DEFAULT_GLB_AXIS_SCALE {
        return None;
    }
    Some(
        Transform::from_rotation(Quat::from_rotation_y(definition.glb_yaw.to_radians()))
            .with_scale(Vec3::from(definition.glb_axis_scale)),
    )
}

/// Attaches the GLB model `handle` to the placement `root`.
///
/// With default `glb_yaw` and `glb_axis_scale` the `WorldAssetRoot` is
/// inserted on `root` itself. Otherwise a [`GlbModelNode`] child holds it.
/// Returns the entity that owns the `WorldAssetRoot`.
pub fn attach_glb_model(
    commands: &mut Commands,
    root: Entity,
    handle: Handle<WorldAsset>,
    definition: &CreatureDefinition,
) -> Entity {
    let Some(transform) = glb_model_transform(definition) else {
        commands.entity(root).insert(WorldAssetRoot(handle));
        return root;
    };
    let node = commands
        .spawn((
            GlbModelNode,
            Name::new("GlbModelNode"),
            transform,
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            WorldAssetRoot(handle),
        ))
        .id();
    commands.entity(root).add_child(node);
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_with(def: &CreatureDefinition) -> (World, Entity, Entity) {
        let mut world = World::new();
        let root = world.spawn(Transform::default()).id();
        let owner = {
            let mut commands = world.commands();
            attach_glb_model(&mut commands, root, Handle::default(), def)
        };
        world.flush();
        (world, root, owner)
    }

    #[test]
    fn test_glb_model_transform_defaults_return_none() {
        assert!(glb_model_transform(&CreatureDefinition::default()).is_none());
    }

    #[test]
    fn test_glb_model_transform_applies_yaw_and_axis_scale() {
        let def = CreatureDefinition {
            glb_yaw: 90.0,
            glb_axis_scale: [2.0, 3.0, 4.0],
            ..Default::default()
        };
        let t = glb_model_transform(&def).unwrap();
        assert_eq!(t.scale, Vec3::new(2.0, 3.0, 4.0));
        // +X turned 90 degrees about Y points down -Z.
        let turned = t.rotation * Vec3::X;
        assert!((turned - Vec3::NEG_Z).length() < 1e-5, "got {turned:?}");
    }

    #[test]
    fn test_attach_glb_model_defaults_create_no_child() {
        let (world, root, owner) = spawn_with(&CreatureDefinition::default());
        assert_eq!(owner, root);
        assert!(world.get::<WorldAssetRoot>(root).is_some());
        assert!(world.get::<Children>(root).is_none());
    }

    #[test]
    fn test_attach_glb_model_non_default_uses_child_node() {
        let def = CreatureDefinition {
            glb_yaw: 180.0,
            ..Default::default()
        };
        let (world, root, owner) = spawn_with(&def);
        assert_ne!(owner, root);
        assert!(world.get::<WorldAssetRoot>(root).is_none());
        assert!(world.get::<WorldAssetRoot>(owner).is_some());
        assert!(world.get::<GlbModelNode>(owner).is_some());
        assert_eq!(world.get::<ChildOf>(owner).map(|c| c.parent()), Some(root));
    }
}
