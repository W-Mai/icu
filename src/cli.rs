use crate::arguments::{EncodeFramesArgs, PngCompressionMode, PngMode, SubCommands, parse_args};
use crate::converter::{ImageFormatCategory, ImageFormats, OutputFileFormatCategory};
use crate::image_viewer::show_image;
use eframe::egui::DroppedFile;
use icu_lib::endecoder::{EnDecoder, common, find_endecoder, lvgl};
use icu_lib::midata::MiData;
use icu_lib::{EncoderParams, endecoder};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn process() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(
        match args.verbose {
            0 => "error",
            1 => "warn",
            2 => "info",
            3 => "debug",
            _ => "trace",
        },
    ))
    .init();

    let commands = args.commands.ok_or("No subcommand provided")?;

    match &commands {
        SubCommands::Info { file, input_format } => {
            let data = fs::read(file)?;
            let info = get_info_with(data, *input_format)?;

            let yaml = serde_yaml::to_string(&info)?;

            println!("{yaml}");
        }
        SubCommands::Show {
            files,
            input_format,
        } => {
            let files = match files {
                None => {
                    vec![]
                }
                Some(files) => files
                    .iter()
                    .map(|file| DroppedFile {
                        path: Some(file.into()),
                        ..Default::default()
                    })
                    .collect::<Vec<DroppedFile>>(),
            };

            show_image(files, *input_format);
        }
        SubCommands::Convert {
            input_files,
            input_format,
            output_folder,
            override_output,
            output_category,
            output_format,
            output_stride_align,
            layers,
            resolution,
            lod,
            material_ramps,
            output_color_format,
            output_compressed_method,
            mirx_coding,
            mirx_quality,
            stdout,
            dither,
            lvgl_version,
            png_mode,
            png_compression,
            quality,
            background,
        } => {
            // calculate converting time
            let total_start_time = std::time::Instant::now();

            let mut user_duration = 0.0;
            let mut converted_files = 0;

            let input_folder = input_files
                .first()
                .filter(|&path| input_files.len() == 1 && Path::new(path).is_dir())
                .map(|path| Path::new(path).to_path_buf());

            use crate::sprite_stack::cli as sprites;
            if (*layers || resolution.is_some() || !lod.is_empty())
                && *output_format != ImageFormats::MIRX
            {
                return Err("sprite conversion requires -F mirx".into());
            }
            if *layers
                && !input_files.iter().all(|file| {
                    Path::new(file).is_file() && sprites::has_extension(Path::new(file), "png")
                })
            {
                return Err("--layers requires an ordered list of PNG files".into());
            }
            if resolution.is_some()
                && !input_files.iter().all(|file| {
                    Path::new(file).is_file() && sprites::has_extension(Path::new(file), "obj")
                })
            {
                return Err("--resolution requires OBJ inputs".into());
            }
            if !lod.is_empty()
                && !*layers
                && !input_files.iter().all(|file| {
                    let path = Path::new(file);
                    path.is_file()
                        && (sprites::has_extension(path, "obj")
                            || sprites::has_extension(path, "mirx"))
                })
            {
                return Err(
                    "--lod requires a sprite MIRX, OBJ, or PNG slices with --layers".into(),
                );
            }
            let ramps = crate::sprite_stack::codec::lod::parse_ramps(
                material_ramps.as_deref().unwrap_or(""),
            )?;
            let mut first_error = None;
            let file_or_folder = if input_folder.is_some() {
                "folder"
            } else {
                "file"
            };
            log::trace!("{file_or_folder} to be converted: {input_files:#?}");
            log::info!("Start converting {file_or_folder}");
            log::info!("");

            // A layer group has one destination, named after its bottom layer.
            let outputs = if *layers {
                &input_files[..1]
            } else {
                input_files
            };
            deal_input_file_paths(outputs, &input_folder, |file_path| {
                let file_path = Path::new(&file_path);

                // calculate converting time
                let start_time = std::time::Instant::now();

                let output_file_path = match deal_path_without_extension(
                    file_path,
                    &input_folder,
                    output_folder.clone(),
                ) {
                    Ok(path) => path.with_extension(output_format.get_file_extension()),
                    Err(error) => {
                        log::error!(
                            "Cannot determine output for {}: {error}",
                            file_path.display()
                        );
                        first_error.get_or_insert(error);
                        return std::ops::ControlFlow::Continue(());
                    }
                };

                let output_file_exists = output_file_path.exists();
                let should_convert = !output_file_exists || *override_output || *stdout;

                if should_convert {
                    if output_file_exists && !*stdout {
                        log::warn!(
                            "Override output file <{}> for converting <{}>",
                            output_file_path.to_string_lossy(),
                            file_path.to_string_lossy()
                        );
                    }
                } else {
                    first_error.get_or_insert_with(|| {
                        format!("output file already exists: {}", output_file_path.display()).into()
                    });
                    log::error!(
                        "Can't convert <{}> to <{}>, output file already exists",
                        file_path.to_string_lossy(),
                        output_file_path.to_string_lossy()
                    );
                }

                if should_convert {
                    if let Err(e) = (|| -> Result<(), Box<dyn std::error::Error>> {
                        let sprite = *layers
                            || !lod.is_empty()
                            || (*output_format == ImageFormats::MIRX
                                && sprites::has_extension(file_path, "obj"));
                        let data = if sprite {
                            if *input_format != ImageFormatCategory::Auto
                                || output_color_format.is_some()
                                || dither.is_some()
                                || *mirx_coding != crate::arguments::MirxCodingMode::Raw
                                || *output_stride_align != 1
                            {
                                return Err("sprite conversion uses an automatically detected source and a raw MIRX atlas with the original layer colors".into());
                            }
                            let base = if *layers {
                                sprites::encode_layers(input_files)?
                            } else if sprites::has_extension(file_path, "mirx") {
                                sprites::read_model_document(file_path)?
                            } else {
                                sprites::encode_model(file_path, *resolution)?
                            };
                            if lod.is_empty() {
                                base
                            } else {
                                crate::sprite_stack::codec::lod::bake(&base, lod, &ramps)?
                            }
                        } else {
                            let params = EncoderParams::new()
                                .with_stride_align(*output_stride_align)
                                .with_dither(*dither)
                                .with_color_format(
                                    (*output_color_format).map(|f| f.into()).unwrap_or_default(),
                                )
                                .with_compress(
                                    (*output_compressed_method)
                                        .map(|t| t.into())
                                        .unwrap_or_default(),
                                )
                                .with_mirx_coding((*mirx_coding).into_coding(*mirx_quality))
                                .with_lvgl_version((*lvgl_version).into())
                                .with_png_color_mode(match png_mode.unwrap_or(PngMode::Rgba) {
                                    PngMode::Rgba => icu_lib::PngColorMode::Rgba,
                                    PngMode::Rgb => icu_lib::PngColorMode::Rgb,
                                    PngMode::Preserve => icu_lib::PngColorMode::Preserve,
                                    PngMode::Indexed1 => icu_lib::PngColorMode::Indexed(1),
                                    PngMode::Indexed2 => icu_lib::PngColorMode::Indexed(2),
                                    PngMode::Indexed4 => icu_lib::PngColorMode::Indexed(4),
                                    PngMode::Indexed8 => icu_lib::PngColorMode::Indexed(8),
                                })
                                .with_png_compression(
                                    match png_compression.unwrap_or(PngCompressionMode::Balanced) {
                                        PngCompressionMode::Fast => icu_lib::PngCompression::Fast,
                                        PngCompressionMode::Balanced => {
                                            icu_lib::PngCompression::Balanced
                                        }
                                        PngCompressionMode::Best => icu_lib::PngCompression::Best,
                                    },
                                )
                                .with_jpeg_quality(quality.unwrap_or(85))
                                .with_jpeg_background(background.unwrap_or([255, 255, 255]));

                            let data = fs::read(file_path)?;
                            let ed = output_format.get_endecoder();
                            let mid = decode_with(data, *input_format)?;
                            let preserve_indexed_png = output_format == &ImageFormats::PNG
                                && matches!(png_mode, Some(PngMode::Preserve));
                            let preserve_indexed_mirx = output_format == &ImageFormats::MIRX
                                && matches!(
                                    output_color_format,
                                    Some(
                                        crate::converter::OutputColorFormats::I1
                                            | crate::converter::OutputColorFormats::I2
                                            | crate::converter::OutputColorFormats::I4
                                            | crate::converter::OutputColorFormats::I8
                                    )
                                );
                            let mid = if output_format != &ImageFormats::LVGL
                                && !preserve_indexed_png
                                && !preserve_indexed_mirx
                            {
                                match mid {
                                    MiData::INDEXED(indexed) => MiData::RGBA(indexed.rgba),
                                    mid => mid,
                                }
                            } else {
                                mid
                            };
                            if preserve_indexed_png && !matches!(mid, MiData::INDEXED(_)) {
                                return Err("--png-mode preserve requires indexed input".into());
                            }
                            let data = mid.encode_into(ed, params);
                            if data.is_empty() {
                                return Err(
                                    "the selected output profile cannot encode this input".into()
                                );
                            }

                            data
                        };

                        match output_category {
                            OutputFileFormatCategory::Common | OutputFileFormatCategory::Bin => {
                                if *stdout {
                                    std::io::stdout().write_all(&data)?;
                                } else if *override_output {
                                    fs::write(&output_file_path, data)?;
                                } else {
                                    let mut file = fs::File::create_new(&output_file_path)?;
                                    if let Err(error) = file.write_all(&data) {
                                        drop(file);
                                        let _ = fs::remove_file(&output_file_path);
                                        return Err(error.into());
                                    }
                                }
                            }
                            OutputFileFormatCategory::C_Array => {
                                return Err("C_Array output format is not supported yet".into());
                            }
                        }
                        Ok(())
                    })() {
                        log::error!(
                            "Failed to convert <{}> to <{}>: {}",
                            file_path.to_string_lossy(),
                            output_file_path.to_string_lossy(),
                            e
                        );
                        first_error.get_or_insert(e);
                    }
                }

                let end_time = std::time::Instant::now();
                let duration = end_time - start_time;
                user_duration += duration.as_secs_f64();
                let output_format_str = if output_format == &ImageFormats::LVGL {
                    format!(
                        "LVGL.{:?}({:?})",
                        lvgl_version,
                        (*output_color_format).unwrap() // safe to unwrap because it's required
                    )
                } else {
                    format!("{output_format:?}")
                };
                log::info!(
                    "took {:.6}s for converting <{}> to <{}> with format <{}>",
                    duration.as_secs_f64(),
                    file_path.to_string_lossy(),
                    output_file_path.to_string_lossy(),
                    output_format_str
                );

                converted_files += 1;
                if !*stdout {
                    std::ops::ControlFlow::Continue(())
                } else {
                    log::error!(
                        "stdout is set, only one file <{}> can be converted",
                        file_path.to_string_lossy()
                    );
                    std::ops::ControlFlow::Break(())
                }
            });

            if let Some(error) = first_error {
                return Err(error);
            }
            let end_time = std::time::Instant::now();
            let duration = end_time - total_start_time;
            log::info!("");
            log::info!("Total converting time:");
            log::info!(
                "\tConsuming  : {:.6}s for {} files",
                duration.as_secs_f64(),
                converted_files
            );
            log::info!("\tUser   time: {user_duration:.6}s");
            log::info!(
                "\tSystem time: {:.6}s",
                duration.as_secs_f64() - user_duration
            );
        }
        SubCommands::EncodeFrames(args) => encode_frames_command(args)?,
        SubCommands::BakeFont {
            ttf,
            charset,
            charset_file,
            size,
            bit_depth,
            spread,
            min_ppem,
            max_ppem,
            format,
            output_folder,
            override_output,
        } => {
            bake_font_command(
                ttf,
                charset,
                charset_file,
                *size,
                *bit_depth,
                *spread,
                *min_ppem,
                *max_ppem,
                *format,
                output_folder.as_deref(),
                *override_output,
            )?;
        }
        SubCommands::MergeFonts { inputs, output } => {
            merge_fonts_command(inputs, output)?;
        }
    }

    Ok(())
}

