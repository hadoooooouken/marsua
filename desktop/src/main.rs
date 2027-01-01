#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod bridge;
mod config;
mod history;
mod i18n;
mod tray;

use app::MarsuaApp;
use eframe::egui::{self, IconData, Vec2};

const WINDOW_TITLE: &str = "marsua — Marstek Venus E GEN 3.0";
const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../assets/logo_64.rgba");

fn build_window_icon() -> IconData {
    IconData {
        rgba: WINDOW_ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    }
}

#[cfg(windows)]
mod single_instance {
    use eframe::egui;
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};

    type Handle = *mut c_void;
    type Hwnd = *mut c_void;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const WAIT_OBJECT_0: u32 = 0;
    const INFINITE: u32 = u32::MAX;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn OpenEventW(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn SetEvent(h_event: Handle) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> Hwnd;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex: Handle,
        show_event: Handle,
        stop: Arc<AtomicBool>,
        listener: Option<JoinHandle<()>>,
    }

    impl SingleInstanceGuard {
        /// Route second-instance activation through egui/winit instead of raw Win32 `ShowWindow`,
        /// which leaves winit's cached `WindowFlags::VISIBLE` stale and breaks hide-on-close.
        pub fn start_show_listener(&mut self, ctx: egui::Context) {
            if self.show_event.is_null() || self.listener.is_some() {
                return;
            }
            let event_raw = self.show_event as usize;
            let stop = Arc::clone(&self.stop);
            self.listener = Some(thread::spawn(move || {
                let handle = event_raw as Handle;
                loop {
                    let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
                    if wait != WAIT_OBJECT_0 || stop.load(Ordering::SeqCst) {
                        break;
                    }
                    crate::tray::show_main_window(&ctx);
                }
            }));
        }

        pub fn shutdown(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if !self.show_event.is_null() {
                unsafe {
                    SetEvent(self.show_event);
                }
            }
            if let Some(listener) = self.listener.take() {
                let _ = listener.join();
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            self.shutdown();
            if !self.show_event.is_null() {
                unsafe {
                    CloseHandle(self.show_event);
                }
            }
            if !self.mutex.is_null() {
                unsafe {
                    CloseHandle(self.mutex);
                }
            }
        }
    }

    pub fn acquire(window_title: &str) -> Option<SingleInstanceGuard> {
        let mutex_name = to_wide("Local\\marsua_single_instance_mutex");
        let event_name = to_wide("Local\\marsua_show_window_event");
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if mutex.is_null() {
            return Some(SingleInstanceGuard {
                mutex: std::ptr::null_mut(),
                show_event: std::ptr::null_mut(),
                stop: Arc::new(AtomicBool::new(false)),
                listener: None,
            });
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_ALREADY_EXISTS {
            let title = to_wide(window_title);
            unsafe {
                let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                if !hwnd.is_null() {
                    let mut pid: u32 = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != 0 {
                        AllowSetForegroundWindow(pid);
                    }
                    if IsWindowVisible(hwnd) != 0 {
                        SetForegroundWindow(hwnd);
                    }
                }
                let event = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
                if !event.is_null() {
                    SetEvent(event);
                    CloseHandle(event);
                }
                CloseHandle(mutex);
            }
            return None;
        }
        let show_event = unsafe { CreateEventW(std::ptr::null(), 0, 0, event_name.as_ptr()) };
        Some(SingleInstanceGuard {
            mutex,
            show_event,
            stop: Arc::new(AtomicBool::new(false)),
            listener: None,
        })
    }
}

#[cfg(not(windows))]
mod single_instance {
    use eframe::egui;

    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub fn start_show_listener(&mut self, _ctx: egui::Context) {}
        pub fn shutdown(&mut self) {}
    }

    pub fn acquire(_window_title: &str) -> Option<SingleInstanceGuard> {
        Some(SingleInstanceGuard)
    }
}

struct AppWithInstanceGuard {
    app: MarsuaApp,
    guard: single_instance::SingleInstanceGuard,
}

impl eframe::App for AppWithInstanceGuard {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.guard.shutdown();
        self.app.on_exit(gl);
    }
}

fn main() -> eframe::Result<()> {
    let Some(mut instance_guard) = single_instance::acquire(WINDOW_TITLE) else {
        return Ok(());
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(Vec2::new(1080.0, 760.0))
            .with_min_inner_size(Vec2::new(860.0, 560.0))
            .with_icon(build_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "marsua",
        options,
        Box::new(move |cc| {
            instance_guard.start_show_listener(cc.egui_ctx.clone());
            Ok(Box::new(AppWithInstanceGuard {
                app: MarsuaApp::new(cc),
                guard: instance_guard,
            }))
        }),
    )
}
