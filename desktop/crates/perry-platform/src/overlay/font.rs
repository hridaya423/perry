//! A TrueType reader for overlay text: character map, advances and `glyf`
//! outlines, filled by the software rasterizer. Fonts with only CFF outlines
//! are skipped when looking for a system font.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    Close,
}

pub struct Font {
    data: Vec<u8>,
    units_per_em: f32,
    ascender: f32,
    long_loca: bool,
    loca: usize,
    glyf: usize,
    hmtx: usize,
    metrics: u16,
    glyphs: u16,
    cmap: usize,
    cmap_format: u16,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|v| v as i16)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?, *data.get(at + 3)?]))
}

fn table(data: &[u8], tag: &[u8; 4]) -> Option<usize> {
    let count = u16_at(data, 4)? as usize;
    (0..count).find_map(|i| {
        let record = 12 + i * 16;
        (data.get(record..record + 4)? == tag).then(|| u32_at(data, record + 8).map(|o| o as usize)).flatten()
    })
}

impl Font {
    pub fn parse(data: Vec<u8>) -> Option<Self> {
        let head = table(&data, b"head")?;
        let hhea = table(&data, b"hhea")?;
        let maxp = table(&data, b"maxp")?;
        let cmap = table(&data, b"cmap")?;
        let (cmap, cmap_format) = {
            let count = u16_at(&data, cmap + 2)? as usize;
            let mut best = None;
            for i in 0..count {
                let record = cmap + 4 + i * 8;
                let (platform, encoding) = (u16_at(&data, record)?, u16_at(&data, record + 2)?);
                let offset = cmap + u32_at(&data, record + 4)? as usize;
                let format = u16_at(&data, offset)?;
                let unicode = platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10));
                if unicode && (format == 12 || (format == 4 && best.is_none())) {
                    best = Some((offset, format));
                }
            }
            best?
        };
        Some(Self {
            units_per_em: f32::from(u16_at(&data, head + 18)?.max(1)),
            long_loca: i16_at(&data, head + 50)? == 1,
            ascender: f32::from(i16_at(&data, hhea + 4)?),
            metrics: u16_at(&data, hhea + 34)?,
            glyphs: u16_at(&data, maxp + 4)?,
            loca: table(&data, b"loca")?,
            glyf: table(&data, b"glyf")?,
            hmtx: table(&data, b"hmtx")?,
            cmap,
            cmap_format,
            data,
        })
    }

    /// Points per font unit at `size`.
    pub fn units_scale(&self, size: f32) -> f32 {
        size / self.units_per_em
    }

    pub fn ascender(&self, size: f32) -> f32 {
        self.ascender / self.units_per_em * size
    }

    pub fn glyph(&self, c: char) -> u16 {
        self.lookup(c as u32).unwrap_or(0)
    }

    fn lookup(&self, code: u32) -> Option<u16> {
        let d = &self.data;
        let at = self.cmap;
        if self.cmap_format == 12 {
            let groups = u32_at(d, at + 12)? as usize;
            let (mut low, mut high) = (0, groups);
            while low < high {
                let mid = (low + high) / 2;
                let group = at + 16 + mid * 12;
                let (start, end) = (u32_at(d, group)?, u32_at(d, group + 4)?);
                if code < start {
                    high = mid;
                } else if code > end {
                    low = mid + 1;
                } else {
                    return Some((u32_at(d, group + 8)? + code - start) as u16);
                }
            }
            return None;
        }
        let code = u16::try_from(code).ok()?;
        let segments = (u16_at(d, at + 6)? / 2) as usize;
        let ends = at + 14;
        let starts = ends + segments * 2 + 2;
        let deltas = starts + segments * 2;
        let ranges = deltas + segments * 2;
        let segment = (0..segments).find(|i| u16_at(d, ends + i * 2).is_some_and(|end| end >= code))?;
        let start = u16_at(d, starts + segment * 2)?;
        if start > code {
            return None;
        }
        let delta = u16_at(d, deltas + segment * 2)?;
        let range = u16_at(d, ranges + segment * 2)? as usize;
        if range == 0 {
            return Some(code.wrapping_add(delta));
        }
        let glyph = u16_at(d, ranges + segment * 2 + range + (code - start) as usize * 2)?;
        (glyph != 0).then(|| glyph.wrapping_add(delta))
    }

    /// The advance of `glyph` at `size` points.
    pub fn advance(&self, glyph: u16, size: f32) -> f32 {
        let index = glyph.min(self.metrics.saturating_sub(1)) as usize;
        f32::from(u16_at(&self.data, self.hmtx + index * 4).unwrap_or(0)) / self.units_per_em * size
    }

    pub fn measure(&self, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.advance(self.glyph(c), size)).sum()
    }

    fn glyph_range(&self, glyph: u16) -> Option<(usize, usize)> {
        if glyph >= self.glyphs {
            return None;
        }
        let i = glyph as usize;
        let (start, end) = if self.long_loca {
            (u32_at(&self.data, self.loca + i * 4)? as usize, u32_at(&self.data, self.loca + i * 4 + 4)? as usize)
        } else {
            (
                u16_at(&self.data, self.loca + i * 2)? as usize * 2,
                u16_at(&self.data, self.loca + i * 2 + 2)? as usize * 2,
            )
        };
        (end > start).then_some((self.glyf + start, self.glyf + end))
    }

    /// The outline of `glyph` in font units, y up, transformed by `[a, b, c, d, dx, dy]`.
    pub fn outline(&self, glyph: u16, transform: [f32; 6], out: &mut Vec<Segment>, depth: u8) {
        let Some((start, _)) = self.glyph_range(glyph) else { return };
        let Some(contours) = i16_at(&self.data, start) else { return };
        if contours >= 0 {
            self.simple(start, contours as usize, transform, out);
        } else if depth < 8 {
            self.composite(start + 10, transform, out, depth);
        }
    }

    fn simple(&self, start: usize, contours: usize, t: [f32; 6], out: &mut Vec<Segment>) -> Option<()> {
        let d = &self.data;
        let ends: Vec<usize> =
            (0..contours).map(|i| u16_at(d, start + 10 + i * 2).map(usize::from)).collect::<Option<_>>()?;
        let count = ends.last().map_or(0, |e| e + 1);
        let instructions = u16_at(d, start + 10 + contours * 2)? as usize;
        let mut at = start + 12 + contours * 2 + instructions;
        let mut flags = Vec::with_capacity(count);
        while flags.len() < count {
            let flag = *d.get(at)?;
            at += 1;
            flags.push(flag);
            if flag & 8 != 0 {
                let repeat = *d.get(at)?;
                at += 1;
                flags.extend(std::iter::repeat_n(flag, repeat as usize));
            }
        }
        flags.truncate(count);
        let mut coordinate = |short: u8, same: u8| -> Option<Vec<i32>> {
            let mut value = 0i32;
            let mut values = Vec::with_capacity(count);
            for flag in &flags {
                if flag & short != 0 {
                    let delta = i32::from(*d.get(at)?);
                    at += 1;
                    value += if flag & same != 0 { delta } else { -delta };
                } else if flag & same == 0 {
                    value += i32::from(i16_at(d, at)?);
                    at += 2;
                }
                values.push(value);
            }
            Some(values)
        };
        let xs = coordinate(2, 16)?;
        let ys = coordinate(4, 32)?;
        let map = |i: usize| {
            let (x, y) = (xs[i] as f32, ys[i] as f32);
            (t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5])
        };
        let mut first = 0;
        for end in ends {
            if end < first || end >= count {
                return None;
            }
            let points: Vec<((f32, f32), bool)> = (first..=end).map(|i| (map(i), flags[i] & 1 != 0)).collect();
            emit_contour(&points, out);
            first = end + 1;
        }
        Some(())
    }

    fn composite(&self, mut at: usize, t: [f32; 6], out: &mut Vec<Segment>, depth: u8) -> Option<()> {
        let d = &self.data;
        loop {
            let flags = u16_at(d, at)?;
            let glyph = u16_at(d, at + 2)?;
            at += 4;
            let (dx, dy) = if flags & 1 != 0 {
                let v = (f32::from(i16_at(d, at)?), f32::from(i16_at(d, at + 2)?));
                at += 4;
                v
            } else {
                let v = (f32::from(*d.get(at)? as i8), f32::from(*d.get(at + 1)? as i8));
                at += 2;
                v
            };
            let f2dot14 = |at: usize| i16_at(d, at).map(|v| f32::from(v) / 16384.0);
            let (a, b, c, e) = if flags & 8 != 0 {
                let s = f2dot14(at)?;
                at += 2;
                (s, 0.0, 0.0, s)
            } else if flags & 0x40 != 0 {
                let v = (f2dot14(at)?, 0.0, 0.0, f2dot14(at + 2)?);
                at += 4;
                v
            } else if flags & 0x80 != 0 {
                let v = (f2dot14(at)?, f2dot14(at + 2)?, f2dot14(at + 4)?, f2dot14(at + 6)?);
                at += 8;
                v
            } else {
                (1.0, 0.0, 0.0, 1.0)
            };
            let inner = [a, b, c, e, dx, dy];
            let combined = [
                t[0] * inner[0] + t[2] * inner[1],
                t[1] * inner[0] + t[3] * inner[1],
                t[0] * inner[2] + t[2] * inner[3],
                t[1] * inner[2] + t[3] * inner[3],
                t[0] * inner[4] + t[2] * inner[5] + t[4],
                t[1] * inner[4] + t[3] * inner[5] + t[5],
            ];
            self.outline(glyph, combined, out, depth + 1);
            if flags & 0x20 == 0 {
                return Some(());
            }
        }
    }
}

