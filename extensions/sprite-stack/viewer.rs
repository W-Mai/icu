use super::codec::{self, ObjMesh, SpriteStack};
use crate::image_viewer::model::{FrameSource, ImageItem, SidebarItem, ViewerState};
use crate::image_viewer::utils::color32_from_rgba;
use eframe::egui::{self, Color32, Pos2, Vec2};
use icu_lib::endecoder::ImageInfo;
use std::path::Path;
use std::sync::Arc;

#[derive(PartialEq)]
pub struct SpriteDocument {
    pub stack: SpriteStack,
    pub pixels: Vec<Color32>,
    wire: Option<Arc<[u8]>>,
    recipe: codec::lod::Recipe,
    source: Option<(Arc<ObjMesh>, u16)>,
}

fn item(
    path: String,
    size: u32,
    stack: SpriteStack,
    source: Option<(Arc<ObjMesh>, u16)>,
    wire: Option<(Arc<[u8]>, codec::lod::Recipe)>,
) -> ImageItem {
    let (width, height) = stack.atlas.dimensions();
    let info = ImageInfo {
        width,
        height,
        data_size: size,
        format: if source.is_some() { "OBJ" } else { "MIRX" }.into(),
        other_info: serde_json::json!({
            "layers": stack.layers.len(),
            "slice_size": stack.canvas,
            "pivot": stack.pivot,
            "layer_spacing": stack.spacing,
        }),
    };
    let (wire, recipe) = wire.map_or_else(
        || (None, codec::lod::Recipe::default()),
        |(bytes, recipe)| (Some(bytes), recipe),
    );
    let pixels = color32_from_rgba(stack.atlas.chunks_exact(4));
    ImageItem {
        path,
        info,
        width,
        height,
        frames: FrameSource::Sprite(Arc::new(SpriteDocument {
            stack,
            pixels,
            source,
            wire,
            recipe,
        })),
        midata: None,
        expanded: false,
    }
}

pub fn open(path: &str, bytes: &[u8]) -> Result<Option<ImageItem>, String> {
    let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    if Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
    {
        let mesh = Arc::new(ObjMesh::parse(
            std::str::from_utf8(bytes).map_err(|e| e.to_string())?,
        )?);
        let stack = mesh.slice(codec::DEFAULT_RESOLUTION)?;
        Ok(Some(item(
            path.to_owned(),
            size,
            stack,
            Some((mesh, codec::DEFAULT_RESOLUTION)),
            None,
        )))
    } else if bytes.starts_with(b"MIRX") {
        let Some(stack) = codec::decode(bytes)? else {
            return Ok(None);
        };
        let recipe = codec::lod::recipe(bytes)?;
        Ok(Some(item(
            path.to_owned(),
            size,
            stack,
            None,
            Some((Arc::from(bytes), recipe)),
        )))
    } else {
        Ok(None)
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Source,
    #[default]
    Stack,
    Exploded,
    Atlas,
}

pub struct SpritePreview {
    mode: Mode,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    extra_gap: f32,
    resolution: Option<u16>,
    step: u16,
    auto_step: bool,
    uploaded_step: u16,
    steps_text: Option<String>,
    ramps_text: Option<String>,
    atlas_texture: Option<AtlasTextures>,
    error: Option<String>,
}

impl Default for SpritePreview {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            yaw: 32.0,
            pitch: 30.0,
            zoom: 1.0,
            extra_gap: 3.0,
            resolution: None,
            step: 1,
            auto_step: false,
            uploaded_step: 0,
            steps_text: None,
            ramps_text: None,
            atlas_texture: None,
            error: None,
        }
    }
}

