//! 안내문의 줄바꿈. Windows의 기본 줄바꿈은 한글을 글자마다 끊고, 닫는 문장 부호로 줄을 시작한다.
//! 여기서는 한글을 띄어쓰기에서만 끊고, 중국어와 일본어의 닫는 문장 부호는 앞 줄에 붙여 둔다.
//! 한 줄보다 긴 주소나 경로는 중간에서 끊어 모두 보인다.

use crate::win_util::get_window_text;
use std::ops::Range;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetTextExtentExPointW, GetTextMetricsW, InvalidateRect,
    SelectObject, TextOutW, HBRUSH, HDC, HFONT, PAINTSTRUCT, TEXTMETRICW,
};
use windows::Win32::UI::Controls::{
    EM_SETWORDBREAKPROC, WB_ISDELIMITER, WB_LEFT, WORD_BREAK_ACTION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// 줄 첫머리에 두지 않는 글자
const CLOSING: &str = "、。，．：；！？）］｝」』】〕〉》〗〙”’…‥・·ー々ゝゞヽヾ％℃\
    ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ),.:;!?]}%";
/// 줄 끝에 두지 않는 글자
const OPENING: &str = "（［｛「『【〔〈《〖〘“‘([{";
const NEWLINE: u16 = b'\n' as u16;

fn within(set: &str, c: u16) -> bool {
    char::from_u32(c.into()).is_some_and(|c| set.contains(c))
}

fn space(c: u16) -> bool {
    char::from_u32(c.into()).is_some_and(|c| c.is_whitespace() && c != '\u{A0}')
}

fn hangul(c: u16) -> bool {
    matches!(c, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF)
}

/// 한자, 가나와 전각 문장 부호. 띄어쓰기 없이 이어 쓴다.
fn unspaced(c: u16) -> bool {
    matches!(c, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF) && !hangul(c)
}

/// `at`번째 글자에서 새 줄을 시작해도 되는지
fn can_break(text: &[u16], at: usize) -> bool {
    let (before, after) = (text[at - 1], text[at]);
    if space(after) {
        return false;
    }
    if space(before) {
        // `.env`처럼 점으로 시작하는 낱말이 있다.
        return after < 0x80 || !within(CLOSING, after);
    }
    (unspaced(before) || unspaced(after))
        && !hangul(before)
        && !hangul(after)
        && !within(CLOSING, after)
        && !within(OPENING, before)
}

/// 끊을 곳이 없는 긴 낱말을 `at` 앞에서 끊는다. 주소 뒤에 붙은 한글 조사는 가르지 않는다.
fn force_break(text: &[u16], start: usize, at: usize) -> usize {
    let mut at = at.max(start + 1);
    let word = text[start..at].iter().rposition(|c| !hangul(*c));
    if let Some(last) = word {
        at = start + last + 1;
    }
    let low_surrogate = |c: u16| (0xDC00..=0xDFFF).contains(&c);
    let stays = |c: u16| low_surrogate(c) || c >= 0x80 && within(CLOSING, c);
    while at > start + 1 && stays(text[at]) {
        at -= 1;
    }
    at
}

/// 한 줄씩의 범위. 띄어쓰기와 줄바꿈 글자도 앞 줄에 넣으므로 이어 붙이면 원문이다. `fits`는 이 글의
/// 앞에서 몇 글자가 한 줄에 들어가는지 돌려준다.
fn lines(text: &[u16], fits: impl Fn(&[u16]) -> usize) -> Vec<Range<usize>> {
    let mut all = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let newline = text[start..].iter().position(|c| *c == NEWLINE);
        let end = newline.map_or(text.len(), |at| start + at);
        let mut stop = start + fits(&text[start..end]);
        // 줄 끝의 띄어쓰기는 칸을 넘어가도 보이지 않는다.
        while stop < end && space(text[stop]) {
            stop += 1;
        }
        let stop = if stop >= end {
            (end + 1).min(text.len())
        } else {
            let found = (start + 1..=stop).rev().find(|at| can_break(text, *at));
            found.unwrap_or_else(|| force_break(text, start, stop))
        };
        all.push(start..stop);
        start = stop;
    }
    all
}

unsafe fn lines_in(dc: HDC, text: &[u16], width: i32) -> Vec<Range<usize>> {
    lines(text, |text| {
        let (mut fit, mut size) = (0, SIZE::default());
        let start = PCWSTR(text.as_ptr());
        let length = text.len() as i32;
        let _ = GetTextExtentExPointW(dc, start, length, width, Some(&mut fit), None, &mut size);
        fit as usize
    })
}