fn emit_contour(points: &[((f32, f32), bool)], out: &mut Vec<Segment>) {
    let n = points.len();
    if n == 0 {
        return;
    }
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let start_index = points.iter().position(|(_, on)| *on);
    let start = match start_index {
        Some(i) => points[i].0,
        None => mid(points[0].0, points[1 % n].0),
    };
    let offset = start_index.unwrap_or(0);
    out.push(Segment::MoveTo(start.0, start.1));
    let mut control: Option<(f32, f32)> = None;
    for k in 1..=n {
        let (p, on) = points[(offset + k) % n];
        match (on, control) {
            (true, None) => out.push(Segment::LineTo(p.0, p.1)),
            (true, Some(c)) => {
                out.push(Segment::QuadTo(c.0, c.1, p.0, p.1));
                control = None;
            }
            (false, None) => control = Some(p),
            (false, Some(c)) => {
                let m = mid(c, p);
                out.push(Segment::QuadTo(c.0, c.1, m.0, m.1));
                control = Some(p);
            }
        }
    }
    if let Some(c) = control {
        out.push(Segment::QuadTo(c.0, c.1, start.0, start.1));
    }
    out.push(Segment::Close);
}

const LINUX_REGULAR: &[&str] = &[
    "NotoSans-Regular.ttf",
    "Ubuntu-R.ttf",
    "DejaVuSans.ttf",
    "LiberationSans-Regular.ttf",
    "FreeSans.ttf",
];
const LINUX_BOLD: &[&str] =
    &["NotoSans-SemiBold.ttf", "Ubuntu-M.ttf", "NotoSans-Bold.ttf", "DejaVuSans-Bold.ttf", "LiberationSans-Bold.ttf"];
