//! The game's models ("TCF MODEL" chunk files, `.mdl`), their materials (`.mdf`) and skins (`.skins`).

use std::collections::HashMap;

use crate::{R, u32_at};

pub struct Mesh {
    pub material: usize,
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
}

pub struct Model {
    /// x0 y0 z0 _ x1 y1 z1 _
    pub bbox: [f32; 8],
    /// level of detail 0 only
    pub meshes: Vec<Mesh>,
}

fn u16_at(d: &[u8], o: usize) -> R<u16> {
    Ok(u16::from_le_bytes(d.get(o..o + 2).ok_or("read past the end")?.try_into()?))
}

fn f32_at(d: &[u8], o: usize) -> R<f32> {
    Ok(f32::from_bits(u32_at(d, o)?))
}

fn half(h: u16) -> f32 {
    let (s, e, m) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as i32, (h & 0x3ff) as f32);
    let v = match e {
        0 => m / 1024.0 * 2f32.powi(-14),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    };
    if s == 1 { -v } else { v }
}

/// one vertex element -> up to four values
fn element(d: &[u8], o: usize, etype: u8) -> R<[f32; 4]> {
    let b = |n: usize| d.get(o..o + n).ok_or("vertex past the end of its stream");
    let mut v = [0f32; 4];
    match etype {
        2 | 3 => {
            for (i, x) in v.iter_mut().take(etype as usize).enumerate() {
                *x = f32_at(d, o + 4 * i)?;
            }
        }
        5 => b(4)?.iter().enumerate().for_each(|(i, &x)| v[i] = x as f32 / 255.0),
        6 => b(4)?.iter().enumerate().for_each(|(i, &x)| v[i] = x as f32),
        // byte4n, signed: the QTangent quaternions come out unit length only this way
        20 => b(4)?.iter().enumerate().for_each(|(i, &x)| v[i] = (x as i8).max(-127) as f32 / 127.0),
        9 | 0x0a => {
            for (i, x) in v.iter_mut().take(if etype == 9 { 2 } else { 4 }).enumerate() {
                *x = u16_at(d, o + 2 * i)? as i16 as f32 / 32767.0;
            }
        }
        15 | 16 => {
            for (i, x) in v.iter_mut().take(if etype == 15 { 2 } else { 4 }).enumerate() {
                *x = half(u16_at(d, o + 2 * i)?);
            }
        }
        _ => return Err(format!("vertex element type {etype}").into()),
    }
    Ok(v)
}

pub fn parse(d: &[u8]) -> R<Model> {
    if d.get(..4) != Some(b"TCF ") {
        return Err("not a TCF model".into());
    }
    let (version, count, table) = (u32_at(d, 0x10)?, u32_at(d, 0x14)? as usize, u32_at(d, 0x18)? as usize);
    let mut head = None;
    let mut meshes = Vec::new();
    for i in 0..count {
        let (t, size, off) = (u32_at(d, table + 16 * i)?, u32_at(d, table + 16 * i + 4)? as usize, u32_at(d, table + 16 * i + 8)? as usize);
        let c = d.get(off..off + size).ok_or("chunk past the end")?;
        match t {
            0xd => head = Some(c),
            0 => meshes.push(c),
            _ => {}
        }
    }
    let h = head.ok_or("no model header")?;
    let mut bbox = [0f32; 8];
    for (i, b) in bbox.iter_mut().enumerate() {
        *b = f32_at(h, 4 * i)?;
    }
    let (lods, ext) = (*h.get(0x4e).ok_or("short header")?, *h.get(0x4f).ok_or("short header")?);
    // level of detail 0: up to the first mesh of level 1 when the header says (v9), else until a material repeats
    let lod1 = if version == 9 && ext == 0 && lods > 1 { Some(u16_at(h, 0x50)? as usize) } else { None };
    let mut out: Vec<Mesh> = Vec::new();
    for (i, m) in meshes.iter().enumerate() {
        let mesh = parse_mesh(m)?;
        if lod1.is_some_and(|n| i >= n) || (lod1.is_none() && out.iter().any(|o| o.material == mesh.material)) {
            break;
        }
        out.push(mesh);
    }
    Ok(Model { bbox, meshes: out })
}

