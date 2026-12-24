const SIDE: u32 = 64;
const SAME: u8 = 16;
const MOST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shot {
    pub number: usize,
    pub new: bool,
}

#[derive(Default)]
pub struct Album(Vec<Vec<u8>>);

impl Album {
    pub fn place(&mut self, picture: &[u8]) -> Option<Shot> {
        let small = image::load_from_memory(picture).ok()?.thumbnail_exact(SIDE, SIDE).into_rgb8().into_raw();
        if let Some(number) = self.0.iter().position(|known| alike(known, &small)) {
            return Some(Shot { number, new: false });
        }
        if self.0.len() == MOST {
            self.0.clear();
        }
        self.0.push(small);
        Some(Shot { number: self.0.len() - 1, new: true })
    }
}

fn alike(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= SAME)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn screen(bar: u32, caret: bool) -> Vec<u8> {
        let mut picture = image::RgbImage::from_pixel(960, 640, image::Rgb([30, 30, 40]));
        for (x, y) in (0..bar).flat_map(|x| (600..612).map(move |y| (x, y))) {
            picture.put_pixel(x, y, image::Rgb([90, 200, 120]));
        }
        let height = if caret { 318 } else { 300 };
        for (x, y) in (400..402).flat_map(|x| (300..height).map(move |y| (x, y))) {
            picture.put_pixel(x, y, image::Rgb([240, 240, 240]));
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_growing_progress_bar_is_news_and_a_blinking_caret_is_news_only_once() {
        let mut album = Album::default();
        let mut see = |bar, caret| album.place(&screen(bar, caret)).map(|shot| (shot.number, shot.new));
        assert_eq!(see(0, false), Some((0, true)));
        assert_eq!(see(1, false), Some((0, false)), "мелочь не в счёт");
        assert_eq!(see(60, false), Some((1, true)));
        assert_eq!(see(120, false), Some((2, true)));
        assert_eq!(see(120, true), Some((3, true)));
        for _ in 0..5 {
            assert_eq!((see(120, false), see(120, true)), (Some((2, false)), Some((3, false))));
        }
        assert_eq!(album.place(b"not a picture"), None);
    }
}
