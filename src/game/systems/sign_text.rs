// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Painted text on procedural sign boards.
//!
//! [`spawn_sign`](super::procedural_meshes::spawn_sign) tags each sign board
//! with a [`SignText`] component. [`render_sign_text_system`] waits for the
//! campaign dialogue font (falling back to Bevy's default font), rasterizes the
//! text into a transparent texture and attaches it to both faces of the board.

use crate::game::resources::{CampaignFontHandles, GlobalState};
use ab_glyph::{point, Font as _, FontRef, Glyph, PxScale, ScaleFont as _};
use bevy::asset::{LoadState, RenderAssetUsages};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Width of the sign text texture in pixels.
pub const SIGN_TEXTURE_WIDTH: u32 = 512;
/// Height of the sign text texture in pixels.
pub const SIGN_TEXTURE_HEIGHT: u32 = 256;
/// Empty border around the text, in pixels.
const SIGN_TEXT_PADDING: u32 = 24;
/// Largest font size tried when fitting text to the board, in pixels.
const SIGN_MAX_FONT_PX: u32 = 96;
/// Smallest font size; text that still does not fit is clipped.
const SIGN_MIN_FONT_PX: u32 = 20;
/// Ink colour of sign lettering (RGB).
const SIGN_INK: [u8; 3] = [30, 18, 8];
/// Distance the text quad floats off the board face to avoid z-fighting.
const SIGN_TEXT_SURFACE_GAP: f32 = 0.002;

/// Text waiting to be painted on a sign board.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SignText {
    /// The text to paint.
    pub text: String,
    /// Width and height of the board face in world units.
    pub face_size: Vec2,
    /// Thickness of the board in world units.
    pub board_depth: f32,
}

/// Marks a sign board whose text has been painted.
#[derive(Component, Debug)]
pub struct SignTextPainted;

/// Greedily wraps `text` into lines no wider than `max_width` pixels.
///
/// A single word wider than `max_width` is kept on its own line. Explicit
/// newlines are preserved.
fn wrap_text(font: &FontRef<'_>, text: &str, size: f32, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && line_width(font, &candidate, size) > max_width {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// Width of a single line in pixels, including kerning.
fn line_width(font: &FontRef<'_>, line: &str, size: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut previous = None;
    for ch in line.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, id);
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width
}

/// Picks the largest font size at which the wrapped text fits the texture.
fn fit_text(font: &FontRef<'_>, text: &str) -> (f32, Vec<String>) {
    let max_width = (SIGN_TEXTURE_WIDTH - 2 * SIGN_TEXT_PADDING) as f32;
    let max_height = (SIGN_TEXTURE_HEIGHT - 2 * SIGN_TEXT_PADDING) as f32;
    let mut size = SIGN_MAX_FONT_PX;
    loop {
        let px = size as f32;
        let lines = wrap_text(font, text, px, max_width);
        let scaled = font.as_scaled(PxScale::from(px));
        let fits = lines.len() as f32 * (scaled.height() + scaled.line_gap()) <= max_height
            && lines.iter().all(|l| line_width(font, l, px) <= max_width);
        if fits || size <= SIGN_MIN_FONT_PX {
            return (px, lines);
        }
        size -= 2;
    }
}

/// Rasterizes `text`, centred and wrapped, into an RGBA8 buffer of
/// [`SIGN_TEXTURE_WIDTH`] × [`SIGN_TEXTURE_HEIGHT`] pixels. Pixels without ink
/// are fully transparent.
///
/// Returns `None` if `font_data` is not a readable font.
///
/// # Examples
///
/// ```
/// use antares::game::systems::sign_text::rasterize_sign_text;
///
/// assert!(rasterize_sign_text(b"not a font", "Inn").is_none());
/// ```
pub fn rasterize_sign_text(font_data: &[u8], text: &str) -> Option<Vec<u8>> {
    let font = FontRef::try_from_slice(font_data).ok()?;
    let (width, height) = (SIGN_TEXTURE_WIDTH, SIGN_TEXTURE_HEIGHT);

    // Transparent pixels still carry the ink colour so filtering does not fringe.
    let mut pixels = [SIGN_INK[0], SIGN_INK[1], SIGN_INK[2], 0].repeat((width * height) as usize);

    let (size, lines) = fit_text(&font, text);
    let scaled = font.as_scaled(PxScale::from(size));
    let line_height = scaled.height() + scaled.line_gap();
    let mut baseline = (height as f32 - lines.len() as f32 * line_height) / 2.0 + scaled.ascent();

    for line in &lines {
        let mut x = (width as f32 - line_width(&font, line, size)) / 2.0;
        let mut previous = None;
        for ch in line.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                x += scaled.kern(prev, id);
            }
            let glyph: Glyph = id.with_scale_and_position(size, point(x, baseline));
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|gx, gy, coverage| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if (0..width as i32).contains(&px) && (0..height as i32).contains(&py) {
                        let alpha = ((py as u32 * width + px as u32) * 4 + 3) as usize;
                        let ink = (coverage.clamp(0.0, 1.0) * 255.0) as u8;
                        pixels[alpha] = pixels[alpha].max(ink);
                    }
                });
            }
            x += scaled.h_advance(id);
            previous = Some(id);
        }
        baseline += line_height;
    }

    Some(pixels)
}

