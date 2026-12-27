use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    Ko,
    En,
    Ja,
    Zh,
}

impl UiLang {
    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "영어" | "english" | "en" => Self::En,
            "일본어" | "日本語" | "japanese" | "ja" => Self::Ja,
            "중국어" | "中文" | "chinese" | "zh" => Self::Zh,
            _ => Self::Ko,
        }
    }

    /// Windows 표시 언어. 설정을 아직 읽을 수 없거나 처음 실행할 때 쓴다.
    pub fn system() -> Self {
        Self::from_windows(unsafe { GetUserDefaultUILanguage() })
    }

    fn from_windows(language: u16) -> Self {
        // 아래 10비트가 지역을 뺀 언어다.
        match language & 0x3FF {
            0x12 => Self::Ko,
            0x11 => Self::Ja,
            0x04 => Self::Zh,
            _ => Self::En,
        }
    }

    /// `index`와 `LANGUAGE_OPTIONS`의 순서
    pub const ALL: [Self; 4] = [Self::Ko, Self::En, Self::Ja, Self::Zh];

    pub fn index(self) -> usize {
        match self {
            Self::Ko => 0,
            Self::En => 1,
            Self::Ja => 2,
            Self::Zh => 3,
        }
    }

    /// 그 언어 자신의 말로 적은 이름. 화면 언어를 몰라도 고를 수 있게 어디서나 이것을 보인다.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Ko => "한국어",
            Self::En => "English",
            Self::Ja => "日本語",
            Self::Zh => "中文",
        }
    }
}

impl Strings {
    /// 안내문의 자동 저장 상태를 실제 설정에 맞춘다.
    pub fn with_auto_save(&self, text: &str, on: bool) -> String {
        let state = if on { self.auto_save_on } else { self.auto_save_off };
        text.replace("{auto_save}", state)
    }
}

pub struct Strings {
    // Overlay
    pub overlay_hint: &'static str,

    // Tray
    pub tray_capture: &'static str,
    pub tray_settings: &'static str,
    pub tray_open_history: &'static str,
    pub tray_exit: &'static str,
    pub reloaded_title: &'static str,
    pub tray_rclick_off: &'static str,
    pub tray_rclick_fmt_prefix: &'static str,

    // Popup
    pub prompt_placeholder: &'static str,
    pub btn_translate: &'static str,
    pub btn_send: &'static str,
    pub btn_busy: &'static str,
    pub popup_idle_hint: &'static str,
    pub popup_status_idle: &'static str,
    pub popup_analyzing: &'static str,
    pub popup_loading: &'static str,
    pub popup_thinking: &'static str,
    pub popup_incomplete: &'static str,
    pub popup_streaming: &'static str,
    pub popup_copied: &'static str,
    pub popup_saved_prefix: &'static str,
    pub popup_autosaved_suffix: &'static str,
    pub popup_no_history: &'static str,
    pub popup_failed: &'static str,
    pub btn_save: &'static str,
    pub btn_folder: &'static str,
    pub btn_copy: &'static str,
    pub btn_recapture: &'static str,
    pub lock_notice: &'static str,
    pub btn_continue: &'static str,
    pub user_auto_translate: &'static str,
    pub user_me: &'static str,
    pub save_dialog_title: &'static str,
    pub save_filter_md: &'static str,
    pub save_filter_all: &'static str,

    // Settings
    pub settings_title: &'static str,
    pub sec_lang: &'static str,
    pub sec_engine: &'static str,
    pub sec_hotkey_rclick: &'static str,
    pub lbl_cur_hotkey: &'static str,
    pub chk_rclick: &'static str,
    pub lbl_hold_time: &'static str,
    pub unit_sec: &'static str,
    pub sec_conv_save: &'static str,
    pub chk_auto_save: &'static str,
    pub btn_history_folder: &'static str,
    pub sec_sys_prompt: &'static str,
    pub prompt_mode_translate: &'static str,
    pub prompt_mode_qa: &'static str,
    pub badge_default: &'static str,
    pub badge_custom: &'static str,
    pub prompt_tip: &'static str,
    pub btn_apply_prompt: &'static str,
    pub btn_reset_prompt: &'static str,
    pub btn_open_file: &'static str,
    pub btn_reload: &'static str,
    pub btn_cancel: &'static str,
    pub btn_save_settings: &'static str,
    pub err_hotkey_title: &'static str,
    pub err_hotkey_modifier: &'static str,
    pub err_save_title: &'static str,

    // Connection
    pub local_name: &'static str,
    pub model_external: &'static str,
    pub run_answer: &'static str,
    pub run_models: &'static str,
    pub run_login: &'static str,
    pub run_status: &'static str,
    pub consent_run: &'static str,
    pub btn_agree_run: &'static str,
    pub btn_add: &'static str,
    pub btn_remove: &'static str,
    pub add_server: &'static str,
    pub add_command: &'static str,
    pub add_file: &'static str,
    pub new_server: &'static str,
    pub new_command: &'static str,
    pub file_filter: &'static str,
    pub added: &'static str,
    pub imported: &'static str,
    pub removed: &'static str,
    pub remove_title: &'static str,
    pub remove_body: &'static str,
    pub lbl_name: &'static str,
    pub lbl_program: &'static str,
    pub lbl_args: &'static str,
    pub args_note: &'static str,
    pub btn_login: &'static str,
    pub login_running: &'static str,
    pub login_done: &'static str,
    pub login_ended: &'static str,
    pub btn_test: &'static str,
    pub test_running: &'static str,
    pub test_done: &'static str,
    pub models_at: &'static str,
    pub models_never: &'static str,
    pub models_fixed: &'static str,
    pub models_typed: &'static str,
    pub model_unlisted: &'static str,
    pub connect_setup: &'static str,

    // Popup, destination
    pub btn_new_chat: &'static str,
    pub popup_target: &'static str,

    // Settings, connection
    pub lbl_address: &'static str,
    pub lbl_model: &'static str,
    pub btn_load_models: &'static str,
    pub models_hint: &'static str,
    pub models_pick: &'static str,
    pub models_loading: &'static str,
    pub models_loaded: &'static str,
    pub models_withheld: &'static str,
    pub btn_apply_address: &'static str,
    pub address_applied: &'static str,
    pub address_pending: &'static str,
    pub model_cleared: &'static str,
    pub model_key_cleared: &'static str,
    pub lbl_key: &'static str,
    pub key_none: &'static str,
    pub key_ready: &'static str,
    pub key_unusable: &'static str,
    pub btn_save_key: &'static str,
    pub btn_delete_key: &'static str,
    pub key_note: &'static str,
    pub key_stored: &'static str,
    pub key_deleted: &'static str,
    pub key_set_aside: &'static str,
    pub reset_keys_title: &'static str,
    pub reset_keys_body: &'static str,
    pub btn_reset_keys: &'static str,
    pub list_left: &'static str,
    pub models_unsaved: &'static str,
    pub lbl_file: &'static str,
    pub file_hint: &'static str,
    pub btn_open_folder: &'static str,
    pub btn_revoke: &'static str,
    pub revoked: &'static str,
    pub btn_privacy: &'static str,
    pub save_note: &'static str,

    // Notices and confirmations
    pub notice_title: &'static str,
    pub notice_body: &'static str,
    /// 안내문의 `{auto_save}`에 넣는 말
    pub auto_save_on: &'static str,
    pub auto_save_off: &'static str,
    pub btn_accept: &'static str,
    pub btn_quit: &'static str,
    pub btn_close: &'static str,
    pub privacy_title: &'static str,
    pub consent_title: &'static str,
    pub consent_target: &'static str,
    pub consent_local: &'static str,
    pub consent_send: &'static str,
    pub consent_list: &'static str,
    pub consent_relay: &'static str,
    pub status_unapproved: &'static str,
    pub btn_agree: &'static str,
    pub btn_agree_send: &'static str,
    pub btn_agree_list: &'static str,
    pub btn_decline: &'static str,
    pub discard_title: &'static str,
    pub discard_body: &'static str,
    pub btn_discard: &'static str,
    pub btn_keep_editing: &'static str,

