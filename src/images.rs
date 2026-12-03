//! The game's interface images as PNG: portraits, banners, emblems, patches and icons, by their sprite names.
//!
//! The game lists them in `ui/textures/common/*.xml`: each `<Atlas texture="...">` holds `<Sprite name rect>`s cut
//! out of one texture, or names an SVG file for the icons.

use std::collections::HashSet;
use std::path::Path;

use clap::ValueEnum;

use crate::archive::{Archives, key};
use crate::pictures::{read_texture, tags, text, write_png};
use crate::{R, texture};

#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    /// player portraits
    Portraits,
    /// profile banner backgrounds
    Banners,
    /// the emblems (stamps) laid on profile banners
    Emblems,
    /// the patches (medals) awarded during battles
    Patches,
    /// weapon, module and perk icons
    Icons,
}

fn lists(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Portraits => &["player_avatar"],
        Kind::Banners => &["profile_banners_bg"],
        Kind::Emblems => &["profile_banners_stamp"],
        Kind::Patches => &["medals_icon"],
        Kind::Icons => &["svg_icon_module_weapon", "svg_icon_module", "svg_icon_module_skill"],
    }
}

/// a sprite's name and rect: x, y, width, height
type Sprite = (String, [u32; 4]);

/// (texture, sprites) of every `<Atlas>` of a list
fn atlases(xml: &str) -> Vec<(String, Vec<Sprite>)> {
    // drop comments first: they may quote tags
    let mut clean = String::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<!--") {
        clean.push_str(&rest[..i]);
        rest = rest[i..].find("-->").map_or("", |j| &rest[i + j + 3..]);
    }
    clean.push_str(rest);
    clean.split("<Atlas").skip(1).filter_map(|block| {
        let head = block.split('>').next()?;
        let texture = crate::pictures::attrs(head).remove("texture")?;
        let body = block.split("</Atlas>").next().unwrap_or("");
        let sprites = tags(body, "Sprite").filter_map(|a| {
            let r: Vec<u32> = a.get("rect")?.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            Some((a.get("name")?.clone(), r.try_into().ok()?))
        }).collect();
        Some((texture, sprites))
    }).collect()
}

/// a file name from the game: plain, nothing that leaves the output folder
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

pub fn run(game: &Path, kind: Kind, out: &Path, filter: Option<&str>, size: u32) -> R<()> {
    let ar = Archives::open(game)?;
    std::fs::create_dir_all(out)?;
    let filter = filter.map(key);
    let wanted = |name: &str| filter.as_ref().is_none_or(|f| key(name).contains(f.as_str()));
    let (mut done, mut skipped) = (0, 0);
    let mut seen = HashSet::new();
    for list in lists(kind) {
        for (tex, sprites) in atlases(&text(&ar, &format!("ui/textures/common/{list}.xml"))?) {
            let result = if let Some(svg) = tex.strip_suffix(".svg") {
                // an icon: one picture per SVG file, named after it
                let name = svg.rsplit('/').next().unwrap_or(svg).to_string();
                if !plain(&name) || !wanted(&name) || !seen.insert(name.clone()) {
                    continue;
                }
                icon(&ar, &tex, size).and_then(|(w, h, px)| write_png(&out.join(format!("{name}.png")), w, h, &px)).map(|()| 1)
            } else {
                let todo: Vec<_> = sprites.into_iter().filter(|(n, _)| plain(n) && wanted(n) && seen.insert(n.clone())).collect();
                if todo.is_empty() {
                    continue;
                }
                cut(&ar, &tex, &todo, out)
            };
            match result {
                Ok(n) => done += n,
                Err(e) => {
                    eprintln!("skip {tex}: {e}");
                    skipped += 1;
                }
            }
        }
    }
    println!("{done} images written to {}, {skipped} skipped", out.display());
    Ok(())
}

/// cuts sprites out of a texture -> how many were written
fn cut(ar: &Archives, tex: &str, sprites: &[Sprite], out: &Path) -> R<usize> {
    let t = read_texture(ar, tex)?.ok_or("not in the game's archives")?;
    let px = texture::rgba(&t)?;
    let mut n = 0;
    for (name, [x, y, w, h]) in sprites {
        // a few of the game's rects run past the texture's edge: keep the part inside
        let (w, h) = ((*w).min(t.width.saturating_sub(*x)), (*h).min(t.height.saturating_sub(*y)));
        if w == 0 || h == 0 {
            eprintln!("skip {name}: outside the {}x{} texture", t.width, t.height);
            continue;
        }
        let row = t.width as usize * 4;
        let part: Vec<u8> = (*y as usize..(y + h) as usize)
            .flat_map(|r| &px[r * row + *x as usize * 4..r * row + (x + w) as usize * 4])
            .copied()
            .collect();
        write_png(&out.join(format!("{name}.png")), w, h, &part)?;
        n += 1;
    }
    Ok(n)
}

/// an SVG drawn so its longer side is `size` px -> (width, height, RGBA8)
fn icon(ar: &Archives, path: &str, size: u32) -> R<(u32, u32, Vec<u8>)> {
    use resvg::{tiny_skia, usvg};
    let data = ar.read(path)?.ok_or("not in the game's archives")?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default())?;
    let s = tree.size();
    let scale = size as f32 / s.width().max(s.height());
    let (w, h) = (((s.width() * scale).round() as u32).max(1), ((s.height() * scale).round() as u32).max(1));
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("bad size")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let px = pixmap.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    Ok((w, h, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_lists() {
        let a = atlases(r#"<?xml version="1.0"?>
<!-- old: <Atlas texture="ignored"> -->
<Atlas texture="ui/textures/a/b" dynamic="true">
  <Sprite name="b" rect="0 0 720 160" />
  <Sprite name="b_1" rect="560 0 160 160" />
</Atlas>
<Atlas texture="ui/textures/svg/c.svg">
  <Sprite name="svg_c_32x32" rect="0 0 32 32" />
</Atlas>"#);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].0, "ui/textures/a/b");
        assert_eq!(a[0].1, vec![("b".to_string(), [0, 0, 720, 160]), ("b_1".to_string(), [560, 0, 160, 160])]);
        assert_eq!(a[1].0, "ui/textures/svg/c.svg");
        assert!(plain("medal_x") && !plain("../x") && !plain("a/b") && !plain(".x"));
    }
}