const WINDOWS_REGULAR: &[&str] = &["segoeui.ttf", "arial.ttf"];
const WINDOWS_BOLD: &[&str] = &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"];

fn font_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        let root = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        return vec![root.join("Fonts")];
    }
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(&home).join(".local/share/fonts"));
        dirs.push(PathBuf::from(home).join(".fonts"));
    }
    dirs
}

fn find(dir: &Path, name: &str, depth: u8) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|entry| find(&entry.path(), name, depth - 1))
}

fn load(names: &[&str]) -> Option<Arc<Font>> {
    let dirs = font_dirs();
    names.iter().find_map(|name| {
        dirs.iter()
            .filter_map(|dir| find(dir, name, 3))
            .find_map(|path| std::fs::read(path).ok().and_then(Font::parse))
            .map(Arc::new)
    })
}

/// The system sans-serif face for `weight` (semibold and up use the bold
/// face), loaded once; `None` when no TrueType face is installed.
pub fn system_font(weight: u16) -> Option<Arc<Font>> {
    static CACHE: OnceLock<Mutex<HashMap<bool, Option<Arc<Font>>>>> = OnceLock::new();
    let bold = weight >= 600;
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(bold)
        .or_insert_with(|| {
            let (regular, heavy) =
                if cfg!(windows) { (WINDOWS_REGULAR, WINDOWS_BOLD) } else { (LINUX_REGULAR, LINUX_BOLD) };
            if bold { load(heavy).or_else(|| load(regular)) } else { load(regular) }
        })
        .clone()
}

/// The width of `text` in the system font, for caption layout.
pub fn measure(text: &str, size: f64, weight: u16) -> Option<f64> {
    system_font(weight).map(|font| f64::from(font.measure(text, size as f32)))
}