    // Errors
    pub err_start: &'static str,
    pub err_capture: &'static str,
    pub err_selection_lost: &'static str,
    pub err_window: &'static str,
    pub err_hotkey_taken: &'static str,
    pub err_tray: &'static str,
    pub err_history: &'static str,
    pub err_open: &'static str,
    pub err_fields: &'static str,
    pub privacy_text: &'static str,
}

static KO: Strings = Strings {
    overlay_hint: "드래그하여 영역 지정  ·  ESC / 우클릭 취소",
    tray_capture: "영역 캡처",
    tray_settings: "설정...",
    tray_open_history: "대화 기록 폴더 열기",
    tray_exit: "종료",
    reloaded_title: "Whathis - 연결 불러오기 완료",
    tray_rclick_off: "우클릭 비활성",
    tray_rclick_fmt_prefix: "우클릭",

    prompt_placeholder: "질문을 입력하세요 (비우고 Enter 시 자동 번역)",
    btn_translate: "보내기 ↵",
    btn_send: "보내기 ↵",
    btn_busy: "분석 중...",
    popup_idle_hint: "Enter를 누르면 한국어로 번역합니다. 질문을 입력하면 이미지에 맞춰 답변합니다.",
    popup_status_idle: "Esc 닫기 · Ctrl+S 저장",
    popup_analyzing: "분석 중...",
    popup_loading: "모델을 불러오는 중일 수 있습니다.",
    popup_thinking: "생각하는 중...",
    popup_incomplete: "미완료",
    popup_streaming: "수신 중...",
    popup_copied: "복사됨!",
    popup_saved_prefix: "저장됨:",
    popup_autosaved_suffix: "자동 저장됨",
    popup_no_history: "저장할 대화가 없습니다",
    popup_failed: "분석 실패",
    btn_save: "저장",
    btn_folder: "폴더",
    btn_copy: "복사",
    btn_recapture: "재캡처",
    lock_notice: "연결이 바뀌어 보내기를 잠갔습니다.",
    btn_continue: "이 연결로 계속",
    user_auto_translate: "자동 번역",
    user_me: "나",
    save_dialog_title: "대화 내용 저장 (Markdown)",
    save_filter_md: "Markdown 파일 (*.md)",
    save_filter_all: "모든 파일 (*.*)",

    settings_title: "Whathis 설정",
    sec_lang: "프로그램 · 번역 언어",
    sec_engine: "AI 연결",
    sec_hotkey_rclick: "캡처 단축키 및 우클릭 유지",
    lbl_cur_hotkey: "현재 단축키:",
    chk_rclick: "마우스 우클릭 길게 눌러 영역 캡처 활성화",
    lbl_hold_time: "유지 시간:",
    unit_sec: "초",
    sec_conv_save: "대화 · 저장 옵션",
    chk_auto_save: "대화 내용 자동 저장 (history/ 첫 질문 시각.md + .png)",
    btn_history_folder: "기록 폴더",
    sec_sys_prompt: "시스템 프롬프트",
    prompt_mode_translate: "번역용 프롬프트",
    prompt_mode_qa: "질문(분석)용 프롬프트",
    badge_default: "기본 값",
    badge_custom: "● 커스텀 프롬프트",
    prompt_tip: "팁: {language}를 넣으면 선택한 언어(한국어/영어/일본어/중국어)가 자동 치환됩니다. 지시문은 이 PC에 평문으로 저장됩니다.",
    btn_apply_prompt: "적용",
    btn_reset_prompt: "기본 값",
    btn_open_file: "파일 열기",
    btn_reload: "다시 불러오기",
    btn_cancel: "취소",
    btn_save_settings: "저장",
    err_hotkey_title: "단축키 설정 오류",
    err_hotkey_modifier: "일반 키(A-Z, 0-9 등)는 Ctrl, Alt, Shift, Win 중 하나 이상과 조합해야 합니다.",
    err_save_title: "설정 저장 실패",

    local_name: "로컬 LLM",
    model_external: "외부 전송",
    run_answer: "답변",
    run_models: "모델 목록",
    run_login: "로그인",
    run_status: "로그인 상태 확인",
    consent_run: "이 프로그램을 실행합니다: {to}\n\n캡처한 화면과 질문·지시문·이전 문답을 이 프로그램에 넘기며, 외부로 전송될 수 있습니다. 해당 서비스의 약관과 요금은 사용자 책임입니다. 민감한 내용은 제외하세요.\n\n모델 목록 명령이 있으면 하루에 한 번 실행합니다. 연결 파일이나 프로그램의 위치가 바뀌면 다시 확인합니다. 동의는 설정에서 철회할 수 있습니다.",
    btn_agree_run: "동의하고 실행",
    btn_add: "추가",
    btn_remove: "삭제",
    add_server: "서버 연결 (OpenAI 호환)",
    add_command: "명령 연결 (프로그램 실행)",
    add_file: "파일에서 가져오기...",
    new_server: "새 서버",
    new_command: "새 명령",
    file_filter: "연결 파일 (*.json)",
    added: "연결을 추가했습니다. 값을 확인하고 [적용]을 누르세요.",
    imported: "연결 파일을 가져왔습니다.",
    removed: "연결을 지웠습니다.",
    remove_title: "연결 삭제",
    remove_body: "{name} 연결을 지울까요? 연결 파일과 이 연결에 저장한 키, 모델 목록이 함께 지워집니다.",
    lbl_name: "이름",
    lbl_program: "프로그램",
    lbl_args: "실행 인수",
    args_note: "{model}과 {image_path}는 실행할 때 채웁니다. 나머지 항목은 [파일 열기]로 고치세요.",
    btn_login: "로그인",
    login_running: "열린 콘솔 창에서 로그인하세요. 이 창을 닫으면 로그인도 멈춥니다.",
    login_done: "로그인되어 있습니다.",
    login_ended: "로그인 명령이 끝났습니다. [시험하기]로 확인하세요.",
    btn_test: "시험하기",
    test_running: "앱에 든 예시 이미지로 한 번 요청하고 있습니다...",
    test_done: "답변을 받았습니다 ({time}초): {text}",
    models_at: "목록 갱신: {at}",
    models_never: "아직 목록을 받지 않았습니다.",
    models_fixed: "연결 파일에 적힌 목록입니다.",
    models_typed: "이 연결에는 목록이 없습니다. 모델 ID를 직접 입력하세요.",
    model_unlisted: "고른 모델이 목록에 없음",
    connect_setup: "연결 설정",


    btn_new_chat: "새 대화",
    popup_target: "보낼 곳 {to} · {model} · 이 이미지와 이전 문답 {n}개를 보냅니다",

    lbl_address: "서버 주소",
    lbl_model: "모델 ID",
    btn_load_models: "목록 갱신",
    models_hint: "[목록 갱신]을 누르면 채워집니다",
    models_pick: "목록에서 고르세요",
    models_loading: "모델 목록을 요청하고 있습니다...",
    models_loaded: "모델 {n}개를 불러왔습니다. 목록에서 고르거나 직접 입력하세요.",
    models_withheld: "키가 섞인 모델 ID는 목록에서 뺐습니다.",
    btn_apply_address: "적용",
    address_applied: "연결 파일에 저장하고 적용했습니다.",
    address_pending: "적용하지 않은 값이 있습니다. [적용]을 누르세요.",
    model_cleared: "주소를 바꿔 모델 칸을 비웠습니다. 이 서버의 모델을 고르거나 입력하세요.",
    model_key_cleared: "모델 칸도 비웠습니다.",
    lbl_key: "API 키 (선택)",
    key_none: "저장된 키 없음",
    key_ready: "● 저장된 키 사용 중",
    key_unusable: "● 저장된 키를 쓸 수 없음",
    btn_save_key: "키 저장",
    btn_delete_key: "키 지우기",
    key_note: "키는 이 PC에 암호화해 저장하고 다시 보여 주지 않습니다. 주소를 바꾸면 이전 키는 지워집니다.",
    key_stored: "키를 저장했습니다.",
    key_deleted: "저장된 키를 지웠습니다.",
    key_set_aside: "키 파일을 열 수 없어 {file}(으)로 옮겼습니다. 키를 쓰던 연결마다 키를 다시 넣으세요. 옮긴 파일은 필요 없으면 직접 지우세요.",
    reset_keys_title: "키 저장소 복구",
    reset_keys_body: "키 파일이 손상되어 열 수 없습니다. 계속하면 이 파일을 지우지 않고 같은 폴더의 {file}(으)로 옮긴 뒤, 저장한 모든 연결에서 키를 뺍니다.\n\n키를 저장한 모든 연결에 키를 다시 넣어야 합니다. 연결은 그대로 남습니다.",
    btn_reset_keys: "옮기고 키 비우기",
    list_left: "이전 모델 목록은 지우지 못했습니다. [목록 갱신]을 누르면 바뀝니다.",
    models_unsaved: "목록을 저장하지 못해 이 창을 닫으면 사라집니다.",
    lbl_file: "연결 파일",
    file_hint: "편집기에서 저장한 뒤 [다시 불러오기]를 눌러야 적용됩니다.",
    btn_open_folder: "폴더 열기",
    btn_revoke: "전송 동의 철회",
    revoked: "전송 동의를 철회했습니다. 다음에 보낼 때 전송 대상을 다시 확인합니다.",
    btn_privacy: "개인정보 안내",
    save_note: "저장하면 선택 영역 PNG와 대화 Markdown이 이 PC에 평문으로 남습니다.",

    notice_title: "처음 사용 안내",
    notice_body: "영역을 고르기 위해 전체 화면을 잠시 메모리에 불러옵니다. 보내기를 누르면 선택 영역과 질문, 언어·사용자 지시문, 이 화면에서 나눈 이전 문답이 선택한 서비스로 전송됩니다. 자동 저장은 {auto_save} 있습니다.",
    auto_save_on: "켜져",
    auto_save_off: "꺼져",
    btn_accept: "확인",
    btn_quit: "종료",
    btn_close: "닫기",
    privacy_title: "개인정보 안내",
    consent_title: "전송 대상 확인",
    consent_target: "전송 대상은 {to}입니다. 이 서비스의 요금과 보관 정책이 적용됩니다. 민감한 내용은 제외하세요.",
    consent_local: "이 PC의 서버로 보냅니다. 서버 설정에 따라 외부 모델을 사용할 수 있습니다.",
    consent_send: "보내기를 누르면 선택 영역·질문·지시문·이전 문답이 이 서버로 갑니다.",
    consent_list: "지금은 모델 목록을 요청하며 입력한 키나 이 주소에 저장한 키가 있으면 서버에 보냅니다. 이후 보내기를 누르면 선택 영역·질문·지시문·이전 문답도 같은 서버로 갑니다.",
    consent_relay: "서버가 받은 내용을 다른 곳으로 전달하는지는 whathis가 알 수 없습니다. 동의하면 모델 목록도 하루에 한 번 새로 받습니다. 동의는 설정에서 철회할 수 있습니다.",
    status_unapproved: "{to} · {model} · 처음 보낼 때 전송 대상을 확인합니다.",
    btn_agree: "동의",
    btn_agree_send: "동의하고 보내기",
    btn_agree_list: "동의하고 불러오기",
    btn_decline: "보내지 않기",
    discard_title: "적용하지 않은 입력",
    discard_body: "적용하거나 저장하지 않은 입력이 있습니다. 버리고 계속할까요?",
    btn_discard: "버리기",
    btn_keep_editing: "계속 편집",

    err_start: "Whathis 시작 오류",
    err_capture: "화면을 가져오지 못했습니다.",
    err_selection_lost: "선택한 영역을 넘기지 못했습니다. 다시 선택하세요.",
    err_window: "창을 열지 못했습니다.",
    err_hotkey_taken: "단축키 {key}를 등록하지 못했습니다. 다른 프로그램에서 쓰고 있을 수 있습니다.",
    err_tray: "트레이 아이콘을 등록하지 못했습니다. 탐색기(explorer.exe)가 실행 중인지 확인하세요. (Win32 {code})",
    err_history: "대화를 저장하지 못했습니다. 저장 위치를 확인하세요.",
    err_open: "파일이나 폴더를 열지 못했습니다.",
    err_fields: "설정 파일에서 다음 항목을 읽지 못해 기본값을 씁니다.",
    privacy_text: r"whathis 앱은 개발자에게 데이터를 보내지 않습니다. 캡처와 질문, 이전 문답은 사용자가 선택한 서버나 프로그램에 전달됩니다. 개발자는 앱 사용 통계나 오류 정보를 자동으로 수집하지 않습니다. 사용자가 GitHub에 직접 제출한 문의와 제보는 GitHub와 제보 수신자가 처리합니다.

보내는 때와 내용
- 화면은 번역이나 질문을 직접 제출할 때만 보냅니다. 선택 영역 이미지 한 장, 질문, 언어와 지시문, 같은 창의 이전 문답, 저장한 키를 보냅니다.
- [시험하기]는 앱에 든 예시 이미지와 언어, 지시문, 저장한 키를 보냅니다.
- [목록 갱신]을 누를 때와 하루에 한 번(UTC 날짜 기준), 모델 목록을 요청합니다. 저장한 키가 있으면 함께 보냅니다. [목록 갱신]은 입력칸에 적은 키가 있으면 저장하기 전이라도 그 키를 보냅니다. 화면이나 질문은 보내지 않습니다.
- 새 서버에는 처음 보내기 전에 주소를, 프로그램은 처음 실행하기 전에 명령을 보여 주고 동의를 받습니다. 설정에서 철회할 수 있습니다.
- 명령 연결은 고른 프로그램을 이 PC에서 실행하고 내용을 넘깁니다. 그 프로그램이 외부로 보내거나 남기는 것은 해당 서비스의 약관을 따릅니다.
- 서버나 프로그램이 받은 내용을 다른 곳으로 전달하는지는 앱이 알 수 없습니다. 이미 보낸 내용은 취소해도 되돌릴 수 없습니다.

이 PC에 남는 것 (%LOCALAPPDATA%\whathis)
- 연결 이름, 주소나 명령, 모델은 connections 폴더의 JSON 파일에, 모델 목록은 models.json에, 언어·단축키·사용자 지시문은 settings.json에 평문으로 저장합니다.
- API 키는 현재 Windows 사용자만 풀 수 있게 암호화해 credentials.bin에 저장합니다.
- 대화 자동 저장은 {auto_save} 있습니다. 저장하면 선택 영역 PNG와 대화 Markdown이 history 폴더나 고른 위치에 평문으로 남습니다.
- 영역을 고르려고 읽은 전체 화면은 메모리에만 두고, 고른 뒤 버립니다.
- 명령 연결에 넘기는 이미지는 실행하는 동안만 run 폴더에 둡니다. 다른 프로그램이 쓰고 있어 지우지 못하면 나중에 다시 지웁니다.

지우는 방법
- 트레이에서 앱을 종료한 뒤 기록만 지우려면 history 폴더의 Markdown과 PNG를, 모두 지우려면 whathis 폴더를 삭제하세요. 다른 곳에 저장한 사본은 따로 지워야 합니다.
- 이미 보낸 자료는 지워지지 않습니다. 해당 서비스의 보관과 삭제 방법을 확인하세요.",
};

