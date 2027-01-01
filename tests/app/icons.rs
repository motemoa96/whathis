//! 앱 아이콘: 실행 파일의 자원이 원본 파일과 같고, 모든 창이 화면 배율에 맞춰 그린 그림을 쓴다.

use crate::desk::{hide, Desk};
use crate::first_run::{first_run, pick, Step};
use crate::screens::*;
use crate::win_util::{app_icon, app_icon_for, TEST_DPI};
use crate::*;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICO: &[u8] = include_bytes!("../../assets/whathis.ico");
const SIZES: [i32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
/// 배율, 제목 표시줄과 트레이의 크기, 작업 표시줄과 Alt+Tab의 크기
const SCALES: [(u32, i32, i32); 4] = [(100, 16, 32), (125, 20, 40), (150, 24, 48), (200, 32, 64)];

/// 원본 파일의 그림마다 (크기, 목록에 적힌 앞 12바이트, PNG)
fn drawn() -> Vec<(i32, &'static [u8], &'static [u8])> {
    let number = |at: usize| u32::from_le_bytes(ICO[at..at + 4].try_into().unwrap()) as usize;
    let entries = (0..ICO[4] as usize).map(|index| 6 + 16 * index);
    let picture = |at: usize| {
        // 256은 0으로 적는다.
        let size = (ICO[at] as i32 + 255) % 256 + 1;
        let data = number(at + 12)..number(at + 12) + number(at + 8);
        (size, &ICO[at..at + 12], &ICO[data])
    };
    entries.map(picture).collect()
}

/// 완전히 투명한 점의 색은 보이지 않으므로 지운다.
fn visible(mut bgra: Vec<u8>) -> Vec<u8> {
    for point in bgra.chunks_mut(4).filter(|point| point[3] == 0) {
        point.fill(0);
    }
    bgra
}

fn decoded(size: i32) -> Vec<u8> {
    let (_, _, png) = drawn().into_iter().find(|d| d.0 == size).unwrap();
    let mut reader = png::Decoder::new(png).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (size as u32, size as u32));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.chunks_mut(4).for_each(|point| point.swap(0, 2));
    visible(pixels)
}

/// 읽어 온 아이콘의 크기와 그림
fn pixels(icon: HICON) -> (i32, Vec<u8>) {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).unwrap();
        let mut bitmap = BITMAP::default();
        let length = std::mem::size_of::<BITMAP>() as i32;
        GetObjectW(info.hbmColor, length, Some(&mut bitmap as *mut _ as *mut _));
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        assert_eq!(width, height);
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        let (color, rows) = (info.hbmColor, height as u32);
        let out = Some(bgra.as_mut_ptr() as *mut _);
        let dc = GetDC(None);
        let read = GetDIBits(dc, color, 0, rows, out, &mut header, DIB_RGB_COLORS);
        assert_eq!(read, height);
        ReleaseDC(None, dc);
        let _ = DeleteObject(info.hbmColor);
        let _ = DeleteObject(info.hbmMask);
        (width, visible(bgra))
    }
}

unsafe fn resource(module: HMODULE, kind: PCWSTR, id: usize) -> &'static [u8] {
    let found = FindResourceW(module, PCWSTR(id as *const u16), kind);
    let size = SizeofResource(module, found) as usize;
    let data = LockResource(LoadResource(module, found).unwrap());
    assert!(!data.is_null() && size > 0, "자원 {id}번");
    std::slice::from_raw_parts(data as *const u8, size)
}

#[test]
fn the_program_holds_every_picture_of_the_icon_file() {
    let program = HSTRING::from(env!("CARGO_BIN_EXE_whathis"));
    let module = unsafe { LoadLibraryExW(&program, None, LOAD_LIBRARY_AS_DATAFILE) }.unwrap();
    let group = unsafe { resource(module, RT_GROUP_ICON, 1) };
    assert_eq!(group[..6], ICO[..6]);
    let drawn = drawn();
    let sizes: Vec<_> = drawn.iter().map(|d| d.0).collect();
    assert_eq!(sizes, SIZES);
    assert_eq!(group.len(), 6 + 14 * drawn.len());
    for (entry, (size, listed, png)) in group[6..].chunks(14).zip(drawn) {
        let id = u16::from_le_bytes([entry[12], entry[13]]) as usize;
        assert_eq!(&entry[..12], listed, "{size}px");
        assert_eq!(unsafe { resource(module, RT_ICON, id) }, png, "{size}px");
    }
    unsafe { FreeLibrary(module) }.unwrap();
}

#[test]
fn each_scale_uses_the_picture_drawn_for_it() {
    for size in SIZES {
        assert_eq!(pixels(app_icon(size)), (size, decoded(size)), "{size}px");
        // 창을 여러 번 열어도 아이콘이 늘지 않는다.
        assert_eq!(app_icon(size), app_icon(size));
    }
    for (percent, small, big) in SCALES {
        let dpi = 96 * percent / 100;
        let chosen = [SM_CXSMICON, SM_CXICON].map(|metric| app_icon_for(metric, dpi));
        assert_eq!(chosen, [small, big].map(app_icon), "{percent}%");
    }
}

fn icons(window: HWND) -> [HICON; 2] {
    [ICON_SMALL, ICON_BIG].map(|kind| {
        let icon = unsafe { SendMessageW(window, WM_GETICON, WPARAM(kind as usize), LPARAM(0)) };
        HICON(icon.0 as *mut _)
    })
}

/// 창의 아이콘이 배율마다 맞는지 본다. 창을 연 배율에서 시작해 다른 배율의 화면으로 옮긴다.
fn check(window: HWND) {
    let first = TEST_DPI.get();
    let scales = SCALES.map(|(percent, small, big)| (96 * percent / 100, small, big));
    let opened = scales.iter().find(|scale| Some(scale.0) == first).unwrap();
    assert_eq!(icons(window), [opened.1, opened.2].map(app_icon));
    for (dpi, small, big) in scales {
        TEST_DPI.set(Some(dpi));
        let area = RECT::default();
        let (both, area) = (WPARAM((dpi << 16 | dpi) as usize), &area as *const RECT);
        unsafe { SendMessageW(window, WM_DPICHANGED, both, LPARAM(area as isize)) };
        assert_eq!(icons(window), [small, big].map(app_icon), "{dpi}");
    }
    TEST_DPI.set(first);
}

#[test]
fn every_window_uses_the_icon_for_its_scale() {
    hide();
    for (percent, ..) in SCALES {
        TEST_DPI.set(Some(96 * percent / 100));
        let pick = || match pick(UiLang::Ko) {
            Step::Language(press) => Step::Language(Box::new(move |window| {
                check(window);
                press(window);
            })),
            other => other,
        };
        let accept = Step::Notice(Box::new(|window| {
            check(window);
            press(window, crate::notice::YES);
        }));
        assert!(first_run(&mut App::fresh(), vec![pick(), accept]));

        let desk = Desk::ready("http://127.0.0.1:9");
        check(desk.settings());
        check(desk.capture());
        desk.quit();
    }
}
