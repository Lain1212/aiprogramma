//! Снимок всего экрана без драйвера и без участия модели.
use anyhow::Result;

#[cfg(windows)]
pub fn screen() -> Result<Vec<u8>> {
    use anyhow::ensure;
    use std::ptr::null_mut;
    use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

    // SAFETY: контексты и картинка создаются и освобождаются здесь же, буфер рассчитан на width × height точек.
    let (width, height, mut pixels) = unsafe {
        let [left, top, width, height] =
            [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN]
                .map(|what| GetSystemMetrics(what));
        ensure!(width > 0 && height > 0, "Экран сейчас недоступен");
        let source = GetDC(null_mut());
        let memory = CreateCompatibleDC(source);
        let bitmap = CreateCompatibleBitmap(source, width, height);
        let before = SelectObject(memory, bitmap);
        let mode = SRCCOPY | CAPTUREBLT;
        let copied = BitBlt(memory, 0, 0, width, height, source, left, top, mode) != 0;
        SelectObject(memory, before);
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        };
        let mut info = BITMAPINFO { bmiHeader: header, ..BITMAPINFO::default() };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let target = pixels.as_mut_ptr().cast();
        let rows = GetDIBits(memory, bitmap, 0, height as u32, target, &mut info, DIB_RGB_COLORS);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(null_mut(), source);
        ensure!(copied && rows == height, "Экран заблокирован, снимок не получился");
        (width as u32, height as u32, pixels)
    };
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    crate::images::photo(width, height, pixels)
}

#[cfg(not(windows))]
pub fn screen() -> Result<Vec<u8>> {
    anyhow::bail!("Снимок экрана работает только в Windows")
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    #[ignore = "Нужен рабочий стол"]
    fn native_screen_is_a_picture() {
        let picture = image::load_from_memory(&super::screen().unwrap()).unwrap();
        println!("ИТОГ экран {} × {}", picture.width(), picture.height());
        let first = picture.to_rgb8().pixels().next().copied().unwrap();
        assert!(picture.to_rgb8().pixels().any(|pixel| *pixel != first), "одноцветный снимок");
    }
}