static EN: Strings = Strings {
    overlay_hint: "Drag to select region  ·  ESC / Right-click to cancel",
    tray_capture: "Capture Region",
    tray_settings: "Settings...",
    tray_open_history: "Open History Folder",
    tray_exit: "Exit",
    reloaded_title: "Whathis - Connections Reloaded",
    tray_rclick_off: "Right-click Off",
    tray_rclick_fmt_prefix: "R-Click",

    prompt_placeholder: "Ask a question (leave blank and press Enter to translate)",
    btn_translate: "Send ↵",
    btn_send: "Send ↵",
    btn_busy: "Working...",
    popup_idle_hint: "Press Enter to translate into English, or type a question about the capture.",
    popup_status_idle: "Esc Close · Ctrl+S Save",
    popup_analyzing: "Analyzing...",
    popup_loading: "The model may still be loading.",
    popup_thinking: "Thinking...",
    popup_incomplete: "Incomplete",
    popup_streaming: "Streaming...",
    popup_copied: "Copied!",
    popup_saved_prefix: "Saved:",
    popup_autosaved_suffix: "Auto-saved",
    popup_no_history: "No conversation to save",
    popup_failed: "Failed",
    btn_save: "Save",
    btn_folder: "Folder",
    btn_copy: "Copy",
    btn_recapture: "Recapture",
    lock_notice: "The connection changed, so sending is locked.",
    btn_continue: "Continue with this connection",
    user_auto_translate: "Auto Translate",
    user_me: "Me",
    save_dialog_title: "Save Conversation (Markdown)",
    save_filter_md: "Markdown Files (*.md)",
    save_filter_all: "All Files (*.*)",

    settings_title: "Whathis Settings",
    sec_lang: "App & Output Language",
    sec_engine: "AI Connection",
    sec_hotkey_rclick: "Capture Hotkey & Right-Click Hold",
    lbl_cur_hotkey: "Hotkey:",
    chk_rclick: "Enable right-click hold to capture region",
    lbl_hold_time: "Hold time:",
    unit_sec: "s",
    sec_conv_save: "Conversation & Storage",
    chk_auto_save: "Auto-save conversations (history/ timestamp.md + .png)",
    btn_history_folder: "History folder",
    sec_sys_prompt: "System Prompt",
    prompt_mode_translate: "Translation Prompt",
    prompt_mode_qa: "Q&A Analysis Prompt",
    badge_default: "Default",
    badge_custom: "● Custom Prompt",
    prompt_tip: "Tip: Use {language} to insert your selected language automatically. Prompts are stored on this PC unencrypted.",
    btn_apply_prompt: "Apply",
    btn_reset_prompt: "Default",
    btn_open_file: "Open file",
    btn_reload: "Reload",
    btn_cancel: "Cancel",
    btn_save_settings: "Save",
    err_hotkey_title: "Invalid Hotkey",
    err_hotkey_modifier: "Regular keys (A-Z, 0-9) require at least one modifier (Ctrl, Alt, Shift, or Win).",
    err_save_title: "Save Failed",

    local_name: "Local LLM",
    model_external: "sent outside",
    run_answer: "Answer",
    run_models: "Model list",
    run_login: "Sign in",
    run_status: "Check sign-in",
    consent_run: "This program will be run: {to}\n\nThe capture, your question, the instructions and the earlier turns are handed to it, and may be sent outside this PC. That service's terms and charges are your responsibility. Leave out anything sensitive.\n\nIf there is a model list command, it runs once a day. You are asked again when the connection file or the program's location changes. You can withdraw consent in Settings.",
    btn_agree_run: "Agree and run",
    btn_add: "Add",
    btn_remove: "Delete",
    add_server: "Server (OpenAI-compatible)",
    add_command: "Command (runs a program)",
    add_file: "Import from a file...",
    new_server: "New server",
    new_command: "New command",
    file_filter: "Connection files (*.json)",
    added: "The connection was added. Check the values and press [Apply].",
    imported: "The connection file was imported.",
    removed: "The connection was deleted.",
    remove_title: "Delete connection",
    remove_body: "Delete the connection {name}? Its file, saved key and model list are deleted too.",
    lbl_name: "Name",
    lbl_program: "Program",
    lbl_args: "Arguments",
    args_note: "{model} and {image_path} are filled in at run time. Edit the other entries with [Open file].",
    btn_login: "Sign in",
    login_running: "Sign in using the console window that opened. Closing this window stops it.",
    login_done: "You are signed in.",
    login_ended: "The sign-in command has ended. Check it with [Test].",
    btn_test: "Test",
    test_running: "Sending one request with the app's sample image...",
    test_done: "Got an answer ({time}s): {text}",
    models_at: "List updated: {at}",
    models_never: "The list has not been loaded yet.",
    models_fixed: "This list comes from the connection file.",
    models_typed: "This connection has no list. Type the model ID yourself.",
    model_unlisted: "chosen model not listed",
    connect_setup: "Set up connection",


    btn_new_chat: "New chat",
    popup_target: "Sends to {to} · {model} · this image and {n} earlier turn(s)",

    lbl_address: "Server address",
    lbl_model: "Model ID",
    btn_load_models: "Refresh list",
    models_hint: "Press [Refresh list] to fill this list",
    models_pick: "Pick from the list",
    models_loading: "Asking for the model list...",
    models_loaded: "Loaded {n} model(s). Pick one from the list or type an ID.",
    models_withheld: "IDs that contained your key were left out.",
    btn_apply_address: "Apply",
    address_applied: "Saved to the connection file and applied.",
    address_pending: "Some values are not applied yet. Press [Apply].",
    model_cleared: "The address changed, so the model was cleared. Pick or type a model for this server.",
    model_key_cleared: "The model box was cleared too.",
    lbl_key: "API key (optional)",
    key_none: "No saved key",
    key_ready: "● Using the saved key",
    key_unusable: "● Saved key cannot be used",
    btn_save_key: "Save key",
    btn_delete_key: "Delete key",
    key_note: "The key is stored encrypted on this PC and is never shown again. Changing the address deletes the old key.",
    key_stored: "The key was saved.",
    key_deleted: "The saved key was deleted.",
    key_set_aside: "The unreadable key file was moved to {file}. Enter the key again for every connection that had one. Delete that file if not needed.",
    reset_keys_title: "Repair the key store",
    reset_keys_body: "The key file is damaged and cannot be opened. If you continue, it is not deleted but moved to {file} in the same folder, and the key is removed from every saved connection.\n\nYou will have to enter the key again for every connection that had one. The connections themselves stay.",
    btn_reset_keys: "Move and clear keys",
    list_left: "The old model list could not be deleted. Press [Refresh list] to replace it.",
    models_unsaved: "The list could not be saved and will be gone when you close this window.",
    lbl_file: "Connection file",
    file_hint: "After saving in the editor, press [Reload] to apply the changes.",
    btn_open_folder: "Open folder",
    btn_revoke: "Withdraw consent",
    revoked: "Consent was withdrawn. You will be asked again before anything is sent.",
    btn_privacy: "Privacy notice",
    save_note: "Saving keeps the selected region as PNG and the conversation as Markdown on this PC, unencrypted.",

    notice_title: "Before you start",
    notice_body: "To let you select a region, the whole screen is briefly loaded into memory. When you press Send, the selected region, your question, the language and your custom instructions, and the earlier turns in that window are sent to the service you chose. Auto-save is {auto_save}.",
    auto_save_on: "on",
    auto_save_off: "off",
    btn_accept: "I understand",
    btn_quit: "Exit",
    btn_close: "Close",
    privacy_title: "Privacy notice",
    consent_title: "Confirm where data is sent",
    consent_target: "Data will be sent to {to}. That service's pricing and retention policies apply. Leave out anything sensitive.",
    consent_local: "This is a server on this PC. Depending on its settings, it may use an external model.",
    consent_send: "Each time you press Send, the selected region, your question, the instructions and the earlier turns go to this server.",
    consent_list: "For now only the model list is requested. A key you typed, or saved for this address, is sent with it. Later, when you press Send, the selected region, your question, the instructions and the earlier turns also go to the same server.",
    consent_relay: "whathis cannot know whether the server passes the data on. Once you agree, the model list is also refreshed once a day. You can withdraw consent in Settings.",
    status_unapproved: "{to} · {model} · You will be asked to confirm before the first send.",
    btn_agree: "Agree",
    btn_agree_send: "Agree and send",
    btn_agree_list: "Agree and load",
    btn_decline: "Don't send",
    discard_title: "Unsaved input",
    discard_body: "Some input has not been applied or saved. Discard it and continue?",
    btn_discard: "Discard",
    btn_keep_editing: "Keep editing",

    err_start: "Whathis could not start",
    err_capture: "The screen could not be captured.",
    err_selection_lost: "The selected region could not be passed on. Select it again.",
    err_window: "The window could not be opened.",
    err_hotkey_taken: "The hotkey {key} could not be registered. Another program may be using it.",
    err_tray: "The tray icon could not be registered. Check that Explorer (explorer.exe) is running. (Win32 {code})",
    err_history: "The conversation could not be saved. Check the location.",
    err_open: "The file or folder could not be opened.",
    err_fields: "These entries in the settings file could not be read, so defaults are used.",
    privacy_text: r"The whathis app does not send data to its developer. Captures, questions and earlier turns go to the server or program you choose. The developer does not automatically collect usage statistics or error reports. Questions and reports you submit on GitHub are handled by GitHub and the people who receive them.

When data is sent, and what
- The screen is sent only when you submit a translation or a question: one image of the selected region, the question, the language and instructions, the earlier turns in the same window, and the saved key.
- [Test] sends the sample image built into the app, the language and instructions, and the saved key.
- The model list is requested when you press [Refresh list] and once a day (by UTC date). The saved key is sent with it. If a key is typed in the key box, [Refresh list] sends that key even before you save it. Captures and questions are not sent.
- Before the first send to a new server the address is shown, and before a program is first run its commands are shown, and you are asked to agree. You can withdraw this in Settings.
- A command connection runs the program you chose on this PC and hands it the data. What that program sends out or keeps is governed by that service's terms.
- The app cannot know whether the server or program passes the data on. What has been sent cannot be taken back by cancelling.

What stays on this PC (%LOCALAPPDATA%\whathis)
- Connection names, addresses or commands, and models are stored as JSON files in the connections folder, model lists in models.json, and the language, hotkey and custom instructions in settings.json, all unencrypted.
- The API key is stored in credentials.bin, encrypted so that only the current Windows user can open it.
- Auto-save is {auto_save}. Saving keeps the selected region as PNG and the conversation as Markdown, unencrypted, in the history folder or the place you choose.
- The full screen that is read for selecting a region stays in memory only and is discarded after you select.
- The image handed to a command connection is kept in the run folder only while the program runs. If another program is using it and it cannot be deleted, the app tries again later.

How to delete it
- Exit the app from the tray. Delete the Markdown and PNG files in the history folder to remove only the history, or delete the whathis folder to remove everything. Copies saved elsewhere must be deleted separately.
- Data already sent is not deleted. Check how that service keeps and deletes data.",
};

