//! Opt-in Windows integration smoke test for the production native browser probes.
//!
//! Run explicitly with:
//! `$env:SECOND_MEMORY_UIA_SMOKE=1; cargo test native_browser_uia_smoke -- --ignored --nocapture --test-threads=1`
//!
//! Browsers run on a newly-created, never-activated Windows desktop. Window
//! discovery is restricted to that desktop and to processes in the test job.
//! No foreground-window enumeration, screenshots, OCR, browser automation,
//! extension, cloud provider, or existing browser profile is used.

#![cfg(all(test, windows))]

use super::browser::{verify_browser_identity, BrowserSkip};
use super::foreground::is_window_protected;
use super::uia::{uia_browser_content, uia_browser_identity, uia_subtree_element_count_for_test};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, BOOL, ERROR_SUCCESS, HANDLE, HWND, LPARAM,
};
use windows::Win32::System::Threading::{
    CreateProcessW, OpenProcess, ResumeThread, WaitForSingleObject, CREATE_SUSPENDED,
    CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, ShowWindow,
    SW_SHOWNOACTIVATE,
};

const OPT_IN: &str = "SECOND_MEMORY_UIA_SMOKE";
const NORMAL_SENTINEL: &str = "NORMAL_SENTINEL_ALPHA_7F42";
const NORMAL_SECOND_SENTINEL: &str = "NORMAL_SENTINEL_BETA_91C8";
const PASSWORD_SENTINEL: &str = "PASSWORD_SENTINEL_NEVER_RETURN_6A10";
const OFFSCREEN_SENTINEL: &str = "OFFSCREEN_SENTINEL_NEVER_RETURN_2B77";
const LAST_ROW_SENTINEL: &str = "LONG_SENTINEL_ROW_79";

#[test]
#[ignore = "opt-in native Windows integration; launches isolated test browsers"]
fn native_browser_uia_smoke() {
    if std::env::var(OPT_IN).as_deref() != Ok("1") {
        eprintln!("native browser UIA smoke skipped: set {OPT_IN}=1 to opt in");
        return;
    }

    let server = FixtureServer::start();
    let desktop = TestDesktop::create().expect("create isolated test desktop");
    let browsers = installed_browsers();
    assert!(!browsers.is_empty(), "neither Chrome nor Edge is installed");

    for browser in browsers {
        eprintln!("native UIA smoke: {} normal long page", browser.app);
        run_normal_case(&browser, &desktop, &server);
        eprintln!(
            "native UIA smoke: {} large page over 3000 UIA elements",
            browser.app
        );
        run_large_case(&browser, &desktop, &server);
        eprintln!("native UIA smoke: {} private mode", browser.app);
        run_private_case(&browser, &desktop, &server);
        eprintln!("native UIA smoke: {} unidentified app window", browser.app);
        run_unidentified_case(&browser, &desktop, &server);
    }
}

#[derive(Clone)]
struct BrowserSpec {
    app: &'static str,
    private_flag: &'static str,
    executable: PathBuf,
}

fn installed_browsers() -> Vec<BrowserSpec> {
    let candidates = [
        (
            "chrome.exe",
            "--incognito",
            [
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
                std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_default()
                    .join(r"Google\Chrome\Application\chrome.exe"),
            ],
        ),
        (
            "msedge.exe",
            "--inprivate",
            [
                PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
                PathBuf::new(),
            ],
        ),
    ];
    candidates
        .into_iter()
        .filter_map(|(app, private_flag, paths)| {
            paths
                .into_iter()
                .find(|path| path.is_file())
                .map(|executable| BrowserSpec {
                    app,
                    private_flag,
                    executable,
                })
        })
        .collect()
}

fn run_normal_case(browser: &BrowserSpec, desktop: &TestDesktop, server: &FixtureServer) {
    run_content_case(browser, desktop, server, "long", "normal");
}

fn run_large_case(browser: &BrowserSpec, desktop: &TestDesktop, server: &FixtureServer) {
    run_content_case(browser, desktop, server, "large", "large");
}

