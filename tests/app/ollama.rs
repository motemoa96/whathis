//! 이 PC의 실제 Ollama로 하는 시험. 평소에는 건너뛴다. 서버를 직접 켠 사람이 그 프로세스 번호를
//! `WHATHIS_OLLAMA_PID`에, 모델을 `WHATHIS_OLLAMA_MODEL`에 넣어 돌린다. 시험이 그 서버를 끈다.

use crate::connection_ui as card;
use crate::desk::*;
use crate::foundation::error::AppError;
use crate::i18n::ui_strings;
use crate::screens::*;
use crate::win_util::{create_ui_font, to_wide};
use crate::*;
use std::process::Command;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

const ADDRESS: &str = "http://127.0.0.1:11434/v1";
const SIZE: (i32, i32) = (900, 260);

/// 흰 바탕에 글을 그린 합성 화면. 실제 화면은 읽지 않는다.
fn draw(lines: &str) {
    let (width, height) = SIZE;
    let info = BITMAPINFO {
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
    let mut bits = std::ptr::null_mut();
    let pixels = unsafe {
        let dc = CreateCompatibleDC(None);
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, bitmap);
        let mut area = RECT {
            right: width,
            bottom: height,
            ..Default::default()
        };
        FillRect(dc, &area, HBRUSH(GetStockObject(WHITE_BRUSH).0));
        let font = create_ui_font(30, true, 96);
        let old_font = SelectObject(dc, font);
        SetTextColor(dc, COLORREF(0));
        area.left = 30;
        area.top = 30;
        let mut wide = to_wide(lines);
        let length = wide.len() - 1;
        DrawTextW(dc, &mut wide[..length], &mut area, DT_NOPREFIX);
        let _ = GdiFlush();
        let count = (width * height) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const [u8; 4], count).to_vec();
        SelectObject(dc, old_font);
        SelectObject(dc, old);
        let _ = (DeleteObject(font), DeleteObject(bitmap), DeleteDC(dc));
        pixels
    };
    fill_screen(0, 0, width as u32, height as u32, move |x, y| {
        let [b, g, r, _] = pixels[(y * width as u32 + x) as usize];
        [b, g, r, 0xFF]
    });
}

pub fn capture(desk: &Desk, lines: &str) -> HWND {
    draw(lines);
    desk.select((0, 0), (SIZE.0 - 1, SIZE.1 - 1));
    windows_of("WhathisSpotlightPopupClass")[0]
}

pub struct Seen {
    pub first: Duration,
    pub total: Duration,
    pub updates: usize,
    pub text: String,
}

/// 질문을 보내고 화면이 바뀌는 것을 지켜본다. `stop`이 참이 되면 답이 끝나기 전에 돌아온다.
pub fn watch(popup: HWND, question: &str, stop: impl Fn(&str) -> bool) -> Seen {
    write(popup, QUESTION, question);
    let before = shown(popup, RESULT);
    let start = Instant::now();
    press(popup, SUBMIT);
    let waiting = shown(popup, RESULT);
    let (mut first, mut updates, mut last) = (None, 0, waiting.clone());
    loop {
        pump();
        let now = shown(popup, RESULT);
        let streaming = shown(popup, STATUS).contains(ui_strings(UiLang::Ko).popup_streaming);
        if now != last && now != before {
            assert!(!now.contains('\u{FFFD}'), "{now}");
            updates += 1;
            last = now;
        }
        if first.is_none() && streaming {
            first = Some(start.elapsed());
        }
        if enabled(popup, SUBMIT) || first.is_some() && stop(&last) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(280), "{last}");
        std::thread::sleep(Duration::from_millis(1));
    }
    Seen {
        first: first.unwrap_or_default(),
        total: start.elapsed(),
        updates,
        text: last,
    }
}

pub fn report(name: &str, seen: &Seen) {
    let Seen {
        first,
        total,
        updates,
        text,
    } = seen;
    println!("실측 {name}: 첫 글 {first:.2?}, 끝 {total:.2?}, 화면 갱신 {updates}번\n{text}\n--");
}

