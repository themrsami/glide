//! The things on a PDF page: finding each text, picture and drawing, taking
//! them out for good, finding watermarks, and adding text of our own.
use crate::files::{err, Res};
use crate::media::{self, inherit, load};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Dictionary, Document, Encoding, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::AppHandle;

/// Where an operation is: its number on the page, or inside a drawing that the
/// page uses, the number there too, and so on.
type At = Vec<usize>;
type M = [f64; 6];

fn mul(a: M, b: M) -> M {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}
fn apply(m: M, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}
fn num(o: &Object) -> f64 {
    o.as_float_f64().unwrap_or(0.0)
}
fn nums(o: &[Object]) -> Vec<f64> {
    o.iter().map(num).collect()
}
fn matrix(v: &[f64]) -> M {
    if v.len() < 6 { [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] } else { [v[0], v[1], v[2], v[3], v[4], v[5]] }
}

type Rect = [f64; 4];
const NONE: Rect = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
fn grow(r: &mut Rect, (x, y): (f64, f64)) {
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}
fn join(a: &mut Rect, b: &Rect) {
    grow(a, (b[0], b[1]));
    grow(a, (b[2], b[3]));
}
fn around(m: M, x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let mut r = NONE;
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        grow(&mut r, apply(m, x, y));
    }
    r
}
fn area(r: &Rect) -> f64 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Text,
    Picture,
    Drawing,
}

#[derive(Serialize, Clone)]
pub struct Part {
    kind: Kind,
    text: String,
    rect: Rect,
    at: Vec<At>,
    /// The same on two pages when it looks the same there.
    key: String,
    /// The font of a text, so it can be edited in one like it.
    font: String,
    /// Marked as a watermark by the program that made it.
    #[serde(skip)]
    marked: bool,
    #[serde(skip)]
    faint: bool,
    #[serde(skip)]
    angle: f64,
    #[serde(skip)]
    end: (f64, f64),
    #[serde(skip)]
    size: f64,
}

struct Font<'a> {
    two: bool,
    first: i64,
    widths: Vec<f64>,
    wide: HashMap<u32, f64>,
    other: f64,
    enc: Option<Encoding<'a>>,
}
/// Widths of the letters from space to tilde in Helvetica and Times, which files
/// may use without saying how wide they are.
const HELVETICA: [u16; 95] = [278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584];
const TIMES: [u16; 95] = [250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541];

impl<'a> Font<'a> {
    fn new(d: &'a Document, f: &'a Dictionary) -> Font<'a> {
        let name = |k: &[u8]| f.get_deref(k, d).ok().and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        let enc = f.get_font_encoding(d).ok();
        let int = |f: &Dictionary, k: &[u8]| f.get_deref(k, d).map(num).ok();
        if name(b"Subtype") == "Type0" {
            let mut wide = HashMap::new();
            let mut other = 1000.0;
            let child = f.get_deref(b"DescendantFonts", d).and_then(Object::as_array).ok().and_then(|a| a.first()).and_then(|o| d.dereference(o).ok()).and_then(|o| o.1.as_dict().ok());
            if let Some(c) = child {
                other = int(c, b"DW").unwrap_or(1000.0);
                let w: Vec<&Object> = c.get_deref(b"W", d).and_then(Object::as_array).map(|a| a.iter().filter_map(|o| d.dereference(o).ok().map(|o| o.1)).collect()).unwrap_or_default();
                let mut i = 0;
                while i + 1 < w.len() {
                    let a = num(w[i]) as u32;
                    if let Ok(list) = w[i + 1].as_array() {
                        wide.extend(list.iter().enumerate().map(|(k, o)| (a + k as u32, num(d.dereference(o).map_or(o, |o| o.1)))));
                        i += 2;
                    } else if i + 2 < w.len() {
                        let (b, v) = (num(w[i + 1]) as u32, num(w[i + 2]));
                        wide.extend((a..=b.min(a.saturating_add(70_000))).map(|k| (k, v)));
                        i += 3;
                    } else {
                        break;
                    }
                }
            }
            return Font { two: true, first: 0, widths: vec![], wide, other, enc };
        }
        let mut widths: Vec<f64> = f.get_deref(b"Widths", d).and_then(Object::as_array).map(|a| a.iter().map(|o| num(d.dereference(o).map_or(o, |o| o.1))).collect()).unwrap_or_default();
        let mut first = int(f, b"FirstChar").unwrap_or(0.0) as i64;
        if name(b"Subtype") == "Type3" {
            let k = f.get_deref(b"FontMatrix", d).and_then(Object::as_array).ok().and_then(|a| a.first()).map_or(0.001, num) * 1000.0;
            widths.iter_mut().for_each(|w| *w *= k);
        }
        let base = name(b"BaseFont");
        let mut other = f.get_deref(b"FontDescriptor", d).and_then(Object::as_dict).ok().and_then(|f| int(f, b"MissingWidth")).unwrap_or(0.0);
        if widths.is_empty() {
            first = 32;
            other = if base.contains("Courier") { 600.0 } else { 500.0 };
            if !base.contains("Courier") {
                widths = if base.contains("Times") { TIMES } else { HELVETICA }.iter().map(|&w| w as f64).collect();
            }
        }
        Font { two: false, first, widths, wide: HashMap::new(), other, enc }
    }
    /// Width of each letter in thousandths, and whether it is a space.
    fn letters<'b>(&'b self, s: &'b [u8]) -> Box<dyn Iterator<Item = (f64, bool)> + 'b> {
        if self.two {
            return Box::new(s.chunks(2).map(|c| {
                let k = c.iter().fold(0u32, |a, &b| a << 8 | b as u32);
                (*self.wide.get(&k).unwrap_or(&self.other), false)
            }));
        }
        Box::new(s.iter().map(|&b| {
            let i = b as i64 - self.first;
            (if i >= 0 { self.widths.get(i as usize).copied().unwrap_or(self.other) } else { self.other }, b == 32)
        }))
    }
}

#[derive(Clone)]
struct State {
    ctm: M,
    font: Vec<u8>,
    size: f64,
    tc: f64,
    tw: f64,
    tz: f64,
    tl: f64,
    ts: f64,
    alpha: f64,
}

struct Walk<'a> {
    d: &'a Document,
    parts: Vec<Part>,
    seen: Seen,
    page: Rect,
}

/// What a change needs to know about the operations of a page.
#[derive(Default)]
struct Seen {
    /// What to put in place of a removed text so that the rest stays put.
    gaps: HashMap<At, f64>,
    /// The drawing state at each text, picture and drawing.
    info: HashMap<At, Info>,
    /// For each font, the letters the page shows with it: their codes and widths.
    /// New text in the same font can use only these, as a font in a file often holds no others.
    glyphs: HashMap<String, HashMap<char, (Vec<u8>, f64, bool)>>,
}
#[derive(Clone, Default)]
struct Info {
    ctm: M,
    tlm: M,
    /// How far along its line the text starts.
    x: f64,
    font: Vec<u8>,
    key: String,
    /// The font's name, to find one like it.
    base: String,
    size: f64,
    tc: f64,
    tw: f64,
    tz: f64,
}

/// All operations, or an error when some of them couldn't be understood. Then
/// the page must not be written again, as that would lose the rest of it.
fn read_ops(mut b: Vec<u8>) -> Res<Vec<Operation>> {
    b.extend_from_slice(b"\nGlideEnd");
    let mut ops = Content::decode(&b).map_err(|e| e.to_string())?.operations;
    if ops.pop().is_none_or(|o| o.operator != "GlideEnd" || !o.operands.is_empty()) {
        return Err("This page is built in a way Glide can't change safely".into());
    }
    Ok(ops)
}
fn sub<'a>(d: &'a Document, res: &'a Dictionary, kind: &[u8], name: &[u8]) -> Option<(Option<ObjectId>, &'a Object)> {
    let o = res.get_deref(kind, d).ok()?.as_dict().ok()?.get(name).ok()?;
    let (id, o) = d.dereference(o).ok()?;
    Some((id, o))
}
fn form_matrix(d: &Document, f: &Dictionary) -> M {
    matrix(&f.get_deref(b"Matrix", d).and_then(Object::as_array).map(|a| nums(a)).unwrap_or_default())
}