pub fn controls(ui: &mut egui::Ui, state: &mut ViewerState) {
    let Some(doc) = state.current_image().and_then(ImageItem::sprite).cloned() else {
        return;
    };
    let view = &mut state.sprite_preview;
    ui.horizontal_wrapped(|ui| {
        if doc.source.is_some() {
            ui.selectable_value(&mut view.mode, Mode::Source, t!("sprite_source"));
        }
        ui.selectable_value(&mut view.mode, Mode::Stack, t!("sprite_model"));
        ui.selectable_value(&mut view.mode, Mode::Exploded, t!("sprite_exploded"));
        ui.selectable_value(&mut view.mode, Mode::Atlas, t!("tab_atlas"));
        if view.mode == Mode::Exploded {
            ui.add(egui::Slider::new(&mut view.extra_gap, 0.0..=16.0).text(t!("sprite_gap")));
        }
        if view.mode != Mode::Atlas {
            if ui.small_button(t!("sprite_reset")).clicked() {
                view.yaw = 32.0;
                view.pitch = 30.0;
                view.zoom = 1.0;
            }
            ui.weak(t!("sprite_orbit_hint"));
        }
    });
    ui.horizontal_wrapped(|ui| {
        if let Some((_, resolution)) = &doc.source {
            let desired = state.sprite_preview.resolution.get_or_insert(*resolution);
            ui.add(
                egui::Slider::new(&mut *desired, 1..=codec::MAX_RESOLUTION)
                    .text(t!("sprite_resolution")),
            );
            let desired = *desired;
            if ui
                .add_enabled(
                    desired != *resolution,
                    egui::Button::new(t!("sprite_reslice")),
                )
                .clicked()
            {
                state.sprite_preview.error = reslice(state, desired).err();
            }
        }
        if ui.button(t!("sprite_export")).clicked() {
            export_selected(state);
        }
    });
    detail_controls(ui, state, &doc);
    if let Some(error) = &state.sprite_preview.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
}

fn reslice(state: &mut ViewerState, resolution: u16) -> Result<(), String> {
    let id = state.selected_id.ok_or("No selected sprite")?;
    let image = state.current_image().ok_or("No selected sprite")?;
    let doc = image.sprite().ok_or("Missing sprite")?;
    let (mesh, _) = doc.source.as_ref().ok_or("Missing OBJ source")?;
    let stack = mesh.slice(resolution)?;
    let wire = if doc.recipe.steps.len() > 1 {
        let bytes = codec::lod::bake(
            &codec::encode(&stack)?,
            &doc.recipe.steps,
            &doc.recipe.ramps,
        )?;
        let recipe = codec::lod::recipe(&bytes)?;
        Some((Arc::from(bytes), recipe))
    } else {
        None
    };
    let image = item(
        image.path.clone(),
        image.info.data_size,
        stack,
        Some((Arc::clone(mesh), resolution)),
        wire,
    );
    let mut preview = std::mem::take(&mut state.sprite_preview);
    preview.atlas_texture = None;
    preview.steps_text = None;
    preview.ramps_text = None;
    state.replace_id(id, SidebarItem::Image(image));
    state.sprite_preview = preview;
    Ok(())
}

pub fn export_controls(ui: &mut egui::Ui, state: &mut ViewerState) {
    if ui.button(t!("sprite_export")).clicked() {
        export_selected(state);
    }
}

fn export_selected(state: &mut ViewerState) {
    let Some(image) = state.current_image() else {
        return;
    };
    let Some(doc) = image.sprite() else { return };
    let name = Path::new(&image.path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sprite");
    let result = doc.encoded().and_then(|bytes| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("MIRX", &["mirx"])
                .set_file_name(format!("{name}.mirx"))
                .save_file()
            {
                crate::image_viewer::utils::write_native_export(&path, bytes, "mirx")?;
            }
        }
        #[cfg(target_arch = "wasm32")]
        crate::image_viewer::utils::save_export_bytes(name, "mirx", bytes);
        Ok(())
    });
    state.sprite_preview.error = result.err();
}

struct Orbit {
    x: Vec2,
    y: Vec2,
    z: Vec2,
    depth: [f32; 3],
}

impl Orbit {
    fn new(yaw: f32, pitch: f32) -> Self {
        let (sy, cy) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        Self {
            x: egui::vec2(cy, sy * sp),
            y: egui::vec2(0.0, -cp),
            z: egui::vec2(-sy, cy * sp),
            depth: [sy * cp, sp, cy * cp],
        }
    }

    fn project(&self, x: f32, y: f32, z: f32) -> Vec2 {
        self.x * x + self.y * y + self.z * z
    }
}