/// Paints the text of every unpainted [`SignText`] board.
///
/// Boards are retried each frame until the font asset is available. If the
/// campaign font fails to load, Bevy's default font is used instead.
#[allow(clippy::too_many_arguments)]
pub fn render_sign_text_system(
    mut commands: Commands,
    signs: Query<(Entity, &SignText), Without<SignTextPainted>>,
    fonts: Option<Res<Assets<Font>>>,
    campaign_fonts: Option<Res<CampaignFontHandles>>,
    global_state: Option<Res<GlobalState>>,
    asset_server: Option<Res<AssetServer>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if signs.is_empty() {
        return;
    }
    let (Some(fonts), Some(mut images), Some(mut meshes), Some(mut materials)) =
        (fonts, images, meshes, materials)
    else {
        return;
    };

    // Signs spawn at startup, possibly before the campaign fonts are requested.
    let campaign = global_state.as_ref().and_then(|gs| gs.0.campaign.as_ref());
    if let (Some(campaign), Some(handles)) = (campaign, campaign_fonts.as_ref()) {
        if campaign.game_config.fonts.dialogue_font.is_some()
            && handles.loaded_for_campaign.as_deref() != Some(campaign.id.as_str())
        {
            return;
        }
    }

    let campaign_font = campaign_fonts.and_then(|f| f.dialogue_font.clone());
    let handle = match campaign_font {
        Some(handle)
            if asset_server
                .as_ref()
                .is_some_and(|s| matches!(s.load_state(&handle), LoadState::Failed(_))) =>
        {
            Handle::default()
        }
        Some(handle) => handle,
        None => Handle::default(),
    };
    let Some(font) = fonts.get(&handle) else {
        return;
    };

    for (entity, sign) in &signs {
        commands.entity(entity).insert(SignTextPainted);
        let Some(pixels) = rasterize_sign_text(font.data.as_ref(), &sign.text) else {
            warn!("render_sign_text_system: unreadable font; sign left blank");
            continue;
        };
        let image = images.add(Image::new(
            Extent3d {
                width: SIGN_TEXTURE_WIDTH,
                height: SIGN_TEXTURE_HEIGHT,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        ));
        let quad = meshes.add(Rectangle::new(sign.face_size.x, sign.face_size.y));
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(image),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.9,
            ..default()
        });
        let offset = sign.board_depth / 2.0 + SIGN_TEXT_SURFACE_GAP;
        // One quad per face; the rear one is turned so its text is not mirrored.
        for (z, yaw) in [(offset, 0.0), (-offset, std::f32::consts::PI)] {
            let face = commands
                .spawn((
                    Mesh3d(quad.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_xyz(0.0, 0.0, z).with_rotation(Quat::from_rotation_y(yaw)),
                    Visibility::default(),
                ))
                .id();
            commands.entity(entity).add_child(face);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_font() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data/test_campaign/fonts/LiberationSerif-Regular.ttf");
        std::fs::read(path).expect("test campaign font fixture must exist")
    }

    fn inked_pixels(pixels: &[u8]) -> usize {
        pixels.chunks(4).filter(|p| p[3] > 0).count()
    }

    #[test]
    fn test_rasterize_sign_text_draws_ink() {
        let pixels = rasterize_sign_text(&fixture_font(), "Cozy Inn").expect("valid font");
        assert_eq!(
            pixels.len(),
            (SIGN_TEXTURE_WIDTH * SIGN_TEXTURE_HEIGHT * 4) as usize
        );
        assert!(inked_pixels(&pixels) > 0);
    }

    #[test]
    fn test_rasterize_sign_text_empty_text_is_transparent() {
        let pixels = rasterize_sign_text(&fixture_font(), "").expect("valid font");
        assert_eq!(inked_pixels(&pixels), 0);
    }

    #[test]
    fn test_fit_text_long_text_wraps_and_shrinks() {
        let data = fixture_font();
        let font = FontRef::try_from_slice(&data).expect("valid font");
        let (short_size, short) = fit_text(&font, "Inn");
        let (long_size, long) =
            fit_text(&font, "General Store - Buy and Sell items for your party!");
        assert_eq!(short.len(), 1);
        assert!(long.len() > 1);
        assert!(long_size < short_size);
        let max_width = (SIGN_TEXTURE_WIDTH - 2 * SIGN_TEXT_PADDING) as f32;
        assert!(long
            .iter()
            .all(|l| line_width(&font, l, long_size) <= max_width));
    }

    #[test]
    fn test_wrap_text_preserves_newlines() {
        let data = fixture_font();
        let font = FontRef::try_from_slice(&data).expect("valid font");
        assert_eq!(
            wrap_text(&font, "North\nSouth", 20.0, 400.0),
            ["North", "South"]
        );
    }

    #[test]
    fn test_render_sign_text_system_adds_two_faces() {
        let mut app = App::new();
        let mut fonts = Assets::<Font>::default();
        fonts
            .insert(AssetId::default(), Font::from_bytes(fixture_font()))
            .expect("default font slot");
        app.insert_resource(fonts)
            .insert_resource(Assets::<Image>::default())
            .insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<StandardMaterial>::default())
            .add_systems(Update, render_sign_text_system);
        let board = app
            .world_mut()
            .spawn(SignText {
                text: "Inn".to_string(),
                face_size: Vec2::new(0.9, 0.45),
                board_depth: 0.05,
            })
            .id();

        app.update();
        app.update();

        let children = app.world().get::<Children>(board).expect("text faces");
        assert_eq!(children.len(), 2);
    }
}
