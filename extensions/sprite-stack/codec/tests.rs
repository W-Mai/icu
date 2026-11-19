use super::*;
use image::Rgba;
use mirui_sprite_stack_format::{CHUNK_TYPE, relocation_policy};
use mirx::{ChunkType, extension::Extension};

const CUBE: &str = "v 0 0 0 1 0 0\nv 1 0 0 1 0 0\nv 1 0 1 1 0 0\nv 0 0 1 1 0 0\n\
v 0 1 0 1 0 0\nv 1 1 0 1 0 0\nv 1 1 1 1 0 0\nv 0 1 1 1 0 0\n\
f 1 2 3 4\nf 5 8 7 6\nf 1 5 6 2\nf 2 6 7 3\nf 3 7 8 4\nf -5 -1 -4 -8\n";

#[test]
fn closed_cube_fills_voxel_centers_including_face_diagonals() {
    let stack = SpriteStack::from_obj(CUBE, 8).unwrap();
    assert_eq!(stack.canvas, [8, 8]);
    assert_eq!(stack.layers.len(), 8);
    for layer in &stack.layers {
        for y in layer.y()..layer.bottom() {
            for x in layer.x()..layer.right() {
                assert_eq!(stack.atlas.get_pixel(x, y).0, [255, 0, 0, 255]);
            }
        }
    }
    let source = ObjMesh::parse(CUBE).unwrap();
    use std::fmt::Write;
    let mut split = String::from("v -99 -99 -99\n");
    for triangle in source.triangles() {
        for &n in triangle {
            let [x, y, z] = source.vertices()[n];
            let [r, g, b] = source.colors()[n].map(|v| f64::from(v) / 255.0);
            writeln!(split, "v {x} {y} {z} {r} {g} {b}").unwrap();
        }
        split.push_str("f -3 -2 -1\n");
    }
    let split = ObjMesh::parse(&split).unwrap();
    assert_eq!(split.bounds(), source.bounds());
    assert_eq!(split.slice(8).unwrap(), stack);
}

#[test]
fn open_and_concave_faces_retain_uncovered_space_and_layer_order() {
    let foot = "v 0 0 0\nv 4 0 0\nv 4 0 1\nv 1 0 1\nv 1 0 4\nv 0 0 4\nf 1 2 3 4 5 6\n";
    let stack = SpriteStack::from_obj(
        &format!("{foot}v 0 4 0\nv 1 4 0\nv 0 4 1\nf -3/-1 -2/-1 -1/-1"),
        8,
    )
    .unwrap();
    assert_eq!(stack.layers.len(), 8);
    assert!(stack.layers[1..7].iter().all(|r| r.is_empty()));
    let (x, y) = (stack.layers[0].x(), stack.layers[0].y());
    assert_eq!(stack.atlas.get_pixel(x + 6, y + 6)[3], 0);
    assert_eq!(stack.atlas.get_pixel(x + 6, y + 1)[3], 255);
    assert_eq!(stack.atlas.get_pixel(x + 1, y + 6)[3], 255);
    assert!(!stack.layers[7].is_empty());
    let sideways = SpriteStack::from_obj("v 0 0 0\nv 0 2 0\nv 0 2 4\nf 1 2 3", 8).unwrap();
    assert_eq!(sideways.canvas, [1, 8]);
    assert_eq!(sideways.layers.len(), 4);
}

#[test]
fn png_layers_round_trip_through_a_primary_image_and_checked_geometry() {
    let layer = RgbaImage::from_pixel(2, 2, Rgba([0, 30, 200, 255]));
    let mut stack =
        SpriteStack::from_layers(&[layer.clone(), RgbaImage::new(2, 2), layer.clone(), layer])
            .unwrap();
    assert_eq!(stack.atlas.dimensions(), (4, 4));
    stack.pivot = [-0.5, 1.25];
    stack.spacing = 0.75;
    let data = encode(&stack).unwrap();
    let reader = Reader::open_with(
        &data,
        &ReadOptions::new().with_payload_limits(PayloadLimits::HOST),
    )
    .unwrap();
    assert_eq!(
        reader.primary().unwrap().unwrap().chunk_type(),
        ChunkType::IMAGE
    );
    let ext = reader
        .chunks()
        .find(|c| c.chunk_type() == CHUNK_TYPE)
        .unwrap();
    assert_eq!(
        &ext.payload()[..24],
        &[
            83, 83, 84, 75, 1, 0, 2, 0, 2, 0, 4, 0, 128, 255, 255, 255, 64, 1, 0, 0, 192, 0, 0, 0
        ]
    );
    assert!(stack.layers[1].is_empty());
    assert_eq!(decode(&data).unwrap().unwrap(), stack);
    let mut corrupt = data.clone();
    corrupt[ext.payload_offset() as usize + 4] = 2;
    assert!(decode(&corrupt).is_err());
    assert!(decode(b"another image").unwrap().is_none());
}