impl SpriteDocument {
    pub(crate) fn encoded(&self) -> Result<Vec<u8>, String> {
        self.wire
            .as_ref()
            .map_or_else(|| codec::encode(&self.stack), |bytes| Ok(bytes.to_vec()))
    }
}
fn detail_controls(ui: &mut egui::Ui, state: &mut ViewerState, doc: &SpriteDocument) {
    let view = &mut state.sprite_preview;
    ui.horizontal_wrapped(|ui| {
        if doc.recipe.steps.len() > 1 {
            ui.label(t!("sprite_detail"));
            if ui
                .selectable_label(view.auto_step, t!("sprite_auto_level"))
                .clicked()
            {
                view.auto_step = true;
            }
            for &step in &doc.recipe.steps {
                if ui
                    .selectable_label(!view.auto_step && view.step == step, step.to_string())
                    .clicked()
                {
                    view.auto_step = false;
                    view.step = step;
                }
            }
        }
    });
    let mut apply = false;
    ui.collapsing(t!("sprite_bake"), |ui| {
        let steps = view.steps_text.get_or_insert_with(|| {
            doc.recipe
                .steps
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(",")
        });
        let ramps = view.ramps_text.get_or_insert_with(|| {
            doc.recipe
                .ramps
                .iter()
                .map(|r| format!("{}-{}", r[0], r[1]))
                .collect::<Vec<_>>()
                .join(",")
        });
        ui.horizontal(|ui| {
            ui.label(t!("sprite_steps"));
            ui.text_edit_singleline(steps);
        });
        ui.horizontal(|ui| {
            ui.label(t!("sprite_ramps"));
            ui.text_edit_singleline(ramps);
        });
        apply = ui.button(t!("sprite_apply")).clicked();
    });
    if apply {
        state.sprite_preview.error = apply_detail(state).err();
    }
}
fn apply_detail(state: &mut ViewerState) -> Result<(), String> {
    let view = &state.sprite_preview;
    let steps = view
        .steps_text
        .as_deref()
        .unwrap_or("1")
        .split(',')
        .map(|s| {
            s.trim()
                .parse::<u16>()
                .map_err(|_| "invalid detail step".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ramps = codec::lod::parse_ramps(view.ramps_text.as_deref().unwrap_or(""))?;
    let id = state.selected_id.ok_or("No selected sprite")?;
    let image = state.current_image().ok_or("No selected sprite")?;
    let doc = image.sprite().ok_or("No selected sprite")?;
    let baked = if let Some(bytes) = &doc.wire {
        codec::lod::bake(bytes, &steps, &ramps)?
    } else {
        codec::lod::bake(&codec::encode(&doc.stack)?, &steps, &ramps)?
    };
    let recipe = codec::lod::recipe(&baked)?;
    let stack = codec::decode(&baked)?.ok_or("missing sprite")?;
    let image = item(
        image.path.clone(),
        image.info.data_size,
        stack,
        doc.source.clone(),
        Some((Arc::from(baked), recipe)),
    );
    let mut view = std::mem::take(&mut state.sprite_preview);
    if !steps.contains(&view.step) {
        view.step = 1;
    }
    view.atlas_texture = None;
    state.replace_id(id, SidebarItem::Image(image));
    state.sprite_preview = view;
    Ok(())
}
impl SpritePreview {
    pub fn atlas(&self) -> bool {
        self.mode == Mode::Atlas
    }

    fn texture(
        &mut self,
        ctx: &egui::Context,
        doc: &SpriteDocument,
        step: u16,
    ) -> Result<&AtlasTextures, String> {
        if self.uploaded_step != step || self.atlas_texture.is_none() {
            let tex = if step == 1 {
                AtlasTextures::upload(ctx, doc)
            } else {
                let bytes = doc.wire.as_ref().ok_or("missing detail level")?;
                let atlas = codec::lod::preview(bytes, step)?;
                let pixels = color32_from_rgba(atlas.chunks_exact(4));
                AtlasTextures::upload_pixels(ctx, atlas.dimensions(), &pixels)
            };
            self.atlas_texture = Some(tex);
            self.uploaded_step = step;
        }
        Ok(self.atlas_texture.as_ref().unwrap())
    }

    pub fn show(&mut self, ui: &mut egui::Ui, doc: &SpriteDocument) {
        if self.mode == Mode::Atlas {
            let step = if self.auto_step { 1 } else { self.step };
            match self.texture(ui.ctx(), doc, step) {
                Ok(atlas) => atlas.show_flat(ui),
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
            return;
        }
        let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::drag());
        let rect = response.rect;
        if rect.width() <= 1.0 || rect.height() <= 1.0 || !ui.is_rect_visible(rect) {
            return;
        }
        if response.dragged() {
            let delta = response.drag_delta();
            self.yaw = (self.yaw - delta.x * 0.5).rem_euclid(360.0);
            self.pitch = (self.pitch + delta.y * 0.5).clamp(-90.0, 90.0);
        }
        if response.hovered() {
            let factor = ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.003).exp());
            self.zoom = (self.zoom * factor).clamp(0.1, 16.0);
        }
        let orbit = Orbit::new(self.yaw, self.pitch);
        let painter = painter.with_clip_rect(rect);
        if self.mode == Mode::Source
            && let Some((mesh, _)) = &doc.source
        {
            paint_mesh(&painter, rect, self.zoom, &orbit, mesh);
            return;
        }
        let extra = if self.mode == Mode::Exploded {
            self.extra_gap
        } else {
            0.
        };
        let scale = fit_scale(&doc.stack, &orbit, rect, self.zoom, extra);
        let step = if self.auto_step {
            let projected = scale * ui.ctx().pixels_per_point();
            doc.recipe
                .steps
                .iter()
                .rev()
                .copied()
                .find(|&step| projected * f32::from(step) <= 1.)
                .unwrap_or(1)
        } else {
            self.step
        };
        let texture = match self.texture(ui.ctx(), doc, step) {
            Ok(texture) => texture,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return;
            }
        };
        let mesh = project_layers(
            &doc.stack,
            &orbit,
            rect,
            scale,
            extra,
            texture.tiles[0].id(),
        );
        if let Some(mesh) = mesh {
            texture.paint(&painter, mesh);
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t!("sprite_geometry_limit"),
                egui::FontId::proportional(14.0),
                ui.visuals().error_fg_color,
            );
        }
    }
}

