//! Closes thin gaps in a photo, such as the strokes of letters taken out of it.
//! Edges go on through the gap in their own direction (after Bornemann and März),
//! then colours are evened out along them, and the grain of the photo is put back.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

type Rgb = [f32; 3];
const NEAR: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];

/// Everything up to `r` pixels away is marked too.
fn widen(w: usize, h: usize, a: &[bool], r: i64) -> Vec<bool> {
    let mut a = a.to_vec();
    for (lines, len, step, jump) in [(h, w, 1, w), (w, h, w, 1)] {
        let mut out = vec![false; a.len()];
        for j in 0..lines {
            let (mut last, mut next) = (i64::MIN / 2, i64::MAX / 2);
            for i in 0..len {
                let (k, m) = (j * jump + i * step, j * jump + (len - 1 - i) * step);
                if a[k] {
                    last = i as i64;
                }
                if a[m] {
                    next = (len - 1 - i) as i64;
                }
                out[k] |= i as i64 - last <= r;
                out[m] |= next - (len - 1 - i) as i64 <= r;
            }
        }
        a = out;
    }
    a
}

/// How much neighbouring pixels differ around the gap: little in a soft photo, much in grass or cloth. `part` of the pixels differ less than this.
pub fn grain(w: usize, h: usize, px: &[u8], gap: &[bool], part: f32) -> f32 {
    let (close, touched) = (widen(w, h, gap, 12), widen(w, h, gap, 1));
    let v = |k: usize| (px[k * 4] as f32 + px[k * 4 + 1] as f32 + px[k * 4 + 2] as f32) / 3.0;
    let mut l = Vec::new();
    for y in 1..h.max(1) - 1 {
        for x in 1..w.max(1) - 1 {
            let k = y * w + x;
            if close[k] && !touched[k] {
                l.push((v(k) - (v(k - 1) + v(k + 1) + v(k - w) + v(k + w)) / 4.0).abs());
            }
        }
    }
    if l.is_empty() {
        return 0.0;
    }
    let m = ((l.len() as f32 * part) as usize).min(l.len() - 1);
    *l.select_nth_unstable_by(m, f32::total_cmp).1
}

