//! The SafeHarbor icon, drawn in code: a sailboat on the water inside a
//! rounded square.
//!
//! This file has no dependencies so that `build.rs` can include it to write the
//! Windows `.ico`, and the GUI can use the same pixels for its window icon.

const SAMPLES: u32 = 4;

/// Renders the icon as tightly packed RGBA bytes (`size * size * 4`).
pub fn render(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let n = (SAMPLES * SAMPLES) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / s;
                    let v = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / s;
                    if let Some(c) = shade(u, v) {
                        acc[0] += c[0];
                        acc[1] += c[1];
                        acc[2] += c[2];
                        acc[3] += 1.0;
                    }
                }
            }
            if acc[3] > 0.0 {
                let i = ((y * size + x) * 4) as usize;
                out[i] = to_u8(acc[0] / acc[3]);
                out[i + 1] = to_u8(acc[1] / acc[3]);
                out[i + 2] = to_u8(acc[2] / acc[3]);
                out[i + 3] = to_u8(acc[3] / n);
            }
        }
    }
    out
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
const SAIL_SHADE: [f32; 3] = [0.86, 0.93, 0.97];
const HULL: [f32; 3] = [0.965, 0.769, 0.271];
const HULL_DARK: [f32; 3] = [0.85, 0.60, 0.16];
const SKY_TOP: [f32; 3] = [0.165, 0.600, 0.780];
const SKY_BOTTOM: [f32; 3] = [0.098, 0.420, 0.600];
const SEA: [f32; 3] = [0.043, 0.224, 0.329];

fn shade(u: f32, v: f32) -> Option<[f32; 3]> {
    if !in_rounded_square(u, v) {
        return None;
    }
    let wave = |base: f32, amp: f32, freq: f32| base + amp * (u * std::f32::consts::TAU * freq).sin();

    // Water: below the waterline, with two white wave crests.
    let waterline = wave(0.75, 0.012, 2.0);
    if v > waterline {
        for (base, phase) in [(0.83, 0.0), (0.91, 0.25)] {
            let crest = base + 0.018 * ((u + phase) * std::f32::consts::TAU * 2.5).sin();
            if (v - crest).abs() < 0.016 {
                return Some(WHITE);
            }
        }
        return Some(SEA);
    }

    // Hull: a trapezoid that sits on the water.
    if v >= 0.63 {
        let t = (v - 0.63) / (waterline - 0.63).max(0.01);
        let left = 0.20 + 0.08 * t;
        let right = 0.82 - 0.10 * t;
        if u >= left && u <= right {
            return Some(if v > 0.70 { HULL_DARK } else { HULL });
        }
    }

    // Mast.
    if (0.488..=0.512).contains(&u) && (0.14..0.63).contains(&v) {
        return Some(WHITE);
    }

    // Mainsail: right of the mast, with a slightly curved leech.
    if u >= 0.53 && v <= 0.59 && v >= 0.16 {
        let t = (v - 0.16) / 0.43;
        let edge = 0.53 + 0.27 * t.powf(0.85);
        if u <= edge {
            return Some(WHITE);
        }
    }

    // Jib: left of the mast.
    if u <= 0.47 && v <= 0.59 && v >= 0.24 {
        let t = (v - 0.24) / 0.35;
        let edge = 0.47 - 0.21 * t;
        if u >= edge {
            return Some(SAIL_SHADE);
        }
    }

    // Sky gradient.
    let t = v.clamp(0.0, 1.0);
    let mut c = [0f32; 3];
    for i in 0..3 {
        c[i] = SKY_TOP[i] + (SKY_BOTTOM[i] - SKY_TOP[i]) * t;
    }
    Some(c)
}

fn in_rounded_square(u: f32, v: f32) -> bool {
    let margin = 0.04;
    let r = 0.20;
    let half = 0.5 - margin - r;
    let dx = ((u - 0.5).abs() - half).max(0.0);
    let dy = ((v - 0.5).abs() - half).max(0.0);
    if (u - 0.5).abs() > 0.5 - margin || (v - 0.5).abs() > 0.5 - margin {
        return false;
    }
    dx * dx + dy * dy <= r * r
}
