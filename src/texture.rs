//! The game's textures: a `.tfh` (header, mip table, the small mips) and a `.tfd` (the large mips).

use wgpu::TextureFormat as F;

use crate::{R, u32_at};

pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub format: F,
    /// 6 for a cube, else 1
    pub layers: u32,
    /// largest mip first; per mip, one slice of bytes per layer
    pub mips: Vec<Vec<Vec<u8>>>,
}

fn format(code: u32) -> Option<F> {
    Some(match code {
        1 | 32 => F::R8Unorm,
        5 => F::Bgra8Unorm,
        6 => F::Bgra8UnormSrgb,
        7 | 8 => F::Bc1RgbaUnorm,
        9 => F::Bc2RgbaUnorm,
        10 => F::Bc3RgbaUnorm,
        11 | 12 => F::Bc1RgbaUnormSrgb,
        13 => F::Bc2RgbaUnormSrgb,
        14 => F::Bc3RgbaUnormSrgb,
        16 => F::Rgba16Float,
        18 => F::Rg8Unorm,
        20 => F::Bc4RUnorm,
        22 => F::Rg11b10Ufloat,
        23 => F::Rgba8Unorm,
        25 => F::Bc7RgbaUnorm,
        26 => F::Bc7RgbaUnormSrgb,
        27 => F::Bc5RgUnorm,
        28 => F::Bc5RgSnorm,
        30 => F::Bc6hRgbUfloat,
        _ => return None,
    })
}

pub fn read(tfh: &[u8], tfd: &[u8]) -> R<Texture> {
    let (w0, w1) = (u32_at(tfh, 0)?, u32_at(tfh, 4)?);
    let (width, height) = ((w0 >> 4) & 0x3fff, w0 >> 18);
    let (mips, in_tfh, code, cube) = ((w1 >> 11) & 0xf, (w1 >> 15) & 0xf, (w1 >> 19) & 0x3f, (w1 >> 25) & 1);
    let format = format(code).ok_or_else(|| format!("texture format code {code}"))?;
    let (bw, bh) = format.block_dimensions();
    if mips == 0 || width % bw != 0 || height % bh != 0 || (w1 >> 26) & 1 == 1 || (w1 & 0x7ff) > 1 && cube == 0 {
        return Err(format!("texture {width}x{height}, {mips} mips: not a plain 2-D texture or cube").into());
    }
    let layers = if cube == 1 { 6 } else { 1 };
    // the table: one (offset, size, pitch, slice) per mip and layer, smallest mip first; the first `in_tfh` mips
    // are in the .tfh
    let mut out = Vec::new();
    for mip in 0..mips {
        let i = mips - 1 - mip; // table order
        let src = if i < in_tfh { tfh } else { tfd };
        let ext = wgpu::Extent3d { width: (width >> mip).max(1), height: (height >> mip).max(1), depth_or_array_layers: 1 }
            .physical_size(format);
        let size = (ext.width / bw * ext.height / bh) as usize * format.block_copy_size(None).ok_or("no block size")? as usize;
        let mut faces = Vec::new();
        for f in 0..layers {
            let off = u32_at(tfh, 8 + 16 * (i * layers + f) as usize)? as usize;
            faces.push(src.get(off..off + size).ok_or("mip past the end of its file")?.to_vec());
        }
        out.push(faces);
    }
    Ok(Texture { width, height, format, layers, mips: out })
}

/// the largest mip of a 2-D texture as RGBA8 rows, top first, values as stored (no colour conversion)
pub fn rgba(t: &Texture) -> R<Vec<u8>> {
    use texture2ddecoder as d;
    let (w, h) = (t.width as usize, t.height as usize);
    let data = &t.mips[0][0];
    let swap = |px: &[u32]| px.iter().flat_map(|p| { let [b, g, r, a] = p.to_le_bytes(); [r, g, b, a] }).collect();
    type Decoder = fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>;
    let block = |f: Decoder| -> R<Vec<u8>> {
        let mut px = vec![0u32; w * h];
        f(data, w, h, &mut px)?;
        Ok(swap(&px))
    };
    let plain = |n: usize, f: &dyn Fn(&[u8]) -> [u8; 4]| -> Vec<u8> { data.chunks_exact(n).take(w * h).flat_map(f).collect() };
    Ok(match t.format.remove_srgb_suffix() {
        F::Bc1RgbaUnorm => block(d::decode_bc1a)?,
        F::Bc2RgbaUnorm => block(d::decode_bc2)?,
        F::Bc3RgbaUnorm => block(d::decode_bc3)?,
        F::Bc4RUnorm => block(d::decode_bc4)?,
        F::Bc5RgUnorm => block(d::decode_bc5)?,
        F::Bc7RgbaUnorm => block(d::decode_bc7)?,
        F::Rgba8Unorm => plain(4, &|p| [p[0], p[1], p[2], p[3]]),
        F::Bgra8Unorm => plain(4, &|p| [p[2], p[1], p[0], p[3]]),
        F::Rg8Unorm => plain(2, &|p| [p[0], p[1], 0, 255]),
        F::R8Unorm => plain(1, &|p| [p[0], p[0], p[0], 255]),
        f => return Err(format!("no PNG conversion for {f:?}").into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header() {
        // an 8x4 BC1 texture with 2 mips, both in the .tfh: mip table smallest first
        let mut tfh = Vec::new();
        tfh.extend((8u32 << 4 | 4 << 18).to_le_bytes());
        tfh.extend((2u32 << 11 | 2 << 15 | 7 << 19).to_le_bytes());
        for (off, size) in [(40u32, 8u32), (48, 16)] {
            [off, size, 0, 0].iter().for_each(|v| tfh.extend(v.to_le_bytes()));
        }
        tfh.extend([1u8; 8]);
        tfh.extend([2u8; 16]);
        let t = read(&tfh, &[]).unwrap();
        assert_eq!((t.width, t.height, t.format, t.layers), (8, 4, F::Bc1RgbaUnorm, 1));
        assert_eq!(t.mips[0][0], vec![2u8; 16]);
        assert_eq!(t.mips[1][0], vec![1u8; 8]);
    }

    #[test]
    fn bgra_to_rgba() {
        let t = Texture { width: 1, height: 1, format: F::Bgra8UnormSrgb, layers: 1, mips: vec![vec![vec![10, 20, 30, 40]]] };
        assert_eq!(rgba(&t).unwrap(), vec![30, 20, 10, 40]);
    }

    #[test]
    fn bc1_solid_block() {
        // colour0 = colour1 = pure red (RGB565 0xF800), every index 0: a 4x4 block of red
        let t = Texture { width: 4, height: 4, format: F::Bc1RgbaUnorm, layers: 1, mips: vec![vec![vec![0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0]]] };
        let px = rgba(&t).unwrap();
        assert_eq!(px.len(), 64);
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
    }
}
