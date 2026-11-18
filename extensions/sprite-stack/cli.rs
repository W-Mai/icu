use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn convert(
    inputs: &[PathBuf],
    output: &Path,
    resolution: Option<u16>,
) -> Result<(), Box<dyn std::error::Error>> {
    use super::codec::{self, DEFAULT_RESOLUTION, SpriteStack};
    use std::io::{BufReader, Read};

    // Bound aggregate source memory before decoding a list of compressed files.
    const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
    let has_extension = |path: &Path, ext: &str| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    };
    let stack = match inputs {
        [model] if has_extension(model, "obj") => {
            let mut source = String::new();
            fs::File::open(model)?
                .take(MAX_INPUT_BYTES + 1)
                .read_to_string(&mut source)?;
            if source.len() as u64 > MAX_INPUT_BYTES {
                return Err("OBJ input exceeds 64 MiB".into());
            }
            SpriteStack::from_obj(&source, resolution.unwrap_or(DEFAULT_RESOLUTION))?
        }
        files if !files.is_empty() && files.iter().all(|path| has_extension(path, "png")) => {
            if resolution.is_some() {
                return Err("--resolution only applies to OBJ input".into());
            }
            if files.len() > u16::MAX as usize {
                return Err("too many PNG layers".into());
            }
            let mut layers = Vec::with_capacity(files.len());
            let mut remaining = MAX_INPUT_BYTES;
            for path in files {
                use image::ImageDecoder;
                let file = BufReader::new(fs::File::open(path)?);
                let decoder = image::ImageReader::with_format(file, image::ImageFormat::Png)
                    .into_decoder()?;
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
                    return Err(
                        format!("{} has different canvas dimensions", path.display()).into(),
                    );
                }
                let layer = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
                layers.push(layer);
            }
            SpriteStack::from_layers(&layers)?
        }
        _ => return Err("supply one OBJ or a bottom-to-top list of PNG layers".into()),
    };
    let bytes = codec::encode(&stack)?;
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create_new(output)?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
        drop(file);
        let _ = fs::remove_file(output);
        return Err(error.into());
    }
    println!("generated {} ({} bytes)", output.display(), bytes.len());
    Ok(())
}