impl<'a> Walk<'a> {
    fn run(&mut self, ops: &[Operation], res: &'a Dictionary, ctm: M, alpha: f64, marked: bool, path: &[usize]) {
        let d = self.d;
        let mut s = State { ctm, font: vec![], size: 1.0, tc: 0.0, tw: 0.0, tz: 1.0, tl: 0.0, ts: 0.0, alpha };
        let mut saved = Vec::new();
        let (mut tm, mut tlm) = (matrix(&[]), matrix(&[]));
        let mut fonts: HashMap<Vec<u8>, Font<'a>> = HashMap::new();
        let mut marks: Vec<bool> = Vec::new();
        let mut line = (NONE, None::<usize>, false);
        let mut lx = 0.0;
        let here = |k: usize| -> At { path.iter().copied().chain([k]).collect() };
        for (k, op) in ops.iter().enumerate() {
            let a = &op.operands;
            let n = || nums(a);
            match op.operator.as_str() {
                "q" => saved.push(s.clone()),
                "Q" => {
                    if let Some(o) = saved.pop() {
                        s = o;
                    }
                }
                "cm" => s.ctm = mul(matrix(&n()), s.ctm),
                "gs" => {
                    let g = a.first().and_then(|o| o.as_name().ok()).and_then(|n| sub(d, res, b"ExtGState", n)).and_then(|o| o.1.as_dict().ok());
                    if let Some(v) = g.and_then(|g| g.get_deref(b"ca", d).ok()) {
                        s.alpha = alpha * num(v);
                    }
                }
                "BDC" | "BMC" => {
                    let tag = a.first().and_then(|o| o.as_name().ok()).unwrap_or_default();
                    let info = a.get(1).and_then(|o| match o {
                        Object::Name(n) => sub(d, res, b"Properties", n).and_then(|o| o.1.as_dict().ok()),
                        o => o.as_dict().ok(),
                    });
                    let says = |key: &[u8]| {
                        info.and_then(|i| i.get_deref(key, d).ok()).is_some_and(|o| {
                            let t = match o {
                                Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
                                o => lopdf::decode_text_string(o).unwrap_or_default(),
                            };
                            t.to_lowercase().contains("watermark")
                        })
                    };
                    marks.push(tag.eq_ignore_ascii_case(b"Watermark") || (tag == b"Artifact" && says(b"Subtype")) || (tag == b"OC" && says(b"Name")));
                }
                "EMC" => {
                    marks.pop();
                }
                "BT" => (tm, tlm, lx) = (matrix(&[]), matrix(&[]), 0.0),
                "Tf" => {
                    s.font = a.first().and_then(|o| o.as_name().ok()).unwrap_or_default().to_vec();
                    s.size = a.get(1).map_or(1.0, num);
                }
                "Tc" => s.tc = a.first().map_or(0.0, num),
                "Tw" => s.tw = a.first().map_or(0.0, num),
                "Tz" => s.tz = a.first().map_or(1.0, |o| num(o) / 100.0),
                "TL" => s.tl = a.first().map_or(0.0, num),
                "Ts" => s.ts = a.first().map_or(0.0, num),
                "Tm" => {
                    tlm = matrix(&n());
                    tm = tlm;
                    lx = 0.0;
                }
                "Td" | "TD" | "T*" => {
                    let v = n();
                    let (x, y) = if op.operator == "T*" { (0.0, -s.tl) } else { (v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0)) };
                    if op.operator == "TD" {
                        s.tl = -y;
                    }
                    tlm = mul([1.0, 0.0, 0.0, 1.0, x, y], tlm);
                    tm = tlm;
                    lx = 0.0;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    if op.operator == "\"" && a.len() > 2 {
                        (s.tw, s.tc) = (num(&a[0]), num(&a[1]));
                    }
                    if matches!(op.operator.as_str(), "'" | "\"") {
                        tlm = mul([1.0, 0.0, 0.0, 1.0, 0.0, -s.tl], tlm);
                        tm = tlm;
                        lx = 0.0;
                    }
                    let found = sub(d, res, b"Font", &s.font);
                    let key = match found {
                        Some((Some(id), _)) => format!("{id:?}"),
                        _ => format!("{}|{:?}", String::from_utf8_lossy(&s.font), path),
                    };
                    let base: String = found.and_then(|o| o.1.as_dict().ok()).and_then(|f| f.get_deref(b"BaseFont", d).ok()).and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).rsplit('+').next().unwrap_or_default().to_string()).unwrap_or_default();
                    self.seen.info.insert(here(k), Info { ctm: s.ctm, tlm, x: lx, font: s.font.clone(), key: key.clone(), base, size: s.size, tc: s.tc, tw: s.tw, tz: s.tz });
                    if !fonts.contains_key(&s.font) {
                        let f = sub(d, res, b"Font", &s.font).and_then(|o| o.1.as_dict().ok());
                        fonts.insert(s.font.clone(), f.map_or(Font { two: false, first: 0, widths: vec![], wide: HashMap::new(), other: 500.0, enc: None }, |f| Font::new(d, f)));
                    }
                    let font = &fonts[&s.font];
                    let one = a.last().cloned().into_iter().collect::<Vec<_>>();
                    let list = match one.first() {
                        Some(Object::Array(l)) => l,
                        _ => &one,
                    };
                    let (mut adv, mut text) = (0.0, String::new());
                    for o in list {
                        match o {
                            Object::String(b, _) => {
                                let g = self.seen.glyphs.entry(key.clone()).or_default();
                                for (c, (w, space)) in b.chunks(if font.two { 2 } else { 1 }).zip(font.letters(b)) {
                                    let one = match &font.enc {
                                        Some(e) => Document::decode_text(e, c).unwrap_or_default(),
                                        None => c.iter().filter(|b| b.is_ascii_graphic() || **b == 32).map(|&b| b as char).collect(),
                                    };
                                    let mut cs = one.chars();
                                    if let (Some(ch), None) = (cs.next(), cs.next()) {
                                        g.entry(ch).or_insert((c.to_vec(), w, space));
                                    }
                                }
                                adv += font.letters(b).map(|(w, space)| (w / 1000.0 * s.size + s.tc + if space { s.tw } else { 0.0 }) * s.tz).sum::<f64>();
                                match &font.enc {
                                    Some(e) => text += &Document::decode_text(e, b).unwrap_or_default(),
                                    None => text.extend(b.iter().filter(|b| b.is_ascii_graphic() || **b == 32).map(|&b| b as char)),
                                }
                            }
                            o => {
                                let gap = num(o);
                                adv -= gap / 1000.0 * s.size * s.tz;
                                if gap < -180.0 && !text.ends_with(' ') {
                                    text.push(' ');
                                }
                            }
                        }
                    }
                    let unit = s.size * s.tz / 1000.0;
                    self.seen.gaps.insert(here(k), if unit.abs() > 1e-9 { -adv / unit } else { 0.0 });
                    lx += adv;
                    let m = mul(tm, s.ctm);
                    let rect = around(m, 0.0, s.ts - 0.24 * s.size, adv, s.ts + 0.86 * s.size);
                    let start = apply(m, 0.0, s.ts);
                    let end = apply(m, adv, s.ts);
                    let angle = m[1].atan2(m[0]).to_degrees();
                    let size = (s.size * m[2].hypot(m[3])).abs();
                    let marked = marked || marks.contains(&true);
                    tm = mul([1.0, 0.0, 0.0, 1.0, adv, 0.0], tm);
                    if text.trim().is_empty() {
                        continue;
                    }
                    // Pieces of one line belong together.
                    if let Some(p) = self.parts.last_mut().filter(|p| p.kind == Kind::Text && p.marked == marked && (p.angle - angle).abs() < 1.0) {
                        let (dx, dy) = (start.0 - p.end.0, start.1 - p.end.1);
                        let (c, z) = (angle.to_radians().cos(), angle.to_radians().sin());
                        let (along, across) = (dx * c + dy * z, dy * c - dx * z);
                        let big = size.max(p.size);
                        if across.abs() < big * 0.35 && along > -big * 0.6 && along < big * 1.6 {
                            if along > big * 0.18 && !p.text.ends_with(' ') && !text.starts_with(' ') {
                                p.text.push(' ');
                            }
                            p.text += &text;
                            join(&mut p.rect, &rect);
                            p.at.push(here(k));
                            p.end = end;
                            p.size = big;
                            continue;
                        }
                    }
                    self.parts.push(Part { kind: Kind::Text, text, rect, at: vec![here(k)], key: String::new(), font: self.seen.info[&here(k)].base.clone(), marked, faint: s.alpha < 0.75, angle, end, size });
                }
                "Do" | "BI" => {
                    self.seen.info.insert(here(k), Info { ctm: s.ctm, ..Default::default() });
                    let name = a.first().and_then(|o| o.as_name().ok()).unwrap_or_default();
                    let marked = marked || marks.contains(&true);
                    let mut add = |rect: Rect, key: String| {
                        let angle = s.ctm[1].atan2(s.ctm[0]).to_degrees();
                        self.parts.push(Part { kind: Kind::Picture, text: String::new(), rect, at: vec![here(k)], key, font: String::new(), marked, faint: s.alpha < 0.75, angle, end: (0.0, 0.0), size: 0.0 })
                    };
                    if op.operator == "BI" {
                        add(around(s.ctm, 0.0, 0.0, 1.0, 1.0), "inline".into());
                        continue;
                    }
                    let Some((id, x)) = sub(d, res, b"XObject", name).and_then(|(id, o)| o.as_stream().ok().map(|o| (id, o))) else { continue };
                    if x.dict.get_deref(b"Subtype", d).and_then(Object::as_name).is_ok_and(|t| t == b"Form") {
                        let inner = if path.len() < 6 { x.get_plain_content().map_err(|e| e.to_string()).and_then(read_ops).ok() } else { None };
                        let m = mul(form_matrix(d, &x.dict), s.ctm);
                        if let Some(o) = inner {
                            let r = x.dict.get_deref(b"Resources", d).and_then(Object::as_dict).unwrap_or(res);
                            self.run(&o, r, m, s.alpha, marked, &here(k));
                        } else if let Ok(b) = x.dict.get_deref(b"BBox", d).and_then(Object::as_array) {
                            let b = nums(b);
                            if b.len() == 4 {
                                add(around(m, b[0], b[1], b[2], b[3]), format!("{id:?}"));
                            }
                        }
                    } else {
                        add(around(s.ctm, 0.0, 0.0, 1.0, 1.0), format!("{id:?}"));
                    }
                }
                "m" | "l" | "c" | "v" | "y" | "re" => {
                    line.1.get_or_insert(k);
                    self.seen.info.insert(here(k), Info { ctm: s.ctm, ..Default::default() });
                    let v = n();
                    if op.operator == "re" && v.len() == 4 {
                        join(&mut line.0, &around(s.ctm, v[0], v[1], v[0] + v[2], v[1] + v[3]));
                    } else {
                        for p in v.chunks_exact(2) {
                            grow(&mut line.0, apply(s.ctm, p[0], p[1]));
                        }
                    }
                }
                "W" | "W*" => line.2 = true,
                "n" => line = (NONE, None, false),
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    let (r, from, clips) = std::mem::replace(&mut line, (NONE, None, false));
                    let Some(from) = from.filter(|_| r[0] <= r[2]) else { continue };
                    let at: Vec<At> = (if clips { k } else { from }..=k).map(here).collect();
                    let marked = marked || marks.contains(&true);
                    let full = area(&self.page).max(1.0);
                    if let Some(p) = self.parts.last_mut().filter(|p| p.kind == Kind::Drawing && p.marked == marked) {
                        let near = r[0] <= p.rect[2] + 3.0 && r[2] >= p.rect[0] - 3.0 && r[1] <= p.rect[3] + 3.0 && r[3] >= p.rect[1] - 3.0;
                        if near && area(&r) < full * 0.5 && area(&p.rect) < full * 0.5 {
                            join(&mut p.rect, &r);
                            p.at.extend(at);
                            continue;
                        }
                    }
                    self.parts.push(Part { kind: Kind::Drawing, text: String::new(), rect: r, at, key: String::new(), font: String::new(), marked, faint: s.alpha < 0.75, angle: 0.0, end: (0.0, 0.0), size: 0.0 });
                }
                _ => {}
            }
        }
    }
}

