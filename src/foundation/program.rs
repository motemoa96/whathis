//! 명령 연결의 프로그램을 실행한다. 셸을 거치지 않고, 자식 프로세스까지 한 묶음으로 끝낸다.

use super::http::TransportError;
use std::ffi::{c_void, OsStr};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, WAIT_OBJECT_0,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Pipes::CreatePipe;
#[cfg(not(test))]
use windows::Win32::System::Threading::CREATE_NEW_CONSOLE;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, UpdateProcThreadAttribute, WaitForSingleObject,
    CREATE_NO_WINDOW, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};
use windows::Win32::UI::Shell::CommandLineToArgvW;

/// 취소와 제한 시간을 확인하는 간격
const TICK: Duration = Duration::from_millis(20);
/// 프로그램이 끝난 뒤에도 손자 프로세스가 파이프를 쥐고 있을 때 더 쓰기를 기다리는 시간. 지나면 손자도 끝낸다.
const DRAIN: Duration = Duration::from_millis(300);
/// 손자까지 끝낸 뒤 이미 쓴 출력을 다 읽기를 기다리는 시간. 보통은 파이프가 곧 닫힌다.
const CLOSE: Duration = Duration::from_secs(5);
/// 답변을 다 받은 뒤 스스로 끝나기를 기다리는 시간
const GRACE: Duration = Duration::from_millis(300);
/// 오류 안내에 쓰려고 남겨 두는 표준 오류의 끝부분
const ERROR_TAIL: usize = 8 * 1024;
/// 화면에 보일 오류의 최대 글자 수
const SHOWN_ERROR: usize = 200;
const MASK: &str = "[***]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramError {
    /// 실행 파일을 찾지 못했다. `.exe`만 실행한다.
    NotFound,
    /// 인수가 Windows의 명령줄 길이 제한을 넘는다.
    TooLong,
    /// 실행 폴더를 준비하거나 프로세스를 시작하지 못했다.
    Start,
    TimedOut,
    /// 프로그램이 알려 준 오류. 로그인 정보로 보이는 값은 가렸다. 알려 준 것이 없으면 비어 있다.
    Failed(String),
    /// 확인 명령이 로그인되지 않았다고 답했다.
    SignedOut,
    /// 이 연결에 적혀 있지 않은 명령이다.
    NoCommand,
}

/// `PATH`의 절대 폴더와 절대 경로에서만 찾는다. 배치 파일은 셸을 거치므로 실행하지 않는다.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let is_exe = |path: &Path| {
        let exe = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        exe && path.is_file()
    };
    let path = Path::new(program);
    if path.is_absolute() {
        return is_exe(path).then(|| path.to_path_buf());
    }
    if program.is_empty() || program.contains(['/', '\\', ':']) {
        return None;
    }
    let mut name = program.to_string();
    if path.extension().is_none() {
        name.push_str(".exe");
    }
    let folders = std::env::var_os("PATH")?;
    std::env::split_paths(&folders)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(&name))
        .find(|path| is_exe(path))
}

/// 프로그램이 받는 인수가 적은 그대로가 되게 따옴표를 붙인다.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // 따옴표 앞의 역슬래시는 두 배로 적고 따옴표에도 하나를 붙인다.
                out.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
    out
}

/// 화면에 보이고 실제로 실행하는 한 줄
pub fn command_line(program: &str, args: &[String]) -> String {
    let all = std::iter::once(program).chain(args.iter().map(String::as_str));
    all.map(quote).collect::<Vec<_>>().join(" ")
}

/// 입력칸의 한 줄을 인수로 나눈다. `quote`로 이어 붙인 글은 그대로 되돌아온다.
pub fn split_args(line: &str) -> Vec<String> {
    let flat: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // 첫 낱말은 프로그램 이름이라 다른 규칙으로 읽힌다.
    let line = wide(format!("x {}", flat.trim()));
    let mut count = 0;
    unsafe {
        let parts = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
        if parts.is_null() {
            return Vec::new();
        }
        let all = std::slice::from_raw_parts(parts, count.max(0) as usize);
        let args = all.iter().skip(1);
        let args = args
            .map(|arg| String::from_utf16_lossy(arg.as_wide()))
            .collect();
        LocalFree(HLOCAL(parts as *mut c_void));
        args
    }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// 실행 한 번
pub struct Run<'a> {
    pub exe: &'a Path,
    pub args: &'a [String],
    /// 이 실행만 쓰는 빈 폴더
    pub folder: &'a Path,
    pub input: Vec<u8>,
    pub timeout: Duration,
}

