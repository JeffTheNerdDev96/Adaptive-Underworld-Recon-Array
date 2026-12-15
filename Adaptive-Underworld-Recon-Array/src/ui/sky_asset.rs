// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bake the Curse skyline once at build time. No procedural work on the UI thread.
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (h ^ (h >> 16)) as f32 / u32::MAX as f32
}
fn noise(x: f32, y: f32) -> f32 {
    let a = x.floor() as i32;
    let b = y.floor() as i32;
    let ease = |t: f32| t * t * (3. - 2. * t);
    let u = ease(x - x.floor());
    let v = ease(y - y.floor());
    let row = |i| hash(a, i) * (1. - u) + hash(a + 1, i) * u;
    row(b) * (1. - v) + row(b + 1) * v
}
fn clouds(mut x: f32, mut y: f32) -> f32 {
    let mut result = 0.;
    let mut weight = 0.52;
    for _ in 0..7 {
        result += weight * noise(x, y);
        (x, y) = (1.68 * x - 1.18 * y, 1.18 * x + 1.68 * y);
        weight *= 0.49;
    }
    result
}
pub fn bake(out: &std::path::Path) -> std::io::Result<()> {
    let mut rgb = Vec::with_capacity(1024 * 512 * 3);
    for j in 0..512 {
        for i in 0..1024 {
            let x = i as f32 / 512.;
            let y = j as f32 / 512.;
            let grain = hash(i, j);
            let gas = clouds(4. * x, 4. * y + 1.3 * x);
            let dust = clouds(8. * x + gas, 9. * y + 2. * gas);
            let band = (y - 0.77 + 0.31 * x + 0.44 * (gas - 0.5)).abs();
            let mist = (gas * dust * 1.9).powi(2) / (1. + band * band * 42.);
            let sun = ((x - 1.43).powi(2) + (y - 0.61).powi(2)).sqrt();
            let flare = 0.014 / (sun + 0.001);
            let star = if grain > 0.996 {
                hash(j, i) * 170.
            } else {
                grain * 3.
            };
            let mut r = 9. + mist * 118. + flare * 230. + star;
            let mut g = 12. + mist * 32. + flare * 93. + star;
            let mut b = 20. + mist * 22. + flare * 41. + star;
            // A planet's limb, thin atmosphere and shadowed surface.
            let altitude = ((x - 1.87).powi(2) + (y - 2.55).powi(2)).sqrt() - 1.98;
            let light = 1. / (1. + (x - 1.43).powi(2) * 9.);
            if altitude < 0. {
                let terrain = clouds(x * 28., altitude * 80.);
                let haze = (altitude * 17.).exp() * light;
                let city = if terrain > 0.57 && grain > 0.936 && dust > 0.56 {
                    140. * hash(j, i)
                } else {
                    0.
                };
                r = 6. + grain * 3. + haze * (32. + terrain * 95.) + city;
                g = 8. + grain * 3. + haze * (13. + terrain * 29.) + city * 0.44;
                b = 14. + grain * 3. + haze * (9. + terrain * 17.) + city * 0.15;
            }
            let rim = light * ((-altitude.abs() * 100.).exp() + (-altitude.abs() * 450.).exp());
            let glint = light * 0.002 / ((y - 0.61).abs() + 0.001) / (1. + (x - 1.43).abs() * 20.);
            rgb.extend([
                (r + rim * 192. + glint * 255.) as u8,
                (g + rim * 86. + glint * 190.) as u8,
                (b + rim * 41. + glint * 130.) as u8,
            ]);
        }
    }
    std::fs::write(out.join("curse.rgb"), rgb)?;
    bake_rift(out)
}

/// Anokis: a dark aperture with a warped dust field and a tilted luminous disk.
fn bake_rift(out: &std::path::Path) -> std::io::Result<()> {
    let mut pixels = Vec::with_capacity(1024 * 512 * 3);
    for j in 0..512 {
        for i in 0..1024 {
            let x = (i as f32 - 642.) / 512.;
            let y = (j as f32 - 268.) / 512.;
            let r = x.hypot(y);
            let horizon = r - 0.157;
            let angle = 0.16 / (r + 0.02);
            let (s, c) = angle.sin_cos();
            let u = x * c - y * s;
            let v = x * s + y * c;
            let fog = clouds(5. * u + 4., 6. * v);
            let filaments = clouds(19. * u, 24. * v + fog);
            let gas =
                (fog * filaments * 2.2).powi(3) / (1. + 32. * (v + fog * 0.27 - 0.15).powi(2));
            let grain = hash(i + 729, j);
            let stars = if grain > 0.996 {
                180. * hash(j, i)
            } else {
                grain * 3.
            };
            let ring = (-horizon.abs() * 45.).exp() * (0.3 + filaments * 1.7);
            let edge = (-horizon.abs() * 350.).exp();
            let altitude = y + x * 0.20;
            let a = x.hypot(altitude * 5.);
            let dust = clouds(a * 24., u * 4.) * (0.72 + 0.28 * (a * 510.).sin());
            let disk = if altitude < 0. && r < 0.158 {
                0.
            } else {
                dust * (-(a - 0.26).abs() * 5.).exp() / (1. + (altitude * 27.).powi(2))
            };
            let outside = (horizon * 100.).clamp(0., 1.);
            let light = (stars + gas * 39.) * outside;
            let glow = ring * (0.15 + 0.85 * outside) + edge;
            pixels.extend([
                (5. + light + gas * outside * 38. + glow * 117. + disk * 530.) as u8,
                (7. + light + glow * 122. + disk * 265.) as u8,
                (15. + light + gas * outside * 104. + glow * 214. + disk * 103.) as u8,
            ]);
        }
    }
    std::fs::write(out.join("rift.rgb"), pixels)
}