fn page_box(d: &Document, page: &Dictionary) -> Rect {
    let get = |k: &[u8]| page.get_deref(k, d).and_then(Object::as_array).ok().map(|a| nums(a)).filter(|v| v.len() == 4).map(|v| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])]);
    get(b"CropBox").or_else(|| get(b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0])
}
const EMPTY: &str = "This page has no contents";
fn scan(d: &Document, id: ObjectId) -> Res<(Vec<Part>, Seen, Vec<Operation>)> {
    let page = d.get_dictionary(id).map_err(|e| e.to_string())?;
    let ops = read_ops(d.get_page_content(id))?;
    let res = page.get_deref(b"Resources", d).and_then(Object::as_dict).map_err(|_| EMPTY)?;
    let mut w = Walk { d, parts: vec![], seen: Seen::default(), page: page_box(d, page) };
    w.run(&ops, res, matrix(&[]), 1.0, false, &[]);
    for p in &mut w.parts {
        let r = p.rect.map(|v| (v / 6.0).round() as i64);
        p.text = p.text.split_whitespace().collect::<Vec<_>>().join(" ");
        p.key = format!("{:?}|{}|{}|{r:?}|{}", p.kind, p.text, p.key, if p.kind == Kind::Drawing { p.at.len() } else { 0 });
        // A thin line still needs something to click on.
        if p.rect[2] - p.rect[0] < 4.0 {
            p.rect = [p.rect[0] - 2.0, p.rect[1], p.rect[2] + 2.0, p.rect[3]];
        }
        if p.rect[3] - p.rect[1] < 4.0 {
            p.rect = [p.rect[0], p.rect[1] - 2.0, p.rect[2], p.rect[3] + 2.0];
        }
    }
    let page = w.page;
    w.parts.retain(|p| p.rect[0] < page[2] && p.rect[2] > page[0] && p.rect[1] < page[3] && p.rect[3] > page[1]);
    Ok((w.parts, w.seen, ops))
}

/* Taking things out */

#[derive(Serialize, Deserialize, Clone)]
pub struct Cut {
    page: u32,
    #[serde(default)]
    at: Vec<At>,
    /// Watermarks that lie on the page as a note.
    #[serde(default)]
    notes: bool,
    /// Moves what is at `at` this far on the page, in points, instead of taking it out.
    #[serde(default)]
    dx: f64,
    #[serde(default)]
    dy: f64,
    /// Writes this in place of the text at `at`.
    #[serde(default)]
    text: Option<String>,
}

/// What happens to one operation.
#[derive(Clone, Default)]
struct Edit {
    remove: bool,
    shift: (f64, f64),
    text: Option<String>,
}
fn edits(cuts: &[&Cut]) -> BTreeMap<At, Edit> {
    let mut m: BTreeMap<At, Edit> = BTreeMap::new();
    for c in cuts {
        for (i, a) in c.at.iter().enumerate() {
            let e = m.entry(a.clone()).or_default();
            match (&c.text, c.dx != 0.0 || c.dy != 0.0) {
                (Some(t), _) if i == 0 => e.text = Some(t.clone()),
                (Some(_), _) => e.remove = true,
                (None, true) => e.shift = (e.shift.0 + c.dx, e.shift.1 + c.dy),
                (None, false) => e.remove = true,
            }
        }
    }
    m
}
/// The `cm` that moves things drawn with `ctm` by (dx, dy) on the page.
fn shift_op(ctm: M, (dx, dy): (f64, f64)) -> Res<Operation> {
    let det = ctm[0] * ctm[3] - ctm[1] * ctm[2];
    if det.abs() < 1e-12 {
        return Err("This can't be moved".into());
    }
    let (ex, ey) = ((dx * ctm[3] - dy * ctm[2]) / det, (dy * ctm[0] - dx * ctm[1]) / det);
    Ok(Operation::new("cm", vec![1.into(), 0.into(), 0.into(), 1.into(), Object::Real(ex), Object::Real(ey)]))
}
fn reals(m: M) -> Vec<Object> {
    m.iter().map(|v| Object::Real(*v)).collect()
}
const LIKE: [(&str, &[&str]); 3] = [("Times", &["times", "serif", "roman", "georgia", "garamond", "cambria", "book", "minion", "palatino", "baskerville"]), ("Courier", &["courier", "mono", "consol", "code"]), ("Helvetica", &[])];
/// A font every PDF reader has, as close as can be to the one the text used.
fn like_font(base: &str) -> (String, &'static [u16; 95], u16) {
    let low = base.to_lowercase();
    let family = LIKE.iter().find(|(_, w)| w.iter().any(|w| low.contains(w)) && !low.contains("sans")).map_or("Helvetica", |f| f.0);
    let bold = ["bold", "black", "heavy", "semibold", "demi"].iter().any(|w| low.contains(w));
    let italic = low.contains("italic") || low.contains("oblique");
    let name = match (family, bold, italic) {
        ("Times", false, false) => "Times-Roman".into(),
        ("Times", b, i) => format!("Times-{}{}", if b { "Bold" } else { "" }, if i { "Italic" } else { "" }),
        (f, false, false) => f.to_string(),
        (f, b, i) => format!("{f}-{}{}", if b { "Bold" } else { "" }, if i { "Oblique" } else { "" }),
    };
    (name, if family == "Times" { &TIMES } else { &HELVETICA }, if family == "Courier" { 600 } else { 0 })
}
/// Letters of Windows-1252, as the standard fonts write them.
fn ansi(c: char) -> Option<u8> {
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match c as u32 {
        32..=126 | 160..=255 => Some(c as u8),
        _ => HIGH.chars().position(|h| h == c).map(|i| 0x80 + i as u8),
    }
}
/// New text for a line, in its own font when that has every letter, or else in
/// the standard font most like it. The operations, and how far they advance.
fn new_text(d: &mut Document, res: &mut Dictionary, seen: &Seen, i: &Info, text: &str) -> Res<(Vec<Operation>, f64)> {
    let unit = i.size * i.tz / 1000.0;
    if let Some(g) = seen.glyphs.get(&i.key).filter(|g| text.chars().all(|c| c == ' ' || g.contains_key(&c))) {
        let (mut parts, mut adv) = (Vec::new(), 0.0);
        let mut run: Vec<u8> = Vec::new();
        for c in text.chars() {
            match g.get(&c) {
                Some((code, w, space)) => {
                    run.extend(code);
                    adv += (w / 1000.0 * i.size + i.tc + if *space { i.tw } else { 0.0 }) * i.tz;
                }
                None => {
                    // The font has no space: a gap of a quarter letter instead.
                    if !run.is_empty() {
                        parts.push(Object::String(std::mem::take(&mut run), lopdf::StringFormat::Hexadecimal));
                    }
                    parts.push(Object::Real(-250.0));
                    adv += 0.25 * i.size * i.tz;
                }
            }
        }
        if !run.is_empty() {
            parts.push(Object::String(run, lopdf::StringFormat::Hexadecimal));
        }
        return Ok((vec![Operation::new("TJ", vec![Object::Array(parts)])], adv));
    }
    let (name, widths, mono) = like_font(&i.base);
    let mut bytes = Vec::new();
    for c in text.chars() {
        bytes.push(ansi(c).ok_or_else(|| format!("The font of this text has no \"{c}\", and the standard fonts can't write it either"))?);
    }
    let adv: f64 = bytes.iter().map(|&b| {
        let w = if mono > 0 { mono } else if (32..127).contains(&b) { widths[b as usize - 32] } else { 556 } as f64;
        (w / 1000.0 * i.size + i.tc + if b == 32 { i.tw } else { 0.0 }) * i.tz
    }).sum();
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name, "Encoding" => "WinAnsiEncoding" });
    let tag = format!("GlideF{}", font.0);
    let mut fonts = res.get_deref(b"Font", d).and_then(Object::as_dict).cloned().unwrap_or_default();
    fonts.set(tag.clone(), font);
    res.set("Font", fonts);
    let _ = unit;
    Ok((
        vec![
            Operation::new("Tf", vec![Object::Name(tag.into_bytes()), Object::Real(i.size)]),
            Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Literal)]),
            Operation::new("Tf", vec![Object::Name(i.font.clone()), Object::Real(i.size)]),
        ],
        adv,
    ))
}
fn is_path(op: &str) -> bool {
    matches!(op, "m" | "l" | "c" | "v" | "y" | "re" | "h")
}
fn is_paint(op: &str) -> bool {
    matches!(op, "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" | "W" | "W*")
}