/// 프로그램이 스스로 끝났을 때의 결과
pub struct Ended {
    pub code: u32,
    /// 표준 오류의 끝부분
    pub errors: Vec<u8>,
}

/// 자식까지 한 묶음인 프로세스. 버리면 모두 끝난다. 앱이 강제로 끝나도 Windows가 끝낸다.
struct Process {
    job: OwnedHandle,
    process: OwnedHandle,
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

impl Process {
    fn start(
        exe: &Path,
        args: &[String],
        folder: &Path,
        flags: PROCESS_CREATION_FLAGS,
        pipes: Option<[&OwnedHandle; 3]>,
    ) -> Result<Self, ProgramError> {
        let line = command_line(&exe.to_string_lossy(), args);
        let mut line = wide(line);
        // 끝의 0까지 32767자를 넘을 수 없다.
        if line.len() > 32767 {
            return Err(ProgramError::TooLong);
        }
        let (exe, folder) = (wide(exe), wide(folder));
        let failed = |_| ProgramError::Start;
        unsafe {
            let job = CreateJobObjectW(None, None).map_err(failed)?;
            let job = OwnedHandle::from_raw_handle(job.0);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const c_void,
                std::mem::size_of_val(&limits) as u32,
            )
            .map_err(failed)?;

            let mut size = 0;
            // 필요한 크기만 묻는 호출이라 언제나 실패로 돌아온다.
            let _ = InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST::default(),
                2,
                0,
                &mut size,
            );
            let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr() as *mut c_void);
            InitializeProcThreadAttributeList(list, 2, 0, &mut size).map_err(failed)?;
            let jobs = [raw(&job)];
            let handles = pipes.map(|pipes| pipes.map(raw));
            let set = |name: u32, values: &[HANDLE]| {
                let size = std::mem::size_of_val(values);
                let value = Some(values.as_ptr() as *const c_void);
                UpdateProcThreadAttribute(list, 0, name as usize, value, size, None, None)
            };
            // 처음부터 묶음 안에서 시작하고, 정한 파이프 말고는 아무것도 물려받지 않는다.
            let ready = set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs).and_then(|()| match &handles {
                Some(handles) => set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles),
                None => Ok(()),
            });

            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = list;
            if let Some([input, output, errors]) = handles {
                startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                startup.StartupInfo.hStdInput = input;
                startup.StartupInfo.hStdOutput = output;
                startup.StartupInfo.hStdError = errors;
            }
            let mut started = PROCESS_INFORMATION::default();
            let created = ready.and_then(|()| {
                CreateProcessW(
                    PCWSTR(exe.as_ptr()),
                    PWSTR(line.as_mut_ptr()),
                    None,
                    None,
                    handles.is_some(),
                    flags | EXTENDED_STARTUPINFO_PRESENT,
                    None,
                    PCWSTR(folder.as_ptr()),
                    &startup.StartupInfo,
                    &mut started,
                )
            });
            DeleteProcThreadAttributeList(list);
            created.map_err(failed)?;
            drop(OwnedHandle::from_raw_handle(started.hThread.0));
            Ok(Self {
                job,
                process: OwnedHandle::from_raw_handle(started.hProcess.0),
            })
        }
    }

    /// `limit`까지 기다린다. 끝났으면 종료 코드다.
    fn ended(&self, limit: Duration) -> Option<u32> {
        let mut code = 0;
        unsafe {
            let waited = WaitForSingleObject(raw(&self.process), limit.as_millis() as u32);
            (waited == WAIT_OBJECT_0).then(|| {
                let _ = GetExitCodeProcess(raw(&self.process), &mut code);
                code
            })
        }
    }

    /// 남은 자식 프로세스까지 끝낸다. 이미 끝난 것의 종료 코드는 그대로다.
    fn stop(&self) {
        let _ = unsafe { TerminateJobObject(raw(&self.job), 1) };
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            // 끝나기 전에는 실행 폴더를 지울 수 없다.
            WaitForSingleObject(raw(&self.process), 3000);
        }
    }
}

