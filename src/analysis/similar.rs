//! A short fingerprint of a photo, to find photos that show the same thing.

use image::RgbImage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Print {
    /// Which of two neighbours is brighter, in a grid of 8 by 8, sideways and downwards.
    pub across: u64,
    pub down: u64,
    /// Average colour of the nine parts of the photo.
    pub colors: [[u8; 3]; 9],
}

impl Print {
    pub fn of(small: &RgbImage) -> Self {
        let grid = crate::decode::resize_to(small, 9, 9);
        let light = |x: u32, y: u32| {
            let p = grid.get_pixel(x, y).0;
            p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19
        };
        let (mut across, mut down) = (0u64, 0u64);
        for y in 0..8 {
            for x in 0..8 {
                across = across << 1 | u64::from(light(x, y) > light(x + 1, y));
                down = down << 1 | u64::from(light(x, y) > light(x, y + 1));
            }
        }
        let nine = crate::decode::resize_to(small, 3, 3);
        let mut colors = [[0; 3]; 9];
        for (c, p) in colors.iter_mut().zip(nine.pixels()) {
            *c = p.0;
        }
        Self { across, down, colors }
    }

    /// 0 is the same photo, 1 is a wholly different one.
    pub fn distance(&self, o: &Print) -> f32 {
        let bits = (self.across ^ o.across).count_ones() + (self.down ^ o.down).count_ones();
        // Unrelated photos differ in about half of the bits.
        let shape = (bits as f32 / 56.0).min(1.0);
        let color: i32 = self
            .colors
            .iter()
            .flatten()
            .zip(o.colors.iter().flatten())
            .map(|(a, b)| (*a as i32 - *b as i32).abs())
            .sum();
        let color = (color as f32 / 27.0 / 50.0).min(1.0);
        shape * 0.65 + color * 0.35
    }
}