/// Operations without the ones at `at`. Drawings used by the page are copied
/// first, as other pages may show them too.
fn without(d: &mut Document, ops: Vec<Operation>, res: &Dictionary, at: &[(&[usize], &Edit)], path: &[usize], seen: &Seen) -> Res<(Vec<Operation>, Dictionary)> {
    let mut res = res.clone();
    let own: HashMap<usize, &Edit> = at.iter().filter(|a| a.0.len() == 1).map(|a| (a.0[0], a.1)).collect();
    let mut inner: BTreeMap<usize, Vec<(&[usize], &Edit)>> = BTreeMap::new();
    for a in at.iter().filter(|a| a.0.len() > 1 && !own.contains_key(&a.0[0])) {
        inner.entry(a.0[0]).or_default().push((&a.0[1..], a.1));
    }
    let moved = |k: usize| own.get(&k).is_some_and(|e| !e.remove && e.text.is_none() && e.shift != (0.0, 0.0));
    let gaps = &seen.gaps;
    let mut out = Vec::with_capacity(ops.len());
    let mut forms = res.get_deref(b"XObject", d).and_then(Object::as_dict).cloned().unwrap_or_default();
    for (k, mut op) in ops.into_iter().enumerate() {
        let here: At = path.iter().copied().chain([k]).collect();
        if let Some(sub) = inner.get(&k) {
            let name = op.operands.first().and_then(|o| o.as_name().ok()).ok_or(EMPTY)?.to_vec();
            let id = forms.get(&name).and_then(Object::as_reference).map_err(|e| e.to_string())?;
            let mut form = d.get_object(id).and_then(Object::as_stream).map_err(|e| e.to_string())?.clone();
            let theirs = form.dict.get_deref(b"Resources", d).and_then(Object::as_dict).unwrap_or(&res).clone();
            let body = read_ops(form.get_plain_content().map_err(|e| e.to_string())?)?;
            let (body, theirs) = without(d, body, &theirs, sub, &here, seen)?;
            form.dict.set("Resources", theirs);
            form.set_plain_content(Content { operations: body }.encode().map_err(|e| e.to_string())?);
            let _ = form.compress();
            let name = format!("Glide{}", d.max_id + 1);
            forms.set(name.clone(), d.add_object(form));
            op.operands = vec![Object::Name(name.into_bytes())];
            out.push(op);
            continue;
        }
        let Some(e) = own.get(&k).copied() else {
            out.push(op);
            continue;
        };
        let gap = || Operation::new("TJ", vec![Object::Array(vec![Object::Real(gaps.get(&here).copied().unwrap_or(0.0))])]);
        let name = op.operator.clone();
        let name = name.as_str();
        if !e.remove && (e.text.is_some() || e.shift != (0.0, 0.0)) {
            let info = seen.info.get(&here).cloned().unwrap_or_default();
            if matches!(name, "Tj" | "TJ" | "'" | "\"") {
                // Moves to the next line first, as these do.
                let mut a = op.operands.clone().into_iter();
                if name == "\"" {
                    let (w, c) = (a.next().unwrap_or(0.into()), a.next().unwrap_or(0.into()));
                    out.extend([Operation::new("Tw", vec![w]), Operation::new("Tc", vec![c])]);
                }
                if name != "Tj" && name != "TJ" {
                    out.push(Operation::new("T*", vec![]));
                }
                let last = op.operands.last().cloned().unwrap_or(Object::Null);
                let unit = info.size * info.tz / 1000.0;
                if unit.abs() < 1e-9 {
                    return Err("This text can't be changed".into());
                }
                let old = -gaps.get(&here).copied().unwrap_or(0.0) * unit;
                let (show, adv) = match &e.text {
                    Some(t) => new_text(d, &mut res, seen, &info, t)?,
                    None => (vec![Operation::new(if matches!(last, Object::Array(_)) { "TJ" } else { "Tj" }, vec![last])], old),
                };
                if e.shift == (0.0, 0.0) {
                    out.extend(show);
                    // The rest of the line stays where it was.
                    out.push(Operation::new("TJ", vec![Object::Array(vec![Object::Real(-(old - adv) / unit)])]));
                } else {
                    // Text can't be moved inside BT, so it gets a text block of its own.
                    let tm = mul([1.0, 0.0, 0.0, 1.0, info.x, 0.0], info.tlm);
                    out.extend([Operation::new("ET", vec![]), Operation::new("q", vec![]), shift_op(info.ctm, e.shift)?, Operation::new("BT", vec![]), Operation::new("Tm", reals(tm))]);
                    out.extend(show);
                    out.extend([Operation::new("ET", vec![]), Operation::new("Q", vec![]), Operation::new("BT", vec![]), Operation::new("Tm", reals(info.tlm))]);
                    out.push(Operation::new("TJ", vec![Object::Array(vec![Object::Real(-(info.x + old) / unit)])]));
                }
                continue;
            }
            if name == "Do" || name == "BI" {
                out.extend([Operation::new("q", vec![]), shift_op(info.ctm, e.shift)?, op, Operation::new("Q", vec![])]);
                continue;
            }
            // A drawing: each unbroken run of its path is moved as one.
            if is_path(name) || is_paint(name) {
                let first = k == 0 || !moved(k - 1);
                if first {
                    if !is_path(name) {
                        return Err("This drawing can't be moved, only deleted".into());
                    }
                    out.extend([Operation::new("q", vec![]), shift_op(info.ctm, e.shift)?]);
                }
                let last = !moved(k + 1);
                out.push(op);
                if last {
                    if !is_paint(name) || matches!(name, "W" | "W*") {
                        return Err("This drawing can't be moved, only deleted".into());
                    }
                    out.push(Operation::new("Q", vec![]));
                }
                continue;
            }
            out.push(op);
            continue;
        }
        match op.operator.as_str() {
            "Tj" | "TJ" => out.push(gap()),
            "'" => out.extend([Operation::new("T*", vec![]), gap()]),
            "\"" => {
                let mut a = op.operands.into_iter();
                let (w, c) = (a.next().unwrap_or(0.into()), a.next().unwrap_or(0.into()));
                out.extend([Operation::new("Tw", vec![w]), Operation::new("Tc", vec![c]), Operation::new("T*", vec![]), gap()]);
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => out.push(Operation::new("n", vec![])),
            _ => {}
        }
    }
    // What is no longer shown must not stay hidden in the file.
    let used: HashSet<Vec<u8>> = out.iter().filter(|o| o.operator == "Do").filter_map(|o| o.operands.first()?.as_name().ok().map(<[u8]>::to_vec)).collect();
    let mut left = Dictionary::new();
    for (k, v) in forms.iter().filter(|(k, _)| used.contains(*k)) {
        left.set(k.clone(), v.clone());
    }
    if res.has(b"XObject") {
        res.set("XObject", left);
    }
    Ok((out, res))
}

fn is_note(d: &Document, note: &Object, kind: &[u8]) -> bool {
    d.dereference(note).ok().and_then(|o| o.1.as_dict().ok()).and_then(|n| n.get_deref(b"Subtype", d).ok()).and_then(|o| o.as_name().ok()) == Some(kind)
}
fn is_watermark(d: &Document, note: &Object) -> bool {
    is_note(d, note, b"Watermark")
}
/// What all pages share moves into them, or it would keep a removed picture in the file.
fn own_resources(d: &mut Document) {
    for id in d.get_pages().into_values().collect::<Vec<_>>() {
        inherit(d, id);
    }
    for o in d.objects.values_mut() {
        if let Ok(t) = o.as_dict_mut().map_err(|_| ()).and_then(|t| if t.has_type(b"Pages") { Ok(t) } else { Err(()) }) {
            t.remove(b"Resources");
        }
    }
}
fn cut(d: &mut Document, cuts: &[Cut]) -> Res<()> {
    let pages = d.get_pages();
    own_resources(d);
    let mut by: BTreeMap<u32, (Vec<&Cut>, bool)> = BTreeMap::new();
    for c in cuts {
        let e = by.entry(c.page).or_default();
        e.0.push(c);
        e.1 |= c.notes;
    }
    for (n, (list, notes)) in by {
        let id = *pages.get(&n).ok_or("No such page")?;
        let ed = edits(&list);
        if !ed.is_empty() {
            let at: Vec<(&[usize], &Edit)> = ed.iter().map(|(a, e)| (a.as_slice(), e)).collect();
            let (_, seen, ops) = scan(d, id)?;
            let res = d.get_dictionary(id).and_then(|p| p.get_deref(b"Resources", d)).and_then(Object::as_dict).map_err(|_| EMPTY)?.clone();
            let (ops, res) = without(d, ops, &res, &at, &[], &seen)?;
            let mut s = Stream::new(Dictionary::new(), Content { operations: ops }.encode().map_err(|e| e.to_string())?);
            let _ = s.compress();
            let c = d.add_object(s);
            let p = d.get_dictionary_mut(id).map_err(|e| e.to_string())?;
            p.set("Contents", c);
            p.set("Resources", res);
            // A preview kept in the file would still show what was removed.
            p.remove(b"Thumb");
        }
        if notes {
            let all = d.get_dictionary(id).and_then(|p| p.get_deref(b"Annots", d)).and_then(Object::as_array).cloned().unwrap_or_default();
            let left: Vec<Object> = all.into_iter().filter(|n| !is_watermark(d, n)).collect();
            d.get_dictionary_mut(id).map_err(|e| e.to_string())?.set("Annots", left);
        }
    }
    d.prune_objects();
    Ok(())
}

/* What the window asks for */

/// The page being changed, as a document of its own, so each change shows at once.
static SHOWN: Mutex<Option<(PathBuf, f64, u32, Document)>> = Mutex::new(None);
fn shown<T>(path: &Path, page: u32, f: impl FnOnce(&Document) -> Res<T>) -> Res<T> {
    let time = crate::edit::file_time(path.to_path_buf());
    let mut s = SHOWN.lock().unwrap();
    if !s.as_ref().is_some_and(|s| s.0 == path && s.1 == time && s.2 == page) {
        *s = Some((path.to_path_buf(), time, page, media::assemble(vec![(load(path)?, Some(vec![page]))])?));
    }
    f(&s.as_ref().unwrap().3)
}
#[tauri::command]
pub fn page_done() {
    *SHOWN.lock().unwrap() = None;
}
#[tauri::command(async)]
pub fn page_parts(path: PathBuf, page: u32) -> Res<Vec<Part>> {
    shown(&path, page, |d| scan(d, d.get_pages()[&1]).map(|s| s.0))
}
/// The page as it looks without some of its parts.
#[tauri::command(async)]
pub fn page_show(path: PathBuf, page: u32, cuts: Vec<Cut>) -> Res<tauri::ipc::Response> {
    shown(&path, page, |d| {
        let mut d = d.clone();
        let cuts: Vec<Cut> = cuts.into_iter().map(|c| Cut { page: 1, ..c }).collect();
        cut(&mut d, &cuts)?;
        let mut v = Vec::new();
        d.save_to(&mut v).map_err(|e| e.to_string())?;
        Ok(tauri::ipc::Response::new(v))
    })
}

#[derive(Serialize)]
pub struct Found {
    text: String,
    kind: &'static str,
    pages: usize,
    /// Nothing else can be meant, so it is chosen from the start.
    sure: bool,
    first: u32,
    cuts: Vec<Cut>,
}

/// Every page's parts, read by all processor cores.
fn all(d: &Document) -> Vec<(u32, Rect, Vec<Part>)> {
    let pages: Vec<(u32, ObjectId)> = d.get_pages().into_iter().collect();
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut v: Vec<_> = std::thread::scope(|s| {
        let hs: Vec<_> = pages.chunks(pages.len().div_ceil(n).max(1)).map(|c| s.spawn(move || c.iter().filter_map(|&(n, id)| Some((n, page_box(d, d.get_dictionary(id).ok()?), scan(d, id).ok()?.0))).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    v.sort_by_key(|p| p.0);
    v
}
fn ready(path: &Path) -> Res<Document> {
    let mut d = load(path)?;
    for id in d.get_pages().into_values().collect::<Vec<_>>() {
        inherit(&mut d, id);
    }
    Ok(d)
}

/// The same thing on every page that has it.
#[tauri::command(async)]
pub fn page_same(path: PathBuf, page: u32, at: Vec<At>) -> Res<Vec<Cut>> {
    let d = ready(&path)?;
    Ok(same(&d, page, &at))
}
fn same(d: &Document, page: u32, at: &[At]) -> Vec<Cut> {
    let pages = all(d);
    // Compared by place, as the page shown is a document of its own with other numbers.
    let keys: HashSet<String> = pages.iter().filter(|p| p.0 == page).flat_map(|p| &p.2).filter(|p| at.contains(&p.at[0])).map(|p| p.key.clone()).collect();
    pages.into_iter().filter_map(|(page, _, parts)| {
        let at: Vec<At> = parts.into_iter().filter(|p| keys.contains(&p.key)).flat_map(|p| p.at).collect();
        (!at.is_empty()).then_some(Cut { page, at, notes: false, dx: 0.0, dy: 0.0, text: None })
    }).collect()
}

fn marks(d: &Document) -> Vec<Found> {
    let pages = all(d);
    let count = d.get_pages().len();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (_, _, parts) in &pages {
        for k in parts.iter().map(|p| p.key.as_str()).collect::<HashSet<_>>() {
            *seen.entry(k).or_default() += 1;
        }
    }
    let says = regex::Regex::new(r"(?i)watermark|trial version|evaluation (copy|version|only)|unregistered|demo version|created with (a )?(trial|demo|evaluation)|scanned (with|by) |camscanner|^(strictly )?(confidential|draft|sample|specimen|do not copy|copy|void)$").unwrap();
    let mut out: BTreeMap<String, Found> = BTreeMap::new();
    let mut order = Vec::new();
    for (n, b, parts) in &pages {
        let full = area(b).max(1.0);
        let wide = (b[2] - b[0]).hypot(b[3] - b[1]);
        for p in parts {
            let share = area(&p.rect) / full;
            let long = (p.rect[2] - p.rect[0]).hypot(p.rect[3] - p.rect[1]) / wide;
            let off = p.angle.rem_euclid(90.0);
            let tilted = (12.0..78.0).contains(&off);
            let often = count >= 3 && seen[p.key.as_str()] * 10 >= count * 6;
            let (likely, sure) = match p.kind {
                _ if p.marked => (true, true),
                Kind::Text => {
                    let by_word = says.is_match(&p.text);
                    let big = (tilted && long > 0.2) || (p.faint && long > 0.2);
                    (by_word || big, big || (by_word && (often || count < 3) && (p.size > 30.0 || p.text.len() > 12)))
                }
                Kind::Picture => (share < 0.97 && share > 0.04 && (p.faint || (often && share > 0.1)), p.faint && often),
                Kind::Drawing => (p.faint && often && share > 0.04, false),
            };
            if !likely {
                continue;
            }
            // The same words count as one, even where they sit a little differently.
            let key = if p.kind == Kind::Text { format!("t{}", p.text) } else { p.key.split('|').take(3).collect::<Vec<_>>().join("|") };
            let f = out.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                Found { text: p.text.clone(), kind: match p.kind { Kind::Text => "text", Kind::Picture => "picture", _ => "drawing" }, pages: 0, sure: false, first: *n, cuts: vec![] }
            });
            f.sure |= sure;
            match f.cuts.last_mut().filter(|c| c.page == *n) {
                Some(c) => c.at.extend(p.at.iter().cloned()),
                None => {
                    f.pages += 1;
                    f.cuts.push(Cut { page: *n, at: p.at.clone(), notes: false, dx: 0.0, dy: 0.0, text: None });
                }
            }
        }
    }
    let notes: Vec<Cut> = d.get_pages().into_iter().filter(|&(_, id)| d.get_dictionary(id).and_then(|p| p.get_deref(b"Annots", d)).and_then(Object::as_array).is_ok_and(|a| a.iter().any(|n| is_watermark(d, n)))).map(|(page, _)| Cut { page, at: vec![], notes: true, dx: 0.0, dy: 0.0, text: None }).collect();
    let mut v: Vec<Found> = order.into_iter().filter_map(|k| out.remove(&k)).collect();
    if let Some(f) = notes.first() {
        v.push(Found { text: String::new(), kind: "note", pages: notes.len(), sure: true, first: f.page, cuts: notes });
    }
    v.sort_by_key(|f| (!f.sure, std::cmp::Reverse(f.pages)));
    v.truncate(12);
    v
}
#[tauri::command(async)]
pub fn page_marks(path: PathBuf) -> Res<Vec<Found>> {
    Ok(marks(&ready(&path)?))
}

#[tauri::command(async)]
pub fn page_cut(app: AppHandle, path: PathBuf, cuts: Vec<Cut>, copy: bool) -> Res<String> {
    let mut d = load(&path)?;
    cut(&mut d, &cuts)?;
    media::keep(&app, &path, d, copy, "edited")
}

/* A page as a picture */

/// Width, height and number of colours of a JPEG.
fn jpeg_size(b: &[u8]) -> Option<(u16, u16, u8)> {
    let two = |k: usize| Some(u16::from_be_bytes([*b.get(k)?, *b.get(k + 1)?]));
    let mut at = 2;
    while two(0) == Some(0xFFD8) && b.get(at) == Some(&0xFF) {
        if matches!(b.get(at + 1)?, 0xC0..=0xC3) {
            return Some((two(at + 7)?, two(at + 5)?, *b.get(at + 9)?));
        }
        at += 2 + two(at + 2)? as usize;
    }
    None
}
/// The picture becomes all there is on the page. What it showed before, seen or
/// not, leaves the file. `scale` is how many dots of the picture make a point.
fn repaint(d: &mut Document, n: u32, jpeg: Vec<u8>, scale: f64) -> Res<()> {
    let (w, h, colours) = jpeg_size(&jpeg).filter(|s| scale > 0.0 && s.0 > 0 && s.1 > 0).ok_or("This picture can't be put on the page")?;
    let id = *d.get_pages().get(&n).ok_or("No such page")?;
    own_resources(d);
    let (wide, high) = (w as f64 / scale, h as f64 / scale);
    let page = d.get_dictionary(id).map_err(|e| e.to_string())?;
    let r = page_box(d, page);
    let turned = page.get_deref(b"Rotate", d).map_or(0.0, num) % 360.0 != 0.0 || page.has(b"UserUnit");
    // A page that kept its shape keeps its size to the point, and its links.
    let fits = !turned && (r[2] - r[0] - wide).abs() < 1.5 && (r[3] - r[1] - high).abs() < 1.5;
    let r = if fits { r } else { [0.0, 0.0, wide, high] };
    let notes = page.get_deref(b"Annots", d).and_then(Object::as_array).cloned().unwrap_or_default();
    let (links, rest): (Vec<_>, Vec<_>) = notes.into_iter().partition(|o| fits && is_note(d, o, b"Link"));
    // Notes and form fields are in the picture now. A field that no other page shows goes too.
    let on: HashSet<ObjectId> = rest.iter().filter_map(|o| o.as_reference().ok()).collect();
    let mut out = on.clone();
    for r in &on {
        let Ok(p) = d.get_dictionary(*r).and_then(|t| t.get(b"Parent")).and_then(Object::as_reference) else { continue };
        if d.get_dictionary(p).and_then(|t| t.get_deref(b"Kids", d)).and_then(Object::as_array).is_ok_and(|k| k.iter().all(|k| k.as_reference().is_ok_and(|k| on.contains(&k)))) {
            out.insert(p);
        }
    }
    d.objects.retain(|k, _| !out.contains(k));
    let tidy = |t: &mut Dictionary| {
        if let Ok(f) = t.get_mut(b"Fields").and_then(Object::as_array_mut) {
            f.retain(|o| !o.as_reference().is_ok_and(|r| out.contains(&r)));
        }
    };
    for t in d.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()) {
        tidy(t);
        if let Ok(f) = t.get_mut(b"AcroForm").and_then(Object::as_dict_mut) {
            tidy(f);
        }
    }
    let pic = d.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => if colours == 1 { "DeviceGray" } else { "DeviceRGB" }, "BitsPerComponent" => 8, "Filter" => "DCTDecode" }, jpeg).with_compression(false));
    let ops = vec![Operation::new("q", vec![]), Operation::new("cm", reals([r[2] - r[0], 0.0, 0.0, r[3] - r[1], r[0], r[1]])), Operation::new("Do", vec!["GlidePage".into()]), Operation::new("Q", vec![])];
    let c = d.add_object(Stream::new(Dictionary::new(), Content { operations: ops }.encode().map_err(|e| e.to_string())?));
    let p = d.get_dictionary_mut(id).map_err(|e| e.to_string())?;
    for k in ["Thumb", "StructParents", "PieceInfo", "Group", "Metadata"] {
        p.remove(k.as_bytes());
    }
    if !fits {
        for k in ["CropBox", "BleedBox", "TrimBox", "ArtBox", "UserUnit"] {
            p.remove(k.as_bytes());
        }
        p.set("Rotate", 0);
        p.set("MediaBox", r.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>());
    }
    p.set("Annots", links);
    p.set("Contents", c);
    p.set("Resources", dictionary! { "XObject" => dictionary! { "GlidePage" => pic } });
    d.prune_objects();
    Ok(())
}