/// 자식이 쓸 쪽만 물려줄 수 있는 파이프. (읽는 쪽, 쓰는 쪽)
fn pipe(child_reads: bool) -> Result<(OwnedHandle, OwnedHandle), ProgramError> {
    let inherit = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: true.into(),
        ..Default::default()
    };
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    unsafe {
        CreatePipe(&mut read, &mut write, Some(&inherit), 0).map_err(|_| ProgramError::Start)?;
        let ours = if child_reads { write } else { read };
        let _ = SetHandleInformation(ours, HANDLE_FLAG_INHERIT.0, Default::default());
        Ok((
            OwnedHandle::from_raw_handle(read.0),
            OwnedHandle::from_raw_handle(write.0),
        ))
    }
}

enum Chunk {
    Output(Vec<u8>),
    Errors(Vec<u8>),
}

/// 이 글이 든 출력은 늦게 넘긴다. 바쁜 PC에서 읽는 스레드가 밀린 것과 같다.
#[cfg(test)]
pub const READ_LATE: &str = "read-late";

#[cfg(test)]
fn read_late(bytes: &[u8]) {
    if String::from_utf8_lossy(bytes).contains(READ_LATE) {
        std::thread::sleep(DRAIN * 3);
    }
}

/// 닫힐 때까지 읽어 넘긴다. 자식이 모두 끝나면 파이프도 닫힌다.
fn forward(pipe: OwnedHandle, wrap: fn(Vec<u8>) -> Chunk, to: Sender<Chunk>) {
    std::thread::spawn(move || {
        let mut pipe = std::fs::File::from(pipe);
        let mut buffer = vec![0; 32 * 1024];
        while let Ok(n @ 1..) = pipe.read(&mut buffer) {
            #[cfg(test)]
            read_late(&buffer[..n]);
            if to.send(wrap(buffer[..n].to_vec())).is_err() {
                return;
            }
        }
    });
}

/// 취소됐거나 시간이 다 됐으면 그 이유다. 돌아올 때는 자식 프로세스까지 모두 끝나 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Cancelled,
    Program(ProgramError),
}

impl From<ProgramError> for RunError {
    fn from(e: ProgramError) -> Self {
        RunError::Program(e)
    }
}

impl From<TransportError> for RunError {
    fn from(_: TransportError) -> Self {
        RunError::Cancelled
    }
}

/// 표준 출력을 받는 대로 `read`에 넘긴다. `read`가 `true`를 돌려주면 다 읽은 것이라 더 기다리지
/// 않고 `None`을 돌려준다. 같은 요청을 다시 실행하지 않는다.
pub fn run(
    run: Run<'_>,
    cancel: &AtomicBool,
    mut read: impl FnMut(&[u8]) -> bool,
) -> Result<Option<Ended>, RunError> {
    let limit = Instant::now() + run.timeout;
    let (child_input, our_input) = pipe(true)?;
    let (our_output, child_output) = pipe(false)?;
    let (our_errors, child_errors) = pipe(false)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(RunError::Cancelled);
    }
    let process = Process::start(
        run.exe,
        run.args,
        run.folder,
        CREATE_NO_WINDOW,
        Some([&child_input, &child_output, &child_errors]),
    )?;
    // 우리 쪽 사본을 닫아야 자식이 끝났을 때 읽기도 끝난다.
    drop((child_input, child_output, child_errors));

    let input = run.input;
    std::thread::spawn(move || {
        // 다 읽지 않고 끝나는 프로그램도 있다. 실패는 종료 코드와 출력으로 드러난다.
        let _ = std::fs::File::from(our_input).write_all(&input);
    });
    let (to, chunks) = channel();
    forward(our_output, Chunk::Output, to.clone());
    forward(our_errors, Chunk::Errors, to);

    let mut errors = Vec::new();
    let mut last_output = Instant::now();
    // 프로그램이 끝난 것을 본 때와 손자까지 끝낸 때
    let (mut seen_end, mut stopped) = (None, None);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(RunError::Cancelled);
        }
        if Instant::now() >= limit {
            return Err(ProgramError::TimedOut.into());
        }
        match chunks.recv_timeout(TICK) {
            Ok(Chunk::Output(bytes)) => {
                last_output = Instant::now();
                if read(&bytes) {
                    process.ended(GRACE);
                    return Ok(None);
                }
            }
            Ok(Chunk::Errors(bytes)) => {
                last_output = Instant::now();
                errors.extend(bytes);
                let extra = errors.len().saturating_sub(ERROR_TAIL);
                errors.drain(..extra);
            }
            Err(RecvTimeoutError::Timeout) => {
                let Some(code) = process.ended(Duration::ZERO) else {
                    continue;
                };
                let seen_end = *seen_end.get_or_insert_with(Instant::now);
                match stopped {
                    // 조용해도 다 읽었다는 뜻은 아니다. 쓰는 쪽을 모두 닫아 파이프가 끝날 때까지 읽는다.
                    None if seen_end.max(last_output).elapsed() >= DRAIN => {
                        process.stop();
                        stopped = Some(Instant::now());
                    }
                    Some(at) if at.elapsed() >= CLOSE => {
                        return Ok(Some(Ended { code, errors }));
                    }
                    _ => {}
                }
            }
            // 출력을 모두 닫고도 잠시 더 도는 프로그램이 있다.
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(code) = process.ended(TICK) {
                    return Ok(Some(Ended { code, errors }));
                }
            }
        }
    }
}

