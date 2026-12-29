//! Looks at the whole shoot: which photos show the same moment, which one of them is best,
//! which set covers the day, and which dark spots are dust on the sensor.

use std::collections::HashMap;

use crate::advice::{Report, relative_blur};
use crate::analysis::{Analysis, similar::Print};
use crate::exif_info::ExifInfo;

/// What is needed of a photo to compare it with others.
#[derive(Clone, Copy)]
pub struct Shot {
    pub taken: Option<i64>,
    pub print: Print,
}

/// Gives every photo the number of its group. Photos on their own get none.
/// `shots` must be in the order in which they were taken.
pub fn groups(shots: &[Shot]) -> Vec<Option<usize>> {
    let mut parent: Vec<usize> = (0..shots.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..shots.len() {
        for j in (0..i).rev() {
            let near = i - j <= 8;
            let d = shots[i].print.distance(&shots[j].print);
            // The closer in time, the more two frames of one moment may differ.
            let limit = match (shots[i].taken, shots[j].taken) {
                (Some(a), Some(b)) if near => match (a - b).abs() {
                    0..=3_000 => 0.40,
                    3_001..=15_000 => 0.31,
                    15_001..=120_000 => 0.21,
                    _ => 0.12,
                },
                _ if near => 0.18,
                // The same file twice, anywhere in the shoot.
                _ => 0.03,
            };
            if d <= limit {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut size = vec![0; shots.len()];
    for i in 0..shots.len() {
        size[root(&mut parent, i)] += 1;
    }
    let mut number = HashMap::new();
    (0..shots.len())
        .map(|i| {
            let r = root(&mut parent, i);
            let next = number.len();
            (size[r] > 1).then(|| *number.entry(r).or_insert(next))
        })
        .collect()
}

/// Finer than the score, to choose between frames that all have the same one.
/// What can be repaired counts less than what cannot.
pub fn quality(a: &Analysis, r: &Report) -> f32 {
    let faces = a.faces.iter().filter(|f| f.w > 0.04).count().min(8) as f32;
    let eyes = a.faces.first().and_then(|f| f.blur).unwrap_or(a.blur.best);
    let eyes = a.blur.motion.map_or(eyes, |m| m.blur.max(eyes));
    r.score * 0.4 + r.after * 0.6 + faces * 1.5 - relative_blur(eyes.min(6.0), a.long_side()) * 4.0
}

/// One photo that can be chosen.
#[derive(Clone, Copy)]
pub struct Candidate {
    pub print: Print,
    pub group: Option<usize>,
    pub quality: f32,
}

/// The best `count` photos that do not all show the same. Gives positions in `all`.
pub fn best_set(all: &[Candidate], count: usize) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    // How much each photo loses because something like it is already in the set.
    let mut loss = vec![0.0f32; all.len()];
    let mut free = vec![true; all.len()];
    while chosen.len() < count.min(all.len()) {
        let Some(i) = (0..all.len())
            .filter(|i| free[*i])
            .max_by(|a, b| (all[*a].quality - loss[*a]).total_cmp(&(all[*b].quality - loss[*b])))
        else {
            break;
        };
        free[i] = false;
        chosen.push(i);
        for j in 0..all.len() {
            let same = all[i].group.is_some() && all[i].group == all[j].group;
            let alike = 30.0 * (1.0 - all[i].print.distance(&all[j].print) / 0.35).max(0.0);
            loss[j] = f32::max(loss[j], alike);
            if same {
                loss[j] += 45.0;
            }
        }
    }
    chosen.sort_unstable();
    chosen
}

/// The best photo of every group.
pub fn winners(all: &[Candidate]) -> HashMap<usize, usize> {
    let mut best: HashMap<usize, usize> = HashMap::new();
    for (i, c) in all.iter().enumerate() {
        if let Some(g) = c.group {
            let b = best.entry(g).or_insert(i);
            if all[*b].quality < c.quality {
                *b = i;
            }
        }
    }
    best
}

/// Dust sits on the sensor, so it shows in the same place in unrelated photos of one camera.
/// Gives the spots of each photo that are dust, in the coordinates of that photo.
pub fn sensor_dust(photos: &[(Option<&Analysis>, &ExifInfo, Option<usize>)]) -> Vec<Vec<(f32, f32)>> {
    const NEAR: f32 = 0.004;
    let mut out = vec![Vec::new(); photos.len()];
    // Per camera and picture size: photo, moment, place on the sensor, place in the photo.
    type Seen = (usize, usize, (f32, f32), (f32, f32));
    let mut cameras: HashMap<(String, u32, u32), Vec<Seen>> = HashMap::new();
    for (i, (a, exif, group)) in photos.iter().enumerate() {
        let Some(a) = a.filter(|a| !a.spots.is_empty()) else { continue };
        if exif.model.is_empty() {
            continue;
        }
        let turned = exif.orientation >= 5;
        let size = if turned { (a.height, a.width) } else { (a.width, a.height) };
        // Frames of one burst share their background, so they count as one.
        let moment = group.unwrap_or(photos.len() + i);
        let list = cameras.entry((exif.model.clone(), size.0, size.1)).or_default();
        for s in &a.spots {
            let on_sensor = match exif.orientation {
                3 => (1.0 - s.x, 1.0 - s.y),
                6 => (s.y, 1.0 - s.x),
                8 => (1.0 - s.y, s.x),
                _ => (s.x, s.y),
            };
            list.push((i, moment, on_sensor, (s.x, s.y)));
        }
    }
    for list in cameras.values() {
        // With many spots, some lie on top of each other by chance. Dust must do better than that.
        let chance = list.len() as f32 * (2.0 * NEAR).powi(2);
        let need = 3.max((2.0 + chance * 5.0).ceil() as usize);
        for (photo, _, at, shown) in list {
            let mut moments: Vec<usize> = list
                .iter()
                .filter(|o| (o.2.0 - at.0).abs() < NEAR && (o.2.1 - at.1).abs() < NEAR)
                .map(|o| o.1)
                .collect();
            moments.sort_unstable();
            moments.dedup();
            if moments.len() >= need {
                out[*photo].push(*shown);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::dust::Spot;

    fn print(seed: u64) -> Print {
        let mix = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        Print { across: mix, down: mix.rotate_left(23), colors: [[(seed * 40) as u8; 3]; 9] }
    }
    fn shot(t: i64, seed: u64) -> Shot {
        Shot { taken: Some(t * 1000), print: print(seed) }
    }

    #[test]
    fn a_burst_is_one_group() {
        let g = groups(&[shot(0, 1), shot(1, 1), shot(2, 1), shot(60, 2), shot(900, 3), shot(901, 3)]);
        assert_eq!(g, [Some(0), Some(0), Some(0), None, Some(1), Some(1)]);
        assert!(groups(&[]).is_empty());
    }

    #[test]
    fn the_set_takes_different_moments_first() {
        let c = |seed, group, quality| Candidate { print: print(seed), group, quality };
        let all = [c(1, Some(0), 95.0), c(1, Some(0), 94.0), c(2, None, 80.0), c(3, None, 70.0)];
        assert_eq!(best_set(&all, 3), [0, 2, 3]);
        assert_eq!(best_set(&all, 9).len(), 4);
        assert_eq!(winners(&all)[&0], 0);
    }

    #[test]
    fn dust_must_be_in_unrelated_photos() {
        let with = |spots: &[(f32, f32)]| Analysis {
            width: 6000,
            height: 4000,
            spots: spots.iter().map(|s| Spot { x: s.0, y: s.1, depth: 9.0 }).collect(),
            ..Default::default()
        };
        let cam = |orientation| ExifInfo { model: "X".into(), orientation, ..Default::default() };
        let (a, b) = (with(&[(0.3, 0.2), (0.7, 0.7)]), with(&[(0.3, 0.2)]));
        // The same place on the sensor, held upright: 0.3, 0.2 is shown at 0.8, 0.3.
        let mut c = with(&[(0.8, 0.3)]);
        (c.width, c.height) = (4000, 6000);
        let (flat, up) = (cam(1), cam(6));
        let list = [(Some(&a), &flat, None), (Some(&b), &flat, None), (Some(&c), &up, None)];
        assert_eq!(sensor_dust(&list), [vec![(0.3, 0.2)], vec![(0.3, 0.2)], vec![(0.8, 0.3)]]);
        let burst = list.map(|(a, e, _)| (a, e, Some(0)));
        assert!(sensor_dust(&burst).iter().all(Vec::is_empty));
    }
}