fn parse_mesh(m: &[u8]) -> R<Mesh> {
    let (material, vc, ic, ns) =
        (u32_at(m, 0x40)? as usize, u32_at(m, 0x44)? as usize, u32_at(m, 0x48)? as usize, u32_at(m, 0x4c)? as usize);
    let mut streams = Vec::new();
    let mut p = 0x70;
    for _ in 0..ns {
        let stride = *m.get(p + 0x3f).ok_or("stream past the end")? as usize;
        streams.push((p + 0x40, stride));
        p = (p + 0x40 + stride * vc + 3) & !3;
    }
    let idx = (0..ic).map(|i| u16_at(m, p + 2 * i).map(u32::from)).collect::<R<Vec<u32>>>()?;
    if idx.iter().any(|&i| i as usize >= vc) {
        return Err("index past the vertices".into());
    }
    // the declaration: (type, usage, stream, offset) per element; 0 position, 3 normal, 4 uv, 9 QTangent
    let mut attr: HashMap<u8, Vec<[f32; 4]>> = HashMap::new();
    for e in m[..0x3c].as_chunks::<4>().0 {
        let (etype, usage, stream, off) = (e[0], e[1], e[2] as usize, e[3] as usize);
        if *e == [0, 0, 0, 0] || ![0, 3, 4, 9].contains(&usage) || attr.contains_key(&usage) {
            continue;
        }
        let &(start, stride) = streams.get(stream).ok_or("element in a missing stream")?;
        attr.insert(usage, (0..vc).map(|v| element(m, start + v * stride + off, etype)).collect::<R<_>>()?);
    }
    let pos = attr.get(&0).ok_or("no positions")?.iter().map(|v| [v[0], v[1], v[2]]).collect();
    let nrm = if let Some(n) = attr.get(&3) {
        n.iter().map(|v| [v[0], v[1], v[2]]).collect()
    } else if let Some(q) = attr.get(&9) {
        // QTangent: a unit quaternion (x, y, z, w); the normal is q·(0, 0, 1)
        q.iter().map(|&[x, y, z, w]| [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)]).collect()
    } else {
        vec![[0.0; 3]; vc]
    };
    let uv = attr.get(&4).map_or_else(|| vec![[0.0; 2]; vc], |u| u.iter().map(|v| [v[0], v[1]]).collect());
    Ok(Mesh { material, pos, nrm, uv, idx })
}

/// `<Parameter name="...">value</Parameter>` of each `<Material>`, in slot order
pub fn materials(mdf: &str) -> Vec<HashMap<String, String>> {
    mdf.split("<Material").skip(1).filter(|b| b.starts_with(|c: char| c.is_whitespace() || c == '>')).map(|block| {
        let block = block.split("</Material>").next().unwrap_or("");
        block.split("<Parameter").skip(1).filter_map(|p| {
            let name = p.split("name=\"").nth(1)?.split('"').next()?;
            let value = p.split_once('>')?.1.split('<').next()?;
            Some((name.to_string(), value.trim().to_string()))
        }).collect()
    }).collect()
}

/// the material file of the model's default skin: `skin default <name>` in `<model>.skins`, else `<model>.mdf`
pub fn default_mdf(model: &str, skins: Option<&str>) -> String {
    let dir = model.rsplit_once('/').map_or("", |(d, _)| d);
    skins
        .and_then(|s| s.lines().find_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            (w.len() == 3 && w[0] == "skin" && w[1] == "default").then(|| format!("{dir}/{}.mdf", w[2]))
        }))
        .unwrap_or_else(|| format!("{model}.mdf"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qtangent_is_signed() {
        // the quaternion turning +Z to +X: 90° about Y = (0, sin 45°, 0, cos 45°), as signed bytes
        let q = element(&[0, 90, 0, 90], 0, 20).unwrap();
        assert!((q[1] - 90.0 / 127.0).abs() < 1e-6);
        let n = element(&[0, 0xa6, 0, 90], 0, 20).unwrap(); // -90
        assert!((n[1] + 90.0 / 127.0).abs() < 1e-6);
        assert_eq!(element(&[0x80, 0, 0, 0], 0, 20).unwrap()[0], -1.0);
    }

    #[test]
    fn halves() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert_eq!(half(0x3800), 0.5);
    }

    #[test]
    fn mdf_and_skins() {
        let m = materials(r#"<?xml version="1.0"?><Materials>
  <Material guid="x"><Parameter name="Invisible" type="pin">1</Parameter></Material>
  <Material guid="x"><Parameter name="DiffuseSampler">a/b_a</Parameter><Parameter name="User6" type="pin">2</Parameter></Material>
</Materials>"#);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0]["Invisible"], "1");
        assert_eq!(m[1]["DiffuseSampler"], "a/b_a");
        assert_eq!(m[1]["User6"], "2");
        assert_eq!(default_mdf("m/w/w", Some("skin default w\nskin left w_left\n")), "m/w/w.mdf");
        assert_eq!(default_mdf("m/w/w", Some("skin skin w_skin\nskin default w_b\n")), "m/w/w_b.mdf");
        assert_eq!(default_mdf("m/w/w", None), "m/w/w.mdf");
    }
}