static JA: Strings = Strings {
    overlay_hint: "ドラッグで範囲を指定  ·  ESC / 右クリックでキャンセル",
    tray_capture: "範囲キャプチャ",
    tray_settings: "設定...",
    tray_open_history: "履歴フォルダを開く",
    tray_exit: "終了",
    reloaded_title: "Whathis - 接続の再読み込み完了",
    tray_rclick_off: "右クリック無効",
    tray_rclick_fmt_prefix: "右クリック",

    prompt_placeholder: "質問を入力（空欄で Enter を押すと自動翻訳）",
    btn_translate: "送信 ↵",
    btn_send: "送信 ↵",
    btn_busy: "分析中...",
    popup_idle_hint: "Enter を押すと日本語に翻訳します。質問を入力すると画像を分析して回答します。",
    popup_status_idle: "Esc 閉じる · Ctrl+S 保存",
    popup_analyzing: "分析中...",
    popup_loading: "モデルを読み込んでいる可能性があります。",
    popup_thinking: "考え中...",
    popup_incomplete: "未完了",
    popup_streaming: "受信中...",
    popup_copied: "コピーしました!",
    popup_saved_prefix: "保存:",
    popup_autosaved_suffix: "自動保存",
    popup_no_history: "保存する会話がありません",
    popup_failed: "分析失敗",
    btn_save: "保存",
    btn_folder: "フォルダ",
    btn_copy: "コピー",
    btn_recapture: "再取得",
    lock_notice: "接続が変わったため、送信をロックしました。",
    btn_continue: "この接続で続ける",
    user_auto_translate: "自動翻訳",
    user_me: "自分",
    save_dialog_title: "会話を保存 (Markdown)",
    save_filter_md: "Markdown ファイル (*.md)",
    save_filter_all: "すべてのファイル (*.*)",

    settings_title: "Whathis 設定",
    sec_lang: "アプリ・翻訳言語",
    sec_engine: "AI 接続",
    sec_hotkey_rclick: "ショートカットと右クリック長押し",
    lbl_cur_hotkey: "現在:",
    chk_rclick: "右クリック長押しで範囲キャプチャを有効化",
    lbl_hold_time: "長押し時間:",
    unit_sec: "秒",
    sec_conv_save: "会話・保存オプション",
    chk_auto_save: "会話を自動保存 (history/ 初回時刻.md + .png)",
    btn_history_folder: "履歴フォルダ",
    sec_sys_prompt: "システムプロンプト",
    prompt_mode_translate: "翻訳用プロンプト",
    prompt_mode_qa: "質問(分析)用プロンプト",
    badge_default: "既定値",
    badge_custom: "● カスタム",
    prompt_tip: "ヒント: {language} を入れると選択した言語に自動で置き換わります。 指示は暗号化せずこの PC に保存します。",
    btn_apply_prompt: "適用",
    btn_reset_prompt: "既定値",
    btn_open_file: "ファイルを開く",
    btn_reload: "再読み込み",
    btn_cancel: "キャンセル",
    btn_save_settings: "保存",
    err_hotkey_title: "ショートカットエラー",
    err_hotkey_modifier: "通常キー(A-Z, 0-9)は Ctrl/Alt/Shift/Win のいずれかと組み合わせてください。",
    err_save_title: "保存エラー",

    local_name: "ローカル LLM",
    model_external: "外部送信",
    run_answer: "回答",
    run_models: "モデル一覧",
    run_login: "ログイン",
    run_status: "ログイン状態の確認",
    consent_run: "このプログラムを実行します: {to}\n\nキャプチャと質問・指示・以前の問答をこのプログラムに渡し、外部に送信される場合があります。そのサービスの規約と料金は利用者の責任です。機密の内容は含めないでください。\n\nモデル一覧のコマンドがあれば 1 日に 1 回実行します。接続ファイルやプログラムの場所が変わったときは再確認します。同意は設定で取り消せます。",
    btn_agree_run: "同意して実行",
    btn_add: "追加",
    btn_remove: "削除",
    add_server: "サーバー (OpenAI 互換)",
    add_command: "コマンド (プログラムを実行)",
    add_file: "ファイルから取り込む...",
    new_server: "新しいサーバー",
    new_command: "新しいコマンド",
    file_filter: "接続ファイル (*.json)",
    added: "接続を追加しました。値を確認して [適用] を押してください。",
    imported: "接続ファイルを取り込みました。",
    removed: "接続を削除しました。",
    remove_title: "接続の削除",
    remove_body: "接続 {name} を削除しますか? 接続ファイルと、この接続に保存したキー、モデル一覧も削除されます。",
    lbl_name: "名前",
    lbl_program: "プログラム",
    lbl_args: "引数",
    args_note: "{model} と {image_path} は実行時に置き換わります。ほかの項目は [ファイルを開く] で編集してください。",
    btn_login: "ログイン",
    login_running: "開いたコンソールでログインしてください。このウィンドウを閉じるとログインも止まります。",
    login_done: "ログインしています。",
    login_ended: "ログインのコマンドが終わりました。[テスト] で確認してください。",
    btn_test: "テスト",
    test_running: "アプリ内のサンプル画像で 1 回要求しています...",
    test_done: "回答を受け取りました ({time} 秒): {text}",
    models_at: "一覧の更新: {at}",
    models_never: "一覧はまだ取得していません。",
    models_fixed: "接続ファイルに書かれた一覧です。",
    models_typed: "この接続には一覧がありません。モデル ID を直接入力してください。",
    model_unlisted: "選んだモデルは一覧にありません",
    connect_setup: "接続設定",


    btn_new_chat: "新しい会話",
    popup_target: "送信先 {to} · {model} · この画像と以前の問答 {n} 件を送ります",

    lbl_address: "サーバーのアドレス",
    lbl_model: "モデル ID",
    btn_load_models: "一覧を更新",
    models_hint: "[一覧を更新] で一覧を表示します",
    models_pick: "一覧から選んでください",
    models_loading: "モデル一覧を要求しています...",
    models_loaded: "モデルを {n} 件読み込みました。一覧から選ぶか直接入力してください。",
    models_withheld: "キーを含むモデル ID は一覧から除きました。",
    btn_apply_address: "適用",
    address_applied: "接続ファイルに保存して適用しました。",
    address_pending: "適用していない値があります。[適用] を押してください。",
    model_cleared: "アドレスを変えたためモデル欄を空にしました。このサーバーのモデルを選ぶか入力してください。",
    model_key_cleared: "モデル欄も空にしました。",
    lbl_key: "API キー (任意)",
    key_none: "保存したキーなし",
    key_ready: "● 保存したキーを使用中",
    key_unusable: "● 保存したキーは使えません",
    btn_save_key: "キーを保存",
    btn_delete_key: "キーを削除",
    key_note: "キーはこの PC に暗号化して保存し、再表示しません。アドレスを変えると以前のキーは削除されます。",
    key_stored: "キーを保存しました。",
    key_deleted: "保存したキーを削除しました。",
    key_set_aside: "キーのファイルを開けないため {file} に移動しました。キーを使っていた接続ごとに入力し直してください。移動したファイルは不要なら自分で削除してください。",
    reset_keys_title: "キーの保管ファイルの復旧",
    reset_keys_body: "キーのファイルが壊れていて開けません。続けると、このファイルを削除せずに同じフォルダーの {file} に移動し、保存したすべての接続からキーを外します。\n\nキーを保存していたすべての接続で、キーを入力し直す必要があります。接続はそのまま残ります。",
    btn_reset_keys: "移動してキーを外す",
    list_left: "以前のモデル一覧は削除できませんでした。[一覧を更新] を押すと置き換わります。",
    models_unsaved: "一覧を保存できなかったため、この画面を閉じると消えます。",
    lbl_file: "接続ファイル",
    file_hint: "エディターで保存したあと [再読み込み] を押すと適用されます。",
    btn_open_folder: "フォルダー",
    btn_revoke: "送信の同意を取消",
    revoked: "送信の同意を取り消しました。次に送るときにもう一度確認します。",
    btn_privacy: "プライバシー",
    save_note: "保存すると、選択範囲の PNG と会話の Markdown が暗号化されずにこの PC に残ります。",

    notice_title: "はじめにお読みください",
    notice_body: "範囲を選ぶため、画面全体を一時的にメモリに読み込みます。送信を押すと、選択範囲と質問、言語・カスタム指示、その画面での以前の問答が、選んだサービスに送信されます。自動保存は{auto_save}です。",
    auto_save_on: "オン",
    auto_save_off: "オフ",
    btn_accept: "確認",
    btn_quit: "終了",
    btn_close: "閉じる",
    privacy_title: "プライバシーについて",
    consent_title: "送信先の確認",
    consent_target: "送信先は {to} です。このサービスの料金と保管ポリシーが適用されます。機密の内容は含めないでください。",
    consent_local: "この PC のサーバーに送ります。サーバーの設定によっては外部のモデルを使う場合があります。",
    consent_send: "送信を押すと、選択範囲・質問・指示・以前の問答がこのサーバーに送られます。",
    consent_list: "今はモデル一覧を要求し、入力したキーかこのアドレスに保存したキーがあればサーバーに送ります。今後送信を押すと、選択範囲・質問・指示・以前の問答も同じサーバーに送られます。",
    consent_relay: "サーバーが受け取った内容をほかへ渡すかどうかは whathis には分かりません。同意すると、モデル一覧も 1 日に 1 回更新します。同意は設定で取り消せます。",
    status_unapproved: "{to} · {model} · 最初に送るときに送信先を確認します。",
    btn_agree: "同意する",
    btn_agree_send: "同意して送信",
    btn_agree_list: "同意して取得",
    btn_decline: "送信しない",
    discard_title: "適用していない入力",
    discard_body: "適用または保存していない入力があります。破棄して続けますか?",
    btn_discard: "破棄",
    btn_keep_editing: "編集を続ける",

    err_start: "Whathis を起動できません",
    err_capture: "画面を取得できませんでした。",
    err_selection_lost: "選択範囲を渡せませんでした。もう一度選択してください。",
    err_window: "ウィンドウを開けませんでした。",
    err_hotkey_taken: "ショートカット {key} を登録できませんでした。ほかのプログラムが使っている可能性があります。",
    err_tray: "トレイアイコンを登録できませんでした。エクスプローラー (explorer.exe) が動いているか確認してください。(Win32 {code})",
    err_history: "会話を保存できませんでした。保存先を確認してください。",
    err_open: "ファイルまたはフォルダーを開けませんでした。",
    err_fields: "設定ファイルの次の項目を読み取れないため既定値を使います。",
    privacy_text: r"whathis アプリは開発者にデータを送信しません。キャプチャと質問、以前の問答は、利用者が選んだサーバーまたはプログラムに渡されます。開発者は利用統計やエラー情報を自動では収集しません。利用者が GitHub に自分で投稿した問い合わせや報告は、GitHub と受信者が扱います。

送信するときと内容
- 画面は翻訳や質問を自分で送信したときだけ送ります。選択範囲の画像 1 枚、質問、言語と指示、同じウィンドウの以前の問答、保存したキーを送ります。
- [テスト] はアプリに入っている見本の画像と言語、指示、保存したキーを送ります。
- [一覧を更新] を押したときと 1 日に 1 回 (UTC の日付)、モデル一覧を要求します。保存したキーがあれば一緒に送ります。[一覧を更新] は入力欄にキーがあれば、保存する前でもそのキーを送ります。画面や質問は送りません。
- 新しいサーバーには最初に送る前にアドレスを、プログラムは最初に実行する前にコマンドを示して同意を求めます。設定で取り消せます。
- コマンド接続は、選んだプログラムをこの PC で実行して内容を渡します。そのプログラムが外部に送るものや残すものは、そのサービスの規約に従います。
- サーバーやプログラムが受け取った内容をほかへ渡すかどうかは、アプリには分かりません。送信済みの内容は取り消しても戻せません。

この PC に残るもの (%LOCALAPPDATA%\whathis)
- 接続の名前、アドレスまたはコマンド、モデルは connections フォルダーの JSON ファイルに、モデル一覧は models.json に、言語・ショートカット・カスタム指示は settings.json に、暗号化せずに保存します。
- API キーは、現在の Windows ユーザーだけが開けるように暗号化して credentials.bin に保存します。
- 会話の自動保存は{auto_save}です。保存すると、選択範囲の PNG と会話の Markdown が history フォルダーか選んだ場所に暗号化されずに残ります。
- 範囲を選ぶために読み込んだ画面全体はメモリにだけ置き、選んだあとに破棄します。
- コマンド接続に渡す画像は、実行している間だけ run フォルダーに置きます。ほかのプログラムが使っていて削除できないときは、あとでもう一度削除します。

削除する方法
- トレイからアプリを終了し、履歴だけを消すなら history フォルダーの Markdown と PNG を、すべて消すなら whathis フォルダーを削除してください。別の場所に保存したコピーは個別に削除してください。
- 送信済みのデータは削除されません。そのサービスの保管と削除の方法を確認してください。",
};

