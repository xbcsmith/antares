// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Small CPU rasterizer used by the mesh preview.
//!
//! It draws textured, flat-lit triangles and depth-tested lines into an RGBA
//! image with a depth buffer. Colors are combined in sRGB space, which matches
//! multiplication in linear space closely enough for a preview.

use eframe::egui::{Color32, ColorImage};
use std::sync::Arc;

/// Largest width or height of a texture kept for sampling.
pub const TEXTURE_MAX_SIZE: u32 = 512;

/// Distance of the perspective near plane from the camera.
const NEAR_PLANE: f32 = 0.02;

/// Direction towards the light, in world space (not normalized).
const LIGHT_DIRECTION: [f32; 3] = [0.35, 0.8, 0.5];

/// A point or direction in world or view space.
pub type Vec3 = [f32; 3];

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn scale(a: Vec3, factor: f32) -> Vec3 {
    a.map(|v| v * factor)
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn normalize(a: Vec3) -> Vec3 {
    let length = dot(a, a).sqrt();
    if length > f32::EPSILON {
        scale(a, 1.0 / length)
    } else {
        [0.0; 3]
    }
}

/// A decoded texture, row 0 at the top (V = 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

impl Texture {
    /// Creates a texture from row-major RGBA pixels.
    ///
    /// Returns `None` when either side is zero or the pixel count differs from
    /// `width * height`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_preview::raster::Texture;
    ///
    /// assert!(Texture::new(1, 1, vec![[255; 4]]).is_some());
    /// assert!(Texture::new(2, 2, vec![[255; 4]]).is_none());
    /// ```
    pub fn new(width: usize, height: usize, pixels: Vec<[u8; 4]>) -> Option<Self> {
        (width > 0 && height > 0 && pixels.len() == width * height).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    /// Converts a decoded image, shrinking it so neither side exceeds
    /// [`TEXTURE_MAX_SIZE`].
    pub fn from_image(image: image::DynamicImage) -> Option<Self> {
        let image = if image.width() > TEXTURE_MAX_SIZE || image.height() > TEXTURE_MAX_SIZE {
            image.thumbnail(TEXTURE_MAX_SIZE, TEXTURE_MAX_SIZE)
        } else {
            image
        };
        let rgba = image.into_rgba8();
        let (width, height) = (rgba.width() as usize, rgba.height() as usize);
        Self::new(width, height, rgba.pixels().map(|p| p.0).collect())
    }

    /// Width and height in pixels.
    pub fn size(&self) -> [usize; 2] {
        [self.width, self.height]
    }

    /// Nearest-neighbour lookup.
    fn sample(&self, uv: [f32; 2], wrap: [Wrap; 2]) -> [u8; 4] {
        let x = wrap[0].texel(uv[0], self.width);
        let y = wrap[1].texel(uv[1], self.height);
        self.pixels[y * self.width + x]
    }
}

/// What happens to texture coordinates outside `0..1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wrap {
    /// Stretch the edge texel.
    #[default]
    Clamp,
    /// Tile the texture.
    Repeat,
    /// Tile, mirroring every other copy.
    Mirror,
}

impl Wrap {
    fn texel(self, coordinate: f32, size: usize) -> usize {
        let unit = match self {
            Wrap::Clamp => coordinate,
            Wrap::Repeat => coordinate - coordinate.floor(),
            Wrap::Mirror => {
                let twice = coordinate.rem_euclid(2.0);
                if twice > 1.0 {
                    2.0 - twice
                } else {
                    twice
                }
            }
        };
        // `as` saturates, so negative and NaN coordinates become 0.
        ((unit * size as f32) as usize).min(size - 1)
    }
}

/// How the triangles of one material look.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// Color multiplied with the texture, sRGB with alpha.
    pub color: [f32; 4],
    /// Base color texture.
    pub texture: Option<Arc<Texture>>,
    /// Wrapping along U and V.
    pub wrap: [Wrap; 2],
    /// Pixels whose alpha is below this are not drawn.
    pub alpha_cutoff: Option<f32>,
    /// Draw back faces too.
    pub double_sided: bool,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            color: [1.0; 4],
            texture: None,
            wrap: [Wrap::Clamp; 2],
            alpha_cutoff: None,
            double_sided: false,
        }
    }
}