// Split only when the device cannot upload the source atlas as one texture.
struct AtlasTextures {
    size: [usize; 2],
    side: usize,
    tiles: Vec<egui::TextureHandle>,
}

impl AtlasTextures {
    fn upload(ctx: &egui::Context, doc: &SpriteDocument) -> Self {
        Self::upload_pixels(ctx, doc.stack.atlas.dimensions(), &doc.pixels)
    }
    fn upload_pixels(ctx: &egui::Context, (width, height): (u32, u32), source: &[Color32]) -> Self {
        let size = [width as usize, height as usize];
        let side = ctx.input(|i| i.max_texture_side).max(1);
        let mut tiles = Vec::new();
        for y in (0..size[1]).step_by(side) {
            for x in (0..size[0]).step_by(side) {
                let w = (size[0] - x).min(side);
                let h = (size[1] - y).min(side);
                let mut pixels = Vec::with_capacity(w * h);
                for row in y..y + h {
                    let offset = row * size[0] + x;
                    pixels.extend_from_slice(&source[offset..offset + w]);
                }
                let image = egui::ColorImage::new([w, h], pixels);
                tiles.push(ctx.load_texture("sprite atlas", image, egui::TextureOptions::NEAREST));
            }
        }
        Self { size, side, tiles }
    }

    fn show_flat(&self, ui: &mut egui::Ui) {
        egui_plot::Plot::new("sprite atlas")
            .id(crate::image_viewer::plotter::ImagePlotter::plot_id(
                "viewer",
            ))
            .data_aspect(1.0)
            .show_background(false)
            .show(ui, |plot| {
                let cols = self.size[0].div_ceil(self.side);
                for (i, texture) in self.tiles.iter().enumerate() {
                    let x = (i % cols * self.side) as f64;
                    let y = (i / cols * self.side) as f64;
                    let [w, h] = texture.size();
                    let center = egui_plot::PlotPoint::new(x + w as f64 * 0.5, -y - h as f64 * 0.5);
                    plot.image(egui_plot::PlotImage::new(
                        i.to_string(),
                        texture.id(),
                        center,
                        egui::vec2(w as f32, h as f32),
                    ));
                }
            });
    }