fn deal_input_file_paths<F: FnMut(&String) -> std::ops::ControlFlow<()>>(
    input_files: &[String],
    input_folder: &Option<PathBuf>,
    mut deal_func: F,
) {
    if let Some(folder) = input_folder {
        let mut folder_list = vec![folder.to_path_buf()];

        while !folder_list.is_empty() {
            if let Some(folder) = folder_list.pop() {
                folder.read_dir().unwrap().for_each(|entry| {
                    let entry = entry.unwrap();
                    let path = entry.path();
                    if path.is_file() {
                        let path_string = path.to_string_lossy().into();
                        if let std::ops::ControlFlow::Break(_) = deal_func(&path_string) {}
                    } else if path.is_dir() {
                        folder_list.push(path);
                    }
                });
            }
        }
    } else {
        input_files
            .iter()
            .filter_map(|file_name| {
                let metadata = fs::metadata(file_name);

                match metadata {
                    Ok(metadata) => {
                        if metadata.is_dir() {
                            log::trace!("{file_name} is a directory, skip it");
                            return None;
                        }
                        Some(file_name.clone())
                    }
                    Err(_) => {
                        log::error!("File not found: {file_name}");
                        None
                    }
                }
            })
            .try_for_each(|file_name| deal_func(&file_name))
            .break_value();
    }
}