#[test]
#[ignore = "실제 Ollama가 필요하다"]
fn the_real_server_reads_translates_and_stops() {
    let (Ok(pid), Ok(model)) = (
        std::env::var("WHATHIS_OLLAMA_PID"),
        std::env::var("WHATHIS_OLLAMA_MODEL"),
    ) else {
        panic!("WHATHIS_OLLAMA_PID, WHATHIS_OLLAMA_MODEL");
    };
    let never = |_: &str| false;

    // 목록 갱신과 목록에서 고르기, 직접 입력
    let desk = Desk::unapproved("http://127.0.0.1:9/v1");
    let window = desk.settings();
    println!("실측 적용: {}", apply(window, ADDRESS, ""));
    press(window, card::LOAD_MODELS);
    println!("실측 동의 창: {:?}", notice_text());
    answer(true);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    let models = dropdown(window, card::MODEL_LIST);
    println!("실측 목록: {} {models:?}", shown(window, card::MESSAGE));
    let at = models.iter().position(|m| *m == model).unwrap();
    choose(window, card::MODEL_LIST, at);
    assert_eq!(shown(window, card::MODEL), model);
    press(window, card::APPLY);
    let picked = desk.file();
    assert!(picked.contains(&format!("\"model\": \"{model}\"")));
    apply(window, ADDRESS, "");
    println!("실측 직접 입력: {}", apply(window, ADDRESS, &model));
    assert_eq!(desk.file(), picked);
    unsafe { DestroyWindow(window) }.unwrap();
    pump();

    // 모델이 올라가지 않은 상태와 올라간 상태
    let popup = capture(&desk, "Order number: 7391\nCustomer: BLUE FOX");
    let read = "그림에 적힌 주문 번호와 고객 이름을 그대로 알려 주세요.";
    let cold = watch(popup, read, never);
    report("글자 판독(모델이 올라가지 않은 상태)", &cold);
    assert!(cold.text.contains("7391") && cold.text.to_uppercase().contains("BLUE FOX"));
    let next = watch(popup, "그 주문 번호에 1을 더한 수는 무엇인가요?", never);
    report("이어 묻기", &next);
    assert!(next.text.contains("7392"));

    let popup = capture(&desk, "Order number: 5284\nCustomer: RED OWL");
    let warm = watch(popup, read, never);
    report("글자 판독(모델이 올라간 상태)", &warm);
    assert!(warm.text.contains("5284") && warm.text.to_uppercase().contains("RED OWL"));

    let popup = capture(
        &desk,
        "The library closes at six today.\nPlease return your books.",
    );
    let translated = watch(popup, "", never);
    report("번역(질문 없이 보내기)", &translated);
    assert!(translated.text.contains("도서관") && translated.updates > 3);

    // 답을 받는 중에 닫으면 바로 돌아오고, 다음 질문이 된다.
    let long = "이 그림을 보고 떠오르는 이야기를 한국어로 아주 길게 써 주세요.";
    let enough = |text: &str| text.chars().count() > 60;
    let popup = capture(&desk, "Order number: 5284\nCustomer: RED OWL");
    let part = watch(popup, long, enough);
    let start = Instant::now();
    unsafe { DestroyWindow(popup) }.unwrap();
    pump();
    println!(
        "실측 취소: {}번째 갱신에서 닫음, {:.2?}",
        part.updates,
        start.elapsed()
    );
    let popup = capture(&desk, "Order number: 6120\nCustomer: GREEN CAT");
    let again = watch(popup, read, never);
    report("취소한 뒤 새 질문", &again);
    assert!(again.text.contains("6120"));
    let kept = shown(popup, TARGET);

    // 답을 받는 중에 서버가 꺼지면 미완료로 끝나고 문답에 넣지 않는다.
    watch(popup, long, enough);
    let stopped = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid])
        .output()
        .unwrap();
    assert!(stopped.status.success());
    let limit = Instant::now() + Duration::from_secs(60);
    while !enabled(popup, SUBMIT) {
        assert!(Instant::now() < limit);
        pump();
        std::thread::sleep(Duration::from_millis(1));
    }
    let end = shown(popup, RESULT);
    println!(
        "실측 받는 중 서버 정지: {}\n{end}\n--",
        shown(popup, STATUS)
    );
    assert_eq!(shown(popup, TARGET), kept);
    let off = watch(popup, "다시", never);
    report("서버가 꺼진 상태", &off);
    assert!(off.text.contains(&AppError::LocalServer.text(UiLang::Ko)));
    desk.quit();
}