    fn paint(&self, painter: &egui::Painter, mesh: egui::Mesh) {
        if self.tiles.len() == 1 {
            painter.add(egui::Shape::mesh(mesh));
            return;
        }
        let cols = self.size[0].div_ceil(self.side);
        let extent = egui::vec2(self.size[0] as f32, self.size[1] as f32);
        let tile_range = |lo: f32, hi: f32| {
            let first = lo.floor() as usize / self.side;
            first
                ..=(hi.ceil() as usize)
                    .saturating_sub(1)
                    .div_euclid(self.side)
                    .max(first)
        };
        for q in mesh.vertices.chunks_exact(4) {
            let a = q[0].uv.to_vec2() * extent;
            let b = q[2].uv.to_vec2() * extent;
            for ty in tile_range(a.y, b.y) {
                for tx in tile_range(a.x, b.x) {
                    let tile = &self.tiles[ty * cols + tx];
                    let origin = egui::vec2((tx * self.side) as f32, (ty * self.side) as f32);
                    let limit = tile.size_vec2();
                    let clip = |d: Vec2| {
                        if d.x > 0.0 {
                            ((origin.x - a.x) / d.x, (origin.x + limit.x - a.x) / d.x)
                        } else if d.y > 0.0 {
                            ((origin.y - a.y) / d.y, (origin.y + limit.y - a.y) / d.y)
                        } else {
                            (0.0, 1.0)
                        }
                    };
                    let u = (q[1].uv - q[0].uv) * extent;
                    let v = (q[3].uv - q[0].uv) * extent;
                    let (s0, s1) = clip(u);
                    let (t0, t1) = clip(v);
                    let st = [(s0, t0), (s1, t0), (s1, t1), (s0, t1)]
                        .map(|(s, t)| (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0)));
                    let pos = st.map(|(s, t)| {
                        q[0].pos + (q[1].pos - q[0].pos) * s + (q[3].pos - q[0].pos) * t
                    });
                    let uv = st.map(|(s, t)| ((a + u * s + v * t - origin) / limit).to_pos2());
                    let mut part = egui::Mesh::with_texture(tile.id());
                    quad(&mut part, pos, uv);
                    painter.add(egui::Shape::mesh(part));
                }
            }
        }
    }
}