/// A triangle in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTriangle {
    /// Corners, counter-clockwise when seen from the front.
    pub positions: [Vec3; 3],
    /// Texture coordinates of the corners.
    pub uvs: [[f32; 2]; 3],
    /// Extra color multiplier, such as vertex color or tint.
    pub color: [f32; 3],
}

/// Strength of the ambient and directional light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// Light every face receives.
    pub ambient: f32,
    /// Extra light for faces turned towards the light.
    pub diffuse: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            ambient: 0.45,
            diffuse: 0.65,
        }
    }
}

impl Lighting {
    /// Shows colors exactly as the surfaces define them.
    pub const UNLIT: Self = Self {
        ambient: 1.0,
        diffuse: 0.0,
    };
}

/// How view space maps onto the image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    /// Parallel projection showing `half_height` world units above and below the
    /// image center.
    Orthographic {
        /// Half of the visible height in world units.
        half_height: f32,
    },
    /// Perspective projection.
    Perspective {
        /// Vertical field of view in radians.
        fov_y: f32,
    },
}

/// A positioned and oriented camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    position: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    projection: Projection,
}

/// A vertex in view space: right, up and distance ahead, plus UV.
#[derive(Debug, Clone, Copy)]
struct ViewVertex {
    point: Vec3,
    uv: [f32; 2],
}

/// A projected vertex. `depth` grows towards the camera and, like `weight`, is
/// linear in screen space.
#[derive(Debug, Clone, Copy)]
struct ScreenVertex {
    x: f32,
    y: f32,
    depth: f32,
    weight: f32,
    uv_weighted: [f32; 2],
}

impl Camera {
    /// A camera at `position` looking along `forward`. `up_hint` must not be
    /// parallel to `forward`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_preview::raster::{Camera, Projection};
    ///
    /// let camera = Camera::new(
    ///     [0.0, 0.0, 5.0],
    ///     [0.0, 0.0, -1.0],
    ///     [0.0, 1.0, 0.0],
    ///     Projection::Orthographic { half_height: 1.0 },
    /// );
    /// let [x, y] = camera.project([0.0, 1.0, 0.0], [100, 100]).unwrap();
    /// assert_eq!((x, y), (50.0, 0.0));
    /// ```
    pub fn new(position: Vec3, forward: Vec3, up_hint: Vec3, projection: Projection) -> Self {
        let forward = normalize(forward);
        let right = normalize(cross(forward, up_hint));
        Self {
            position,
            right,
            up: cross(right, forward),
            forward,
            projection,
        }
    }

    /// Image coordinates of a world point, or `None` when it is behind a
    /// perspective camera.
    pub fn project(&self, point: Vec3, size: [usize; 2]) -> Option<[f32; 2]> {
        let view = self.view(point);
        if matches!(self.projection, Projection::Perspective { .. }) && view[2] < NEAR_PLANE {
            return None;
        }
        let screen = self.screen(
            ViewVertex {
                point: view,
                uv: [0.0; 2],
            },
            size,
        );
        Some([screen.x, screen.y])
    }

    /// The unit vectors pointing right and up in the image.
    pub(crate) fn image_axes(&self) -> (Vec3, Vec3) {
        (self.right, self.up)
    }

    fn view(&self, point: Vec3) -> Vec3 {
        let relative = sub(point, self.position);
        [
            dot(relative, self.right),
            dot(relative, self.up),
            dot(relative, self.forward),
        ]
    }

    fn screen(&self, vertex: ViewVertex, size: [usize; 2]) -> ScreenVertex {
        let [x, y, z] = vertex.point;
        let half = [size[0] as f32 * 0.5, size[1] as f32 * 0.5];
        let (pixels_per_unit, depth, weight) = match self.projection {
            Projection::Orthographic { half_height } => (half[1] / half_height, -z, 1.0),
            Projection::Perspective { fov_y } => {
                let inverse = 1.0 / z;
                (half[1] / (fov_y * 0.5).tan() * inverse, inverse, inverse)
            }
        };
        ScreenVertex {
            x: half[0] + x * pixels_per_unit,
            y: half[1] - y * pixels_per_unit,
            depth,
            weight,
            uv_weighted: [vertex.uv[0] * weight, vertex.uv[1] * weight],
        }
    }

