#[cfg(test)]
use base64::Engine as _;
use std::ptr;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub fn from_points(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Self {
            left: x1.min(x2),
            top: y1.min(y2),
            right: x1.max(x2),
            bottom: y1.max(y2),
        }
    }

    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn clamp(self, bounds: RectI) -> Self {
        let left = self.left.clamp(bounds.left, bounds.right);
        let right = self.right.clamp(bounds.left, bounds.right);
        let top = self.top.clamp(bounds.top, bounds.bottom);
        let bottom = self.bottom.clamp(bounds.top, bounds.bottom);
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScreenCapture {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    /// Top-down 32-bit BGRA buffer (`width * height * 4` bytes).
    pub pixels_bgra: Vec<u8>,
}

impl ScreenCapture {
    pub fn bounds(&self) -> RectI {
        RectI {
            left: self.origin_x,
            top: self.origin_y,
            right: self.origin_x + self.width as i32,
            bottom: self.origin_y + self.height as i32,
        }
    }

    #[cfg_attr(test, allow(dead_code))]
    pub fn capture_virtual_screen() -> Result<Self, String> {
        unsafe {
            let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

            if width <= 0 || height <= 0 {
                return Err("화면 크기를 가져오지 못했습니다.".to_string());
            }

            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("화면 DC를 가져오지 못했습니다.".to_string());
            }

            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
                return Err("호환 DC 생성에 실패했습니다.".to_string());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // negative = top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut std::ffi::c_void = ptr::null_mut();
            let hbitmap = match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => bmp,
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    return Err(format!("DIB 비트맵 생성 실패: {e}"));
                }
            };

            if bits.is_null() {
                let _ = DeleteObject(hbitmap);
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return Err("비트맵 버퍼 포인터가 비어 있습니다.".to_string());
            }

            let prev_obj = SelectObject(mem_dc, hbitmap);
            let blt_res = BitBlt(
                mem_dc,
                0,
                0,
                width,
                height,
                screen_dc,
                origin_x,
                origin_y,
                SRCCOPY | CAPTUREBLT,
            );
            let _ = GdiFlush();

            let byte_len = (width as usize) * (height as usize) * 4;
            let mut pixels_bgra = vec![0u8; byte_len];
            if blt_res.is_ok() {
                ptr::copy_nonoverlapping(bits as *const u8, pixels_bgra.as_mut_ptr(), byte_len);
            }

            SelectObject(mem_dc, prev_obj);
            let _ = DeleteObject(hbitmap);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);

            if let Err(e) = blt_res {
                return Err(format!("화면 캡처(BitBlt) 실패: {e}"));
            }

            Ok(Self {
                origin_x,
                origin_y,
                width: width as u32,
                height: height as u32,
                pixels_bgra,
            })
        }
    }

    pub fn crop_virtual_rect(&self, rect: RectI) -> Result<CroppedImage, String> {
        let clamped = rect.clamp(self.bounds());
        let w = clamped.width();
        let h = clamped.height();
        if w < 4 || h < 4 {
            return Err("선택한 영역이 너무 작습니다.".to_string());
        }

        let start_x = (clamped.left - self.origin_x) as usize;
        let start_y = (clamped.top - self.origin_y) as usize;
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (w as usize) * 4;
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];

        for row in 0..(h as usize) {
            let src_offset = (start_y + row) * src_stride + start_x * 4;
            let dst_offset = row * dst_stride;
            out[dst_offset..dst_offset + dst_stride]
                .copy_from_slice(&self.pixels_bgra[src_offset..src_offset + dst_stride]);
        }

        Ok(CroppedImage {
            width: w as u32,
            height: h as u32,
            pixels_bgra: out,
            screen_rect: clamped,
        })
    }
}

#[derive(Debug, Clone)]
pub struct CroppedImage {
    pub width: u32,
    pub height: u32,
    /// Top-down 32-bit BGRA buffer.
    pub pixels_bgra: Vec<u8>,
    pub screen_rect: RectI,
}

pub const MAX_ANALYSIS_DIMENSION: u32 = 1280;

impl CroppedImage {
    /// Returns a downscaled copy if either dimension exceeds `max_dim`, preserving aspect ratio.
    pub fn downscale_if_needed(&self, max_dim: u32) -> (u32, u32, std::borrow::Cow<'_, [u8]>) {
        if self.width <= max_dim && self.height <= max_dim {
            return (
                self.width,
                self.height,
                std::borrow::Cow::Borrowed(&self.pixels_bgra),
            );
        }

        let scale = (max_dim as f64) / (self.width.max(self.height) as f64);
        let dst_w = ((self.width as f64) * scale).round().max(1.0) as u32;
        let dst_h = ((self.height as f64) * scale).round().max(1.0) as u32;
        let resized = resize_bgra_bilinear(&self.pixels_bgra, self.width, self.height, dst_w, dst_h);
        (dst_w, dst_h, std::borrow::Cow::Owned(resized))
    }

    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        let (w, h, bgra) = self.downscale_if_needed(MAX_ANALYSIS_DIMENSION);
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in bgra.chunks_exact(4) {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }

        let mut png_buf = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_buf, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            encoder.set_filter(png::FilterType::Sub);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("PNG 헤더 생성 실패: {e}"))?;
            writer
                .write_image_data(&rgb)
                .map_err(|e| format!("PNG 인코딩 실패: {e}"))?;
        }
        Ok(png_buf)
    }

    #[cfg(test)]
    pub fn to_base64_png(&self) -> Result<String, String> {
        let bytes = self.to_png_bytes()?;
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

fn resize_bgra_bilinear(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let max_x = (src_w - 1) as usize;
    let max_y = (src_h - 1) as usize;
    let src_stride = (src_w as usize) * 4;

    // Precompute x-axis fixed-point (8-bit fraction) indices & weights once per column.
    let mut x_lut: Vec<(usize, usize, u32)> = Vec::with_capacity(dst_w as usize);
    let x_step = ((src_w as u64) << 16) / (dst_w as u64);
    for dx in 0..(dst_w as u64) {
        let sx16 = dx * x_step;
        let x0 = ((sx16 >> 16) as usize).min(max_x);
        let x1 = (x0 + 1).min(max_x);
        let wx = ((sx16 >> 8) & 0xFF) as u32;
        x_lut.push((x0 * 4, x1 * 4, wx));
    }

    let y_step = ((src_h as u64) << 16) / (dst_h as u64);
    for dy in 0..(dst_h as usize) {
        let sy16 = (dy as u64) * y_step;
        let y0 = ((sy16 >> 16) as usize).min(max_y);
        let y1 = (y0 + 1).min(max_y);
        let wy = ((sy16 >> 8) & 0xFF) as u32;
        let inv_wy = 256 - wy;

        let row0 = y0 * src_stride;
        let row1 = y1 * src_stride;
        let out_row = dy * (dst_w as usize) * 4;

        for (dx, &(x0_off, x1_off, wx)) in x_lut.iter().enumerate() {
            let inv_wx = 256 - wx;
            let i00 = row0 + x0_off;
            let i10 = row0 + x1_off;
            let i01 = row1 + x0_off;
            let i11 = row1 + x1_off;
            let out_i = out_row + dx * 4;

            for c in 0..3 {
                let top = (src[i00 + c] as u32) * inv_wx + (src[i10 + c] as u32) * wx;
                let bot = (src[i01 + c] as u32) * inv_wx + (src[i11 + c] as u32) * wx;
                dst[out_i + c] = ((top * inv_wy + bot * wy + 32768) >> 16) as u8;
            }
            dst[out_i + 3] = 255;
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_clamps_rect() {
        let raw = RectI::from_points(120, 90, 20, 10);
        assert_eq!(
            raw,
            RectI {
                left: 20,
                top: 10,
                right: 120,
                bottom: 90
            }
        );
        let bounds = RectI {
            left: 0,
            top: 0,
            right: 100,
            bottom: 80,
        };
        let clamped = raw.clamp(bounds);
        assert_eq!(clamped.width(), 80);
        assert_eq!(clamped.height(), 70);
    }

    #[test]
    fn crops_and_encodes_png() {
        // 10x10 solid blue/green/red BGRA image
        let mut bgra = Vec::with_capacity(10 * 10 * 4);
        for _ in 0..100 {
            bgra.extend_from_slice(&[10, 20, 30, 255]); // B=10, G=20, R=30
        }
        let capture = ScreenCapture {
            origin_x: -100,
            origin_y: 0,
            width: 10,
            height: 10,
            pixels_bgra: bgra,
        };
        let cropped = capture
            .crop_virtual_rect(RectI {
                left: -98,
                top: 2,
                right: -92,
                bottom: 8,
            })
            .expect("crop should succeed");

        assert_eq!(cropped.width, 6);
        assert_eq!(cropped.height, 6);

        let png_bytes = cropped.to_png_bytes().expect("png encoding should succeed");
        assert_eq!(&png_bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

        let b64 = cropped.to_base64_png().expect("base64 should succeed");
        assert!(b64.starts_with("iVBORw0KGgo"));
    }

    #[test]
    fn downscales_oversized_images_preserving_aspect_ratio() {
        let w = 2560u32;
        let h = 1280u32;
        let bgra = vec![128u8; (w * h * 4) as usize];
        let img = CroppedImage {
            width: w,
            height: h,
            pixels_bgra: bgra,
            screen_rect: RectI {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            },
        };
        let (nw, nh, buf) = img.downscale_if_needed(MAX_ANALYSIS_DIMENSION);
        assert_eq!(nw, 1280);
        assert_eq!(nh, 640);
        assert_eq!(buf.len(), (nw * nh * 4) as usize);
    }
}