fn run_content_case(
    browser: &BrowserSpec,
    desktop: &TestDesktop,
    server: &FixtureServer,
    fixture: &str,
    case: &str,
) {
    let profile = tempfile::Builder::new()
        .prefix(&format!("second-memory-uia-{case}-"))
        .tempdir()
        .expect("create disposable content profile");
    let url = server.url(fixture);
    // Chrome can omit the scheme in UIA. The parser assigns HTTPS to an
    // unschemed address, so compare the loopback host, port, and path as a unit.
    let fixture_https = url.replacen("http://", "https://", 1);
    let process = TestBrowserProcess::launch(browser, desktop, profile.path(), &url, None)
        .expect("launch isolated content browser");
    let window = desktop
        .wait_for_browser_window(process.job, Duration::from_secs(45))
        .expect("find test-owned content browser window");

    let deadline = Instant::now() + Duration::from_secs(45);
    let mut last_status: String;
    loop {
        assert_test_owned(window, process.job);
        let affinity = display_affinity(window.hwnd);
        assert_eq!(affinity, Ok(0), "normal browser display affinity");
        assert!(!is_window_protected(window.hwnd));

        let identity = uia_browser_identity(window.hwnd);
        let title = window_title(window.hwnd);
        match verify_browser_identity(browser.app, window.hwnd, &title, &identity, &[], false) {
            Ok(page) if page.url == url || page.url == fixture_https => {
                // This is a real UIA identity probe and a real denylist decision.
                // Do not extract content from the denied page.
                assert_eq!(
                    verify_browser_identity(
                        browser.app,
                        window.hwnd,
                        &title,
                        &identity,
                        &["127.0.0.1".into()],
                        false,
                    ),
                    Err(BrowserSkip::Denied)
                );

                let content_started = Instant::now();
                let content = uia_browser_content(window.hwnd);
                let content_elapsed = content_started.elapsed();
                let prepared = super::browser::prepare_browser_content(&content);
                let after = uia_browser_identity(window.hwnd);
                let stable = super::browser::revalidate_browser_identity(
                    &page,
                    browser.app,
                    window.hwnd,
                    &window_title(window.hwnd),
                    &after,
                    &[],
                    is_window_protected(window.hwnd),
                );
                if stable.is_ok()
                    && prepared.text.contains(NORMAL_SENTINEL)
                    && prepared.text.contains(NORMAL_SECOND_SENTINEL)
                    && prepared.char_count >= 400
                    && prepared.lines_len() >= 4
                {
                    assert!(!prepared.text.contains(PASSWORD_SENTINEL));
                    assert!(!prepared.text.contains(OFFSCREEN_SENTINEL));
                    assert!(!prepared.text.contains(LAST_ROW_SENTINEL));
                    assert!(!prepared.text.contains("Address and search bar"));
                    if case == "large" {
                        let elements = uia_subtree_element_count_for_test(window.hwnd)
                            .expect("count test-owned large fixture UIA subtree");
                        assert!(
                            elements > 3000,
                            "large fixture exposed only {elements} UIA elements"
                        );
                        eprintln!(
                            "  large PASS: {elements} UIA subtree elements, {} captured chars, {} lines, content {:?}; sensitive/offscreen gates unchanged",
                            prepared.char_count,
                            prepared.lines_len(),
                            content_elapsed,
                        );
                    } else {
                        eprintln!(
                            "  normal PASS: {} real UIA chars, {} lines, content {:?}; denied/private gates unchanged",
                            prepared.char_count,
                            prepared.lines_len(),
                            content_elapsed,
                        );
                    }
                    return;
                }
                last_status = format!(
                    "content pending: chars={}, lines={}, stable={:?}",
                    prepared.char_count,
                    prepared.lines_len(),
                    stable.err()
                );
            }
            Ok(_) => last_status = "waiting for the synthetic fixture URL".into(),
            Err(skip) => {
                last_status = format!(
                    "identity={skip:?}, normal={}, private={}, addresses={}, editing={}, document={}",
                    identity.normal_marker,
                    identity.private_marker,
                    identity.address_values.len(),
                    identity.address_editing,
                    identity.document_rect.is_some()
                );
            }
        }
        assert!(
            Instant::now() < deadline,
            "{} {case} case timed out: {last_status}",
            browser.app
        );
        thread::sleep(Duration::from_millis(250));
    }
}

