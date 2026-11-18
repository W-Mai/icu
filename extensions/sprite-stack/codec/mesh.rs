use std::collections::HashMap;

use image::Rgba;

use super::{MAX_RESOLUTION, PackedAtlas, SpriteStack};

type Point = [f64; 3];
const MAX_GEOMETRY: usize = 200_000;
const MAX_SAMPLES: usize = 32 * 1024 * 1024;
const MAX_CROSSINGS: usize = 2 * 1024 * 1024;
const NEUTRAL: [u8; 3] = [184, 192, 200];

/// Triangulated OBJ positions and optional per-vertex sRGB colors.
#[derive(Debug, PartialEq)]
pub struct ObjMesh {
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
    colors: Vec<[u8; 3]>,
    bounds: [Point; 2],
}

fn orient(a: Point, b: Point, p: Point, i: usize, j: usize) -> f64 {
    (b[i] - a[i]) * (p[j] - a[j]) - (b[j] - a[j]) * (p[i] - a[i])
}

impl ObjMesh {
    /// OBJ positions, indexed by each triangle.
    pub fn vertices(&self) -> &[[f64; 3]] {
        &self.vertices
    }

    /// Triangulated faces with validated position indices.
    pub fn triangles(&self) -> &[[usize; 3]] {
        &self.triangles
    }

    /// One sRGB color for each position.
    pub fn colors(&self) -> &[[u8; 3]] {
        &self.colors
    }

    /// Minimum and maximum coordinates of positions used by faces.
    pub fn bounds(&self) -> [[f64; 3]; 2] {
        self.bounds
    }

