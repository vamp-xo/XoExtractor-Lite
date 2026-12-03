//! Item pictures of parts, drawn from the game's own models the way the game draws them: the camera and placement
//! of `gamedata/screenshot_settings.xml`, the light of the map `levels/maps/screenshot`, transparent background.

use std::collections::HashMap;
use std::path::Path;

use crate::archive::{Archives, key};
use crate::render::{Draw, Gpu, Vertex};
use crate::{R, model, texture};

/// supersampling: drawn this many times larger, then averaged down
const SS: u32 = 4;

/// the `name="value"` attributes of one tag
pub fn attrs(tag: &str) -> HashMap<String, String> {
    let parts: Vec<&str> = tag.split('"').collect();
    parts.chunks(2).filter_map(|c| {
        let k = c[0].trim_end().strip_suffix('=')?.rsplit(char::is_whitespace).next()?;
        Some((k.to_string(), c.get(1)?.to_string()))
    }).collect()
}

/// every `<name ...>` tag of a text, as attributes (the game's xml files are not always well-formed: several roots)
pub fn tags<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = HashMap<String, String>> + 'a {
    text.split('<').skip(1).filter_map(move |t| {
        let t = t.split('>').next()?;
        t.strip_prefix(name).filter(|rest| rest.starts_with(char::is_whitespace)).map(attrs)
    })
}