#[test]
fn indexed_atlases_use_their_palette_and_require_binary_alpha() {
    use mirx::image::{ColorDescription, RawImageAsset, SurfaceDescriptor};

    let template =
        SpriteStack::from_layers(&[RgbaImage::from_pixel(2, 1, Rgba([0, 0, 0, 255]))]).unwrap();
    let bytes = encode(&template).unwrap();
    let reader = Reader::open(&bytes).unwrap();
    let descriptor = reader
        .chunks()
        .find(|chunk| chunk.chunk_type() == CHUNK_TYPE)
        .unwrap()
        .payload();
    for (layout, samples) in [
        (SampleLayout::I1, &[0x40][..]),
        (SampleLayout::I2, &[0x10][..]),
        (SampleLayout::I4, &[0x01][..]),
        (SampleLayout::I8, &[0x00, 0x01][..]),
    ] {
        let surface = SurfaceDescriptor::new(2, 1, layout, ColorDescription::SRGB).unwrap();
        let mut palette = vec![0; layout.color_table_entries().unwrap() as usize * 4];
        for alpha in [255, 33] {
            palette[4..8].copy_from_slice(&[70, 30, 210, alpha]);
            let mut doc = Document::new();
            let id = doc
                .push_image(&RawImageAsset::new(surface, &[samples]).with_color_table(&palette))
                .unwrap();
            doc.set_primary(id).unwrap();
            let policy = relocation_policy();
            doc.push_extension(Extension::borrowed(CHUNK_TYPE, descriptor).with_policy(policy))
                .unwrap();
            let bytes = doc.encode(&mirx::document::EncodeOptions::new()).unwrap();
            if alpha == 255 {
                let sprite = decode(&bytes).unwrap().unwrap();
                assert_eq!(sprite.atlas.as_raw(), &[0, 0, 0, 0, 70, 30, 210, 255]);
                assert_eq!(sprite.layers, template.layers);
                let baked = lod::bake(&bytes, &[1, 2], &[]).unwrap();
                let coarse = lod::preview(&baked, 2).unwrap();
                assert_eq!(coarse.get_pixel(0, 0).0, [70, 30, 210, 255]);
                assert_eq!(coarse.get_pixel(1, 0), coarse.get_pixel(0, 0));
            } else {
                assert!(decode(&bytes).is_err());
                assert!(lod::bake(&bytes, &[1, 2], &[]).is_err());
            }
        }
    }
}

#[test]
fn rejects_invalid_mesh_dimensions_alpha_and_descriptor_ranges() {
    assert!(ObjMesh::parse("v 0 0 0\nf 1 1 -4").is_err());
    assert!(ObjMesh::parse("v inf 0 0\nf 1 1 1").is_err());
    assert!(SpriteStack::from_obj("v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3", 16).is_err());
    assert!(SpriteStack::from_obj(CUBE, 0).is_err());
    assert!(SpriteStack::from_obj(CUBE, MAX_RESOLUTION + 1).is_err());
    assert!(PackedAtlas::new([u16::MAX, 128], 3).is_err());
    assert!(
        SpriteStack::from_layers(&[RgbaImage::from_pixel(1, 1, Rgba([5, 6, 7, 254]))]).is_err()
    );
    let mut stack = SpriteStack::from_layers(&[RgbaImage::new(1, 1); 1]).unwrap();
    stack.layers[0] = Region::new(1, 0, 0, 0).unwrap();
    assert!(encode(&stack).is_err());
    stack.layers = vec![Region::new(0, 0, 0, 0).unwrap(); 3];
    stack.spacing = 8388607.;
    assert!(encode(&stack).is_err());
    stack.spacing = 1.;
    stack.pivot = [-8388608., 0.];
    assert!(encode(&stack).is_err());
}

#[test]
fn rebaking_changes_only_detail_levels_and_previews_clipped_blocks() {
    let mut layer = RgbaImage::new(3, 1);
    layer.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    layer.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
    layer.put_pixel(2, 0, Rgba([0, 255, 0, 255]));
    let base =
        encode(&SpriteStack::from_layers(&[layer.clone(), RgbaImage::new(3, 1)]).unwrap()).unwrap();
    let baked = lod::bake(&base, &[1, 2, 4], &[]).unwrap();
    assert_eq!(lod::recipe(&baked).unwrap().steps, [1, 2, 4]);
    let preview = lod::preview(&baked, 2).unwrap();
    assert_eq!(preview.get_pixel(1, 0), layer.get_pixel(0, 0));
    assert_eq!(preview.get_pixel(2, 0), layer.get_pixel(2, 0));
    let chunks = |data: &[u8]| {
        Reader::open(data)
            .unwrap()
            .chunks()
            .filter(|c| c.chunk_type() != mirui_sprite_stack_format::lod::CHUNK_TYPE)
            .map(|c| (c.chunk_type(), c.payload().to_vec()))
            .collect::<Vec<_>>()
    };
    assert_eq!(chunks(&base), chunks(&baked));
    let revised = lod::bake(&baked, &[1, 3], &[]).unwrap();
    assert_eq!(lod::recipe(&revised).unwrap().steps, [1, 3]);
    assert_eq!(chunks(&revised), chunks(&base));
    let removed = lod::bake(&revised, &[1], &[]).unwrap();
    assert_eq!(lod::recipe(&removed).unwrap().steps, [1]);
    assert_eq!(chunks(&removed), chunks(&base));
    assert!(lod::bake(&base, &[1, 2], &[[1, 2]]).is_err());
}