/// The picture comes as raw bytes; everything else is in the headers.
#[tauri::command(async)]
pub fn page_picture(app: AppHandle, request: tauri::ipc::Request<'_>) -> Res<String> {
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else { return Err("No picture".into()) };
    let get = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let path = PathBuf::from(crate::edit::percent(get("x-path")));
    let mut d = load(&path)?;
    repaint(&mut d, get("x-page").parse().map_err(|_| "No such page")?, b.clone(), get("x-scale").parse().unwrap_or(0.0))?;
    media::keep(&app, &path, d, get("x-copy") == "1", "edited")
}

/* Adding text */

#[derive(Deserialize)]
pub struct Word {
    page: u32,
    text: String,
    /// Where its line starts and ends on the page.
    from: (f64, f64),
    to: (f64, f64),
    size: f64,
}
fn add_content(d: &mut Document, id: ObjectId, kind: &str, items: Vec<(String, Object)>, ops: Vec<Operation>, under: bool) -> Res<()> {
    inherit(d, id);
    let page = d.get_dictionary(id).map_err(|e| e.to_string())?;
    let mut res = page.get_deref(b"Resources", d).and_then(Object::as_dict).cloned().unwrap_or_default();
    for (group, it) in items.iter().map(|(n, o)| (if n.starts_with("GlideG") { "ExtGState" } else { kind }, (n, o))) {
        let mut g = res.get_deref(group.as_bytes(), d).and_then(Object::as_dict).cloned().unwrap_or_default();
        g.set(it.0.clone(), it.1.clone());
        res.set(group, g);
    }
    let was = match page.get(b"Contents") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(o @ Object::Reference(r)) => match d.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![o.clone()],
        },
        _ => vec![],
    };
    let mut put = |ops: Vec<Operation>| -> Res<Object> {
        let mut s = Stream::new(Dictionary::new(), Content { operations: ops }.encode().map_err(|e| e.to_string())?);
        let _ = s.compress();
        Ok(d.add_object(s).into())
    };
    // The page may leave the drawing state changed, so its own part is closed off.
    let (open, shut) = (put(vec![Operation::new("q", vec![])])?, put(vec![Operation::new("Q", vec![])])?);
    let mine = put(ops)?;
    let mut all = Vec::new();
    if under {
        all.push(mine.clone());
    }
    all.push(open);
    all.extend(was);
    all.push(shut);
    if !under {
        all.push(mine);
    }
    let p = d.get_dictionary_mut(id).map_err(|e| e.to_string())?;
    p.set("Contents", all);
    p.set("Resources", res);
    Ok(())
}