fn fit_scale(stack: &SpriteStack, orbit: &Orbit, rect: egui::Rect, zoom: f32, extra: f32) -> f32 {
    let [w, h] = stack.canvas.map(f32::from);
    let top = stack.layers.len().saturating_sub(1) as f32 * (stack.spacing as f32 + extra);
    let span = orbit.x.abs() * w + orbit.z.abs() * h + orbit.y.abs() * top;
    zoom * 0.85 * (rect.width() / span.x.max(1.)).min(rect.height() / span.y.max(1.))
}
fn project_layers(
    stack: &SpriteStack,
    orbit: &Orbit,
    rect: egui::Rect,
    scale: f32,
    extra: f32,
    tex: egui::TextureId,
) -> Option<egui::Mesh> {
    let [w, h] = stack.canvas.map(f32::from);
    let [px, pz] = stack.pivot.map(|v| v as f32);
    let layer_step = stack.spacing as f32 + extra;
    let top = stack.layers.len().saturating_sub(1) as f32 * layer_step;
    let center = orbit.project(w * 0.5 - px, top * 0.5, h * 0.5 - pz);
    let origin = rect.center() - center * scale;
    let (aw, ah) = stack.atlas.dimensions();
    let mut mesh = egui::Mesh::with_texture(tex);
    for n in 0..stack.layers.len() {
        let i = if orbit.depth[1] < 0.0 {
            stack.layers.len() - 1 - n
        } else {
            n
        };
        let region = stack.layers[i];
        let (x, y, width, height) = (region.x(), region.y(), region.width(), region.height());
        if width == 0 || height == 0 {
            continue;
        }
        let layer = origin + orbit.y * (i as f32 * layer_step * scale);
        let center_y = layer.y + (orbit.project(w * 0.5 - px, 0.0, h * 0.5 - pz) * scale).y;
        let half = (orbit.x.y.abs() * w + orbit.z.y.abs() * h) * scale * 0.5 + scale * 0.5;
        if center_y + half < rect.top() || center_y - half > rect.bottom() {
            continue;
        }
        // Edge-on planes have zero area. Project source rows as pixel-wide strips
        // from back to front so transparent holes still reveal the correct rows.
        if orbit.depth[1] == 0.0 {
            let rows = orbit.x.x.abs() >= orbit.z.x.abs();
            let count = if rows { height } else { width };
            // Bound scratch even if a document references the same tall slice thousands of times.
            if mesh.vertices.len() / 4 + count as usize > u16::MAX as usize {
                return None;
            }
            let depth = if rows { orbit.depth[2] } else { orbit.depth[0] };
            for strip in 0..count {
                let strip = if depth < 0.0 {
                    count - 1 - strip
                } else {
                    strip
                };
                let mid = strip as f32 + 0.5;
                let (a, b, uv) = if rows {
                    let v = (y as f32 + mid) / ah as f32;
                    (
                        orbit.project(-px, 0.0, mid - pz),
                        orbit.project(w - px, 0.0, mid - pz),
                        [x as f32 / aw as f32, v, (x + width) as f32 / aw as f32, v],
                    )
                } else {
                    let u = (x as f32 + mid) / aw as f32;
                    (
                        orbit.project(mid - px, 0.0, -pz),
                        orbit.project(mid - px, 0.0, h - pz),
                        [u, y as f32 / ah as f32, u, (y + height) as f32 / ah as f32],
                    )
                };
                let a = layer + a * scale;
                let b = layer + b * scale;
                let e = egui::vec2(0.0, scale * 0.5);
                let texture_uv = [
                    egui::pos2(uv[0], uv[1]),
                    egui::pos2(uv[2], uv[3]),
                    egui::pos2(uv[2], uv[3]),
                    egui::pos2(uv[0], uv[1]),
                ];
                quad(&mut mesh, [a - e, b - e, b + e, a + e], texture_uv);
            }
        } else {
            let a = layer + orbit.project(-px, 0.0, -pz) * scale;
            let dx = orbit.x * (w * scale);
            let dz = orbit.z * (h * scale);
            let uv = egui::Rect::from_min_max(
                egui::pos2(x as f32 / aw as f32, y as f32 / ah as f32),
                egui::pos2(
                    (x + width) as f32 / aw as f32,
                    (y + height) as f32 / ah as f32,
                ),
            );
            quad(
                &mut mesh,
                [a, a + dx, a + dx + dz, a + dz],
                [
                    uv.left_top(),
                    uv.right_top(),
                    uv.right_bottom(),
                    uv.left_bottom(),
                ],
            );
        }
    }
    Some(mesh)
}