#[cfg(not(test))]
const CONSOLE: PROCESS_CREATION_FLAGS = CREATE_NEW_CONSOLE;
/// 시험에서는 사용자의 화면에 창을 띄우지 않는다.
#[cfg(test)]
const CONSOLE: PROCESS_CREATION_FLAGS = CREATE_NO_WINDOW;

/// 보이는 콘솔 창에서 실행하고 끝날 때까지 기다린다. 취소하면 창도 닫힌다.
pub fn run_in_console(
    exe: &Path,
    args: &[String],
    folder: &Path,
    cancel: &AtomicBool,
) -> Result<(), RunError> {
    let process = Process::start(exe, args, folder, CONSOLE, None)?;
    while process.ended(TICK * 5).is_none() {
        if cancel.load(Ordering::SeqCst) {
            return Err(RunError::Cancelled);
        }
    }
    Ok(())
}

/// 프로그램이 쓴 오류를 한 줄로 줄이고 로그인 정보나 키로 보이는 값을 가린다.
pub fn shown_error(text: &str) -> String {
    let mut out = String::new();
    let mut hide_next = false;
    for word in without_colors(text).split_whitespace() {
        let word: String = word.chars().filter(|c| !c.is_control()).collect();
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&hidden(&word, &mut hide_next));
        if out.chars().count() > SHOWN_ERROR {
            return out.chars().take(SHOWN_ERROR).chain(Some('…')).collect();
        }
    }
    out
}

/// 콘솔의 글자색 지정(`ESC [ … 글자`)을 뺀다.
fn without_colors(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        out.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    out
}

/// `hide_next`는 바로 앞이 `token=`이나 `Bearer`처럼 값의 이름이었는지다.
fn hidden(word: &str, hide_next: &mut bool) -> String {
    let in_value = |c: char| c.is_ascii_alphanumeric() || "-_.+/~%@".contains(c);
    let mut out = String::new();
    let mut rest = word;
    while !rest.is_empty() {
        let end = rest.find(|c| !in_value(c)).unwrap_or(rest.len());
        let (part, after) = rest.split_at(end);
        let mark = after.chars().next();
        out.push_str(if part.is_empty() {
            ""
        } else if *hide_next || looks_secret(part) {
            MASK
        } else {
            part
        });
        if !part.is_empty() {
            *hide_next = names_secret(part, mark);
        }
        out.extend(mark);
        rest = &after[mark.map_or(0, char::len_utf8)..];
    }
    out
}

fn names_secret(word: &str, mark: Option<char>) -> bool {
    let word = word.to_ascii_lowercase();
    let named = [
        "key",
        "token",
        "secret",
        "password",
        "authorization",
        "cookie",
        "code",
    ];
    word == "bearer"
        || (matches!(mark, Some('=' | ':' | '"' | '\'')) && named.iter().any(|n| word.ends_with(n)))
}

fn looks_secret(part: &str) -> bool {
    let has = |test: fn(&u8) -> bool| part.as_bytes().iter().any(test);
    let long = part.len() >= 20 && has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic);
    let prefixed = ["sk-", "sess-", "eyJ", "ya29."]
        .iter()
        .any(|p| part.starts_with(p));
    long || (prefixed && part.len() >= 8) || part.contains('@')
}
