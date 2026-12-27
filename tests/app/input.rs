//! `src/input.rs` 대신 쓴다. 실제 단축키와 마우스 후크는 사용자의 입력을 가로채므로 등록하지 않는다.

use crate::config::HotkeyConfig;
use std::cell::Cell;
use windows::Win32::Foundation::HWND;

pub const HOTKEY_ID: i32 = 1;

thread_local! {
    pub static HOLDING: Cell<bool> = const { Cell::new(false) };
    /// 다른 프로그램이 단축키를 쓰고 있다.
    pub static TAKEN: Cell<bool> = const { Cell::new(false) };
}

pub struct InputHooks;

impl InputHooks {
    pub fn install(_: HWND, _: bool) -> Self {
        Self
    }

    pub fn set_right_click_enabled(&self, _: bool) {}

    pub fn uninstall(&mut self) {}
}

pub fn set_capture_active(_: bool) {}

pub fn is_rbutton_still_held() -> bool {
    HOLDING.get()
}

pub fn register_global_hotkey(_: HWND, _: &HotkeyConfig) -> windows::core::Result<()> {
    if TAKEN.get() {
        return Err(windows::core::Error::empty());
    }
    Ok(())
}

pub fn unregister_global_hotkey(_: HWND) {}

pub fn register_escape(_: HWND, _: i32) {}

pub fn unregister_escape(_: HWND, _: i32) {}