fn deal_path_without_extension(
    file_path: &Path,
    folder: &Option<PathBuf>,
    output_folder: Option<String>,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let full_path = file_path.canonicalize()?;
    if !file_path.exists() {
        return Err(format!("File not found: {}", file_path.to_string_lossy()).into());
    }

    let file_folder = match folder {
        None => Path::new(&file_path),
        Some(folder) => full_path.strip_prefix(folder.canonicalize()?)?,
    }
    .parent()
    .ok_or("Unable to get parent folder of input file")?;

    let file_name = file_path.file_name().unwrap_or_default();
    let output_file_name = Path::new(file_name).with_extension("PLACEHOLDER");
    let mut output_file_path = file_folder.join(&output_file_name);

    if let Some(output_folder) = output_folder {
        let output_folder = match folder {
            None => Path::new(&output_folder).to_path_buf(),
            Some(_) => Path::new(&output_folder).join(file_folder),
        };

        if !output_folder.exists() {
            fs::create_dir_all(&output_folder)?;
        }

        output_file_path = output_folder.join(&output_file_name);
    }

    Ok(output_file_path)
}

fn decode_with(
    data: Vec<u8>,
    input_format: ImageFormatCategory,
) -> Result<MiData, Box<dyn std::error::Error>> {
    match input_format {
        ImageFormatCategory::Auto => {
            let ed = find_endecoder(&data);
            Ok(ed.ok_or("No supported endecoder found")?.decode(data))
        }
        ImageFormatCategory::Common => Ok(MiData::decode_from(&common::AutoDetect {}, data)),
        ImageFormatCategory::LVGL_V9 => Ok(MiData::decode_from(&lvgl::LVGL {}, data)),
    }
}

