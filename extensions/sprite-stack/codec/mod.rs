//! Layered sprite assets stored as a primary image atlas and an SSTK extension.
use std::borrow::Cow;

use icu_lib::mirx;
use image::RgbaImage;
use mirui_sprite_stack_format::{StackDescriptor, StackError};
use mirx::image::{AtlasMap, ColorFormat, ImageAsset, Region, SampleLayout};
use mirx::reader::{PayloadLimits, ReadOptions};
use mirx::{Document, Reader};

mod mesh;
pub use mesh::ObjMesh;

pub const DEFAULT_RESOLUTION: u16 = 32;
pub const MAX_RESOLUTION: u16 = 128;
pub const MAX_ATLAS_PIXELS: u64 = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct SpriteStack {
    pub atlas: RgbaImage,
    /// Atlas regions ordered from bottom to top. An all-zero region is an empty layer.
    pub layers: Vec<Region>,
    pub canvas: [u16; 2],
    /// Pixel-plane coordinates, positive right and down.
    pub pivot: [f64; 2],
    pub spacing: f64,
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > u32::from(u16::MAX)
        || height > u32::from(u16::MAX)
        || u64::from(width) * u64::from(height) > MAX_ATLAS_PIXELS
    {
        return Err("sprite atlas exceeds the pixel limit or has an empty canvas".into());
    }
    Ok(())
}

fn opaque_or_clear(image: &RgbaImage) -> Result<(), String> {
    if image.pixels().any(|p| !matches!(p[3], 0 | 255)) {
        return Err("sprite layers require fully opaque or fully transparent pixels".into());
    }
    Ok(())
}

struct PackedAtlas {
    image: RgbaImage,
    regions: Vec<Region>,
    canvas: [u16; 2],
}

impl PackedAtlas {
    fn new(canvas: [u16; 2], count: u16) -> Result<Self, String> {
        let [w, h] = canvas.map(u32::from);
        let count = u32::from(count);
        if w == 0
            || h == 0
            || count == 0
            || u64::from(w) * u64::from(h) * u64::from(count) > MAX_ATLAS_PIXELS
        {
            return Err("sprite volume exceeds the pixel limit or has empty dimensions".into());
        }
        // Minimize the longest texture edge within the budget. Each tile stores one complete layer.
        let cols = (1..=count)
            .filter(|&c| u64::from(w * c) * u64::from(h * count.div_ceil(c)) <= MAX_ATLAS_PIXELS)
            .min_by_key(|&c| {
                let (x, y) = (w * c, h * count.div_ceil(c));
                (x.max(y), u64::from(x) * u64::from(y))
            })
            .unwrap();
        let image = RgbaImage::new(w * cols, h * count.div_ceil(cols));
        let regions = (0..count)
            .map(|i| Region::new((i % cols) * w, (i / cols) * h, w, h).expect("bounded atlas tile"))
            .collect();
        Ok(Self {
            image,
            regions,
            canvas,
        })
    }

    fn pixel_mut(&mut self, x: u32, y: u32, z: u32) -> &mut image::Rgba<u8> {
        let tile = self.regions[y as usize];
        self.image.get_pixel_mut(tile.x() + x, tile.y() + z)
    }

    fn finish(mut self) -> SpriteStack {
        let [w, h] = self.canvas;
        for region in &mut self.regions {
            let visible = (region.y()..region.bottom()).any(|row| {
                let start = ((row * self.image.width() + region.x()) * 4) as usize;
                self.image.as_raw()[start..start + region.width() as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] != 0)
            });
            if !visible {
                *region = Region::new(0, 0, 0, 0).unwrap();
            }
        }
        SpriteStack {
            atlas: self.image,
            layers: self.regions,
            canvas: self.canvas,
            pivot: [f64::from(w) / 2., f64::from(h) / 2.],
            spacing: 1.,
        }
    }
}

#[cfg(any(test, not(target_arch = "wasm32")))]
impl SpriteStack {
    pub fn from_obj(text: &str, longest_axis: u16) -> Result<Self, String> {
        ObjMesh::parse(text)?.slice(longest_axis)
    }