fn quad(mesh: &mut egui::Mesh, pos: [Pos2; 4], uv: [Pos2; 4]) {
    let base = mesh.vertices.len() as u32;
    for (pos, uv) in pos.into_iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

fn paint_mesh(painter: &egui::Painter, rect: egui::Rect, zoom: f32, orbit: &Orbit, mesh: &ObjMesh) {
    let [min, max] = mesh.bounds();
    let span = (0..3).map(|k| max[k] - min[k]).fold(0.0, f64::max);
    if span <= 0.0 || !span.is_finite() {
        return;
    }
    let scale = rect.width().min(rect.height()) * zoom * 0.62;
    let positions: Vec<_> = mesh
        .vertices()
        .iter()
        .map(|p| {
            let [x, y, z] = std::array::from_fn(|k| {
                ((p[k] - min[k]) / span - (max[k] - min[k]) / (2.0 * span)) as f32
            });
            let pos = rect.center() + orbit.project(x, y, z) * scale;
            let depth = x * orbit.depth[0] + y * orbit.depth[1] + z * orbit.depth[2];
            (pos, depth)
        })
        .collect();
    let mut faces: Vec<_> = mesh
        .triangles()
        .iter()
        .map(|&tri| (tri, tri.iter().map(|&i| positions[i].1).sum::<f32>()))
        .collect();
    faces.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let mut shapes = egui::Mesh::default();
    for (tri, _) in faces {
        let [(a, da), (b, db), (c, dc)] = tri.map(|i| positions[i]);
        let ab = (b - a) / scale;
        let ac = (c - a) / scale;
        let nz = ab.x * ac.y - ab.y * ac.x;
        let nx = ab.y * (dc - da) - (db - da) * ac.y;
        let ny = (db - da) * ac.x - ab.x * (dc - da);
        let length = (nx * nx + ny * ny + nz * nz).sqrt();
        if length <= 0.0 {
            continue;
        }
        let light = ((0.3 * nx - 0.5 * ny + 0.8 * nz) / length).abs().min(1.0);
        let brightness = 0.4 + 0.6 * light;
        let start = shapes.vertices.len() as u32;
        for (i, pos) in tri.into_iter().zip([a, b, c]) {
            let [r, g, b] = mesh.colors()[i].map(|v| (f32::from(v) * brightness).round() as u8);
            shapes.colored_vertex(pos, Color32::from_rgb(r, g, b));
        }
        shapes.add_triangle(start, start + 1, start + 2);
    }
    painter.add(egui::Shape::mesh(shapes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::converter::ImageFormatCategory;
    use crate::image_viewer::model::{ConvertParams, ImageFormat};
    use crate::image_viewer::utils::{convert_image, process_images_with_format};
    use icu_lib::mirx::image::Region;

    fn layers() -> SpriteStack {
        SpriteStack {
            atlas: image::RgbaImage::from_pixel(4, 2, image::Rgba([200, 120, 80, 255])),
            canvas: [2, 2],
            pivot: [1.0, 1.0],
            spacing: 1.0,
            layers: vec![
                Region::new(0, 0, 2, 2).unwrap(),
                Region::new(0, 0, 0, 0).unwrap(),
                Region::new(2, 0, 2, 2).unwrap(),
            ],
        }
    }

    #[test]
    fn projection_preserves_uv_order_empty_slices_and_edge_views() {
        let doc = layers();
        let viewport = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(120.0, 550.0));
        let project = |yaw, pitch, gap| {
            project_layers(
                &doc,
                &Orbit::new(yaw, pitch),
                viewport,
                fit_scale(&doc, &Orbit::new(yaw, pitch), viewport, 1.0, gap),
                gap,
                egui::TextureId::Managed(1),
            )
            .unwrap()
        };
        let above = project(20.0, 45.0, 0.0);
        let below = project(20.0, -45.0, 0.0);
        assert_eq!(above.vertices.len(), 8);
        assert_eq!(above.vertices[0].uv, egui::pos2(0.0, 0.0));
        assert_eq!(below.vertices[0].uv, egui::pos2(0.5, 0.0));
        let gap = |mesh: &egui::Mesh| mesh.vertices[0].pos.y - mesh.vertices[4].pos.y;
        assert!(gap(&above) > 0.0);
        let exploded = project(20.0, 45.0, 2.0);
        assert!((gap(&exploded) - gap(&above) * 3.0).abs() < 0.02);
        for yaw in [0.0, 90.0, 180.0, 270.0] {
            let edge = project(yaw, 0.0, 0.0);
            assert!(
                edge.vertices
                    .chunks_exact(4)
                    .all(|q| (q[1].pos.x - q[0].pos.x).abs() > 1.0 && q[2].pos.y > q[1].pos.y)
            );
        }
    }

    #[test]
    fn opened_obj_can_be_resliced_exported_and_reopened_without_losing_the_layers() {
        let source = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n";
        let files = ["wing01.obj", "wing02.obj"].map(|name| egui::DroppedFile {
            name: name.into(),
            bytes: Some(Arc::from(source.as_slice())),
            ..Default::default()
        });
        let mut state = ViewerState::default();
        let images = process_images_with_format(&files, ImageFormatCategory::Auto);
        assert_eq!(images.len(), 2);
        state.insert_and_select_first(images.into_iter().map(SidebarItem::Image));
        assert_eq!(state.len(), 2, "numbered sprites retain their model data");
        let selected = state.selected_id;
        state.sprite_preview.mode = Mode::Exploded;
        state.sprite_preview.steps_text = Some("1,2,4".into());
        apply_detail(&mut state).unwrap();
        state.sprite_preview.step = 2;
        reslice(&mut state, 8).unwrap();
        assert_eq!(state.sprite_preview.step, 2);
        assert_eq!(state.selected_id, selected);
        assert!(matches!(state.sprite_preview.mode, Mode::Exploded));
        let image = state.current_image().unwrap();
        let doc = image.sprite().unwrap();
        assert_eq!(doc.source.as_ref().unwrap().1, 8);
        let params = ConvertParams {
            output_format: ImageFormat::MIRX,
            ..Default::default()
        };
        let (encoded, _) = convert_image(image, &params).unwrap();
        let reopened = open("wing.mirx", &encoded).unwrap().unwrap();
        assert_eq!(reopened.sprite().unwrap().stack, doc.stack);
        assert_eq!(reopened.sprite().unwrap().recipe.steps, [1, 2, 4]);
        assert!(reopened.sprite().unwrap().source.is_none());
    }

    #[test]
    fn quads_crossing_a_device_texture_boundary_keep_position_and_uvs() {
        let stack = SpriteStack {
            atlas: image::RgbaImage::new(2050, 2),
            canvas: [4, 2],
            pivot: [2.0, 1.0],
            spacing: 1.0,
            layers: vec![Region::new(2046, 0, 4, 2).unwrap()],
        };
        let image = item("long.mirx".into(), 0, stack, None, None);
        let doc = image.sprite().unwrap();
        let ctx = egui::Context::default();
        let mut ids = Vec::new();
        let out = ctx.run_ui(
            egui::RawInput {
                max_texture_side: Some(2048),
                ..Default::default()
            },
            |ui| {
                let tex = AtlasTextures::upload(ui.ctx(), doc);
                ids = tex.tiles.iter().map(|t| t.id()).collect();
                assert_eq!(ids.len(), 2);
                let mesh = project_layers(
                    &doc.stack,
                    &Orbit::new(0.0, 90.0),
                    egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(80.0, 80.0)),
                    1.0,
                    0.0,
                    ids[0],
                )
                .unwrap();
                tex.paint(ui.painter(), mesh);
            },
        );
        let parts = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(m) if ids.contains(&m.texture_id) => Some(m),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].vertices[1].pos, parts[1].vertices[0].pos);
        assert_eq!(parts[0].vertices[1].uv.x, 1.0);
        assert_eq!(parts[1].vertices[0].uv.x, 0.0);
    }

    #[test]
    fn selecting_and_orbiting_a_baked_level_keep_original_export_and_geometry() {
        let base = codec::encode(&layers()).unwrap();
        let baked = codec::lod::bake(&base, &[1, 2], &[]).unwrap();
        let item = open("levels.mirx", &baked).unwrap().unwrap();
        let doc = item.sprite().unwrap();
        let mut view = SpritePreview {
            step: 2,
            mode: Mode::Exploded,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let draw = |view: &mut SpritePreview| {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| view.show(ui, doc));
        };
        draw(&mut view);
        let id = view.atlas_texture.as_ref().unwrap().tiles[0].id();
        view.yaw += 17.;
        draw(&mut view);
        assert_eq!(view.atlas_texture.as_ref().unwrap().tiles[0].id(), id);
        assert_eq!(doc.encoded().unwrap(), baked);
        assert_eq!(doc.recipe.steps, [1, 2]);
        assert_eq!(doc.stack.layers, layers().layers);
    }

    #[test]
    fn egui_canvas_orbits_while_reusing_the_atlas_upload() {
        let doc = item("sample.mirx".into(), 0, layers(), None, None);
        let doc = doc.sprite().unwrap();
        let mut view = SpritePreview::default();
        let ctx = egui::Context::default();
        let frame = |view: &mut SpritePreview, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(300.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| view.show(ui, doc),
            );
        };
        frame(&mut view, vec![]);
        let atlas = view.atlas_texture.as_ref().unwrap().tiles[0].id();
        let p = egui::pos2(100.0, 100.0);
        frame(
            &mut view,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        frame(
            &mut view,
            vec![egui::Event::PointerMoved(p + egui::vec2(25.0, 15.0))],
        );
        assert_ne!(view.yaw, 32.0);
        assert_ne!(view.pitch, 30.0);
        assert_eq!(view.atlas_texture.as_ref().unwrap().tiles[0].id(), atlas);
    }
}