fn run_private_case(browser: &BrowserSpec, desktop: &TestDesktop, server: &FixtureServer) {
    let profile = tempfile::Builder::new()
        .prefix("second-memory-uia-private-")
        .tempdir()
        .expect("create disposable private profile");
    let url = server.url("private");
    let process = TestBrowserProcess::launch(
        browser,
        desktop,
        profile.path(),
        &url,
        Some(browser.private_flag),
    )
    .expect("launch isolated private browser");
    let window = desktop
        .wait_for_browser_window(process.job, Duration::from_secs(45))
        .expect("find test-owned private browser window");

    let deadline = Instant::now() + Duration::from_secs(45);
    let mut last_status: String;
    loop {
        assert_test_owned(window, process.job);
        assert_eq!(display_affinity(window.hwnd), Ok(0));
        assert!(!is_window_protected(window.hwnd));
        let identity = uia_browser_identity(window.hwnd);
        let title = window_title(window.hwnd);
        let result =
            verify_browser_identity(browser.app, window.hwnd, &title, &identity, &[], false);
        if result == Err(BrowserSkip::Private) {
            assert!(identity.private_marker || super::browser::title_is_private(&title));
            eprintln!("  private PASS: production identity rejected; content probe not called");
            return;
        }
        last_status = format!(
            "result={result:?}, normal={}, private={}, addresses={}, editing={}, document={}",
            identity.normal_marker,
            identity.private_marker,
            identity.address_values.len(),
            identity.address_editing,
            identity.document_rect.is_some()
        );
        assert!(
            Instant::now() < deadline,
            "{} private case timed out: {last_status}",
            browser.app
        );
        thread::sleep(Duration::from_millis(250));
    }
}

fn run_unidentified_case(browser: &BrowserSpec, desktop: &TestDesktop, server: &FixtureServer) {
    let profile = tempfile::Builder::new()
        .prefix("second-memory-uia-unknown-")
        .tempdir()
        .expect("create disposable app-window profile");
    let url = server.url("unidentified");
    let app_arg = format!("--app={url}");
    let process =
        TestBrowserProcess::launch(browser, desktop, profile.path(), &url, Some(&app_arg))
            .expect("launch isolated unidentified app browser");
    let window = desktop
        .wait_for_browser_window(process.job, Duration::from_secs(45))
        .expect("find test-owned unidentified browser window");

    let deadline = Instant::now() + Duration::from_secs(45);
    let mut last_status: String;
    loop {
        assert_test_owned(window, process.job);
        assert_eq!(display_affinity(window.hwnd), Ok(0));
        assert!(!is_window_protected(window.hwnd));
        let identity = uia_browser_identity(window.hwnd);
        let title = window_title(window.hwnd);
        let result =
            verify_browser_identity(browser.app, window.hwnd, &title, &identity, &[], false);
        if result == Err(BrowserSkip::Unidentified) && identity.document_rect.is_some() {
            eprintln!(
                "  unidentified PASS: production identity rejected; content probe not called"
            );
            return;
        }
        last_status = format!(
            "result={result:?}, normal={}, private={}, addresses={}, editing={}, document={}",
            identity.normal_marker,
            identity.private_marker,
            identity.address_values.len(),
            identity.address_editing,
            identity.document_rect.is_some()
        );
        assert!(
            Instant::now() < deadline,
            "{} unidentified case timed out: {last_status}",
            browser.app
        );
        thread::sleep(Duration::from_millis(250));
    }
}

// Avoid printing prepared page text in diagnostics. This helper is intentionally
// test-local and does not alter production capture behavior.
trait PreparedTextSmoke {
    fn lines_len(&self) -> usize;
}

impl PreparedTextSmoke for super::browser::PreparedText {
    fn lines_len(&self) -> usize {
        self.text.lines().count()
    }
}

#[derive(Clone, Copy)]
struct TestWindow {
    hwnd: isize,
    pid: u32,
}

struct TestDesktop {
    handle: *mut c_void,
    previous_thread_desktop: *mut c_void,
    name: Vec<u16>,
}

// The desktop handle is only used by Win32 calls and is closed on drop. Tests
// run serially via the documented command; no window handle escapes the test.
unsafe impl Send for TestDesktop {}
unsafe impl Sync for TestDesktop {}