    /// Whether the face with `normal` through `point` is turned away.
    fn is_back_face(&self, point: Vec3, normal: Vec3) -> bool {
        let towards = match self.projection {
            Projection::Orthographic { .. } => self.forward,
            Projection::Perspective { .. } => sub(point, self.position),
        };
        dot(normal, towards) > 0.0
    }

    /// The part of a view-space polygon in front of the near plane.
    fn clip(&self, polygon: &[ViewVertex; 3]) -> ([ViewVertex; 4], usize) {
        let mut output = [polygon[0]; 4];
        let mut count = 0;
        let orthographic = matches!(self.projection, Projection::Orthographic { .. });
        for index in 0..3 {
            let current = polygon[index];
            let next = polygon[(index + 1) % 3];
            let inside = |v: &ViewVertex| orthographic || v.point[2] >= NEAR_PLANE;
            if inside(&current) {
                output[count] = current;
                count += 1;
            }
            if inside(&current) != inside(&next) {
                let t = (NEAR_PLANE - current.point[2]) / (next.point[2] - current.point[2]);
                output[count] = ViewVertex {
                    point: add(current.point, scale(sub(next.point, current.point), t)),
                    uv: std::array::from_fn(|i| current.uv[i] + (next.uv[i] - current.uv[i]) * t),
                };
                count += 1;
            }
        }
        (output, count)
    }
}

/// An image being drawn, with its depth buffer.
#[derive(Debug, Clone)]
pub struct Frame {
    size: [usize; 2],
    color: Vec<Color32>,
    depth: Vec<f32>,
}

impl Frame {
    /// An image of `width` by `height` pixels filled with `background`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_preview::raster::Frame;
    /// use eframe::egui::Color32;
    ///
    /// let frame = Frame::new(4, 2, Color32::BLACK);
    /// assert_eq!(frame.pixel(3, 1), Color32::BLACK);
    /// ```
    pub fn new(width: usize, height: usize, background: Color32) -> Self {
        Self {
            size: [width, height],
            color: vec![background; width * height],
            depth: vec![f32::NEG_INFINITY; width * height],
        }
    }

    /// Width and height in pixels.
    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// The color at `(x, y)`; `(0, 0)` is the top left corner.
    ///
    /// # Panics
    ///
    /// Panics when the position is outside the image.
    pub fn pixel(&self, x: usize, y: usize) -> Color32 {
        assert!(x < self.size[0] && y < self.size[1], "pixel outside frame");
        self.color[y * self.size[0] + x]
    }

    /// The finished image.
    pub fn into_image(self) -> ColorImage {
        ColorImage::new(self.size, self.color)
    }

    /// Draws one triangle with depth testing.
    pub fn draw_triangle(
        &mut self,
        camera: &Camera,
        triangle: &WorldTriangle,
        surface: &Surface,
        lighting: Lighting,
    ) {
        let [a, b, c] = triangle.positions;
        let mut normal = normalize(cross(sub(b, a), sub(c, a)));
        if camera.is_back_face(a, normal) {
            if !surface.double_sided {
                return;
            }
            normal = scale(normal, -1.0);
        }
        let facing_light = dot(normal, normalize(LIGHT_DIRECTION)).max(0.0);
        let shade = lighting.ambient + lighting.diffuse * facing_light;
        let factor: [f32; 3] =
            std::array::from_fn(|i| (surface.color[i] * triangle.color[i] * shade).max(0.0));
        self.rasterize(camera, triangle, |uv| {
            let texel = match &surface.texture {
                Some(texture) => texture.sample(uv, surface.wrap),
                None => [255; 4],
            };
            if let Some(cutoff) = surface.alpha_cutoff {
                if f32::from(texel[3]) / 255.0 * surface.color[3] < cutoff {
                    return None;
                }
            }
            // `as` saturates at 255.
            let channel = |i: usize| (f32::from(texel[i]) * factor[i] + 0.5) as u8;
            Some(Color32::from_rgb(channel(0), channel(1), channel(2)))
        });
    }

    /// Blends a translucent color over the pixels where the triangle is nearest,
    /// from either side, without changing the depth buffer.
    pub fn blend_triangle(&mut self, camera: &Camera, positions: [Vec3; 3], color: Color32) {
        let triangle = WorldTriangle {
            positions,
            uvs: [[0.0; 2]; 3],
            color: [1.0; 3],
        };
        let size = self.size;
        for_each_pixel(camera, &triangle, size, |index, depth, _| {
            if depth > self.depth[index] {
                self.color[index] = self.color[index].blend(color);
            }
        });
    }