/// Puts the words read from scanned pages behind them, unseen, so every program
/// can search and copy them.
#[tauri::command(async)]
pub fn page_words(app: AppHandle, path: PathBuf, words: Vec<Word>, copy: bool) -> Res<String> {
    let mut d = load(&path)?;
    write_words(&mut d, words)?;
    media::keep(&app, &path, d, copy, "searchable")
}
fn write_words(d: &mut Document, words: Vec<Word>) -> Res<()> {
    let ranges: Vec<String> = (0..256).map(|h| format!("<{h:02X}00> <{h:02X}FF> <{h:02X}00>")).collect();
    let map: String = ranges.chunks(100).map(|c| format!("{} beginbfrange\n{}\nendbfrange\n", c.len(), c.join("\n"))).collect();
    let map = d.add_object(Stream::new(Dictionary::new(), format!("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{map}endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend").into_bytes()));
    let about = d.add_object(dictionary! { "Type" => "FontDescriptor", "FontName" => "GlideText", "Flags" => 4, "FontBBox" => vec![0.into(), (-200).into(), 1000.into(), 800.into()], "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80 });
    let child = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "GlideText", "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 }, "FontDescriptor" => about, "DW" => 500 });
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "GlideText", "Encoding" => "Identity-H", "DescendantFonts" => vec![child.into()], "ToUnicode" => map });
    let pages = d.get_pages();
    let mut by: BTreeMap<u32, Vec<Word>> = BTreeMap::new();
    for w in words {
        by.entry(w.page).or_default().push(w);
    }
    for (n, list) in by {
        let id = *pages.get(&n).ok_or("No such page")?;
        let r = |v: f64| Object::Real(v);
        let mut ops = vec![Operation::new("BT", vec![]), Operation::new("Tr", vec![3.into()])];
        for w in list {
            let code: Vec<u8> = w.text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let (dx, dy) = (w.to.0 - w.from.0, w.to.1 - w.from.1);
            let len = dx.hypot(dy);
            if code.is_empty() || len < 0.1 || w.size < 0.1 {
                continue;
            }
            let (c, s) = (dx / len, dy / len);
            let own = (code.len() / 2) as f64 * 0.5 * w.size;
            ops.extend([
                Operation::new("Tf", vec!["GlideText".into(), r(w.size)]),
                Operation::new("Tz", vec![r(len / own * 100.0)]),
                Operation::new("Tm", vec![r(c), r(s), r(-s), r(c), r(w.from.0), r(w.from.1)]),
                Operation::new("Tj", vec![Object::String(code, lopdf::StringFormat::Hexadecimal)]),
            ]);
        }
        ops.push(Operation::new("ET", vec![]));
        add_content(d, id, "Font", vec![("GlideText".into(), font.into())], ops, false)?;
    }
    Ok(())
}