    /// Reads polygonal geometry, including relative OBJ face indices and RGB vertices.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 32 * 1024 * 1024 {
            return Err("OBJ exceeds 32 MiB".into());
        }
        let mut mesh = Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
            colors: Vec::new(),
            bounds: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
        };
        for (n, line) in text.lines().enumerate() {
            let mut words = line.split('#').next().unwrap_or("").split_whitespace();
            let error = |reason: &str| format!("OBJ line {}: {reason}", n + 1);
            match words.next() {
                Some("v") => {
                    if mesh.vertices.len() >= MAX_GEOMETRY {
                        return Err(error("vertex limit exceeded"));
                    }
                    let mut data = [0.; 6];
                    let mut len = 0;
                    for word in words {
                        let dest = data
                            .get_mut(len)
                            .ok_or_else(|| error("expected XYZ, XYZW, or XYZ RGB"))?;
                        *dest = word
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .ok_or_else(|| error("invalid vertex component"))?;
                        len += 1;
                    }
                    let mut pos = [data[0], data[1], data[2]];
                    let mut color = NEUTRAL;
                    match len {
                        3 => (),
                        4 if data[3] != 0. => {
                            pos = pos.map(|v| v / data[3]);
                        }
                        6 if data[3..6].iter().all(|&v| (0.0..=1.0).contains(&v)) => {
                            color = std::array::from_fn(|i| (data[i + 3] * 255.).round() as u8);
                        }
                        _ => {
                            return Err(error("expected XYZ, nonzero XYZW, or unit-range XYZ RGB"));
                        }
                    }
                    if !pos.iter().all(|v| v.is_finite()) {
                        return Err(error("vertex coordinate out of range"));
                    }
                    mesh.vertices.push(pos);
                    mesh.colors.push(color);
                }
                Some("f") => {
                    let mut face = Vec::new();
                    for word in words {
                        if face.len() >= 64 {
                            return Err(error("polygon exceeds 64 vertices; triangulate it first"));
                        }
                        let idx = word
                            .split('/')
                            .next()
                            .and_then(|v| v.parse::<i64>().ok())
                            .ok_or_else(|| error("invalid face index"))?;
                        let index = if idx > 0 {
                            idx - 1
                        } else {
                            mesh.vertices.len() as i64 + idx
                        };
                        if !(0..mesh.vertices.len() as i64).contains(&index) {
                            return Err(error("face index out of range"));
                        }
                        face.push(index as usize);
                    }
                    if face.len() < 3 || mesh.triangles.len() + face.len() - 2 > MAX_GEOMETRY {
                        return Err(error("invalid face size or triangle limit exceeded"));
                    }
                    triangulate(&mesh.vertices, &mut face, &mut mesh.triangles).map_err(error)?;
                }
                Some("l" | "p" | "curv" | "curv2" | "surf") => {
                    return Err(error("only polygonal surfaces can be sliced"));
                }
                _ => (), // Texture coordinates, normals, groups, and material names do not affect geometry.
            }
        }
        if mesh.triangles.is_empty() {
            return Err("OBJ contains no faces".into());
        }
        for &i in mesh.triangles.iter().flatten() {
            for (axis, v) in mesh.vertices[i].into_iter().enumerate() {
                mesh.bounds[0][axis] = mesh.bounds[0][axis].min(v);
                mesh.bounds[1][axis] = mesh.bounds[1][axis].max(v);
            }
        }
        if (0..3).any(|i| !(mesh.bounds[1][i] - mesh.bounds[0][i]).is_finite()) {
            return Err("mesh bounds overflow".into());
        }
        Ok(mesh)
    }

    /// Samples opaque surfaces and fills closed components. Y is the layer axis; X and Z map to atlas columns and rows.
    pub fn slice(&self, longest_axis: u16) -> Result<SpriteStack, String> {
        if !(1..=MAX_RESOLUTION).contains(&longest_axis) {
            return Err(format!("resolution must be between 1 and {MAX_RESOLUTION}"));
        }
        let [low, high] = self.bounds;
        let extent: Point = std::array::from_fn(|i| high[i] - low[i]);
        let longest = extent.into_iter().fold(0., f64::max);
        if !longest.is_finite() || longest <= 0. {
            return Err("mesh has invalid bounds".into());
        }
        let dims = extent.map(|v| ((v / longest * f64::from(longest_axis)).ceil() as u32).max(1));
        let points: Vec<Point> = self
            .vertices
            .iter()
            .map(|v| std::array::from_fn(|i| (v[i] - low[i]) / longest * f64::from(longest_axis)))
            .collect();
        let [w, ny, h] = dims;
        let mut atlas = PackedAtlas::new([w as u16, h as u16], ny as u16)?;
        let solid = closed_triangles(&self.vertices, &self.triangles);
        let mut crossings = vec![Vec::<(f64, [u8; 3])>::new(); (w * h) as usize];
        let mut hits = 0;
        let mut has_surface = false;
        let mut remaining = MAX_SAMPLES;
        for (ids, is_closed) in self.triangles.iter().zip(solid) {
            let p = ids.map(|i| points[i]);
            let color = std::array::from_fn(|c| {
                ((u16::from(self.colors[ids[0]][c])
                    + u16::from(self.colors[ids[1]][c])
                    + u16::from(self.colors[ids[2]][c]))
                    / 3) as u8
            });
            let areas = [
                orient(p[0], p[1], p[2], 1, 2),
                orient(p[0], p[1], p[2], 2, 0),
                orient(p[0], p[1], p[2], 0, 1),
            ];
            let axis = (0..3)
                .max_by(|&a, &b| areas[a].abs().total_cmp(&areas[b].abs()))
                .unwrap();
            if areas[axis] == 0. {
                continue;
            }
            has_surface = true;
            for k in 0..3 {
                let a = p[k];
                let b = p[(k + 1) % 3];
                let steps = (0..3)
                    .map(|i| (b[i] - a[i]).abs().ceil() as usize)
                    .max()
                    .unwrap()
                    .max(1);
                remaining = remaining
                    .checked_sub(steps + 1)
                    .ok_or("OBJ exceeds slice sampling budget")?;
                for i in 0..=steps {
                    let t = i as f64 / steps as f64;
                    let q = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t);
                    paint(&mut atlas, dims, q, color);
                }
            }
            sample_plane(p, dims, axis, &mut remaining, |q| {
                paint(&mut atlas, dims, q, color);
                Ok(())
            })?;
            if is_closed && areas[1] != 0. {
                sample_plane(p, dims, 1, &mut remaining, |q| {
                    if hits >= MAX_CROSSINGS {
                        return Err("OBJ exceeds solid intersection budget".into());
                    }
                    crossings[(q[2] as u32 * w + q[0] as u32) as usize].push((q[1], color));
                    hits += 1;
                    Ok(())
                })?;
            }
        }
        if !has_surface {
            return Err("mesh contains no nondegenerate triangles".into());
        }
        for (xz, column) in crossings.iter_mut().enumerate() {
            column.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let x = xz as u32 % w;
            let z = xz as u32 / w;
            for extent in column.as_chunks::<2>().0 {
                let lo = (extent[0].0 - 0.5).ceil().max(0.) as u32;
                let hi = (extent[1].0 - 0.5).ceil().max(0.) as u32;
                let [r, g, b] = extent[0].1;
                for y in lo..hi.min(ny) {
                    let px = atlas.pixel_mut(x, y, z);
                    if px[3] == 0 {
                        *px = Rgba([r, g, b, 255]);
                    }
                }
            }
        }
        Ok(atlas.finish())
    }
}