static ZH: Strings = Strings {
    overlay_hint: "拖动选择区域  ·  ESC / 右键取消",
    tray_capture: "截取区域",
    tray_settings: "设置...",
    tray_open_history: "打开记录文件夹",
    tray_exit: "退出",
    reloaded_title: "Whathis - 连接已重新加载",
    tray_rclick_off: "右键禁用",
    tray_rclick_fmt_prefix: "右键",

    prompt_placeholder: "输入问题（留空按 Enter 自动翻译）",
    btn_translate: "发送 ↵",
    btn_send: "发送 ↵",
    btn_busy: "分析中...",
    popup_idle_hint: "按 Enter 翻译为中文；输入问题即可根据截图内容回答。",
    popup_status_idle: "Esc 关闭 · Ctrl+S 保存",
    popup_analyzing: "分析中...",
    popup_loading: "可能正在加载模型。",
    popup_thinking: "思考中...",
    popup_incomplete: "未完成",
    popup_streaming: "接收中...",
    popup_copied: "已复制!",
    popup_saved_prefix: "已保存:",
    popup_autosaved_suffix: "已自动保存",
    popup_no_history: "没有可保存的对话",
    popup_failed: "分析失败",
    btn_save: "保存",
    btn_folder: "文件夹",
    btn_copy: "复制",
    btn_recapture: "重截",
    lock_notice: "连接已更改，发送已锁定。",
    btn_continue: "使用此连接继续",
    user_auto_translate: "自动翻译",
    user_me: "我",
    save_dialog_title: "保存对话 (Markdown)",
    save_filter_md: "Markdown 文件 (*.md)",
    save_filter_all: "所有文件 (*.*)",

    settings_title: "Whathis 设置",
    sec_lang: "界面与输出语言",
    sec_engine: "AI 连接",
    sec_hotkey_rclick: "截图快捷键与右键长按",
    lbl_cur_hotkey: "当前:",
    chk_rclick: "启用长按鼠标右键截取区域",
    lbl_hold_time: "长按时间:",
    unit_sec: "秒",
    sec_conv_save: "对话与保存选项",
    chk_auto_save: "自动保存对话 (history/ 首次提问时间.md + .png)",
    btn_history_folder: "记录文件夹",
    sec_sys_prompt: "系统提示词",
    prompt_mode_translate: "翻译提示词",
    prompt_mode_qa: "问答分析提示词",
    badge_default: "默认值",
    badge_custom: "● 自定义提示词",
    prompt_tip: "提示: 使用 {language} 将自动替换为所选语言（韩语/英语/日语/中文）。 指令以明文保存在此电脑上。",
    btn_apply_prompt: "应用",
    btn_reset_prompt: "默认值",
    btn_open_file: "打开文件",
    btn_reload: "重新加载",
    btn_cancel: "取消",
    btn_save_settings: "保存",
    err_hotkey_title: "快捷键错误",
    err_hotkey_modifier: "普通按键(A-Z, 0-9)需要至少搭配一个修饰键(Ctrl/Alt/Shift/Win)。",
    err_save_title: "保存失败",

    local_name: "本地 LLM",
    model_external: "外部发送",
    run_answer: "回答",
    run_models: "模型列表",
    run_login: "登录",
    run_status: "检查登录状态",
    consent_run: "将运行此程序: {to}\n\n截图、问题、指令和之前的问答会交给此程序，并可能发送到外部。该服务的条款和费用由您自行负责。请勿包含敏感内容。\n\n如有模型列表命令，每天运行一次。连接文件或程序位置更改后会再次确认。您可以在设置中撤回同意。",
    btn_agree_run: "同意并运行",
    btn_add: "添加",
    btn_remove: "删除",
    add_server: "服务器（OpenAI 兼容）",
    add_command: "命令（运行程序）",
    add_file: "从文件导入...",
    new_server: "新服务器",
    new_command: "新命令",
    file_filter: "连接文件 (*.json)",
    added: "已添加连接。请检查各项并按 [应用]。",
    imported: "已导入连接文件。",
    removed: "已删除连接。",
    remove_title: "删除连接",
    remove_body: "要删除连接 {name} 吗？其连接文件、已保存的密钥和模型列表也会一并删除。",
    lbl_name: "名称",
    lbl_program: "程序",
    lbl_args: "运行参数",
    args_note: "{model} 和 {image_path} 在运行时填入。其他项目请用 [打开文件] 修改。",
    btn_login: "登录",
    login_running: "请在打开的控制台窗口中登录。关闭此窗口会中止登录。",
    login_done: "已登录。",
    login_ended: "登录命令已结束。请用 [测试] 确认。",
    btn_test: "测试",
    test_running: "正在用应用自带的示例图像发送一次请求...",
    test_done: "已收到回答（{time} 秒）: {text}",
    models_at: "列表更新: {at}",
    models_never: "尚未获取列表。",
    models_fixed: "此列表来自连接文件。",
    models_typed: "此连接没有列表。请直接输入模型 ID。",
    model_unlisted: "所选模型不在列表中",
    connect_setup: "连接设置",


    btn_new_chat: "新对话",
    popup_target: "发送到 {to} · {model} · 此图像和之前的 {n} 轮问答",

    lbl_address: "服务器地址",
    lbl_model: "模型 ID",
    btn_load_models: "更新列表",
    models_hint: "按 [更新列表] 后显示列表",
    models_pick: "请从列表中选择",
    models_loading: "正在请求模型列表...",
    models_loaded: "已加载 {n} 个模型。请从列表中选择或直接输入。",
    models_withheld: "包含密钥的模型 ID 已从列表中去除。",
    btn_apply_address: "应用",
    address_applied: "已保存到连接文件并应用。",
    address_pending: "有尚未应用的值。请按 [应用]。",
    model_cleared: "地址已更改，因此清空了模型栏。请选择或输入此服务器的模型。",
    model_key_cleared: "模型栏也已清空。",
    lbl_key: "API 密钥（可选）",
    key_none: "没有已保存的密钥",
    key_ready: "● 正在使用已保存的密钥",
    key_unusable: "● 已保存的密钥无法使用",
    btn_save_key: "保存密钥",
    btn_delete_key: "删除密钥",
    key_note: "密钥加密保存在此电脑上，不会再次显示。更改地址后，旧密钥将被删除。",
    key_stored: "密钥已保存。",
    key_deleted: "已删除保存的密钥。",
    key_set_aside: "无法打开密钥文件，已将其移到 {file}。请在每个使用过密钥的连接中重新输入密钥。移走的文件如不需要，请自行删除。",
    reset_keys_title: "修复密钥存储",
    reset_keys_body: "密钥文件已损坏，无法打开。继续后不会删除此文件，而是将其移到同一文件夹的 {file}，并从所有已保存的连接中移除密钥。\n\n所有保存过密钥的连接都需要重新输入密钥。连接本身会保留。",
    btn_reset_keys: "移走并清空密钥",
    list_left: "未能删除之前的模型列表。按 [更新列表] 可替换。",
    models_unsaved: "无法保存列表，关闭此窗口后将消失。",
    lbl_file: "连接文件",
    file_hint: "在编辑器中保存后，请按 [重新加载] 才会生效。",
    btn_open_folder: "打开文件夹",
    btn_revoke: "撤回发送同意",
    revoked: "已撤回发送同意。下次发送前会再次确认。",
    btn_privacy: "隐私说明",
    save_note: "保存后，所选区域的 PNG 和对话 Markdown 将以明文保留在此电脑上。",

    notice_title: "首次使用说明",
    notice_body: "为了选择区域，会将整个屏幕短暂读入内存。按下发送后，所选区域、问题、语言和自定义指令，以及该窗口中之前的问答会发送到您选择的服务。自动保存已{auto_save}。",
    auto_save_on: "开启",
    auto_save_off: "关闭",
    btn_accept: "确认",
    btn_quit: "退出",
    btn_close: "关闭",
    privacy_title: "隐私说明",
    consent_title: "确认发送对象",
    consent_target: "发送对象为 {to}。适用该服务的收费和数据保留政策。请勿包含敏感内容。",
    consent_local: "将发送到此电脑上的服务器。根据服务器设置，可能会使用外部模型。",
    consent_send: "按下发送后，所选区域、问题、指令和之前的问答会发送到此服务器。",
    consent_list: "现在只请求模型列表，如已输入密钥或为此地址保存过密钥，则会发送给服务器。以后按下发送时，所选区域、问题、指令和之前的问答也会发送到同一服务器。",
    consent_relay: "whathis 无法得知服务器是否会将内容转发到其他地方。同意后，模型列表也会每天更新一次。您可以在设置中撤回同意。",
    status_unapproved: "{to} · {model} · 首次发送时会确认发送对象。",
    btn_agree: "同意",
    btn_agree_send: "同意并发送",
    btn_agree_list: "同意并加载",
    btn_decline: "不发送",
    discard_title: "尚未应用的输入",
    discard_body: "有尚未应用或保存的输入。要放弃并继续吗？",
    btn_discard: "放弃",
    btn_keep_editing: "继续编辑",

    err_start: "Whathis 无法启动",
    err_capture: "无法截取屏幕。",
    err_selection_lost: "无法传递所选区域。请重新选择。",
    err_window: "无法打开窗口。",
    err_hotkey_taken: "无法注册快捷键 {key}。可能已被其他程序占用。",
    err_tray: "无法注册托盘图标。请确认资源管理器 (explorer.exe) 正在运行。(Win32 {code})",
    err_history: "无法保存对话。请检查保存位置。",
    err_open: "无法打开文件或文件夹。",
    err_fields: "无法读取设置文件中的以下项目，将使用默认值。",
    privacy_text: r"whathis 应用不会向开发者发送数据。截图、问题和之前的问答会传送到您选择的服务器或程序。开发者不会自动收集使用统计或错误信息。您自行在 GitHub 上提交的咨询和报告由 GitHub 及接收者处理。

何时发送以及发送什么
- 仅在您主动提交翻译或问题时发送画面：所选区域的一张图像、问题、语言和指令、同一窗口中之前的问答，以及已保存的密钥。
- [测试] 会发送应用自带的示例图像、语言和指令，以及已保存的密钥。
- 按 [更新列表] 时以及每天一次（按 UTC 日期），会请求模型列表，并一并发送已保存的密钥。如果输入框中有密钥，[更新列表] 会在保存之前就发送该密钥。不发送画面或问题。
- 首次向新服务器发送之前会显示地址，首次运行程序之前会显示命令，并征求您的同意。您可以在设置中撤回。
- 命令连接会在此电脑上运行您选择的程序并交付内容。该程序向外发送或保留的内容适用该服务的条款。
- 应用无法得知服务器或程序是否会将内容转发到其他地方。已发送的内容无法通过取消来收回。

保留在此电脑上的内容 (%LOCALAPPDATA%\whathis)
- 连接名称、地址或命令以及模型保存在 connections 文件夹的 JSON 文件中，模型列表保存在 models.json 中，语言、快捷键和自定义指令保存在 settings.json 中，均为明文。
- API 密钥经加密保存在 credentials.bin 中，只有当前 Windows 用户可以打开。
- 自动保存对话已{auto_save}。保存后，所选区域的 PNG 和对话 Markdown 会以明文保留在 history 文件夹或您选择的位置。
- 为选择区域而读取的整个屏幕只保留在内存中，选择后即丢弃。
- 交给命令连接的图像仅在程序运行期间保留在 run 文件夹中。如果因其他程序正在使用而无法删除，应用稍后会再次删除。

如何删除
- 从托盘退出应用后，只删除记录请删除 history 文件夹中的 Markdown 和 PNG；全部删除请删除 whathis 文件夹。保存在其他位置的副本需要另行删除。
- 已发送的数据不会被删除。请查看该服务的保留和删除方式。",
};

