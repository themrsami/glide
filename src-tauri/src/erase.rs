//! Takes things out of a photo. The gap is filled with pieces of the photo
//! itself: every small square around the gap looks for the square elsewhere
//! that resembles it most (PatchMatch), and those squares vote for the missing
//! pixels. This goes from a tiny version of the picture up to the full size.
use crate::files::Res;
use std::path::PathBuf;

/// Half the side of a square, which is 7 pixels wide.
const R: i32 = 3;
type Px = [f32; 4];

struct Level {
    w: usize,
    h: usize,
    img: Vec<Px>,
    hole: Vec<bool>,
}
impl Level {
    fn half(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let (mut img, mut hole) = (vec![[0.0; 4]; w * h], vec![false; w * h]);
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut n, mut any) = ([0.0; 4], 0.0, false);
                for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let k = (y * 2 + b).min(self.h - 1) * self.w + (x * 2 + a).min(self.w - 1);
                    if self.hole[k] {
                        any = true;
                    } else {
                        n += 1.0;
                        (0..4).for_each(|c| sum[c] += self.img[k][c]);
                    }
                }
                if n > 0.0 {
                    img[y * w + x] = sum.map(|v| v / n);
                }
                hole[y * w + x] = any;
            }
        }
        Level { w, h, img, hole }
    }
    /// How many steps each missing pixel is away from the known ones.
    fn depth(&self) -> Vec<u16> {
        let mut d = vec![0u16; self.hole.len()];
        let mut edge: Vec<usize> = (0..d.len()).filter(|&k| !self.hole[k]).collect();
        let mut seen: Vec<bool> = self.hole.iter().map(|h| !h).collect();
        let mut n = 0;
        while !edge.is_empty() {
            n += 1;
            let mut next = Vec::new();
            for &k in &edge {
                self.around(k, |j| {
                    if !seen[j] {
                        seen[j] = true;
                        d[j] = n;
                        next.push(j);
                    }
                });
            }
            edge = next;
        }
        d
    }
    fn around(&self, k: usize, mut f: impl FnMut(usize)) {
        let (x, y) = (k % self.w, k / self.w);
        for b in y.saturating_sub(1)..=(y + 1).min(self.h - 1) {
            for a in x.saturating_sub(1)..=(x + 1).min(self.w - 1) {
                f(b * self.w + a);
            }
        }
    }
    /// Centres of squares without a missing pixel, the only ones to copy from.
    fn sources(&self) -> Vec<bool> {
        let (w, h) = (self.w, self.h);
        let mut sum = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            for x in 0..w {
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + sum[(y + 1) * (w + 1) + x] - sum[y * (w + 1) + x] + self.hole[y * w + x] as u32;
            }
        }
        let r = R as usize;
        let mut ok = vec![false; w * h];
        for y in r..h.saturating_sub(r) {
            for x in r..w.saturating_sub(r) {
                let (a, b, c, d) = (x - r, y - r, x + r + 1, y + r + 1);
                ok[y * w + x] = sum[d * (w + 1) + c] + sum[b * (w + 1) + a] == sum[b * (w + 1) + c] + sum[d * (w + 1) + a];
            }
        }
        ok
    }
    /// A first guess: colours grow inwards from the edge.
    fn grow(&mut self, depth: &[u16]) {
        let mut l: Vec<usize> = (0..depth.len()).filter(|&k| self.hole[k]).collect();
        l.sort_by_key(|&k| depth[k]);
        for k in l {
            let (mut s, mut n) = ([0.0; 4], 0.0);
            self.around(k, |j| {
                if depth[j] < depth[k] {
                    n += 1.0;
                    (0..4).for_each(|c| s[c] += self.img[j][c]);
                }
            });
            self.img[k] = s.map(|v| v / f32::max(n, 1.0));
        }
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 33) % n.max(1) as u64) as i32
    }
}

type At = (i32, i32);
/// Everything a search needs to look at.
struct Look<'a> {
    l: &'a Level,
    ok: &'a [bool],
    /// Known pixels count most, those deep in the gap least.
    trust: &'a [f32],
    targets: &'a [bool],
    list: &'a [At],
}
impl Look<'_> {
    fn good(&self, s: At) -> bool {
        s.0 >= 0 && s.1 >= 0 && s.0 < self.l.w as i32 && s.1 < self.l.h as i32 && self.ok[s.1 as usize * self.l.w + s.0 as usize]
    }
    fn differ(&self, t: At, s: At, most: f32) -> f32 {
        let (w, h) = (self.l.w as i32, self.l.h as i32);
        let (mut sum, mut n) = (0.0, 0.0);
        for b in -R..=R {
            if t.1 + b < 0 || t.1 + b >= h {
                continue;
            }
            let (a0, a1) = ((-R).max(-t.0), R.min(w - 1 - t.0));
            let p = ((t.1 + b) * w + t.0 + a0) as usize;
            let q = ((s.1 + b) * w + s.0 + a0) as usize;
            let m = (a1 - a0 + 1) as usize;
            for ((x, y), k) in self.l.img[p..p + m].iter().zip(&self.l.img[q..q + m]).zip(&self.trust[p..p + m]) {
                let (r, g, b) = (x[0] - y[0], x[1] - y[1], x[2] - y[2]);
                sum += k * (r * r + g * g + b * b);
                n += k;
            }
            // Only ever grows against a full square, so this is safe to give up on.
            if sum > most * ((2 * R + 1) * (2 * R + 1)) as f32 {
                return f32::MAX;
            }
        }
        sum / n
    }
}