// Ear clipping accepts concave simple polygons in either winding.
fn triangulate(
    vertices: &[Point],
    face: &mut Vec<usize>,
    out: &mut Vec<[usize; 3]>,
) -> Result<(), &'static str> {
    if face.len() > 3 {
        let mut area = [0.; 3];
        for k in 1..face.len() - 1 {
            for (axis, acc) in area.iter_mut().enumerate() {
                *acc += orient(
                    vertices[face[0]],
                    vertices[face[k]],
                    vertices[face[k + 1]],
                    (axis + 1) % 3,
                    (axis + 2) % 3,
                );
            }
        }
        let axis = (0..3)
            .max_by(|&i, &j| area[i].abs().total_cmp(&area[j].abs()))
            .unwrap();
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        if !area[axis].is_finite() || area[axis] == 0. {
            return Err("degenerate or non-simple polygon");
        }
        let sign = area[axis].signum();
        while face.len() > 3 {
            let n = face.len();
            let Some(k) = (0..n).find(|&k| {
                let corners = [face[(k + n - 1) % n], face[k], face[(k + 1) % n]];
                let [a, b, c] = corners.map(|v| vertices[v]);
                orient(a, b, c, i, j) * sign > 0.
                    && !face.iter().filter(|v| !corners.contains(v)).any(|&v| {
                        let p = vertices[v];
                        orient(a, b, p, i, j) * sign >= 0.
                            && orient(b, c, p, i, j) * sign >= 0.
                            && orient(c, a, p, i, j) * sign >= 0.
                    })
            }) else {
                return Err("cannot triangulate polygon; supply non-intersecting faces");
            };
            out.push([face[(k + n - 1) % n], face[k], face[(k + 1) % n]]);
            face.remove(k);
        }
    }
    out.push([face[0], face[1], face[2]]);
    Ok(())
}

fn find(sets: &mut [usize], mut i: usize) -> usize {
    while i != sets[i] {
        sets[i] = sets[sets[i]];
        i = sets[i];
    }
    i
}

fn closed_triangles(vertices: &[Point], triangles: &[[usize; 3]]) -> Vec<bool> {
    // Face exports can split the same position at UV seams or hard normals.
    // Join exact positions for topology only. Surface colors still use the original vertices.
    let ids: Vec<_> = {
        let mut positions = HashMap::new();
        vertices
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let key = p.map(|c| if c == 0. { 0 } else { c.to_bits() });
                *positions.entry(key).or_insert(i)
            })
            .collect()
    };
    let mut sets: Vec<_> = (0..triangles.len()).collect();
    let mut edges = HashMap::<(usize, usize), (usize, usize)>::new();
    for (face, triangle) in triangles.iter().enumerate() {
        let t = triangle.map(|i| ids[i]);
        for j in 0..3 {
            let (a, b) = (t[j], t[(j + 1) % 3]);
            let (first, count) = edges.entry((a.min(b), a.max(b))).or_insert((face, 0));
            if *count > 0 {
                let r = find(&mut sets, *first);
                let s = find(&mut sets, face);
                sets[s] = r;
            }
            *count += 1;
        }
    }
    let mut closed = vec![true; triangles.len()];
    for ((a, b), (face, count)) in edges {
        if count != 2 || a == b {
            closed[find(&mut sets, face)] = false;
        }
    }
    (0..triangles.len())
        .map(|i| closed[find(&mut sets, i)])
        .collect()
}

fn paint(atlas: &mut PackedAtlas, dims: [u32; 3], p: Point, [r, g, b]: [u8; 3]) {
    let [x, y, z] = std::array::from_fn(|i| (p[i] as u32).min(dims[i] - 1));
    *atlas.pixel_mut(x, y, z) = Rgba([r, g, b, 255]);
}

fn sample_plane(
    mut tri: [Point; 3],
    dims: [u32; 3],
    axis: usize,
    budget: &mut usize,
    mut emit: impl FnMut(Point) -> Result<(), String>,
) -> Result<(), String> {
    let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut area = orient(tri[0], tri[1], tri[2], i, j);
    if area == 0. {
        return Ok(());
    }
    if area < 0. {
        tri.swap(1, 2);
        area = -area;
    }
    let [a, b, c] = tri;
    let range = |k: usize| {
        let lo = (a[k].min(b[k]).min(c[k]) - 0.5).ceil().max(0.) as u32;
        let hi = ((a[k].max(b[k]).max(c[k]) - 0.5).floor() + 1.).max(0.) as u32;
        lo.min(dims[k])..hi.min(dims[k])
    };
    let ir = range(i);
    let jr = range(j);
    *budget = budget
        .checked_sub(ir.len() * jr.len())
        .ok_or("OBJ exceeds slice sampling budget")?;
    let top_left = |p: Point, q: Point| p[j] < q[j] || (p[j] == q[j] && p[i] > q[i]);
    let include = [top_left(b, c), top_left(c, a), top_left(a, b)];
    for v in jr {
        for u in ir.clone() {
            let mut p = [0.; 3];
            p[i] = f64::from(u) + 0.5;
            p[j] = f64::from(v) + 0.5;
            let edge = [
                orient(b, c, p, i, j),
                orient(c, a, p, i, j),
                orient(a, b, p, i, j),
            ];
            if edge
                .iter()
                .zip(include)
                .all(|(&e, inclusive)| e > 0. || (e == 0. && inclusive))
            {
                p[axis] = (edge[0] * a[axis] + edge[1] * b[axis] + edge[2] * c[axis]) / area;
                emit(p)?;
            }
        }
    }
    Ok(())
}
