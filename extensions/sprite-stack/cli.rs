use super::codec::{self, DEFAULT_RESOLUTION, SpriteStack};
use std::fs;
use std::io::{BufReader, Read};
use std::path::Path;

const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

pub(crate) fn encode_model(
    model: &Path,
    resolution: Option<u16>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut source = String::new();
    fs::File::open(model)?
        .take(MAX_INPUT_BYTES + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_INPUT_BYTES {
        return Err("OBJ input exceeds 64 MiB".into());
    }
    let stack = SpriteStack::from_obj(&source, resolution.unwrap_or(DEFAULT_RESOLUTION))?;
    Ok(codec::encode(&stack)?)
}

pub(crate) fn encode_layers(files: &[String]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if files.len() > u16::MAX as usize {
        return Err("too many PNG layers".into());
    }
    let mut layers = Vec::with_capacity(files.len());
    let mut remaining = MAX_INPUT_BYTES;
    for path in files {
        use image::ImageDecoder;
        let file = BufReader::new(fs::File::open(path)?);
        let decoder =
            image::ImageReader::with_format(file, image::ImageFormat::Png).into_decoder()?;
        let (w, h) = decoder.dimensions();
        remaining = u64::from(w)
            .checked_mul(u64::from(h))
            .and_then(|n| n.checked_mul(4))
            .and_then(|size| remaining.checked_sub(size))
            .ok_or("decoded PNG layers exceed 64 MiB")?;
        if layers
            .first()
            .is_some_and(|first: &image::RgbaImage| first.dimensions() != (w, h))
        {
            return Err(format!("{path} has different canvas dimensions").into());
        }
        let layer = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        layers.push(layer);
    }
    Ok(codec::encode(&SpriteStack::from_layers(&layers)?)?)
}

pub(crate) fn read_model_document(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("sprite input exceeds 64 MiB".into());
    }
    Ok(bytes)
}