fn get_info_with(
    data: Vec<u8>,
    input_format: ImageFormatCategory,
) -> Result<endecoder::ImageInfo, Box<dyn std::error::Error>> {
    match input_format {
        ImageFormatCategory::Auto => {
            let ed = find_endecoder(&data);
            Ok(ed.ok_or("No endecoder found")?.info(&data))
        }
        ImageFormatCategory::Common => Ok(common::AutoDetect {}.info(&data)),
        ImageFormatCategory::LVGL_V9 => Ok(lvgl::LVGL {}.info(&data)),
    }
}

fn encode_frames_command(args: &EncodeFramesArgs) -> Result<(), Box<dyn std::error::Error>> {
    use icu_lib::endecoder::common::animation;
    use icu_lib::endecoder::mirui::frames::{self, FramesOptions};
    use icu_lib::mirx::types::ByteAlignment;

    let output = Path::new(&args.output);
    if output.exists() && !args.override_output {
        return Err(format!(
            "output file already exists: {} (use --override-output to replace it)",
            output.display()
        )
        .into());
    }
    let source = fs::read(&args.input)?;
    let animation =
        animation::decode(&source)?.ok_or("input is not an animated GIF, APNG, or WebP")?;
    let input_alignment = ByteAlignment::new(args.input_align).map_err(|_| {
        format!(
            "input alignment must be a nonzero power of two: {}",
            args.input_align
        )
    })?;
    let mut options = FramesOptions::new()
        .with_format(args.format.color_format())
        .with_timebase(args.timebase)
        .with_default_duration(args.default_duration)
        .with_play_count(args.play_count)
        .with_max_delta_frames(args.max_delta_frames)
        .with_input_alignment(input_alignment);
    options = match args.tile.dimensions() {
        Some((width, height)) => options.with_tiles(width, height),
        None => options.without_tiles(),
    };
    if let Some(quality) = args.quality {
        options = options.with_quality(quality);
    }
    let encoded = frames::encode(&animation, options)?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(output, encoded.bytes())?;
    println!(
        "generated {} ({} frames, {}x{}, {} bytes)",
        output.display(),
        animation.frames().len(),
        animation.width(),
        animation.height(),
        encoded.bytes().len()
    );
    for report in encoded.reports() {
        println!(
            "  frame {}: {:?} / {:?}, body {} B, stored {} B, recovery {}",
            report.frame(),
            report.storage(),
            report.encoding(),
            report.encoded_bytes(),
            report.stored_bytes(),
            report.delta_frames()
        );
    }
    Ok(())
}

