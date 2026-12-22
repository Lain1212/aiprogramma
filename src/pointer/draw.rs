use std::f32::consts::{PI, TAU};

/// Сторона картинки в точках. Остриё стрелки ровно посередине.
pub const SIDE: f32 = 150.;
const RING: f32 = 22.;
const CENTER: (f32, f32) = (8., 8.5);
const SHAPE: [(f32, f32); 4] = [(1.4, 1.4), (6.6, 19.), (10.3, 12.), (18., 9.6)];

type Color = [f32; 3];
const DEEP: Color = [0.36, 0.13, 0.86];
const MAIN: Color = [0.545, 0.36, 1.];
const SOFT: Color = [0.70, 0.50, 1.];
const WHITE: Color = [1.; 3];
const SHADE: Color = [0.08, 0.02, 0.2];

/// Что видно в этот миг.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// Откуда прилетела стрелка: хвост тянется в эту сторону.
    pub trail: (f32, f32),
    /// Оборот кометы вокруг стрелки и насколько она проявилась.
    pub thought: (f32, f32),
    /// Какая часть волны от нажатия уже прошла.
    pub tap: Option<f32>,
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    color: Color,
    alpha: f32,
}

impl Pixel {
    fn lay(&mut self, color: Color, alpha: f32) {
        let alpha = alpha.clamp(0., 1.);
        for (under, over) in self.color.iter_mut().zip(color) {
            *under = over * alpha + *under * (1. - alpha);
        }
        self.alpha = alpha + self.alpha * (1. - alpha);
    }
}

fn mix(from: Color, to: Color, part: f32) -> Color {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

fn soft(distance: f32, width: f32) -> f32 {
    let part = distance / width;
    if part.abs() > 3. { 0. } else { (-part * part).exp() }
}

/// Расстояние до края стрелки, внутри отрицательное.
fn arrow(x: f32, y: f32) -> f32 {
    let (mut near, mut inside) = (f32::MAX, false);
    let mut last = SHAPE[SHAPE.len() - 1];
    for at in SHAPE {
        let (ex, ey) = (last.0 - at.0, last.1 - at.1);
        let (wx, wy) = (x - at.0, y - at.1);
        let part = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0., 1.);
        near = near.min((wx - ex * part).hypot(wy - ey * part));
        if (at.1 > y) != (last.1 > y) && wx < ex * wy / ey {
            inside = !inside;
        }
        last = at;
    }
    if inside { -near } else { near }
}

impl Look {
    fn pixel(&self, x: f32, y: f32, scale: f32) -> Pixel {
        let mut out = Pixel::default();
        let sharp = |distance: f32| (distance * scale + 0.5).clamp(0., 1.);
        let (dx, dy) = (x - CENTER.0, y - CENTER.1);
        let around = dx.hypot(dy);
        out.lay(MAIN, 0.34 * soft(around, 15.));

        let (tx, ty) = self.trail;
        let long = tx * tx + ty * ty;
        if long > 4. {
            let part = (((x - 6.) * tx + (y - 6.) * ty) / long).clamp(0., 1.);
            let away = (x - 6. - tx * part).hypot(y - 6. - ty * part);
            out.lay(MAIN, 0.6 * (1. - part).powf(1.5) * soft(away, 7. - 6. * part));
        }

        let (turn, strength) = self.thought;
        if strength > 0. && (around - RING).abs() < 14. {
            let behind = (dy.atan2(dx) / TAU - turn).rem_euclid(1.);
            let tail = behind.powf(2.2) * strength;
            out.lay(MAIN, 0.42 * tail * soft(around - RING, 3.4));
            let line = sharp(0.6 + 0.8 * behind - (around - RING).abs());
            out.lay(mix(MAIN, WHITE, 0.55 * behind.powi(6)), tail * line);
            let (sin, cos) = (turn * TAU).sin_cos();
            let head = (dx - RING * cos).hypot(dy - RING * sin);
            out.lay(MAIN, 0.6 * strength * soft(head, 5.));
            out.lay(WHITE, strength * sharp(1.9 - head));
        }

        let mut size = 1.;
        if let Some(part) = self.tap {
            let wave = 5. + 25. * (1. - (1. - part).powi(3));
            let (away, fade) = (x.hypot(y) - wave, (1. - part).powf(1.5));
            out.lay(MAIN, 0.5 * fade * soft(away, 4.5));
            out.lay(SOFT, fade * sharp(1.1 - away.abs()));
            size -= 0.16 * (PI * (part * 2.2).min(1.)).sin();
        }

        if (-6.0..32.).contains(&x) && (-6.0..34.).contains(&y) {
            let edge = arrow(x / size, y / size) * size;
            out.lay(SHADE, 0.42 * soft((arrow(x - 0.6, y - 2.) - 1.5).max(0.), 4.));
            out.lay(WHITE, sharp(3. - edge));
            out.lay(mix(SOFT, DEEP, ((x + y) / 26.).clamp(0., 1.)), sharp(1.5 - edge));
        }
        out
    }
}

