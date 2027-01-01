use crate::i18n::{ui_strings, UiLang};
use crate::llm::SyncState;
use crate::win_util::{app_icon_for, to_menu_wide, write_wide_fixed, WM_APP_TRAY};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, HWND, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
    SetMenuDefaultItem, TrackPopupMenu, HICON, HMENU, IDI_APPLICATION, MENU_ITEM_FLAGS,
    MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
};

pub const TRAY_UID: u32 = 1001;

pub const IDM_CAPTURE: usize = 2001;
pub const IDM_SETTINGS: usize = 2004;
pub const IDM_OPEN_FILE: usize = 2005;
pub const IDM_RELOAD: usize = 2006;
pub const IDM_OPEN_HISTORY: usize = 2007;
pub const IDM_EXIT: usize = 2008;
pub const IDM_OPEN_FOLDER: usize = 2009;
pub const IDM_PROVIDER_BASE: usize = 2100;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
}

impl TrayIcon {
    /// 실패하면 Win32 오류 번호를 돌려준다.
    pub fn add(hwnd: HWND, tooltip: &str) -> Result<Self, u32> {
        let mut active_icon = current_icon();
        let mut last_err = 0u32;

        unsafe {
            for attempt in 0..3 {
                if attempt > 0 {
                    let mut del = build_nid(hwnd, active_icon, tooltip);
                    let _ = Shell_NotifyIconW(NIM_DELETE, &mut del);
                    std::thread::sleep(Duration::from_millis(200));
                }
                let mut nid = build_nid(hwnd, active_icon, tooltip);
                if Shell_NotifyIconW(NIM_ADD, &mut nid).as_bool() {
                    return Ok(Self {
                        hwnd,
                        icon: active_icon,
                    });
                }
                last_err = GetLastError().0;
            }

            if let Ok(fallback) = LoadIconW(None, IDI_APPLICATION) {
                active_icon = fallback;
                let mut nid = build_nid(hwnd, active_icon, tooltip);
                if Shell_NotifyIconW(NIM_ADD, &mut nid).as_bool() {
                    return Ok(Self {
                        hwnd,
                        icon: active_icon,
                    });
                }
                last_err = GetLastError().0;
            }
        }

        Err(last_err)
    }

    /// 탐색기가 다시 시작됐거나 주 화면의 배율이 바뀌었다. 배율에 맞는 아이콘으로 다시 등록하고, 등록이
    /// 남아 있으면 그림만 바꾼다.
    pub fn re_add(&mut self, tooltip: &str) {
        self.icon = current_icon();
        let nid = build_nid(self.hwnd, self.icon, tooltip);
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    pub fn update_tooltip(&self, tooltip: &str) {
        let mut nid = build_nid(self.hwnd, self.icon, tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &mut nid);
        }
    }

    pub fn remove(&self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
        }
    }
}

/// 트레이가 있는 주 화면의 배율에 맞는 아이콘
fn current_icon() -> HICON {
    let (mut dpi, mut same) = (96, 96);
    unsafe {
        let screen = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
    }
    app_icon_for(SM_CXSMICON, dpi)
}

fn build_nid(hwnd: HWND, icon: HICON, tooltip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    write_wide_fixed(&mut nid.szTip, tooltip);
    nid
}

pub fn build_tray_menu(sync: &SyncState) -> windows::core::Result<HMENU> {
    let lang = UiLang::from_setting(&sync.settings.target_language);
    let s = ui_strings(lang);
    unsafe {
        let menu = CreatePopupMenu()?;
        let add = |flags: MENU_ITEM_FLAGS, id: usize, label: &str| {
            let label = to_menu_wide(label);
            let _ = AppendMenuW(menu, MF_STRING | flags, id, PCWSTR(label.as_ptr()));
        };
        let line = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        };

        let hotkey = sync.settings.hotkey.display_string();
        let plain = MF_UNCHECKED;
        add(plain, IDM_CAPTURE, &format!("{} ({hotkey})", s.tray_capture));
        let _ = SetMenuDefaultItem(menu, IDM_CAPTURE as u32, 0);
        line();
        // 바로 보낼 수 없을 때만 까닭을 보인다. 설정 창의 상태 줄과 같은 문구다.
        if sync.connection.is_err() {
            add(MF_GRAYED, 0, &sync.status(lang));
        }
        for item in &sync.items {
            let mark = if item.selected { MF_CHECKED } else { plain };
            let label = match item.external {
                true => format!("{}  ·  {}", item.label, s.model_external),
                false => item.label.clone(),
            };
            add(mark, IDM_PROVIDER_BASE + item.slot, &label);
        }
        line();
        add(plain, IDM_SETTINGS, s.tray_settings);
        add(plain, IDM_OPEN_HISTORY, s.tray_open_history);
        line();
        add(plain, IDM_EXIT, s.tray_exit);
        Ok(menu)
    }
}

pub fn show_tray_context_menu(hwnd: HWND, sync: &SyncState) {
    let Ok(hmenu) = build_tray_menu(sync) else {
        return;
    };
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(hmenu);
    }
}
