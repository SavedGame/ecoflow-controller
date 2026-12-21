//! Генератор динамических иконок трея в памяти (32×32 ARGB32 big-endian для SNI).
//! Чистый Rust + встроенный пиксельный шрифт (без fontconfig / freetype / Cairo).
//! Тёмный фон #121212, чёткие белые цифры `%` (или буква `E`) и цветной акцент по заряду.

pub const ICON_SIZE: i32 = 32;

const BG_RGB: [u8; 3] = [0x12, 0x12, 0x12];
const WHITE_RGB: [u8; 3] = [0xFF, 0xFF, 0xFF];
const GREEN_RGB: [u8; 3] = [0x38, 0xC8, 0x82];
const YELLOW_RGB: [u8; 3] = [0xF5, 0xC8, 0x41];
const RED_RGB: [u8; 3] = [0xE0, 0x55, 0x55];
const GRAY_RGB: [u8; 3] = [0x5C, 0x63, 0x70];

/// 5×7 пиксельный шрифт для цифр 0..=9 (каждая строка — 5 бит, старший бит слева).
const DIGIT_5X7: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110], // 0
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110], // 1
    [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111], // 2
    [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110], // 3
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010], // 4
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110], // 5
    [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110], // 6
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000], // 7
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110], // 8
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110], // 9
];

/// Компактный 4×7 шрифт для «100» (3 цифры влезают в 32px при масштабе 2×).
const DIGIT_4X7_1: [u8; 7] = [0b0100, 0b1100, 0b0100, 0b0100, 0b0100, 0b0100, 0b1110];
const DIGIT_4X7_0: [u8; 7] = [0b0110, 0b1001, 0b1001, 0b1001, 0b1001, 0b1001, 0b0110];

fn accent_for_soc(soc: Option<u8>) -> [u8; 3] {
    match soc {
        Some(v) if v >= 50 => GREEN_RGB,
        Some(v) if v >= 20 => YELLOW_RGB,
        Some(_) => RED_RGB,
        None => GRAY_RGB,
    }
}

fn set_px(buf: &mut [u8], x: usize, y: usize, rgb: [u8; 3]) {
    if x < ICON_SIZE as usize && y < ICON_SIZE as usize {
        let idx = (y * ICON_SIZE as usize + x) * 4;
        // SNI IconPixmap формат: ARGB32 в big-endian (network byte order)
        buf[idx] = 0xFF;
        buf[idx + 1] = rgb[0];
        buf[idx + 2] = rgb[1];
        buf[idx + 3] = rgb[2];
    }
}

fn fill_rect(buf: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, rgb: [u8; 3]) {
    for y in y0..y1.min(ICON_SIZE as usize) {
        for x in x0..x1.min(ICON_SIZE as usize) {
            set_px(buf, x, y, rgb);
        }
    }
}

fn draw_glyph_5x7(buf: &mut [u8], glyph: &[u8; 7], ox: usize, oy: usize, scale: usize, rgb: [u8; 3]) {
    for (row, &bits) in glyph.iter().enumerate() {
        for col in 0..5 {
            if (bits & (1 << (4 - col))) != 0 {
                let px = ox + col * scale;
                let py = oy + row * scale;
                fill_rect(buf, px, py, px + scale, py + scale, rgb);
            }
        }
    }
}

fn draw_glyph_4x7(buf: &mut [u8], glyph: &[u8; 7], ox: usize, oy: usize, scale: usize, rgb: [u8; 3]) {
    for (row, &bits) in glyph.iter().enumerate() {
        for col in 0..4 {
            if (bits & (1 << (3 - col))) != 0 {
                let px = ox + col * scale;
                let py = oy + row * scale;
                fill_rect(buf, px, py, px + scale, py + scale, rgb);
            }
        }
    }
}

/// Рендерит 32×32 ARGB32 (big-endian) иконку трея:
/// - `Some(soc)` -> тёмный фон #121212, белые цифры `soc`, нижняя цветная полоса-акцент
/// - `None` -> тёмный фон #121212, чёткая белая буква `E`
pub fn render_tray_argb32(soc: Option<u8>) -> Vec<u8> {
    let mut buf = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
    fill_rect(&mut buf, 0, 0, 32, 32, BG_RGB);

    let accent = accent_for_soc(soc);
    // Нижняя 4px акцентная полоска уровня заряда
    fill_rect(&mut buf, 2, 27, 30, 31, accent);

    match soc {
        None => {
            // Чёткая белая буква «E»
            fill_rect(&mut buf, 9, 4, 14, 24, WHITE_RGB);
            fill_rect(&mut buf, 9, 4, 23, 8, WHITE_RGB);
            fill_rect(&mut buf, 9, 12, 21, 16, WHITE_RGB);
            fill_rect(&mut buf, 9, 20, 23, 24, WHITE_RGB);
        }
        Some(v) if v >= 100 => {
            // «100» компактным 4×7 шрифтом в масштабе 2× (8+1+8+1+8 = 26px)
            draw_glyph_4x7(&mut buf, &DIGIT_4X7_1, 2, 7, 2, WHITE_RGB);
            draw_glyph_4x7(&mut buf, &DIGIT_4X7_0, 11, 7, 2, WHITE_RGB);
            draw_glyph_4x7(&mut buf, &DIGIT_4X7_0, 21, 7, 2, WHITE_RGB);
        }
        Some(v) if v >= 10 => {
            let tens = (v / 10) as usize;
            let ones = (v % 10) as usize;
            draw_glyph_5x7(&mut buf, &DIGIT_5X7[tens], 4, 7, 2, WHITE_RGB);
            draw_glyph_5x7(&mut buf, &DIGIT_5X7[ones], 18, 7, 2, WHITE_RGB);
        }
        Some(v) => {
            draw_glyph_5x7(&mut buf, &DIGIT_5X7[v as usize], 11, 7, 2, WHITE_RGB);
        }
    }

    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_exact_argb32_buffer() {
        for v in [None, Some(5), Some(42), Some(99), Some(100)] {
            let buf = render_tray_argb32(v);
            assert_eq!(buf.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
            // Есть хотя бы один белый пиксель
            assert!(buf.chunks_exact(4).any(|p| p == [0xFF, 0xFF, 0xFF, 0xFF]));
        }
    }
}
