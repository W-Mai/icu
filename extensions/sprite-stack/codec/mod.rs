//! Layered sprite assets stored as a primary image atlas and an SSTK extension.
use std::borrow::Cow;

use icu_lib::mirx;
use image::RgbaImage;
use mirx::extension::{Extension, Policy, Relocation};
use mirx::image::{AtlasMap, ColorFormat, ImageAsset, SampleLayout};
use mirx::reader::{PayloadLimits, ReadOptions};
use mirx::{ChunkFlags, ChunkType, Document, Reader};

mod mesh;
pub use mesh::ObjMesh;

pub const DEFAULT_RESOLUTION: u16 = 32;
pub const MAX_RESOLUTION: u16 = 128;
pub const MAX_ATLAS_PIXELS: u64 = 16 * 1024 * 1024;
const KIND: ChunkType = ChunkType::new(0x5353).unwrap();

#[derive(Debug, PartialEq)]
pub struct SpriteStack {
    pub atlas: RgbaImage,
    /// Atlas regions ordered from bottom to top. An all-zero region is an empty layer.
    pub layers: Vec<[u32; 4]>,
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
    regions: Vec<[u32; 4]>,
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
            .map(|i| [(i % cols) * w, (i / cols) * h, w, h])
            .collect();
        Ok(Self {
            image,
            regions,
            canvas,
        })
    }

    fn pixel_mut(&mut self, x: u32, y: u32, z: u32) -> &mut image::Rgba<u8> {
        let [left, top, ..] = self.regions[y as usize];
        self.image.get_pixel_mut(left + x, top + z)
    }

    fn finish(mut self) -> SpriteStack {
        let [w, h] = self.canvas;
        for region in &mut self.regions {
            let [x, y, w, h] = *region;
            let visible = (y..y + h).any(|row| {
                let start = ((row * self.image.width() + x) * 4) as usize;
                self.image.as_raw()[start..start + w as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] != 0)
            });
            if !visible {
                *region = [0; 4];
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
        for (layer, &[x, y, ..]) in layers.iter().zip(&atlas.regions) {
            image::imageops::replace(&mut atlas.image, layer, i64::from(x), i64::from(y));
        }
        Ok(atlas.finish())
    }
}

fn checked_layout(payload: &[u8], w: u32, h: u32) -> Result<([u16; 2], AtlasMap<'_>), String> {
    if payload.len() < 24 || &payload[..4] != b"SSTK" || payload[4..6] != 1u16.to_le_bytes() {
        return Err("invalid sprite stack header or version".into());
    }
    let word = |i| u16::from_le_bytes([payload[i], payload[i + 1]]);
    let canvas = [word(6), word(8)];
    let count = usize::from(word(10));
    if canvas.contains(&0) || count == 0 || payload.len() != 24 + 16 * count {
        return Err("invalid sprite canvas or layer count".into());
    }
    let q8 = |at: usize| i32::from_le_bytes(payload[at..at + 4].try_into().unwrap());
    let spacing = q8(20);
    if spacing < 0 || spacing.checked_mul((count - 1) as i32).is_none() {
        return Err("sprite stack height exceeds Q24.8".into());
    }
    for (pivot, extent) in [q8(12), q8(16)].into_iter().zip(canvas) {
        if pivot.checked_neg().is_none()
            || (256 * i32::from(extent - 1)).checked_sub(pivot).is_none()
        {
            return Err("sprite pivot displaces its canvas outside Q24.8".into());
        }
    }
    check_size(w, h)?;
    let map = AtlasMap::open(w, h, &payload[24..])
        .map_err(|e| format!("invalid sprite region: {e:?}"))?;
    if map.iter().any(|r| {
        [r.x(), r.y(), r.width(), r.height()] != [0; 4]
            && [r.width(), r.height()] != canvas.map(u32::from)
    }) {
        return Err("sprite region size differs from its canvas".into());
    }
    Ok((canvas, map))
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
    let count = u16::try_from(stack.layers.len()).map_err(|_| "too many sprite layers")?;
    let (w, h) = stack.atlas.dimensions();
    let mut payload = Vec::with_capacity(24 + 16 * usize::from(count));
    payload.extend_from_slice(b"SSTK");
    for v in [1, stack.canvas[0], stack.canvas[1], count] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    for v in [stack.pivot[0], stack.pivot[1], stack.spacing] {
        payload.extend_from_slice(&fixed(v)?.to_le_bytes());
    }
    for rect in &stack.layers {
        for field in rect {
            payload.extend_from_slice(&field.to_le_bytes());
        }
    }
    checked_layout(&payload, w, h)?;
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
    let policy = Policy::infer().with_relocation(Relocation::AssumeRelocatable);
    doc.push_extension(Extension::owned(KIND, payload).with_policy(policy))
        .map_err(err)?;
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
    let mut chunks = reader.chunks().filter(|c| c.chunk_type() == KIND);
    let Some(chunk) = chunks.next() else {
        return Ok(None);
    };
    if chunks.next().is_some() || chunk.flags() != ChunkFlags::NONE {
        return Err("invalid sprite extension flags or duplicate extension".into());
    }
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
    let payload = chunk.payload();
    let (canvas, map) = checked_layout(payload, surface.width(), surface.height())?;
    let layers = map
        .iter()
        .map(|r| [r.x(), r.y(), r.width(), r.height()])
        .collect();
    let value =
        |at: usize| f64::from(i32::from_le_bytes(payload[at..at + 4].try_into().unwrap())) / 256.;
    let atlas =
        icu_lib::endecoder::mirui::decode_image(image).ok_or("cannot decode sprite atlas")?;
    opaque_or_clear(&atlas)?;
    Ok(Some(SpriteStack {
        atlas,
        layers,
        canvas,
        pivot: [value(12), value(16)],
        spacing: value(20),
    }))
}

#[cfg(test)]
mod tests;