impl TestDesktop {
    fn create() -> Result<Self, String> {
        let name = wide(&format!(
            "second-memory-uia-smoke-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let handle = unsafe {
            CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                DESKTOP_ALL_ACCESS,
                std::ptr::null(),
            )
        };
        if handle.is_null() {
            return Err(last_error("CreateDesktopW"));
        }
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId());
            if previous.is_null() || !SetThreadDesktop(handle).as_bool() {
                let error = last_error("SetThreadDesktop");
                let _ = CloseDesktop(handle);
                return Err(error);
            }
            Ok(Self {
                handle,
                previous_thread_desktop: previous,
                name,
            })
        }
    }

    fn wait_for_browser_window(
        &self,
        job: HANDLE,
        timeout: Duration,
    ) -> Result<TestWindow, String> {
        let deadline = Instant::now() + timeout;
        loop {
            let mut windows = Vec::new();
            let mut context = EnumContext {
                windows: &mut windows,
            };
            let ok = unsafe {
                SetLastError(ERROR_SUCCESS);
                EnumDesktopWindows(
                    self.handle,
                    Some(enum_window_callback),
                    LPARAM((&mut context as *mut EnumContext) as isize),
                )
            };
            // An empty desktop can return FALSE without setting an error.
            if !ok.as_bool() && unsafe { GetLastError() } != ERROR_SUCCESS {
                return Err(last_error("EnumDesktopWindows"));
            }
            for window in windows {
                if process_in_job(window.pid, job) == Some(true) {
                    unsafe {
                        if IsIconic(HWND(window.hwnd as *mut _)).as_bool() {
                            let _ = ShowWindow(HWND(window.hwnd as *mut _), SW_SHOWNOACTIVATE);
                        }
                    }
                    return Ok(window);
                }
            }
            assert!(
                Instant::now() < deadline,
                "no test-owned browser window appeared"
            );
            thread::sleep(Duration::from_millis(250));
        }
    }
}

impl Drop for TestDesktop {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDesktop(self.previous_thread_desktop);
            let _ = CloseDesktop(self.handle);
        }
    }
}

struct EnumContext<'a> {
    windows: &'a mut Vec<TestWindow>,
}

unsafe extern "system" fn enum_window_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let context = unsafe { &mut *(lparam.0 as *mut EnumContext) };
    if !IsWindowVisible(hwnd).as_bool() {
        return true.into();
    }
    let mut class = [0u16; 64];
    let length = GetClassNameW(hwnd, &mut class);
    let class = String::from_utf16_lossy(&class[..length as usize]);
    if !class.starts_with("Chrome_WidgetWin_") {
        return true.into();
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return true.into();
    }
    // The callback receives only windows from our newly-created desktop. Job
    // membership is checked before any display-affinity or UIA call.
    context.windows.push(TestWindow {
        hwnd: hwnd.0 as isize,
        pid,
    });
    true.into()
}

struct TestBrowserProcess {
    job: HANDLE,
    process: HANDLE,
}