/// One round of looking for better squares, on all cores.
fn search(v: &Look, found: &mut [(At, f32)], round: u32, reach: i32) {
    let (w, h) = (v.l.w, v.l.h);
    let old: Vec<(At, f32)> = found.to_vec();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(h.div_ceil(16)).max(1);
    let rows = h.div_ceil(cores);
    std::thread::scope(|sc| {
        for (n, part) in found.chunks_mut(rows * w).enumerate() {
            let old = &old;
            sc.spawn(move || {
                let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ ((n as u64 + 1) << 20) ^ (round as u64 + 1));
                let top = n * rows;
                let many = part.len() / w;
                let back = round % 2 == 1;
                let d: i32 = if back { 1 } else { -1 };
                for i in 0..many {
                    let y = if back { many - 1 - i } else { i };
                    for j in 0..w {
                        let x = if back { w - 1 - j } else { j };
                        let k = y * w + x;
                        if !v.targets[(top + y) * w + x] {
                            continue;
                        }
                        let t = (x as i32, (top + y) as i32);
                        let (mut at, mut best) = part[k];
                        let attempt = |s: At, at: &mut At, best: &mut f32| {
                            if s != *at && v.good(s) {
                                let m = v.differ(t, s, *best);
                                if m < *best {
                                    (*at, *best) = (s, m);
                                }
                            }
                        };
                        // What suits the neighbour probably suits this one, moved along.
                        for (a, b) in [(d, 0), (0, d)] {
                            let (nx, ny) = (t.0 + a, t.1 + b);
                            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 || !v.targets[ny as usize * w + nx as usize] {
                                continue;
                            }
                            let ly = ny - top as i32;
                            let s = if ly >= 0 && ly < many as i32 { part[ly as usize * w + nx as usize].0 } else { old[ny as usize * w + nx as usize].0 };
                            attempt((s.0 - a, s.1 - b), &mut at, &mut best);
                        }
                        let mut r = reach;
                        while r >= 1 {
                            let s = (at.0 + rng.below(2 * r + 1) - r, at.1 + rng.below(2 * r + 1) - r);
                            attempt(s, &mut at, &mut best);
                            r /= 2;
                        }
                        // And one from anywhere, so it can't get stuck.
                        let s = v.list[rng.below(v.list.len() as i32) as usize];
                        attempt(s, &mut at, &mut best);
                        part[k] = (at, best);
                    }
                }
            });
        }
    });
}
/// The squares vote for the missing pixels; the better they fit, the more they count.
fn vote(l: &Level, targets: &[bool], trust: &[f32], found: &[(At, f32)], sharp: f32) -> Vec<(usize, Px)> {
    let mut d: Vec<f32> = found.iter().zip(targets).filter(|(f, t)| **t && f.1 < f32::MAX).map(|(f, _)| f.1).step_by(7).collect();
    d.sort_by(f32::total_cmp);
    let usual = (d.get(d.len() * 3 / 4).copied().unwrap_or(1.0) * sharp).max(0.5);
    let gaps: Vec<usize> = (0..l.hole.len()).filter(|&k| l.hole[k]).collect();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let one = |k: usize| {
        let (x, y) = ((k % l.w) as i32, (k / l.w) as i32);
        let (mut s, mut n) = ([0.0f32; 4], 0.0f32);
        for b in -R..=R {
            for a in -R..=R {
                let (qx, qy) = (x + a, y + b);
                if qx < 0 || qy < 0 || qx >= l.w as i32 || qy >= l.h as i32 {
                    continue;
                }
                let q = qy as usize * l.w + qx as usize;
                if !targets[q] {
                    continue;
                }
                let (at, m) = found[q];
                let g = trust[q] * (-m / (2.0 * usual)).exp() + 1e-9;
                let c = l.img[((at.1 - b) * l.w as i32 + at.0 - a) as usize];
                (0..4).for_each(|i| s[i] += c[i] * g);
                n += g;
            }
        }
        (k, s.map(|v| v / n))
    };
    std::thread::scope(|sc| {
        let one = &one;
        let hs: Vec<_> = gaps.chunks(gaps.len().div_ceil(cores).max(1)).map(|c| sc.spawn(move || c.iter().map(|&k| one(k)).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// Fills the marked pixels. `px` holds four bytes a pixel, `mark` one.
pub fn fill(w: usize, h: usize, px: &mut [u8], mark: &[u8]) -> Res<()> {
    let img = px.chunks_exact(4).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]).collect();
    let mut levels = vec![Level { w, h, img, hole: mark.iter().map(|&m| m > 0).collect() }];
    if !levels[0].hole.contains(&true) {
        return Ok(());
    }
    if levels[0].sources().iter().filter(|&&o| o).count() < 64 {
        return Err("Too little of the picture is left to fill this from".into());
    }
    loop {
        let l = levels.last().unwrap();
        if l.w.min(l.h) < 40 || l.depth().iter().max().is_some_and(|&d| d <= 2) {
            break;
        }
        let n = l.half();
        if n.sources().iter().filter(|&&o| o).count() < 64 {
            break;
        }
        levels.push(n);
    }
    let mut before: Option<(usize, usize, Vec<(At, f32)>)> = None;
    for (n, mut l) in levels.into_iter().enumerate().rev() {
        let depth = l.depth();
        let ok = l.sources();
        let trust: Vec<f32> = depth.iter().map(|&d| 1.25f32.powi(-(d.min(30) as i32))).collect();
        let list: Vec<At> = (0..ok.len()).filter(|&k| ok[k]).map(|k| ((k % l.w) as i32, (k / l.w) as i32)).collect();
        let mut targets = vec![false; ok.len()];
        for k in (0..ok.len()).filter(|&k| l.hole[k]) {
            let (x, y) = (k % l.w, k / l.w);
            for b in y.saturating_sub(R as usize)..=(y + R as usize).min(l.h - 1) {
                targets[b * l.w + x.saturating_sub(R as usize)..=b * l.w + (x + R as usize).min(l.w - 1)].fill(true);
            }
        }
        let mut rng = Rng(0x2545_f491_4f6c_dd1d + n as u64);
        let mut found = vec![((0, 0), f32::MAX); ok.len()];
        for k in (0..ok.len()).filter(|&k| targets[k]) {
            let (x, y) = (k % l.w, k / l.w);
            let guess = before.as_ref().and_then(|(bw, bh, b)| {
                let (cx, cy) = ((x / 2).min(bw - 1), (y / 2).min(bh - 1));
                let (s, _) = b[cy * bw + cx];
                let s = (s.0 * 2 + (x % 2) as i32, s.1 * 2 + (y % 2) as i32);
                (s.0 < l.w as i32 && s.1 < l.h as i32 && ok[(s.1 * l.w as i32 + s.0) as usize]).then_some(s)
            });
            found[k].0 = guess.unwrap_or_else(|| list[rng.below(list.len() as i32) as usize]);
        }
        if before.is_some() {
            // The squares found in the smaller picture give a sharp start here.
            found.iter_mut().for_each(|f| f.1 = 1.0);
            for (k, c) in vote(&l, &targets, &trust, &found, 1.0) {
                l.img[k] = c;
            }
        } else {
            l.grow(&depth);
        }
        let big = targets.iter().filter(|&&t| t).count();
        let rounds = if before.is_none() { 14 } else if big > 400_000 { 2 } else if big > 60_000 { 4 } else { 7 };
        let reach = if before.is_none() { l.w.max(l.h) as i32 } else { 24 };
        for i in 0..rounds {
            let look = Look { l: &l, ok: &ok, trust: &trust, targets: &targets, list: &list };
            // The picture changed, so the old measures no longer hold.
            found.iter_mut().for_each(|f| f.1 = f32::MAX);
            remeasure(&look, &mut found);
            search(&look, &mut found, i * 2, reach);
            search(&look, &mut found, i * 2 + 1, reach);
            // The last word at full size goes to the best squares alone, which keeps it sharp.
            let sharp = if n == 0 && i + 1 == rounds { 0.12 } else { 0.6 };
            for (k, c) in vote(&l, &targets, &trust, &found, sharp) {
                l.img[k] = c;
            }
        }
        if n == 0 {
            for k in (0..l.hole.len()).filter(|&k| l.hole[k]) {
                (0..4).for_each(|c| px[k * 4 + c] = l.img[k][c].round().clamp(0.0, 255.0) as u8);
            }
        }
        before = Some((l.w, l.h, found));
    }
    Ok(())
}
fn remeasure(v: &Look, found: &mut [(At, f32)]) {
    let w = v.l.w;
    let rows = v.l.h.div_ceil(std::thread::available_parallelism().map_or(4, |n| n.get()));
    std::thread::scope(|sc| {
        for (n, part) in found.chunks_mut(rows * w).enumerate() {
            sc.spawn(move || {
                for (k, f) in part.iter_mut().enumerate() {
                    let k = n * rows * w + k;
                    if v.targets[k] {
                        f.1 = v.differ(((k % w) as i32, (k / w) as i32), f.0, f32::MAX);
                    }
                }
            });
        }
    });
}

/// The page sends width, height, the pixels and then the marks; it gets the pixels back.
#[tauri::command(async)]
pub fn photo_erase(request: tauri::ipc::Request<'_>) -> Res<tauri::ipc::Response> {
    filled(&request, |w, h, px, mark| fill(w, h, px, mark))
}
/// The same for the strokes of letters. In a soft photo what is behind them goes on; a pattern is made up of its own pieces.
#[tauri::command(async)]
pub fn photo_heal(request: tauri::ipc::Request<'_>) -> Res<tauri::ipc::Response> {
    filled(&request, |w, h, px, mark| {
        let gap: Vec<bool> = mark.iter().map(|m| *m > 0).collect();
        if crate::heal::grain(w, h, px, &gap, 0.75) > 7.0 {
            return fill(w, h, px, mark);
        }
        crate::heal::mend(w, h, px, &gap);
        Ok(())
    })
}
/// The healing brush. A flat place is evened out; where there are edges or a pattern, pieces from beside it keep them sharp.
#[tauri::command(async)]
pub fn photo_spot(request: tauri::ipc::Request<'_>) -> Res<tauri::ipc::Response> {
    filled(&request, |w, h, px, mark| {
        let gap: Vec<bool> = mark.iter().map(|m| *m > 0).collect();
        if crate::heal::grain(w, h, px, &gap, 0.97) > 0.7 {
            return fill(w, h, px, mark);
        }
        crate::heal::mend(w, h, px, &gap);
        Ok(())
    })
}
fn filled(request: &tauri::ipc::Request<'_>, how: impl FnOnce(usize, usize, &mut Vec<u8>, &[u8]) -> Res<()>) -> Res<tauri::ipc::Response> {
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else { return Err("No picture".into()) };
    let side = |k: usize| b.get(k..k + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()) as usize);
    let (w, h) = (side(0), side(4));
    if w == 0 || h == 0 || w > 20_000 || h > 20_000 || b.len() != 8 + w * h * 5 {
        return Err("This part of the picture can't be used".into());
    }
    let mut px = b[8..8 + w * h * 4].to_vec();
    how(w, h, &mut px, &b[8 + w * h * 4..])?;
    Ok(tauri::ipc::Response::new(px))
}
/// The pixels of a picture the page can't decode itself, upright and at full size.
#[tauri::command(async)]
pub fn photo_open(path: PathBuf) -> Res<tauri::ipc::Response> {
    let p = crate::ops::sta(move || crate::thumbs::decode(&path, 16_000).map_err(|e| e.message()))?;
    let mut out = Vec::with_capacity(8 + p.px.len());
    out.extend(p.w.to_le_bytes());
    out.extend(p.h.to_le_bytes());
    out.extend(p.px.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]));
    Ok(tauri::ipc::Response::new(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Stripes with a blot on them: afterwards the stripes should go on.
    #[test]
    fn stripes_go_on() {
        let (w, h) = (400, 300);
        let want = |x: usize, y: usize| if (x + y / 2) / 10 % 2 == 0 { [200u8, 160, 90, 255] } else { [40, 70, 120, 255] };
        let mut px: Vec<u8> = (0..w * h).flat_map(|k| want(k % w, k / w)).collect();
        let mut mark = vec![0u8; w * h];
        for y in 110..190 {
            for x in 150..240 {
                mark[y * w + x] = 1;
                px[(y * w + x) * 4..][..4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let first = px.clone();
        let t = std::time::Instant::now();
        fill(w, h, &mut px, &mark).unwrap();
        println!("{:?}", t.elapsed());
        let (mut off, mut n) = (0u64, 0u64);
        for k in 0..w * h {
            if mark[k] == 0 {
                assert_eq!(px[k * 4..][..4], first[k * 4..][..4], "the rest stays as it is");
            } else {
                off += (0..3).map(|c| px[k * 4 + c].abs_diff(want(k % w, k / w)[c]) as u64).sum::<u64>();
                n += 3;
            }
        }
        assert!(off / n < 14, "off by {} on average", off / n);
        assert!(fill(w, h, &mut px, &vec![1; w * h]).is_err());
        fill(w, h, &mut px, &vec![0; w * h]).unwrap();
    }
}