    fn rasterize(
        &mut self,
        camera: &Camera,
        triangle: &WorldTriangle,
        mut shade: impl FnMut([f32; 2]) -> Option<Color32>,
    ) {
        let size = self.size;
        for_each_pixel(camera, triangle, size, |index, depth, uv| {
            if depth > self.depth[index] {
                if let Some(color) = shade(uv) {
                    self.depth[index] = depth;
                    self.color[index] = color;
                }
            }
        });
    }

    /// Draws a one-pixel line, hidden where geometry is in front of it.
    pub fn draw_line(&mut self, camera: &Camera, from: Vec3, to: Vec3, color: Color32) {
        let mut ends = [camera.view(from), camera.view(to)];
        if matches!(camera.projection, Projection::Perspective { .. }) {
            if ends[0][2] < NEAR_PLANE && ends[1][2] < NEAR_PLANE {
                return;
            }
            for i in 0..2 {
                let other = ends[1 - i];
                if ends[i][2] < NEAR_PLANE {
                    let t = (NEAR_PLANE - ends[i][2]) / (other[2] - ends[i][2]);
                    ends[i] = add(ends[i], scale(sub(other, ends[i]), t));
                }
            }
        }
        let [a, b] = ends.map(|point| {
            camera.screen(
                ViewVertex {
                    point,
                    uv: [0.0; 2],
                },
                self.size,
            )
        });
        let Some((start, end)) = clip_to_image([a.x, a.y], [b.x, b.y], self.size) else {
            return;
        };
        let length = (b.x - a.x).abs().max((b.y - a.y).abs());
        let steps = (length * (end - start)).ceil() as usize;
        for step in 0..=steps {
            let t = if steps == 0 {
                start
            } else {
                start + (end - start) * step as f32 / steps as f32
            };
            let x = (a.x + (b.x - a.x) * t).floor();
            let y = (a.y + (b.y - a.y) * t).floor();
            if x < 0.0 || y < 0.0 || x >= self.size[0] as f32 || y >= self.size[1] as f32 {
                continue;
            }
            let index = y as usize * self.size[0] + x as usize;
            let depth = a.depth + (b.depth - a.depth) * t;
            // Lines lying on a surface stay visible.
            if depth + depth.abs() * 1e-4 + 1e-5 >= self.depth[index] {
                self.color[index] = color;
            }
        }
    }
}

/// The parameter range of the segment `a`–`b` that lies inside the image.
fn clip_to_image(a: [f32; 2], b: [f32; 2], size: [usize; 2]) -> Option<(f32, f32)> {
    let (mut start, mut end) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        let delta = b[axis] - a[axis];
        let limit = size[axis] as f32;
        if delta.abs() < f32::EPSILON {
            if a[axis] < 0.0 || a[axis] >= limit {
                return None;
            }
            continue;
        }
        let first = -a[axis] / delta;
        let second = (limit - a[axis]) / delta;
        start = start.max(first.min(second));
        end = end.min(first.max(second));
    }
    (start <= end).then_some((start, end))
}

/// Calls `visit(pixel index, depth, uv)` for every pixel center inside the
/// triangle.
fn for_each_pixel(
    camera: &Camera,
    triangle: &WorldTriangle,
    size: [usize; 2],
    mut visit: impl FnMut(usize, f32, [f32; 2]),
) {
    let view: [ViewVertex; 3] = std::array::from_fn(|i| ViewVertex {
        point: camera.view(triangle.positions[i]),
        uv: triangle.uvs[i],
    });
    let (polygon, count) = camera.clip(&view);
    for next in 2..count {
        let corners = [polygon[0], polygon[next - 1], polygon[next]]
            .map(|vertex| camera.screen(vertex, size));
        fill(&corners, size, &mut visit);
    }
}