/// Fills the gap in place.
pub fn mend(w: usize, h: usize, px: &mut [u8], gap: &[bool]) {
    let mut u: Vec<Rgb> = px.chunks_exact(4).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let at = |x: i32, y: i32| (x >= 0 && y >= 0 && x < w as i32 && y < h as i32).then(|| y as usize * w + x as usize);
    let xy = |k: usize| ((k % w) as i32, (k / w) as i32);
    // From the rim inwards.
    let mut queue = BinaryHeap::new();
    for k in (0..w * h).filter(|&k| !gap[k]) {
        let (x, y) = xy(k);
        for (dx, dy) in NEAR {
            if let Some(n) = at(x + dx, y + dy).filter(|&n| gap[n]) {
                queue.push(Reverse((dx * dx + dy * dy, n, k)));
            }
        }
    }
    let mut known: Vec<bool> = gap.iter().map(|g| !g).collect();
    let (mut seen, mut order) = (known.clone(), Vec::new());
    while let Some(Reverse((_, k, from))) = queue.pop() {
        if std::mem::replace(&mut seen[k], true) {
            continue;
        }
        order.push(k);
        let ((x, y), (fx, fy)) = (xy(k), xy(from));
        for (dx, dy) in NEAR {
            if let Some(n) = at(x + dx, y + dy).filter(|&n| !seen[n]) {
                queue.push(Reverse(((x + dx - fx).pow(2) + (y + dy - fy).pow(2), n, from)));
            }
        }
    }
    // Which way colours change, where all four neighbours are known.
    let slope = |u: &[Rgb], known: &[bool], k: usize| {
        let (x, y) = xy(k);
        if x < 1 || y < 1 || x + 1 >= w as i32 || y + 1 >= h as i32 || !(known[k] && known[k - 1] && known[k + 1] && known[k - w] && known[k + w]) {
            return None;
        }
        let mut t = [0f32; 3];
        for c in 0..3 {
            let (a, b) = ((u[k + 1][c] - u[k - 1][c]) / 2.0, (u[k + w][c] - u[k - w][c]) / 2.0);
            t = [t[0] + a * a, t[1] + a * b, t[2] + b * b];
        }
        Some(t)
    };
    let close = widen(w, h, gap, 12);
    let mut slopes: Vec<Option<[f32; 3]>> = (0..w * h).map(|k| if close[k] { slope(&u, &known, k) } else { None }).collect();
    for &k in &order {
        let (x, y) = xy(k);
        let mut t = [0f32; 3];
        let mut all = 1e-6;
        for dy in -9..=9 {
            for dx in -9..=9 {
                if let Some(s) = at(x + dx, y + dy).and_then(|n| slopes[n]) {
                    let g = (-((dx * dx + dy * dy) as f32) / 45.0).exp();
                    all += g;
                    for c in 0..3 {
                        t[c] += s[c] * g;
                    }
                }
            }
        }
        let [a, b, c] = t.map(|v| v / all);
        let gain = ((a - c).powi(2) + 4.0 * b * b).sqrt();
        let (sin, cos) = (0.5 * (2.0 * b).atan2(a - c)).sin_cos();
        let mu = 40.0 * (gain / (a + c + 1e-3)).powi(2) * gain / (gain + 3.0);
        let (mut sum, mut total) = ([0f32; 3], 0f32);
        for dy in -6i32..=6 {
            for dx in -5i32..=5 {
                let d2 = (dx * dx + dy * dy) as f32;
                if d2 == 0.0 || d2 > 36.0 {
                    continue;
                }
                if let Some(n) = at(x + dx, y + dy).filter(|&n| known[n]) {
                    let across = cos * dx as f32 + sin * dy as f32;
                    let g = ((-mu * mu / 72.0 * across * across).exp() + 1e-7) / d2.sqrt();
                    total += g;
                    for c in 0..3 {
                        sum[c] += u[n][c] * g;
                    }
                }
            }
        }
        u[k] = sum.map(|v| v / total.max(1e-12));
        known[k] = true;
        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            if let Some(n) = at(x + dx, y + dy) {
                slopes[n] = slope(&u, &known, n);
            }
        }
    }
    // Evens out where the sides meet: freely along an edge, hardly across it.
    for _ in 0..(14_000_000 / order.len().max(1)).clamp(20, 80) {
        let next: Vec<Rgb> = order.iter().map(|&k| {
            let (x, y) = xy(k);
            let p = |dx: i32, dy: i32| u[at(x + dx, y + dy).unwrap_or(k)];
            let [nw, n, ne, we, m, ea, sw, s, se] = [p(-1, -1), p(0, -1), p(1, -1), p(-1, 0), u[k], p(1, 0), p(-1, 1), p(0, 1), p(1, 1)];
            let mut t = [0f32; 3];
            for c in 0..3 {
                let a = (ne[c] + 2.0 * ea[c] + se[c] - nw[c] - 2.0 * we[c] - sw[c]) / 8.0;
                let b = (sw[c] + 2.0 * s[c] + se[c] - nw[c] - 2.0 * n[c] - ne[c]) / 8.0;
                t = [t[0] + a * a, t[1] + a * b, t[2] + b * b];
            }
            let g = 1.0 / (1.0 + (t[0] + t[2]) / 4.0).sqrt();
            let (sin, cos) = (0.5 * (2.0 * t[1]).atan2(t[0] - t[2])).sin_cos();
            let (xx, xy, yy) = (g + (1.0 - g) * sin * sin, -(1.0 - g) * sin * cos, g + (1.0 - g) * cos * cos);
            std::array::from_fn(|c| m[c] + 0.2 * (xx * (ea[c] + we[c] - 2.0 * m[c]) + yy * (n[c] + s[c] - 2.0 * m[c]) + xy * (se[c] + nw[c] - ne[c] - sw[c]) / 2.0))
        }).collect();
        for (&k, v) in order.iter().zip(next) {
            u[k] = v;
        }
    }
    // The same grain as beside it, or the place would look polished.
    let most = grain(w, h, px, gap, 0.5) * 3.0;
    let rim = widen(w, h, gap, 1);
    for &k in &order {
        let (x, y) = xy(k);
        let from = (1..60).flat_map(|n| [(0, -17 * n), (0, 17 * n), (23 * n, 0), (-23 * n, 0)]).find_map(|(dx, dy)| {
            at(x + dx, y + dy).filter(|&n| !rim[n] && x + dx > 0 && y + dy > 0 && x + dx + 1 < w as i32 && y + dy + 1 < h as i32)
        });
        for c in 0..3 {
            let v = |n: usize| px[n * 4 + c] as f32;
            let speck = from.map_or(0.0, |n| (v(n) - (v(n - 1) + v(n + 1) + v(n - w) + v(n + w)) / 4.0).clamp(-most, most) * 0.9);
            u[k][c] += speck;
        }
    }
    for k in order {
        px[k * 4..][..4].copy_from_slice(&[u[k][0].round() as u8, u[k][1].round() as u8, u[k][2].round() as u8, 255]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A slanting edge between two soft colours, with strokes across it: afterwards it should go on.
    #[test]
    fn edges_go_on() {
        let (w, h) = (240, 160);
        let want = |x: usize, y: usize| if x > 60 + y / 2 { [40 + x / 6, 90, 200 - y / 4] } else { [220 - y / 3, 160 + x / 8, 60] };
        let mut px: Vec<u8> = (0..w * h).flat_map(|k| { let c = want(k % w, k / w); [c[0] as u8, c[1] as u8, c[2] as u8, 255] }).collect();
        let gap: Vec<bool> = (0..w * h).map(|k| (20..220).contains(&(k % w)) && (k / w) % 40 > 30 && k / w < 150).collect();
        for k in (0..w * h).filter(|&k| gap[k]) {
            px[k * 4..][..4].copy_from_slice(&[255; 4]);
        }
        assert!(grain(w, h, &px, &gap, 0.75) < 2.0);
        let first = px.clone();
        mend(w, h, &mut px, &gap);
        let (mut off, mut n) = (0, 0);
        for k in 0..w * h {
            if gap[k] {
                off += (0..3).map(|c| (px[k * 4 + c] as usize).abs_diff(want(k % w, k / w)[c])).sum::<usize>();
                n += 3;
            } else {
                assert_eq!(px[k * 4..][..4], first[k * 4..][..4]);
            }
        }
        assert!(off / n < 4, "off by {} on average", off / n);
        mend(w, h, &mut px, &vec![true; w * h]);
        mend(w, h, &mut px, &vec![false; w * h]);
    }
}
