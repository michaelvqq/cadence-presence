//! Pure, headless rendering of the approved SVG's three capsules.
pub(crate) const SIZE: u32 = 36;

pub(crate) fn rgba() -> Vec<u8> {
    let mut pixels = vec![0; (SIZE * SIZE * 4) as usize];
    // SVG coordinates, scaled without changing relative widths/heights/spacing.
    const BARS: [(f64, f64, f64); 3] = [
        (304.0, 368.0, 288.0),
        (464.0, 296.0, 432.0),
        (624.0, 400.0, 224.0),
    ];
    const SAMPLES: u32 = 8;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut covered = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = (f64::from(x) + (f64::from(sx) + 0.5) / f64::from(SAMPLES)) * 1024.0
                        / f64::from(SIZE);
                    let py = (f64::from(y) + (f64::from(sy) + 0.5) / f64::from(SAMPLES)) * 1024.0
                        / f64::from(SIZE);
                    if BARS.iter().any(|&(left, top, height)| {
                        let dx = px - (left + 48.0);
                        let dy = py - py.clamp(top + 48.0, top + height - 48.0);
                        dx * dx + dy * dy <= 48.0 * 48.0
                    }) {
                        covered += 1;
                    }
                }
            }
            pixels[((y * SIZE + x) * 4 + 3) as usize] = (covered * 255 / (SAMPLES * SAMPLES)) as u8;
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_capsules_have_transparent_exterior_and_rounded_ends() {
        let pixels = rgba();
        assert_eq!(SIZE, 36);
        assert_eq!(pixels.len(), 36 * 36 * 4);
        let alpha = |x: usize, y: usize| pixels[(y * 36 + x) * 4 + 3];
        for y in 0..36 {
            for x in 0..36 {
                assert_eq!(&pixels[(y * 36 + x) * 4..(y * 36 + x) * 4 + 3], &[0; 3]);
                if !(10..26).contains(&x) || !(10..26).contains(&y) {
                    assert_eq!(alpha(x, y), 0, "exterior at {x},{y}");
                }
            }
        }
        // Thresholded connected components must be three separated bars.
        let mut seen = [false; 36 * 36];
        let mut bounds = Vec::new();
        for y in 0..36 {
            for x in 0..36 {
                if seen[y * 36 + x] || alpha(x, y) < 128 {
                    continue;
                }
                let mut todo = vec![(x, y)];
                let (mut left, mut right, mut top, mut bottom) = (x, x, y, y);
                while let Some((x, y)) = todo.pop() {
                    if seen[y * 36 + x] || alpha(x, y) < 128 {
                        continue;
                    }
                    seen[y * 36 + x] = true;
                    left = left.min(x);
                    right = right.max(x);
                    top = top.min(y);
                    bottom = bottom.max(y);
                    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                        todo.push((nx, ny));
                    }
                }
                bounds.push((left, right, top, bottom));
            }
        }
        bounds.sort();
        assert_eq!(
            bounds,
            [(11, 13, 13, 22), (16, 19, 11, 24), (22, 24, 14, 21)]
        );
        // Caps taper symmetrically instead of rectangular ends, with antialiasing.
        assert!(alpha(16, 10) < alpha(17, 10));
        assert_eq!(alpha(16, 10), alpha(19, 25));
        assert!(pixels.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
    }
}