fn fill(
    corners: &[ScreenVertex; 3],
    size: [usize; 2],
    visit: &mut impl FnMut(usize, f32, [f32; 2]),
) {
    let [a, b, c] = corners;
    let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
    if area.abs() < 1e-12 || !area.is_finite() {
        return;
    }
    // Pixel centers within the bounding box, limited to the image.
    let first = |low: f32| (low - 0.5).ceil().max(0.0) as usize;
    let past =
        |high: f32, limit: usize| ((high - 0.5).floor() + 1.0).clamp(0.0, limit as f32) as usize;
    let columns = first(a.x.min(b.x).min(c.x))..past(a.x.max(b.x).max(c.x), size[0]);
    let rows = first(a.y.min(b.y).min(c.y))..past(a.y.max(b.y).max(c.y), size[1]);
    let inverse = 1.0 / area;
    for y in rows {
        let py = y as f32 + 0.5;
        for x in columns.clone() {
            let px = x as f32 + 0.5;
            let wa = ((b.x - px) * (c.y - py) - (c.x - px) * (b.y - py)) * inverse;
            let wb = ((c.x - px) * (a.y - py) - (a.x - px) * (c.y - py)) * inverse;
            let wc = 1.0 - wa - wb;
            // A little slack so neighbouring triangles leave no seams.
            if wa < -1e-5 || wb < -1e-5 || wc < -1e-5 {
                continue;
            }
            let mix = |p: f32, q: f32, r: f32| wa * p + wb * q + wc * r;
            let weight = mix(a.weight, b.weight, c.weight);
            let uv = std::array::from_fn(|i| {
                mix(a.uv_weighted[i], b.uv_weighted[i], c.uv_weighted[i]) / weight
            });
            visit(y * size[0] + x, mix(a.depth, b.depth, c.depth), uv);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

    /// Looks down -Z at the square from -1 to 1.
    fn camera() -> Camera {
        Camera::new(
            [0.0, 0.0, 5.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            Projection::Orthographic { half_height: 1.0 },
        )
    }

    fn triangle(z: f32) -> WorldTriangle {
        WorldTriangle {
            positions: [[-1.0, -1.0, z], [1.0, -1.0, z], [0.0, 1.0, z]],
            uvs: [[0.0; 2]; 3],
            color: [1.0; 3],
        }
    }

    fn flat(color: [f32; 4]) -> Surface {
        Surface {
            color,
            ..Surface::default()
        }
    }

    /// The square from -1 to 1 with V = 0 along its top edge.
    fn quad(surface: &Surface, camera: &Camera) -> Frame {
        let corner = |x: f32, y: f32| ([x, y, 0.0], [(x + 1.0) / 2.0, (1.0 - y) / 2.0]);
        let (bl, br) = (corner(-1.0, -1.0), corner(1.0, -1.0));
        let (tr, tl) = (corner(1.0, 1.0), corner(-1.0, 1.0));
        let mut frame = Frame::new(8, 8, Color32::BLACK);
        for [a, b, c] in [[bl, br, tr], [bl, tr, tl]] {
            let triangle = WorldTriangle {
                positions: [a.0, b.0, c.0],
                uvs: [a.1, b.1, c.1],
                color: [1.0; 3],
            };
            frame.draw_triangle(camera, &triangle, surface, Lighting::UNLIT);
        }
        frame
    }

    fn checker() -> Surface {
        let pixels = vec![
            [200, 0, 0, 255],
            [0, 200, 0, 255],
            [0, 0, 200, 255],
            [200, 200, 200, 255],
        ];
        Surface {
            texture: Texture::new(2, 2, pixels).map(Arc::new),
            ..Surface::default()
        }
    }

    #[test]
    fn test_nearer_triangle_wins_in_either_submission_order() {
        for order in [[(0.0, RED), (1.0, GREEN)], [(1.0, GREEN), (0.0, RED)]] {
            let mut frame = Frame::new(16, 16, Color32::BLACK);
            for (z, color) in order {
                frame.draw_triangle(&camera(), &triangle(z), &flat(color), Lighting::UNLIT);
            }
            assert_eq!(frame.pixel(8, 8), Color32::from_rgb(0, 255, 0));
        }
    }

    #[test]
    fn test_textured_quad_samples_expected_texels() {
        let frame = quad(&checker(), &camera());

        assert_eq!(frame.pixel(1, 1), Color32::from_rgb(200, 0, 0));
        assert_eq!(frame.pixel(6, 1), Color32::from_rgb(0, 200, 0));
        assert_eq!(frame.pixel(1, 6), Color32::from_rgb(0, 0, 200));
        assert_eq!(frame.pixel(6, 6), Color32::from_rgb(200, 200, 200));
    }

    #[test]
    fn test_surface_and_triangle_color_multiply_the_texel() {
        let mut surface = checker();
        surface.color = [0.5, 1.0, 1.0, 1.0];

        let frame = quad(&surface, &camera());

        assert_eq!(frame.pixel(1, 1), Color32::from_rgb(100, 0, 0));
        assert_eq!(frame.pixel(6, 6), Color32::from_rgb(100, 200, 200));
    }

    #[test]
    fn test_perspective_texture_lookup_is_perspective_correct() {
        // A floor strip seen from above its near end: the middle of the screen
        // is far closer to the near end of the texture than screen-linear
        // interpolation would give.
        let camera = Camera::new(
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            Projection::Perspective {
                fov_y: std::f32::consts::FRAC_PI_2,
            },
        );
        let strip = WorldTriangle {
            positions: [[-20.0, 0.0, -1.0], [20.0, 0.0, -1.0], [0.0, 0.0, -20.0]],
            uvs: [[0.0, 0.0], [0.0, 0.0], [0.0, 1.0]],
            color: [1.0; 3],
        };
        let mut seen = Vec::new();
        for_each_pixel(&camera, &strip, [100, 100], |index, _, uv| {
            if index == 75 * 100 + 50 {
                seen.push(uv[1]);
            }
        });

        // Row 75 looks at distance ~1.96, V ~0.05 along the strip.
        assert!(
            (seen[0] - (50.0 / 25.5 - 1.0) / 19.0).abs() < 1e-3,
            "{seen:?}"
        );
    }

    #[test]
    fn test_back_faces_are_culled_unless_double_sided() {
        let mut away = triangle(0.0);
        away.positions.swap(0, 1);
        let mut surface = flat(RED);
        let draw = |surface: &Surface| {
            let mut frame = Frame::new(16, 16, Color32::BLACK);
            frame.draw_triangle(&camera(), &away, surface, Lighting::UNLIT);
            frame.pixel(8, 8)
        };

        assert_eq!(draw(&surface), Color32::BLACK);
        surface.double_sided = true;
        assert_eq!(draw(&surface), Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn test_alpha_cutoff_skips_transparent_texels() {
        let mut surface = Surface {
            texture: Texture::new(1, 1, vec![[255, 255, 255, 10]]).map(Arc::new),
            alpha_cutoff: Some(0.5),
            ..Surface::default()
        };
        assert_eq!(quad(&surface, &camera()).pixel(4, 4), Color32::BLACK);

        surface.alpha_cutoff = None;
        assert_eq!(quad(&surface, &camera()).pixel(4, 4), Color32::WHITE);
    }

    #[test]
    fn test_triangle_crossing_the_near_plane_is_clipped_not_dropped() {
        let camera = Camera::new(
            [0.0, 0.5, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            Projection::Perspective { fov_y: 1.0 },
        );
        let floor = WorldTriangle {
            positions: [[-5.0, 0.0, 5.0], [5.0, 0.0, 5.0], [0.0, 0.0, -10.0]],
            uvs: [[0.0; 2]; 3],
            color: [1.0; 3],
        };
        let mut frame = Frame::new(32, 32, Color32::BLACK);

        frame.draw_triangle(&camera, &floor, &flat(RED), Lighting::UNLIT);

        assert_eq!(frame.pixel(16, 31), Color32::from_rgb(255, 0, 0));
        assert_eq!(frame.pixel(16, 0), Color32::BLACK);
    }

    #[test]
    fn test_line_is_hidden_behind_geometry() {
        let mut frame = Frame::new(16, 16, Color32::BLACK);
        frame.draw_triangle(&camera(), &triangle(0.0), &flat(RED), Lighting::UNLIT);

        frame.draw_line(
            &camera(),
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, -1.0],
            Color32::WHITE,
        );

        assert_eq!(frame.pixel(8, 8), Color32::from_rgb(255, 0, 0));
        assert_eq!(frame.pixel(0, 8), Color32::WHITE);
    }

    #[test]
    fn test_large_texture_is_downsampled() {
        let image = image::DynamicImage::new_rgba8(TEXTURE_MAX_SIZE * 4, TEXTURE_MAX_SIZE);

        let texture = Texture::from_image(image).unwrap();

        assert_eq!(
            texture.size(),
            [TEXTURE_MAX_SIZE as usize, TEXTURE_MAX_SIZE as usize / 4]
        );
    }
}