fn num(a: &HashMap<String, String>, k: &str) -> f32 {
    a.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

pub fn text(ar: &Archives, path: &str) -> R<String> {
    let d = ar.read(path)?.ok_or_else(|| format!("{path} is not in the game's archives"))?;
    Ok(String::from_utf8_lossy(&d).trim_start_matches('\u{feff}').to_string())
}

pub fn read_texture(ar: &Archives, name: &str) -> R<Option<texture::Texture>> {
    let Some(tfh) = ar.read(&format!("{name}.tfh"))? else { return Ok(None) };
    let tfd = ar.read(&format!("{name}.tfd"))?.unwrap_or_default();
    Ok(Some(texture::read(&tfh, &tfd).map_err(|e| format!("{name}: {e}"))?))
}

// row-vector 3x3 maths, as the game's (p' = p·M)
type M3 = [[f32; 3]; 3];
fn mm(a: M3, b: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
fn vm(p: [f32; 3], m: M3) -> [f32; 3] {
    std::array::from_fn(|j| (0..3).map(|k| p[k] * m[k][j]).sum())
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// the game's turn order: yaw, then pitch, then roll (degrees)
fn euler(y: f32, p: f32, r: f32) -> M3 {
    let (y, p, r) = (y.to_radians(), p.to_radians(), r.to_radians());
    let ry = [[y.cos(), 0.0, -y.sin()], [0.0, 1.0, 0.0], [y.sin(), 0.0, y.cos()]];
    let rx = [[1.0, 0.0, 0.0], [0.0, p.cos(), p.sin()], [0.0, -p.sin(), p.cos()]];
    let rz = [[r.cos(), r.sin(), 0.0], [-r.sin(), r.cos(), 0.0], [0.0, 0.0, 1.0]];
    mm(mm(ry, rx), rz)
}

pub struct Camera {
    /// horizontal field of view, degrees; the picture is square
    fov: f32,
    yaw: f32,
    pitch: f32,
    min_dist: f32,
    dist_scale: f32,
}

/// where the model goes: model space -> view space (right-handed, looking down -Z)
pub fn placement(cam: &Camera, bbox: [f32; 8], entry: &HashMap<String, String>, wheel: bool) -> impl Fn([f32; 3], bool) -> [f32; 3] + use<> {
    let c: [f32; 3] = std::array::from_fn(|k| (bbox[k] + bbox[k + 4]) / 2.0);
    let [w, h, d]: [f32; 3] = std::array::from_fn(|k| bbox[k + 4] - bbox[k]);
    let tv = (cam.fov / 2.0).to_radians().tan();
    // shortcut: the box leaves out attached children (preview_children); fine for single-model parts
    let dist = cam.min_dist.max(cam.dist_scale * (0.5 * w.hypot(d) / tv).max(0.5 * w.min(d).hypot(h) / tv));
    let flip = |k: &str| if num(entry, k) != 0.0 { -1.0 } else { 1.0 };
    let mirror = [[flip("mirrorX"), 0.0, 0.0], [0.0, flip("mirrorY"), 0.0], [0.0, 0.0, flip("mirrorZ")]];
    let half = if wheel { [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]] } else { euler(0.0, 0.0, 0.0) }; // wheels: a half turn
    let m = mm(mm(mm(mirror, half), euler(num(entry, "dYaw"), num(entry, "dPitch"), num(entry, "dRoll"))), euler(cam.yaw, cam.pitch, 0.0));
    // the camera, turned by the entry: degrees, 345 = 15° up
    let wrap = |a: f32| ((a + 180.0).rem_euclid(360.0) - 180.0).to_radians();
    let (cy, cp) = (wrap(num(entry, "camYaw")), wrap(num(entry, "camPitch")));
    let fwd = [cy.sin() * cp.cos(), -cp.sin(), cy.cos() * cp.cos()];
    let r = cross([0.0, 1.0, 0.0], fwd);
    let right = r.map(|v| v / dot(r, r).sqrt());
    let up = cross(fwd, right);
    let (dx, dy, dz) = (num(entry, "dx"), num(entry, "dy"), num(entry, "dz"));
    let at: [f32; 3] = std::array::from_fn(|k| (dist + dz) * fwd[k] + dx * right[k] + dy * up[k]);
    move |p, is_normal| {
        let q = if is_normal { vm(p, m) } else { let q = vm([p[0] - c[0], p[1] - c[1], p[2] - c[2]], m); std::array::from_fn(|k| q[k] + at[k]) };
        [dot(q, right), dot(q, up), -dot(q, fwd)] // the one mirror: the game's axes are left-handed
    }
}

struct Part {
    id: String,
    model: String,
    wheel: bool,
    glow: f32,
}

fn read_parts(path: &Path) -> R<Vec<Part>> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head: Vec<&str> = lines.next().ok_or("empty parts list")?.split('\t').map(str::trim).collect();
    let col = |name: &str| head.iter().position(|h| *h == name);
    let (id, model) = (col("id").ok_or("parts list: no id column")?, col("model").ok_or("parts list: no model column")?);
    let (et, gl) = (col("editor_type"), col("preview_emissive_intensity"));
    Ok(lines.map(|l| {
        let f: Vec<&str> = l.split('\t').map(str::trim).collect();
        let get = |i: Option<usize>| i.and_then(|i| f.get(i).copied()).unwrap_or("");
        Part {
            id: get(Some(id)).to_string(),
            model: get(Some(model)).to_string(),
            wheel: get(et) == "wheel",
            glow: get(gl).parse::<f32>().unwrap_or(0.0).clamp(0.0, 1.0), // 0 when absent: no glow
        }
    }).collect())
}

/// the light probe cubes of the picture map: envsettings -> probe id -> its Diffuse and Specular textures
fn probe(ar: &Archives) -> R<(texture::Texture, texture::Texture)> {
    const MAP: &str = "levels/maps/screenshot";
    let env = text(ar, &format!("{MAP}/envsettings.mxml"))?;
    let id = tags(&env, "Item").find_map(|a| a.get("Id").cloned()).ok_or("no probe in the picture map")?;
    let xml = text(ar, &format!("{MAP}/light_probes/{id}.xml"))?;
    let lp = tags(&xml, "LightProbe").next().ok_or("no LightProbe")?;
    let cube = |k: &str| -> R<texture::Texture> {
        let file = lp.get(k).ok_or_else(|| format!("LightProbe has no {k}"))?;
        let name = format!("{MAP}/{}", file.strip_suffix(".dds").unwrap_or(file));
        let t = read_texture(ar, &name)?.ok_or_else(|| format!("{name} is not in the game's archives"))?;
        if t.layers != 6 { return Err(format!("{name} is not a cube").into()) }
        Ok(t)
    };
    Ok((cube("Diffuse")?, cube("Specular")?))
}

pub fn run(game: &Path, parts: &Path, out: &Path, size: u32, gain: f32, software: bool) -> R<()> {
    let ar = Archives::open(game)?;
    let settings = text(&ar, "gamedata/screenshot_settings.xml")?;
    let es = tags(&settings, "EntityScreenshot").next().ok_or("no EntityScreenshot settings")?;
    let cam = Camera {
        fov: num(&es, "initialFov"),
        yaw: num(&es, "initialYaw").to_degrees(),
        pitch: num(&es, "initialPitch").to_degrees(),
        min_dist: num(&es, "minDistanceForScreenshot"),
        dist_scale: num(&es, "distanceScaleForRender"),
    };
    // card pictures are square
    let entries: HashMap<String, HashMap<String, String>> = tags(&settings, "item")
        .filter(|a| a.get("targetSize").is_some_and(|t| t == "Square"))
        .filter_map(|a| Some((key(a.get("modelName")?), a)))
        .collect();
    let (irr, refl) = probe(&ar)?;
    let gpu = Gpu::new(software, &irr, &refl)?;
    eprintln!("drawing on {}", gpu.adapter);
    std::fs::create_dir_all(out)?;
    let parts = read_parts(parts)?;
    let (mut done, mut skipped) = (0, 0);
    for p in &parts {
        match picture(&ar, &gpu, &cam, &entries, p, size, gain) {
            Ok(rgba) => {
                write_png(&out.join(format!("{}.png", p.id)), size, size, &rgba)?;
                done += 1;
            }
            Err(e) => {
                eprintln!("skip {}: {e}", p.id);
                skipped += 1;
            }
        }
    }
    println!("{done} pictures written to {}, {skipped} skipped", out.display());
    Ok(())
}

fn picture(ar: &Archives, gpu: &Gpu, cam: &Camera, entries: &HashMap<String, HashMap<String, String>>, p: &Part, size: u32, gain: f32) -> R<Vec<u8>> {
    if p.id.is_empty() || p.id.contains(['/', '\\', ':', '.']) {
        return Err("not a plain part id".into());
    }
    let mdl = ar.read(&format!("{}.mdl", p.model))?.ok_or_else(|| format!("no model {}", p.model))?;
    let model = model::parse(&mdl).map_err(|e| format!("{}: {e}", p.model))?;
    let skins = ar.read(&format!("{}.skins", p.model))?.map(|s| String::from_utf8_lossy(&s).into_owned());
    let mdf = model::default_mdf(&p.model, skins.as_deref());
    let mats = model::materials(&text(ar, &mdf)?);
    let place = placement(cam, model.bbox, entries.get(&key(&p.model)).unwrap_or(&HashMap::new()), p.wheel);
    let mut textures: HashMap<(String, bool), Option<wgpu::Texture>> = HashMap::new();
    let mut load = |name: Option<&String>, srgb: bool| -> R<()> {
        if let Some(n) = name.filter(|n| !n.is_empty())
            && let std::collections::hash_map::Entry::Vacant(slot) = textures.entry((n.clone(), srgb))
        {
            slot.insert(read_texture(ar, n)?.map(|t| gpu.upload(&t, srgb)).transpose()?);
        }
        Ok(())
    };
    let mut plan = Vec::new();
    for mesh in &model.meshes {
        let Some(mat) = mats.get(mesh.material) else { continue };
        if mat.get("Invisible").is_some_and(|v| v == "1") {
            continue;
        }
        let glass = mat.get("DiffuseSampler").is_some_and(|d| d.to_lowercase().contains("glass"));
        let kind = if mat.contains_key("ColormapSampler") || mat.get("User6").is_some_and(|v| v == "2") { 1 } else if glass { 2 } else { 0 };
        if kind == 1 && p.glow == 0.0 {
            continue;
        }
        load(mat.get("DiffuseSampler"), true)?;
        load(mat.get("NormalSampler"), false)?;
        load(mat.get("SpecularColorSampler"), false)?;
        plan.push((mesh, mat, kind));
    }
    let tex = |name: Option<&String>, srgb: bool| name.and_then(|n| textures.get(&(n.clone(), srgb))?.as_ref());
    let draws: Vec<Draw> = plan.iter().filter_map(|&(mesh, mat, kind)| {
        Some(Draw {
            albedo: tex(mat.get("DiffuseSampler"), true)?, // no colour map: not drawn
            normal: tex(mat.get("NormalSampler"), false),
            spec: tex(mat.get("SpecularColorSampler"), false),
            kind,
            vertices: (0..mesh.pos.len()).map(|i| Vertex { pos: place(mesh.pos[i], false), nrm: place(mesh.nrm[i], true), uv: mesh.uv[i] }).collect(),
            indices: mesh.idx.clone(),
        })
    }).collect();
    if draws.is_empty() {
        return Err("nothing to draw".into());
    }
    let focal = 1.0 / (cam.fov / 2.0).to_radians().tan();
    let big = gpu.draw(&draws, size * SS, focal, gain, 1.5 * p.glow)?;
    Ok(downsample(&big, size))
}

/// SS x SS pixels -> one, averaged with alpha weights so the transparent background does not darken the edges
fn downsample(big: &[u8], size: u32) -> Vec<u8> {
    let (s, w) = (SS as usize, (size * SS) as usize);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size as usize {
        for x in 0..size as usize {
            let mut acc = [0f32; 4];
            for j in 0..s {
                for i in 0..s {
                    let o = ((y * s + j) * w + x * s + i) * 4;
                    let a = big[o + 3] as f32;
                    (0..3).for_each(|k| acc[k] += big[o + k] as f32 * a);
                    acc[3] += a;
                }
            }
            let a = acc[3].max(1e-6);
            out.extend([acc[0] / a, acc[1] / a, acc[2] / a, acc[3] / (s * s) as f32].map(|v| v.round().clamp(0.0, 255.0) as u8));
        }
    }
    out
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> R<()> {
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        Camera { fov: 47.0, yaw: 0.698132f32.to_degrees(), pitch: -0.349066f32.to_degrees(), min_dist: 2.5, dist_scale: 1.0 }
    }

    #[test]
    fn settings_tags() {
        let x = r#"<?xml version="1.0"?>
<EntityScreenshot exposureValue="1.000000" initialFov="47.000000" />
<itemsNode>
  <item modelName="models/a/b" targetSize="Square" dx="0.5" dYaw="180" camPitch="345" />
</itemsNode>"#;
        let es = tags(x, "EntityScreenshot").next().unwrap();
        assert_eq!(num(&es, "initialFov"), 47.0);
        let it: Vec<_> = tags(x, "item").collect();
        assert_eq!(it.len(), 1); // not <itemsNode>
        assert_eq!(it[0]["modelName"], "models/a/b");
        assert_eq!(num(&it[0], "dYaw"), 180.0);
    }

    #[test]
    fn distance_and_centre() {
        // a 1.19 x 1.01 x 2.92 box: the distance is 0.5·√(w² + d²) / tan 23.5° = 3.63, and its centre lands there
        let place = placement(&cam(), [0.0, 0.0, 0.0, 0.0, 1.19, 1.01, 2.92, 0.0], &HashMap::new(), false);
        let v = place([0.595, 0.505, 1.46], false);
        assert!(v[0].abs() < 1e-5 && v[1].abs() < 1e-5 && (v[2] + 3.626).abs() < 0.005, "{v:?}");
    }

    #[test]
    fn camera_looks_down_at_the_front_right() {
        // with the default turn (40°, 20° down), a point above the centre comes out up in the picture; a normal
        // pointing up tilts towards the camera
        let place = placement(&cam(), [-1.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 0.0], &HashMap::new(), false);
        assert!(place([0.0, 1.0, 0.0], false)[1] > 0.0);
        assert!(place([0.0, 1.0, 0.0], true)[2] > 0.0);
    }

    #[test]
    fn downsample_ignores_transparent() {
        let mut big = vec![0u8; (4 * SS * SS) as usize];
        big[..4].copy_from_slice(&[200, 100, 50, 255]); // one solid pixel among transparent black
        let px = downsample(&big, 1);
        assert_eq!(&px[..3], &[200, 100, 50]);
        assert_eq!(px[3], (255.0f32 / 16.0).round() as u8);
    }
}