pub const fn ui_strings(lang: UiLang) -> &'static Strings {
    match lang {
        UiLang::Ko => &KO,
        UiLang::En => &EN,
        UiLang::Ja => &JA,
        UiLang::Zh => &ZH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_four_languages() {
        assert_eq!(UiLang::from_setting("한국어"), UiLang::Ko);
        assert_eq!(UiLang::from_setting("영어"), UiLang::En);
        assert_eq!(UiLang::from_setting("일본어"), UiLang::Ja);
        assert_eq!(UiLang::from_setting("중국어"), UiLang::Zh);
        assert_eq!(ui_strings(UiLang::En).settings_title, "Whathis Settings");
        assert_eq!(ui_strings(UiLang::Ja).btn_save, "保存");
        assert_eq!(ui_strings(UiLang::Zh).btn_copy, "复制");
        for (index, lang) in UiLang::ALL.into_iter().enumerate() {
            assert_eq!(lang.index(), index);
            assert_eq!(
                UiLang::from_setting(crate::config::LANGUAGE_OPTIONS[index].0),
                lang
            );
        }
    }

    #[test]
    fn other_windows_languages_start_in_english() {
        let of = UiLang::from_windows;
        assert_eq!(of(0x0412), UiLang::Ko);
        assert_eq!(of(0x0411), UiLang::Ja);
        // 중국, 대만, 홍콩, 싱가포르
        assert_eq!([0x0804, 0x0404, 0x0C04, 0x1004].map(of), [UiLang::Zh; 4]);
        // 미국, 영국, 독일, 프랑스, 스페인, 아랍, 지역 없음
        let others = [0x0409, 0x0809, 0x0407, 0x040C, 0x0C0A, 0x0401, 0];
        assert_eq!(others.map(of), [UiLang::En; 7]);
    }
}
