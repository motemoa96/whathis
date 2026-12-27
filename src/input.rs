use crate::config::HotkeyConfig;
use crate::win_util::{WM_APP_RBUTTON_CANCEL, WM_APP_RBUTTON_DOWN};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSLLHOOKSTRUCT,
    WH_MOUSE_LL, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

pub const HOTKEY_ID: i32 = 1;
const MOVE_CANCEL_THRESHOLD_PX: i32 = 14;

static CONTROLLER_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_ENABLED: AtomicBool = AtomicBool::new(true);
static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
static RBUTTON_HELD: AtomicBool = AtomicBool::new(false);
static PRESS_X: AtomicI32 = AtomicI32::new(0);
static PRESS_Y: AtomicI32 = AtomicI32::new(0);

pub struct InputHooks {
    mouse_hook: Option<HHOOK>,
}

impl InputHooks {
    pub fn install(controller_hwnd: HWND, right_click_enabled: bool) -> Self {
        CONTROLLER_HWND.store(controller_hwnd.0 as isize, Ordering::SeqCst);
        HOOK_ENABLED.store(right_click_enabled, Ordering::SeqCst);
        CAPTURE_ACTIVE.store(false, Ordering::SeqCst);
        RBUTTON_HELD.store(false, Ordering::SeqCst);

        let mouse_hook = unsafe {
            SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0).ok()
        };

        Self { mouse_hook }
    }

    pub fn set_right_click_enabled(&self, enabled: bool) {
        HOOK_ENABLED.store(enabled, Ordering::SeqCst);
        if !enabled {
            RBUTTON_HELD.store(false, Ordering::SeqCst);
        }
    }

    pub fn uninstall(&mut self) {
        if let Some(h) = self.mouse_hook.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
        }
    }
}

impl Drop for InputHooks {
    fn drop(&mut self) {
        self.uninstall();
    }
}

pub fn set_capture_active(active: bool) {
    CAPTURE_ACTIVE.store(active, Ordering::SeqCst);
    if active {
        RBUTTON_HELD.store(false, Ordering::SeqCst);
    }
}

pub fn is_rbutton_still_held() -> bool {
    RBUTTON_HELD.load(Ordering::SeqCst)
}

pub fn register_global_hotkey(hwnd: HWND, hotkey: &HotkeyConfig) -> windows::core::Result<()> {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
        RegisterHotKey(
            hwnd,
            HOTKEY_ID,
            HOT_KEY_MODIFIERS(hotkey.win32_modifiers()),
            hotkey.vk,
        )
    }
}

/// 영역을 고르는 동안 다른 창에 초점이 있어도 Esc로 취소할 수 있게 한다.
pub fn register_escape(hwnd: HWND, id: i32) {
    unsafe {
        let _ = RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
    }
}

pub fn unregister_escape(hwnd: HWND, id: i32) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, id);
    }
}

pub fn unregister_global_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let controller = HWND(CONTROLLER_HWND.load(Ordering::Relaxed) as *mut std::ffi::c_void);

        match msg {
            WM_RBUTTONDOWN => {
                if HOOK_ENABLED.load(Ordering::Relaxed) && !CAPTURE_ACTIVE.load(Ordering::Relaxed) {
                    PRESS_X.store(info.pt.x, Ordering::Relaxed);
                    PRESS_Y.store(info.pt.y, Ordering::Relaxed);
                    RBUTTON_HELD.store(true, Ordering::SeqCst);
                    if !controller.is_invalid() {
                        let _ = PostMessageW(controller, WM_APP_RBUTTON_DOWN, WPARAM(0), LPARAM(0));
                    }
                }
            }
            WM_MOUSEMOVE => {
                if RBUTTON_HELD.load(Ordering::Relaxed) {
                    let dx = (info.pt.x - PRESS_X.load(Ordering::Relaxed)).abs();
                    let dy = (info.pt.y - PRESS_Y.load(Ordering::Relaxed)).abs();
                    if dx > MOVE_CANCEL_THRESHOLD_PX || dy > MOVE_CANCEL_THRESHOLD_PX {
                        RBUTTON_HELD.store(false, Ordering::SeqCst);
                        if !controller.is_invalid() {
                            let _ = PostMessageW(
                                controller,
                                WM_APP_RBUTTON_CANCEL,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            }
            WM_RBUTTONUP => {
                RBUTTON_HELD.store(false, Ordering::SeqCst);
                if !controller.is_invalid() {
                    let _ = PostMessageW(controller, WM_APP_RBUTTON_CANCEL, WPARAM(0), LPARAM(0));
                }
                // Always let WM_RBUTTONUP pass through to win32k so Windows never gets stuck
                // thinking VK_RBUTTON is still pressed. When capture overlay is active, it owns
                // foreground + capture and absorbs the initial release cleanly without opening
                // any background context menu.
            }
            _ => {}
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}
