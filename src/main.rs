#![windows_subsystem = "windows"]

mod app;
mod capture;
mod config;
mod connection_ui;
mod conversation;
#[allow(dead_code)] // 폼 전송과 요청 번호는 시험에서만 쓴다.
mod foundation;
mod history;
mod i18n;
mod input;
mod language;
mod llm;
mod messages;
mod notice;
mod overlay;
mod popup;
mod settings_ui;
mod tray;
mod win_util;
mod wrapped_text;

use crate::app::{
    connect_inputs, create_controller, first_run_language, pump_one, start_first_run,
};
use crate::foundation::config::{load_settings, Loaded, Settings};
use crate::foundation::state::{local_app_data, StateDir, StateError};
use crate::i18n::{ui_strings, UiLang};
use crate::win_util::{create_app_icon, show_info, show_warning, trim_working_set};
use std::sync::Arc;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};

fn main() {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        run();
        if com_ok {
            CoUninitialize();
        }
    }
}

unsafe fn run() {
    // Single-instance mutex
    let _mutex = CreateMutexW(None, false, w!("Local\\WhathisSingleInstanceMutex"));
    let opened = if GetLastError() == ERROR_ALREADY_EXISTS {
        Err(StateError::AnotherInstance)
    } else {
        local_app_data().and_then(|folder| StateDir::open(&folder))
    };
    // 잠금을 얻기 전에는 설정도 읽지 않으므로 여기서는 Windows 표시 언어를 쓴다.
    let system = UiLang::system();
    let state_dir = match opened {
        Ok(state_dir) => Arc::new(state_dir),
        Err(e @ StateError::AnotherInstance) => {
            return show_info(HWND::default(), "Whathis", &e.text(system));
        }
        Err(e) => {
            let title = ui_strings(system).err_start;
            return show_warning(HWND::default(), title, &e.text(system));
        }
    };

    let mut loaded = load_settings(&state_dir).unwrap_or_else(|e| {
        // 파일은 그대로 두고 기본값으로 시작한다. 고치기 전에는 저장도 거절된다.
        show_warning(HWND::default(), "Whathis", &e.text(system));
        Loaded {
            settings: Settings::default(),
            warnings: Vec::new(),
            needs_setup: true,
        }
    });
    first_run_language(&mut loaded);
    let mut settings = loaded.settings;

    let icon = create_app_icon()
        .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
        .unwrap_or_default();
    if !start_first_run(icon, &mut settings, &state_dir) {
        return;
    }
    let lang = UiLang::from_setting(&settings.target_language);
    let Ok(controller) = create_controller(icon, settings, state_dir.clone()) else {
        let s = ui_strings(lang);
        return show_warning(HWND::default(), s.err_start, s.err_window);
    };
    if !connect_inputs(controller) {
        return;
    }
    if !loaded.warnings.is_empty() {
        let names: Vec<_> = loaded.warnings.iter().map(|w| w.0).collect();
        let body = format!("{}\n\n{}", ui_strings(lang).err_fields, names.join(", "));
        show_warning(controller, "Whathis", &body);
    }
    trim_working_set();
    while pump_one() {}
    // 취소한 실행이 프로그램을 끝내고 이미지를 지울 때까지만 기다린다.
    state_dir.finish_runs(Duration::from_secs(3));
}