/// Page numbers at the foot of every page, or a text across it.
#[tauri::command(async)]
pub fn page_stamp(app: AppHandle, path: PathBuf, text: Option<String>, copy: bool) -> Res<String> {
    let mut d = load(&path)?;
    let name = if text.is_some() { "watermark" } else { "numbered" };
    stamp(&mut d, text.as_deref())?;
    media::keep(&app, &path, d, copy, name)
}
fn stamp(d: &mut Document, text: Option<&str>) -> Res<()> {
    if text.is_some_and(|t| t.trim().is_empty()) {
        return Err("Type the text first".into());
    }
    if text.is_some_and(|t| !t.chars().all(|c| (' '..='~').contains(&c))) {
        return Err("Only English letters, numbers and signs can be used here".into());
    }
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let pages = d.get_pages();
    let last = pages.len();
    let r = |v: f64| Object::Real(v);
    let width = |t: &str| t.bytes().map(|b| HELVETICA.get((b as usize).wrapping_sub(32)).copied().unwrap_or(500) as f64).sum::<f64>() / 1000.0;
    for (n, id) in pages {
        inherit(d, id);
        let page = d.get_dictionary(id).map_err(|e| e.to_string())?;
        let b = page_box(d, page);
        let turn = page.get_deref(b"Rotate", d).map(num).unwrap_or(0.0).rem_euclid(360.0);
        let (w, h) = if turn % 180.0 == 0.0 { (b[2] - b[0], b[3] - b[1]) } else { (b[3] - b[1], b[2] - b[0]) };
        // From the page as it is seen to the page as it is stored.
        let seen: M = match turn as i64 {
            90 => [0.0, 1.0, -1.0, 0.0, b[2], b[1]],
            180 => [-1.0, 0.0, 0.0, -1.0, b[2], b[3]],
            270 => [0.0, -1.0, 1.0, 0.0, b[0], b[3]],
            _ => [1.0, 0.0, 0.0, 1.0, b[0], b[1]],
        };
        let (t, size, grey, m) = match text {
            None => {
                let t = format!("{n} / {last}");
                let x = (w - width(&t) * 10.0) / 2.0;
                (t, 10.0, 0.35, [1.0, 0.0, 0.0, 1.0, x, 20.0])
            }
            Some(t) => {
                let a = h.atan2(w);
                let size = (w.hypot(h) * 0.68 / width(t).max(0.1)).min(w.min(h) * 0.2);
                let half = width(t) * size / 2.0;
                let (c, s) = (a.cos(), a.sin());
                (t.to_string(), size, 0.4, [c, s, -s, c, w / 2.0 - half * c + size * 0.35 * s, h / 2.0 - half * s - size * 0.35 * c])
            }
        };
        let m = mul(m, seen);
        let mut ops = vec![Operation::new("q", vec![])];
        let mut items = vec![("GlideFont".to_string(), Object::from(font))];
        if text.is_some() {
            items.push(("GlideGhost".into(), dictionary! { "Type" => "ExtGState", "ca" => Object::Real(0.22) }.into()));
            // The mark other programs look for, so any of them can remove it again.
            ops.insert(0, Operation::new("BDC", vec!["Artifact".into(), dictionary! { "Subtype" => "Watermark", "Type" => "Pagination" }.into()]));
            ops.push(Operation::new("gs", vec!["GlideGhost".into()]));
        }
        ops.extend([
            Operation::new("g", vec![r(grey)]),
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["GlideFont".into(), r(size)]),
            Operation::new("Tm", m.iter().map(|&v| r(v)).collect()),
            Operation::new("Tj", vec![Object::string_literal(t)]),
            Operation::new("ET", vec![]),
            Operation::new("Q", vec![]),
        ]);
        if text.is_some() {
            ops.push(Operation::new("EMC", vec![]));
        }
        add_content(d, id, "Font", items, ops, false)?;
    }
    Ok(())
}

/// Pictures kept as bare colours become PNG.
fn plain_picture(s: &Stream, w: i64, h: i64, bits: Option<i64>) -> Option<(Vec<u8>, &'static str)> {
    let px = s.get_plain_content().ok()?;
    let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    let dots = (w as usize).checked_mul(h as usize).filter(|d| *d > 0 && bits == Some(8))?;
    let kind = match px.len() / dots {
        1 if px.len() == dots && s.dict.get(b"ColorSpace").and_then(Object::as_name).is_ok_and(|n| n == b"DeviceGray") => png::ColorType::Grayscale,
        3 if px.len() == dots * 3 => png::ColorType::Rgb,
        _ => return None,
    };
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(kind);
    e.write_header().ok()?.write_image_data(&px).ok()?;
    Some((out, "png"))
}

