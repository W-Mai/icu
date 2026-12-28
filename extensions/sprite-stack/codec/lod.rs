//! Sprite detail selection and offline baking.
use super::{MAX_ATLAS_PIXELS, check_size};
use icu_lib::{
    endecoder::mirui::{palette_index, with_image_surface},
    mirx,
};
use image::{Rgba, RgbaImage};
use mirui_sprite_stack::format::{
    self as format, StackDescriptor,
    lod::{self, LodColor, LodError, StackLods},
};
use mirx::{
    Document, Reader,
    document::{EncodeOptions, OpenOptions},
    extension::{Extension, SourcePolicy},
    image::{ImageView, SampleLayout},
    reader::{PayloadLimits, ReadOptions},
};

pub fn parse_ramps(text: &str) -> Result<Vec<[u8; 2]>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|range| {
            let error = || format!("invalid palette ramp {range:?}; expected start-end");
            let (lo, hi) = range.trim().split_once('-').ok_or_else(error)?;
            Ok([
                lo.trim().parse().map_err(|_| error())?,
                hi.trim().parse().map_err(|_| error())?,
            ])
        })
        .collect()
}
struct Source<'a> {
    desc: StackDescriptor<'a>,
    image: ImageView<'a>,
    levels: Option<StackLods<'a>>,
}
impl<'a> Source<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let reader = Reader::open_with(
            bytes,
            &ReadOptions::new().with_payload_limits(&PayloadLimits::HOST),
        )
        .map_err(|e| format!("invalid MIRX: {e:?}"))?;
        let (desc, image) =
            StackDescriptor::from_reader_with_atlas(&reader).map_err(|e| e.to_string())?;
        check_size(image.surface().width(), image.surface().height())?;
        let levels = StackLods::from_reader(&reader, desc, image).map_err(|e| e.to_string())?;
        Ok(Self {
            desc,
            image,
            levels,
        })
    }
}
#[derive(Debug, PartialEq)]
pub struct Recipe {
    pub steps: Vec<u16>,
    pub ramps: Vec<[u8; 2]>,
}
impl Default for Recipe {
    fn default() -> Self {
        Self {
            steps: vec![1],
            ramps: Vec::new(),
        }
    }
}
pub fn recipe(bytes: &[u8]) -> Result<Recipe, String> {
    let source = Source::open(bytes)?;
    let mut steps = vec![1];
    let mut ramps = Vec::new();
    if let Some(levels) = source.levels {
        steps.extend((0..levels.len()).map(|i| levels.level(i).unwrap().step()));
        ramps.extend(levels.ramps());
    }
    Ok(Recipe { steps, ramps })
}
pub fn bake(bytes: &[u8], steps: &[u16], ramps: &[[u8; 2]]) -> Result<Vec<u8>, String> {
    let source = Source::open(bytes)?;
    let cells: u64 = source
        .desc
        .layers()
        .into_iter()
        .map(|r| u64::from(r.width()) * u64::from(r.height()))
        .sum();
    if cells.saturating_mul(steps.len().saturating_sub(1) as u64)
        > PayloadLimits::HOST.max_raster_work()
    {
        return Err("sprite detail generation exceeds the image work limit".into());
    }
    let payload = with_image_surface(source.image, |view| {
        let layout = view.surface().sample_layout();
        let format = layout.color_format()?;
        let plane = view.plane(0)?;
        let samples = if layout.is_indexed() {
            lod::bake::Samples::Indexed(view.color_table()?.as_bytes())
        } else if layout == SampleLayout::RGBA8888 {
            lod::bake::Samples::Rgba
        } else {
            return None;
        };
        let bits = usize::from(format.bits_per_pixel());
        Some(lod::bake::encode(
            source.desc,
            samples,
            steps,
            ramps,
            (MAX_ATLAS_PIXELS * 4) as usize,
            |x, y| {
                let row = plane.row(y).ok().flatten().ok_or(LodError::InvalidSample)?;
                let x = x as usize;
                match samples {
                    lod::bake::Samples::Indexed(_) => palette_index(row, x, bits)
                        .map(LodColor::Indexed)
                        .ok_or(LodError::InvalidSample),
                    lod::bake::Samples::Rgba => row
                        .get(x * 4..x * 4 + 4)
                        .and_then(|p| p.try_into().ok())
                        .map(LodColor::Rgba)
                        .ok_or(LodError::InvalidSample),
                }
            },
        ))
    })
    .ok_or("cannot decode sprite atlas pixels")?
    .map_err(|e| e.to_string())?;
    if payload.is_none() && source.levels.is_none() {
        return Ok(bytes.to_vec());
    }
    let policies = [
        SourcePolicy::new(format::CHUNK_TYPE, format::relocation_policy()),
        SourcePolicy::new(lod::CHUNK_TYPE, format::relocation_policy()),
    ];
    let mut doc = Document::open_with(
        bytes,
        &OpenOptions::new()
            .with_payload_limits(&PayloadLimits::HOST)
            .with_source_policies(&policies),
    )
    .map_err(|e| format!("cannot open sprite document: {e:?}"))?;
    let old = doc.chunks_of_type(lod::CHUNK_TYPE).next().map(|c| c.id());
    let ext = payload
        .map(|p| Extension::owned(lod::CHUNK_TYPE, p).with_policy(format::relocation_policy()));
    match (old, ext) {
        (Some(id), Some(ext)) => doc.get_mut(id).unwrap().replace_extension(ext),
        (None, Some(ext)) => doc.push_extension(ext).map(|_| ()),
        (Some(id), None) => doc.remove(id),
        (None, None) => Ok(()),
    }
    .map_err(|e| format!("cannot update sprite detail levels: {e:?}"))?;
    doc.encode(&EncodeOptions::new())
        .map_err(|e| format!("cannot encode sprite detail levels: {e:?}"))
}
/// Expands a selected sparse level only for the desktop preview, preserving base geometry and layer order.
pub fn preview(bytes: &[u8], step: u16) -> Result<RgbaImage, String> {
    let source = Source::open(bytes)?;
    let levels = source.levels.ok_or("sprite has no extra detail levels")?;
    let level = (0..levels.len())
        .filter_map(|i| levels.level(i))
        .find(|level| level.step() == step)
        .ok_or("unknown sprite detail level")?;
    let img = source.image.surface();
    let palette = source.image.color_table();
    let mut atlas = RgbaImage::new(img.width(), img.height());
    let step = u32::from(step);
    for (layer, region) in source.desc.layers().into_iter().enumerate() {
        for cell in level.layer(layer).ok_or("missing sprite layer")? {
            let rgba = match cell.color {
                LodColor::Rgba(c) => c,
                LodColor::Indexed(i) => {
                    let c = palette
                        .and_then(|p| p.get(usize::from(i)))
                        .ok_or("invalid sprite palette index")?;
                    [c.r, c.g, c.b, c.a]
                }
            };
            let x = u32::from(cell.x);
            let y = u32::from(cell.y);
            for j in y..(y + step).min(region.height()) {
                for i in x..(x + step).min(region.width()) {
                    atlas.put_pixel(region.x() + i, region.y() + j, Rgba(rgba));
                }
            }
        }
    }
    Ok(atlas)
}