    pub fn from_layers(layers: &[RgbaImage]) -> Result<Self, String> {
        let (w, h) = layers
            .first()
            .ok_or("supply at least one sprite layer")?
            .dimensions();
        let canvas = [
            u16::try_from(w).map_err(|_| "sprite canvas too wide")?,
            u16::try_from(h).map_err(|_| "sprite canvas too tall")?,
        ];
        let count = u16::try_from(layers.len()).map_err(|_| "too many sprite layers")?;
        let mut atlas = PackedAtlas::new(canvas, count)?;
        for layer in layers {
            if layer.dimensions() != (w, h) {
                return Err("sprite layers must share one canvas size".into());
            }
            opaque_or_clear(layer)?;
        }
        for (layer, tile) in layers.iter().zip(&atlas.regions) {
            image::imageops::replace(
                &mut atlas.image,
                layer,
                i64::from(tile.x()),
                i64::from(tile.y()),
            );
        }
        Ok(atlas.finish())
    }
}

fn fixed(value: f64) -> Result<i32, String> {
    let raw = value * 256.;
    if !raw.is_finite()
        || raw.fract() != 0.
        || raw < f64::from(i32::MIN)
        || raw > f64::from(i32::MAX)
    {
        return Err("sprite pivot and spacing must be representable in signed Q24.8".into());
    }
    Ok(raw as i32)
}

/// Encodes the atlas and layer geometry in one MIRX document.
pub fn encode(stack: &SpriteStack) -> Result<Vec<u8>, String> {
    let (w, h) = stack.atlas.dimensions();
    check_size(w, h)?;
    let map =
        AtlasMap::new(w, h, &stack.layers).map_err(|e| format!("invalid sprite atlas: {e:?}"))?;
    let descriptor = StackDescriptor::new(
        (stack.canvas[0], stack.canvas[1]),
        [fixed(stack.pivot[0])?, fixed(stack.pivot[1])?],
        fixed(stack.spacing)?,
        map,
    )
    .map_err(|e| e.to_string())?;
    opaque_or_clear(&stack.atlas)?;
    let asset = ImageAsset::new(
        w,
        h,
        ColorFormat::RGBA8888,
        ColorFormat::RGBA8888
            .minimum_stride(w)
            .ok_or("invalid row stride")?,
        Cow::Borrowed(stack.atlas.as_raw()),
    );
    let mut doc = Document::new_with_limits(PayloadLimits::HOST);
    let err = |e| format!("cannot assemble sprite document: {e:?}");
    let id = doc.push_image(&asset).map_err(err)?;
    doc.set_primary(id).map_err(err)?;
    doc.push_extension(descriptor.extension()).map_err(err)?;
    doc.encode(&mirx::document::EncodeOptions::new())
        .map_err(|e| format!("cannot encode sprite: {e:?}"))
}

/// Recognizes a stack by its extension. A corrupt stack produces an error.
pub fn decode(bytes: &[u8]) -> Result<Option<SpriteStack>, String> {
    if !bytes.starts_with(b"MIRX") {
        return Ok(None);
    }
    let reader = Reader::open_with(
        bytes,
        &ReadOptions::new().with_payload_limits(PayloadLimits::HOST),
    )
    .map_err(|e| format!("invalid MIRX document: {e:?}"))?;
    let descriptor = match StackDescriptor::from_reader(&reader) {
        Ok(descriptor) => descriptor,
        Err(StackError::MissingDescriptor) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let image = reader
        .primary()
        .map_err(|e| format!("invalid primary: {e:?}"))?
        .ok_or("missing sprite atlas")?
        .image()
        .map_err(|e| format!("invalid sprite image: {e:?}"))?
        .ok_or("sprite primary must be an IMAGE")?;
    let surface = image.surface();
    let layout = surface.sample_layout();
    if layout != SampleLayout::RGBA8888 && !layout.is_indexed() {
        return Err("sprite primary must use RGBA8888 or an indexed palette".into());
    }
    check_size(surface.width(), surface.height())?;
    let (width, height) = descriptor.canvas();
    let atlas =
        icu_lib::endecoder::mirui::decode_image(image).ok_or("cannot decode sprite atlas")?;
    opaque_or_clear(&atlas)?;
    Ok(Some(SpriteStack {
        atlas,
        layers: descriptor.layers().iter().collect(),
        canvas: [width, height],
        pivot: descriptor.pivot_q8().map(|v| f64::from(v) / 256.),
        spacing: f64::from(descriptor.spacing_q8()) / 256.,
    }))
}

#[cfg(test)]
mod tests;