/// The pictures of a page as files, at the size they have inside the document.
#[tauri::command(async)]
pub fn page_pictures(app: AppHandle, path: PathBuf) -> Res<String> {
    let d = ready(&path)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut seen = HashSet::new();
    let mut found: Vec<(u32, Vec<u8>, &str)> = Vec::new();
    for (n, id) in d.get_pages() {
        for i in d.get_page_images(id).unwrap_or_default() {
            let Ok(s) = d.get_object(i.id).and_then(Object::as_stream) else { continue };
            if !seen.insert(i.id) {
                continue;
            }
            let filters = s.filters().unwrap_or_default();
            let one = filters.len() == 1;
            let got = match filters.last() {
                Some(f) if *f == b"DCTDecode" && one => Some((s.content.clone(), "jpg")),
                Some(f) if *f == b"JPXDecode" && one => Some((s.content.clone(), "jp2")),
                Some(f) if f.ends_with(b"CTDecode") || f.ends_with(b"PXDecode") || f.ends_with(b"CITTFaxDecode") || f.ends_with(b"JBIG2Decode") => None,
                _ => plain_picture(s, i.width, i.height, i.bits_per_component),
            };
            if let Some((b, e)) = got {
                found.push((n, b, e));
            }
        }
    }
    if found.is_empty() {
        return Err("No photos found in this document".into());
    }
    let to = crate::tools::free(path.parent().unwrap_or(Path::new("")), &format!("{stem} pictures"), "");
    std::fs::create_dir(&to).map_err(err)?;
    for (k, (n, b, e)) in found.iter().enumerate() {
        std::fs::write(to.join(format!("Page {n} picture {}.{e}", k + 1)), b).map_err(err)?;
    }
    crate::remember(&app, crate::Undo::Create(vec![to.clone()]));
    Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc(pages: usize) -> Document {
        let mut d = Document::with_version("1.7");
        let tree = d.new_object_id();
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let logo = d.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 300.into(), 300.into()], "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } } }, b"BT /F1 40 Tf .7 .7 -.7 .7 20 20 Tm (CONFIDENTIAL) Tj ET BT /F1 9 Tf 5 5 Td (inside) Tj ET".to_vec()));
        let photo = d.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8 }, b"SECRETPHOTO".to_vec()));
        let kids: Vec<Object> = (0..pages)
            .map(|k| {
                let c = d.add_object(Stream::new(Dictionary::new(), format!("BT /F1 12 Tf 50 700 Td (Hello ) Tj (world {k}) Tj 0 -20 Td (Second line) Tj ET\n10 10 m 60 60 l S\nq 100 0 0 50 200 300 cm /Im Do Q q 1 0 0 1 100 200 cm /Wm Do Q").into_bytes()));
                d.add_object(dictionary! { "Type" => "Page", "Parent" => tree, "Contents" => c }).into()
            })
            .collect();
        d.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => pages as i64, "Kids" => kids, "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()], "Resources" => dictionary! { "Font" => dictionary! { "F1" => font }, "XObject" => dictionary! { "Wm" => logo, "Im" => photo } } }.into());
        let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        d.trailer.set("Root", root);
        for id in d.get_pages().into_values().collect::<Vec<_>>() {
            inherit(&mut d, id);
        }
        d
    }
    fn cut0() -> Cut {
        Cut { page: 1, at: vec![], notes: false, dx: 0.0, dy: 0.0, text: None }
    }
    #[test]
    fn moves_and_rewrites() {
        let mut d = doc(1);
        let p = parts(&d, 1);
        // The second line in its own font: every letter of "Second line" is there.
        cut(&mut d, &[Cut { at: p[1].at.clone(), text: Some("Line one".into()), ..cut0() }, Cut { at: p[3].at.clone(), dx: 50.0, dy: -100.0, ..cut0() }, Cut { at: p[2].at.clone(), dx: 5.0, dy: 5.0, ..cut0() }]).unwrap();
        let q = parts(&d, 1);
        assert_eq!(texts(&d, 1)[..2], ["Hello world 0", "Line one"]);
        assert!(!format!("{:?}", d.get_dictionary(d.get_pages()[&1]).unwrap().get(b"Resources")).contains("GlideF"));
        assert_eq!(q[3].rect, [250.0, 200.0, 350.0, 250.0]);
        assert!((q[2].rect[0] - p[2].rect[0] - 5.0).abs() < 0.01);
        // Moving text keeps the rest of the line in place, and new letters use a standard font.
        let mut d = doc(1);
        let p = parts(&d, 1);
        cut(&mut d, &[Cut { at: vec![p[0].at[0].clone()], dx: 0.0, dy: 40.0, ..cut0() }, Cut { at: p[1].at.clone(), text: Some("Zebra".into()), ..cut0() }]).unwrap();
        let q = parts(&d, 1);
        let hello = q.iter().find(|x| x.text == "Hello").unwrap();
        assert!((hello.rect[1] - p[0].rect[1] - 40.0).abs() < 0.01, "{:?}", hello.rect);
        let world = q.iter().find(|x| x.text == "world 0").unwrap();
        assert!((world.rect[2] - p[0].rect[2]).abs() < 0.01);
        assert!(q.iter().any(|x| x.text == "Zebra"));
        assert!(cut(&mut doc(1), &[Cut { at: p[1].at.clone(), text: Some("اردو".into()), ..cut0() }]).is_err());
    }
    fn parts(d: &Document, n: u32) -> Vec<Part> {
        scan(d, d.get_pages()[&n]).unwrap().0
    }
    fn texts(d: &Document, n: u32) -> Vec<String> {
        parts(d, n).into_iter().map(|p| if p.kind == Kind::Text { p.text } else { format!("{:?}", p.kind) }).collect()
    }
    #[test]
    fn finds_and_removes() {
        let mut d = doc(2);
        assert_eq!(texts(&d, 1), ["Hello world 0", "Second line", "Drawing", "Picture", "CONFIDENTIAL", "inside"]);
        let p = parts(&d, 1);
        assert_eq!(p[3].rect, [200.0, 300.0, 300.0, 350.0]);
        assert!((p[0].rect[0] - 50.0).abs() < 0.1 && (p[0].rect[2] - 119.35).abs() < 0.1, "{:?}", p[0].rect);
        // The word inside the shared drawing goes on page 1 only.
        cut(&mut d, &[Cut { page: 1, at: [p[4].at.clone(), p[2].at.clone(), p[3].at.clone()].concat(), ..cut0() }]).unwrap();
        assert_eq!(texts(&d, 1), ["Hello world 0", "Second line", "inside"]);
        assert_eq!(texts(&d, 2).len(), 6);
        // Removing the start of a line leaves the rest where it was.
        let was = parts(&d, 2)[0].rect[2];
        let at = vec![parts(&d, 2)[0].at[0].clone()];
        cut(&mut d, &[Cut { page: 2, at, ..cut0() }]).unwrap();
        let now = &parts(&d, 2)[0];
        assert_eq!(now.text, "world 1");
        assert!((now.rect[2] - was).abs() < 0.01, "{} {was}", now.rect[2]);
    }
    #[test]
    fn removed_pictures_leave_the_file() {
        let mut d = doc(1);
        let at = parts(&d, 1)[3].at.clone();
        cut(&mut d, &[Cut { page: 1, at, ..cut0() }]).unwrap();
        let mut v = Vec::new();
        d.save_to(&mut v).unwrap();
        assert!(!v.windows(11).any(|w| w == b"SECRETPHOTO"));
    }
    fn picture(w: u16, h: u16) -> Vec<u8> {
        let mut v = Vec::new();
        jpeg_encoder::Encoder::new(&mut v, 90).encode(&vec![120; w as usize * h as usize * 3], w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        v
    }
    #[test]
    fn a_page_becomes_a_picture() {
        assert_eq!(jpeg_size(&picture(30, 40)), Some((30, 40, 3)));
        let mut d = doc(1);
        let id = d.get_pages()[&1];
        let link = d.add_object(dictionary! { "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()] });
        let field = d.new_object_id();
        let widget = d.add_object(dictionary! { "Subtype" => "Widget", "Parent" => field });
        d.objects.insert(field, dictionary! { "FT" => "Tx", "V" => Object::string_literal("SECRETFIELD"), "Kids" => vec![widget.into()] }.into());
        let root = d.trailer.get(b"Root").unwrap().as_reference().unwrap();
        d.get_dictionary_mut(root).unwrap().set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
        d.get_dictionary_mut(id).unwrap().set("Annots", vec![link.into(), widget.into()]);
        let mut small = d.clone();
        repaint(&mut d, 1, picture(300, 400), 0.5).unwrap();
        let p = parts(&d, 1);
        assert_eq!((p.len(), p[0].rect), (1, [0.0, 0.0, 600.0, 800.0]));
        assert_eq!(d.get_dictionary(id).unwrap().get(b"Annots").unwrap().as_array().unwrap().len(), 1);
        let mut v = Vec::new();
        d.save_to(&mut v).unwrap();
        for t in [&b"SECRETPHOTO"[..], b"SECRETFIELD", b"Second line", b"CONFIDENTIAL"] {
            assert!(!v.windows(t.len()).any(|w| w == t), "{}", String::from_utf8_lossy(t));
        }
        assert_eq!(Document::load_mem(&v).unwrap().get_pages().len(), 1);
        // Cropped, the page takes the shape of what is left. Other pages stay as they are.
        repaint(&mut small, 1, picture(100, 50), 0.5).unwrap();
        assert_eq!(page_box(&small, small.get_dictionary(id).unwrap()), [0.0, 0.0, 200.0, 100.0]);
        let mut two = doc(2);
        repaint(&mut two, 1, picture(300, 400), 0.5).unwrap();
        assert_eq!(texts(&two, 2)[0], "Hello world 1");
        assert!(repaint(&mut two, 1, b"not a picture".to_vec(), 1.0).is_err());
    }
    #[test]
    fn finds_watermarks() {
        let mut d = doc(4);
        let f = marks(&d);
        assert_eq!((f[0].text.as_str(), f[0].pages, f[0].sure), ("CONFIDENTIAL", 4, true));
        assert!(f.iter().all(|f| !f.text.contains("Hello") && f.text != "Second line" && f.text != "inside"));
        let c = f[0].cuts.clone();
        cut(&mut d, &c).unwrap();
        assert!((1..=4).all(|n| !texts(&d, n).contains(&"CONFIDENTIAL".into())));
        // Our own can be found and taken out again.
        stamp(&mut d, Some("My copy")).unwrap();
        stamp(&mut d, None).unwrap();
        assert!(texts(&d, 3).contains(&"3 / 4".into()));
        let f = marks(&d);
        assert_eq!((f.len(), f[0].text.as_str(), f[0].pages), (1, "My copy", 4));
        assert!(stamp(&mut d, Some("اردو")).is_err());
    }
    #[test]
    fn same_on_every_page() {
        let d = doc(3);
        let picture = parts(&d, 2)[3].at.clone();
        assert_eq!(same(&d, 2, &picture).iter().map(|c| c.page).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(same(&d, 2, &parts(&d, 2)[0].at).len(), 1);
    }
    #[test]
    fn unseen_words() {
        let mut d = doc(1);
        write_words(&mut d, vec![Word { page: 1, text: "Größe اردو ".into(), from: (50.0, 100.0), to: (150.0, 100.0), size: 10.0 }]).unwrap();
        let p = parts(&d, 1).pop().unwrap();
        assert_eq!(p.text, "Größe اردو");
        assert!((p.rect[2] - 150.0).abs() < 0.5);
    }
    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(read_ops(b"q 1 0 0 1 0 0 cm (open string Tj Q".to_vec()).is_err());
        assert_eq!(read_ops(b"q Q".to_vec()).unwrap().len(), 2);
    }
}