/// Сколько точек экрана занимает сторона картинки.
pub fn side(scale: f32) -> usize {
    (SIDE * scale).round() as usize
}

/// Рисует картинку в том виде, в каком её берёт Windows: BGRA, цвет уже умножен на прозрачность.
pub fn paint(look: &Look, scale: f32, out: &mut [u8]) {
    let side = side(scale);
    let place = |i: usize| (i as f32 + 0.5) / scale - SIDE / 2.;
    for (i, bytes) in out.as_chunks_mut::<4>().0.iter_mut().take(side * side).enumerate() {
        let pixel = look.pixel(place(i % side), place(i / side), scale);
        let [red, green, blue] = pixel.color.map(|part| (part * 255.).round() as u8);
        *bytes = [blue, green, red, (pixel.alpha * 255.).round() as u8];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(look: Look) -> Vec<u8> {
        let mut out = vec![0; side(1.) * side(1.) * 4];
        paint(&look, 1., &mut out);
        out
    }

    fn alpha(picture: &[u8], x: f32, y: f32) -> u8 {
        let at = |v: f32| (v + SIDE / 2.) as usize;
        picture[(at(y) * side(1.) + at(x)) * 4 + 3]
    }

    #[test]
    fn the_arrow_is_solid_and_the_corners_are_clear() {
        let calm = picture(Look::default());
        assert_eq!(alpha(&calm, 8., 8.), 255);
        for (x, y) in [(-74., -74.), (74., 74.), (-74., 74.), (60., 0.)] {
            assert_eq!(alpha(&calm, x, y), 0, "{x} {y}");
        }
        let brighter = |pixel: &[u8; 4]| pixel[..3].iter().any(|color| *color > pixel[3]);
        assert!(!calm.as_chunks::<4>().0.iter().any(brighter));
    }

    #[test]
    fn a_thought_goes_around_and_a_tap_spreads() {
        let head = |turn| picture(Look { thought: (turn, 1.), ..Look::default() });
        let (right, left) = (CENTER.0 + RING, CENTER.0 - RING);
        assert_eq!(alpha(&head(0.), right, CENTER.1), 255);
        assert!(alpha(&head(0.5), left, CENTER.1) == 255 && alpha(&head(0.5), right, CENTER.1) < 200);
        let tap = |part| picture(Look { tap: Some(part), ..Look::default() });
        assert!(alpha(&tap(0.02), -28., 0.) < 10 && alpha(&tap(0.6), -28., 0.) > 40);
        assert!(alpha(&tap(1.), -30., 0.) < 10);
    }

    #[test]
    #[cfg(feature = "preview")]
    fn every_look_is_drawn() {
        let looks = [
            Look::default(),
            Look { trail: (-46., -22.), ..Look::default() },
            Look { tap: Some(0.12), ..Look::default() },
            Look { tap: Some(0.45), ..Look::default() },
            Look { thought: (0.05, 1.), ..Look::default() },
            Look { thought: (0.62, 1.), ..Look::default() },
        ];
        let side = side(2.) as u32;
        let mut sheet = image::RgbaImage::new(side * looks.len() as u32, side * 2);
        for (column, look) in looks.iter().enumerate() {
            let mut bytes = vec![0; (side * side * 4) as usize];
            paint(look, 2., &mut bytes);
            for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i as u32 % side, i as u32 / side);
                for (row, back) in [(0, 244_u32), (1, 33)] {
                    let blend = |c: u8| (u32::from(c) + back * u32::from(255 - pixel[3]) / 255).min(255) as u8;
                    let color = image::Rgba([blend(pixel[2]), blend(pixel[1]), blend(pixel[0]), 255]);
                    sheet.put_pixel(x + side * column as u32, y + side * row, color);
                }
            }
        }
        std::fs::create_dir_all("previews").unwrap();
        sheet.save("previews/28-pointer.png").unwrap();
    }
}