impl TestBrowserProcess {
    fn launch(
        browser: &BrowserSpec,
        desktop: &TestDesktop,
        profile: &Path,
        url: &str,
        extra: Option<&str>,
    ) -> Result<Self, String> {
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_invalid() {
            return Err(last_error("CreateJobObjectW"));
        }
        let mut limits = JobObjectExtendedLimitInformation::default();
        limits.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = unsafe {
            SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&limits as *const JobObjectExtendedLimitInformation).cast(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if !set.as_bool() {
            let error = last_error("SetInformationJobObject");
            unsafe {
                let _ = CloseHandle(job);
            }
            return Err(error);
        }

        let mut args = vec![
            format!("--user-data-dir={}", profile.display()),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--disable-extensions".into(),
            "--disable-component-extensions-with-background-pages".into(),
            "--disable-background-networking".into(),
            "--disable-component-update".into(),
            "--disable-default-apps".into(),
            "--disable-sync".into(),
            "--no-service-autorun".into(),
            "--password-store=basic".into(),
            "--use-mock-keychain".into(),
            "--no-proxy-server".into(),
            "--host-resolver-rules=MAP * ~NOTFOUND,EXCLUDE 127.0.0.1".into(),
            "--disable-backgrounding-occluded-windows".into(),
            "--disable-renderer-backgrounding".into(),
            "--disable-features=Translate,OptimizationHints,MediaRouter,AutofillServerCommunication,CertificateTransparencyComponentUpdater,InterestFeedContentSuggestions".into(),
            "--window-position=0,0".into(),
            "--window-size=1100,800".into(),
        ];
        if let Some(extra) = extra {
            args.push(extra.to_string());
        }
        if extra.is_none_or(|arg| !arg.starts_with("--app=")) {
            args.push(url.to_string());
        }
        let mut command = quote_arg(&browser.executable.to_string_lossy());
        for arg in args {
            command.push(' ');
            command.push_str(&quote_arg(&arg));
        }
        let mut command = wide(&command);
        let executable = wide(&browser.executable.to_string_lossy());
        let current_dir = wide(&profile.to_string_lossy());
        let mut startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESHOWWINDOW,
            wShowWindow: SW_SHOWNOACTIVATE.0 as u16,
            ..Default::default()
        };
        startup.lpDesktop = PWSTR(desktop.name.as_ptr() as *mut u16);
        let mut info = PROCESS_INFORMATION::default();
        let created = unsafe {
            CreateProcessW(
                PCWSTR(executable.as_ptr()),
                PWSTR(command.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                None,
                PCWSTR(current_dir.as_ptr()),
                &startup,
                &mut info,
            )
        };
        if let Err(error) = created {
            unsafe {
                let _ = CloseHandle(job);
            }
            return Err(format!("CreateProcessW {}: {error}", browser.app));
        }

        let assigned = unsafe { AssignProcessToJobObject(job, info.hProcess) };
        if !assigned.as_bool() {
            let error = last_error("AssignProcessToJobObject");
            unsafe {
                let _ = TerminateProcess(info.hProcess, 1);
                let _ = CloseHandle(info.hThread);
                let _ = CloseHandle(info.hProcess);
                let _ = CloseHandle(job);
            }
            return Err(error);
        }
        unsafe {
            if ResumeThread(info.hThread) == u32::MAX {
                let error = last_error("ResumeThread");
                let _ = TerminateJobObject(job, 1);
                let _ = CloseHandle(info.hThread);
                let _ = CloseHandle(info.hProcess);
                let _ = CloseHandle(job);
                return Err(error);
            }
            let _ = CloseHandle(info.hThread);
        }
        Ok(Self {
            job,
            process: info.hProcess,
        })
    }
}

impl Drop for TestBrowserProcess {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job, 0);
            let _ = WaitForSingleObject(self.process, 5_000);
            let _ = CloseHandle(self.process);
            let _ = CloseHandle(self.job);
        }
    }
}

fn assert_test_owned(window: TestWindow, job: HANDLE) {
    assert_eq!(
        process_in_job(window.pid, job),
        Some(true),
        "window PID is outside test job"
    );
}

fn process_in_job(pid: u32, job: HANDLE) -> Option<bool> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut result = BOOL(0);
        let status = IsProcessInJob(process, job, &mut result);
        let _ = CloseHandle(process);
        status.as_bool().then(|| result.as_bool())
    }
}

fn display_affinity(hwnd: isize) -> Result<u32, String> {
    let mut affinity = 0;
    let ok = unsafe { GetWindowDisplayAffinity(HWND(hwnd as *mut _), &mut affinity) };
    if ok.as_bool() {
        Ok(affinity)
    } else {
        Err(last_error("GetWindowDisplayAffinity"))
    }
}

fn window_title(hwnd: isize) -> String {
    let mut title = [0u16; 512];
    let length = unsafe { GetWindowTextW(HWND(hwnd as *mut _), &mut title) };
    String::from_utf16_lossy(&title[..length as usize])
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn quote_arg(value: &str) -> String {
    if !value.is_empty()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '^' | '&' | '|' | '<' | '>'))
    {
        return value.to_string();
    }
    // Browser arguments in this test contain no quotes. Backslashes before the
    // closing quote are doubled per the Windows CommandLineToArgvW rules.
    assert!(
        !value.contains('"'),
        "test browser argument contains a quote"
    );
    let trailing = value.chars().rev().take_while(|c| *c == '\\').count();
    format!("\"{value}{}\"", "\\".repeat(trailing))
}