fn bake_font_command(
    ttf: &str,
    charset: &str,
    charset_file: &Option<String>,
    size: u16,
    bit_depth: u8,
    spread: Option<u16>,
    min_ppem: Option<u16>,
    max_ppem: Option<u16>,
    format: crate::arguments::BakeFormat,
    output_folder: Option<&str>,
    override_output: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use icu_lib::endecoder::mirui::font_bake::{FontBakeKind, FontBakeParams, bake_font};

    let ttf_bytes = fs::read(ttf)?;
    let charset_str = match charset_file {
        Some(path) => fs::read_to_string(path)?,
        None => charset.to_string(),
    };
    let chars = crate::font_charset::parse(&charset_str);

    let kind = match format {
        crate::arguments::BakeFormat::Sdf => FontBakeKind::SignedDistance,
        crate::arguments::BakeFormat::Gray => FontBakeKind::Coverage,
    };
    let valid_bd = match kind {
        FontBakeKind::SignedDistance => bit_depth == 8,
        FontBakeKind::Coverage => matches!(bit_depth, 1 | 2 | 4 | 8),
    };
    if !valid_bd {
        return Err(format!(
            "bit_depth {bit_depth} invalid for format {:?} (sdf: 8, gray: 1|2|4|8)",
            format
        )
        .into());
    }
    let spread = spread.unwrap_or((size / 4).max(1));

    let params = FontBakeParams {
        kind,
        source_size: size,
        bit_depth,
        spread,
        min_ppem,
        max_ppem,
        charset: chars,
        face_index: 0,
        #[cfg(not(target_arch = "wasm32"))]
        variations: Vec::new(),
    };
    let font = bake_font(&ttf_bytes, &params)?;
    let mut document =
        icu_lib::mirx::Document::new_with_limits(&icu_lib::mirx::reader::PayloadLimits::HOST);
    let id = document
        .push_font_with_flags(&font, icu_lib::mirx::ChunkFlags::CRITICAL)
        .map_err(|error| format!("failed to add MIRX font: {error:?}"))?;
    document
        .set_primary(id)
        .map_err(|error| format!("failed to select MIRX font: {error:?}"))?;
    let mirx_bytes = document
        .encode(&icu_lib::mirx::document::EncodeOptions::new())
        .map_err(|error| format!("failed to encode MIRX font: {error:?}"))?;

    let ttf_path = Path::new(ttf);
    let stem = ttf_path.file_stem().unwrap_or_default().to_string_lossy();
    let suffix = match kind {
        FontBakeKind::SignedDistance => "sdf",
        FontBakeKind::Coverage => "coverage",
    };
    let out_name = format!("{stem}_{suffix}_{size}.mirx");
    let out_path = match output_folder {
        Some(dir) => Path::new(dir).join(&out_name),
        None => ttf_path.with_file_name(&out_name),
    };
    if out_path.exists() && !override_output {
        return Err(format!(
            "output {} exists; pass --override-output to replace",
            out_path.display()
        )
        .into());
    }
    fs::write(&out_path, &mirx_bytes)?;
    println!(
        "wrote {} bytes to {} ({} raster glyphs, {} mapped scalars, format={:?}, source_size={}, bit_depth={})",
        mirx_bytes.len(),
        out_path.display(),
        font.face().raster_count(),
        font.cmap().len(),
        kind,
        size,
        bit_depth,
    );
    Ok(())
}

fn merge_fonts_command(inputs: &[String], output: &str) -> Result<(), Box<dyn std::error::Error>> {
    use icu_lib::endecoder::mirui::font_bake::merge_font_chunks;
    let mut input_bytes: Vec<Vec<u8>> = Vec::with_capacity(inputs.len());
    for path in inputs {
        input_bytes.push(fs::read(path)?);
    }
    let merged = merge_font_chunks(&input_bytes)?;
    fs::write(output, &merged)?;
    println!(
        "merged {} fonts into {} ({} bytes)",
        inputs.len(),
        output,
        merged.len(),
    );
    Ok(())
}