unsafe fn line_height(dc: HDC) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    let _ = GetTextMetricsW(dc, &mut metrics);
    metrics.tmHeight
}

/// `dc`에 고른 글꼴로 이 너비에 그릴 때의 높이
pub unsafe fn wrapped_height(dc: HDC, text: &str, width: i32) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    lines_in(dc, &text, width).len() as i32 * line_height(dc)
}

/// STATIC 칸의 글을 이 규칙으로 그린다. 창의 글은 원문 그대로다.
pub unsafe fn wrap_label(label: HWND) {
    let proc = label_proc as *const () as usize as isize;
    let original = SetWindowLongPtrW(label, GWLP_WNDPROC, proc);
    SetWindowLongPtrW(label, GWLP_USERDATA, original);
}

unsafe extern "system" fn label_proc(
    label: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // 원래 처리는 글을 바꾸면서 기본 줄바꿈으로 바로 그린다.
        WM_SETTEXT => {
            let result = DefWindowProcW(label, msg, wparam, lparam);
            let _ = InvalidateRect(label, None, false);
            result
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(label, &mut paint);
            draw_label(label, dc);
            let _ = EndPaint(label, &paint);
            LRESULT(0)
        }
        _ => {
            let original = GetWindowLongPtrW(label, GWLP_USERDATA);
            let original = std::mem::transmute::<isize, WNDPROC>(original);
            CallWindowProcW(original, label, msg, wparam, lparam)
        }
    }
}

// 시험이 화면에 그린 줄을 원문과 비교한다.
#[cfg(test)]
thread_local! {
    pub static DRAWN: std::cell::RefCell<std::collections::HashMap<isize, Vec<String>>> =
        std::cell::RefCell::default();
}

unsafe fn draw_label(label: HWND, dc: HDC) {
    let mut area = RECT::default();
    let _ = GetClientRect(label, &mut area);
    let font = SendMessageW(label, WM_GETFONT, WPARAM(0), LPARAM(0)).0;
    let old = SelectObject(dc, HFONT(font as *mut _));
    // 글자색과 바탕은 다른 칸처럼 부모 창이 정한다.
    let (parent, dc_param) = (GetParent(label).unwrap_or_default(), WPARAM(dc.0 as usize));
    let brush = SendMessageW(
        parent,
        WM_CTLCOLORSTATIC,
        dc_param,
        LPARAM(label.0 as isize),
    )
    .0;
    let _ = FillRect(dc, &area, HBRUSH(brush as *mut _));
    let text: Vec<u16> = get_window_text(label).encode_utf16().collect();
    let height = line_height(dc);
    let mut y = 0;
    #[cfg(test)]
    let mut drawn = Vec::new();
    for line in lines_in(dc, &text, area.right) {
        // 아래가 잘린 줄은 그리지 않는다.
        if y > 0 && y + height > area.bottom + 1 {
            break;
        }
        let line = &text[line];
        let end = line
            .iter()
            .rposition(|c| *c != NEWLINE && *c != b'\r' as u16);
        let line = &line[..end.map_or(0, |last| last + 1)];
        let _ = TextOutW(dc, 0, y, line);
        #[cfg(test)]
        drawn.push(String::from_utf16_lossy(line));
        y += height;
    }
    SelectObject(dc, old);
    #[cfg(test)]
    DRAWN.with_borrow_mut(|all| all.insert(label.0 as isize, drawn));
}

/// 여러 줄 EDIT 칸도 같은 곳에서 줄을 바꾸게 한다.
pub unsafe fn wrap_edit(edit: HWND) {
    let proc = LPARAM(edit_break as *const () as isize);
    SendMessageW(edit, EM_SETWORDBREAKPROC, WPARAM(0), proc);
}

unsafe extern "system" fn edit_break(
    text: PCWSTR,
    current: i32,
    length: i32,
    action: WORD_BREAK_ACTION,
) -> i32 {
    let text = std::slice::from_raw_parts(text.0, length.max(0) as usize);
    let at = (current.max(0) as usize).min(text.len());
    if action == WB_ISDELIMITER {
        return text.get(at).is_some_and(|c| space(*c)).into();
    }
    let starts = |at: &usize| can_break(text, *at);
    let found = if action == WB_LEFT {
        (1..=at.min(text.len().saturating_sub(1)))
            .rev()
            .find(starts)
            .unwrap_or(0)
    } else {
        (at + 1..text.len()).find(starts).unwrap_or(text.len())
    };
    found as i32
}