fn last_error(operation: &str) -> String {
    format!(
        "{operation} failed with Win32 error {}",
        unsafe { GetLastError() }.0
    )
}

struct FixtureServer {
    base: String,
    stop: Option<Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FixtureServer {
    fn start() -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("bind loopback fixture server");
        let base = format!("http://{}", server.server_addr());
        let (stop, rx) = channel();
        let thread = thread::spawn(move || {
            while matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                let request = match server.recv_timeout(Duration::from_millis(100)) {
                    Ok(Some(request)) => request,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                let html = fixture_html(request.url());
                let response = tiny_http::Response::from_string(html).with_header(
                    tiny_http::Header::from_bytes(
                        &b"Content-Type"[..],
                        &b"text/html; charset=utf-8"[..],
                    )
                    .expect("fixture content type"),
                );
                let _ = request.respond(response);
            }
        });
        Self {
            base,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn fixture_html(path: &str) -> String {
    let (title, body) = match path
        .trim_start_matches('/')
        .split('?')
        .next()
        .unwrap_or_default()
    {
        "long" => (
            "Second Memory synthetic long fixture",
            long_fixture_body(80),
        ),
        "large" => (
            "Second Memory synthetic long fixture",
            long_fixture_body(3_300),
        ),
        "private" => (
            "Private synthetic fixture",
            "<p>PRIVATE_SENTINEL_NEVER_READ_48D2</p>".into(),
        ),
        _ => (
            "Unidentified synthetic fixture",
            "<p>UNIDENTIFIED_SENTINEL_NEVER_READ_31E9</p>".into(),
        ),
    };
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{title}</title></head>\
         <body><h1>{title}</h1>\
         <label>Synthetic password</label><input type=password value=\"{PASSWORD_SENTINEL}\">\
         {body}<div style=\"position:absolute;top:5000px\">{OFFSCREEN_SENTINEL}</div></body></html>"
    )
}

fn long_fixture_body(rows: usize) -> String {
    (0..rows)
        .map(|row| {
            let text = if row == 0 {
                format!("{NORMAL_SENTINEL} production UIA must return this synthetic normal sentence.")
            } else if row == 1 {
                format!("{NORMAL_SECOND_SENTINEL} confirms a second visible line from real browser content.")
            } else {
                format!("LONG_SENTINEL_ROW_{row:02} synthetic long-page paragraph with enough neutral words to exercise production extraction.")
            };
            format!("<p>{text}</p>")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const DESKTOP_ALL_ACCESS: u32 = 0x000F_01FF;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;

#[repr(C)]
#[derive(Default)]
struct JobObjectBasicLimitInformation {
    per_process_time_limit: i64,
    per_job_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
#[derive(Default)]
struct JobObjectExtendedLimitInformation {
    basic: JobObjectBasicLimitInformation,
    io: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        desktop: *const u16,
        device: *const u16,
        devmode: *const c_void,
        flags: u32,
        desired_access: u32,
        security_attributes: *const c_void,
    ) -> *mut c_void;
    fn CloseDesktop(desktop: *mut c_void) -> BOOL;
    fn GetThreadDesktop(thread_id: u32) -> *mut c_void;
    fn SetThreadDesktop(desktop: *mut c_void) -> BOOL;
    fn EnumDesktopWindows(
        desktop: *mut c_void,
        callback: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    fn GetWindowDisplayAffinity(hwnd: HWND, affinity: *mut u32) -> BOOL;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn CreateJobObjectW(security_attributes: *const c_void, name: *const u16) -> HANDLE;
    fn SetInformationJobObject(
        job: HANDLE,
        information_class: u32,
        information: *const c_void,
        information_length: u32,
    ) -> BOOL;
    fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> BOOL;
    fn IsProcessInJob(process: HANDLE, job: HANDLE, result: *mut BOOL) -> BOOL;
    fn TerminateJobObject(job: HANDLE, exit_code: u32) -> BOOL;
    fn TerminateProcess(process: HANDLE, exit_code: u32) -> BOOL;
}
