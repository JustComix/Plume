#![windows_subsystem = "windows"]
mod anim;
mod app;
mod audio;
mod canvas;
mod com;
mod files;
mod fmodel;
mod fonts;
mod fshell;
mod ghost;
mod glass;
mod iconed;
mod looks;
mod menus;
mod online;
mod pkg;
mod run;
mod settings;
mod setup;
mod skin;
mod start;
mod stage;
mod tray;
mod ui;
mod update;
mod widgets;
mod win;
mod wins;
mod zipdir;

use win::*;

fn bar() -> H { unsafe { FindWindowW(wide(BAR).as_ptr(), std::ptr::null()) as H } }

/// Last line of defense: if Plume faults, give the Windows taskbar back.
unsafe extern "system" fn on_fault(e: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    let r = &*(*e).ExceptionRecord;
    log(&format!("crashed with {:#x} at +{:#x}, restoring the Windows taskbar", r.ExceptionCode, r.ExceptionAddress as usize - hinst() as usize));
    if cfg!(debug_assertions) { log(&std::backtrace::Backtrace::force_capture().to_string()) }
    wins::restore_native();
    1
}

fn main() {
    std::panic::set_hook(Box::new(|i| {
        log(&format!("panic: {i}"));
        if std::env::args().nth(1).is_none_or(|a| a == "--startup") { wins::restore_native() }
    }));
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    match std::env::args().nth(1).as_deref() {
        Some("--settings") => ui::run_settings(),
        Some("--icon") => iconed::run_icon(&std::env::args().nth(2).unwrap_or_default()),
        Some("--files") => files::run_files(),
        Some("--quit") => unsafe { PostMessageW(bar() as _, M_QUIT, 0, 0); },
        // Test builds only: plays minimize then open on one window. Arguments: window, icon rectangle, effect, milliseconds.
        #[cfg(feature = "test-input")]
        Some("--ghost") => {
            let v: Vec<i32> = std::env::args().skip(2).filter_map(|a| a.parse().ok()).collect();
            register("PlumeGhost", Some(wndproc));
            let j = ghost::Job { target: v[0] as H, kind: v[5], from: ghost::normal_rect(v[0] as H), to: RECT { left: v[1], top: v[2], right: v[3], bottom: v[4] }, vertical: false, min_s: v[6] as f32 / 1000., open_s: v[6] as f32 / 1000., bar: 0 };
            for open in [false, true] { ghost::play(j, open, !open && v.len() > 7); while ghost::active(j.target).is_some() { std::thread::sleep(std::time::Duration::from_millis(5)) } }
        }
        Some("--restore") => {
            let _ = std::fs::write(settings::dir().join("native.state"), std::fs::read_to_string(settings::dir().join("native.state")).unwrap_or("2".into()));
            wins::restore_native()
        }
        Some("--uninstall") => setup::uninstall(),
        Some("--update") => update::run(std::env::args().any(|a| a == "--auto")),
        _ if setup::is_setup() => setup::install(),
        _ => {
            // Started by hand a second time means "open settings". Started twice at sign-in means nothing.
            if bar() != 0 { if std::env::args().nth(1).as_deref() != Some("--startup") { app::open_settings() } return }
            unsafe { windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(Some(on_fault)); }
            app::run_bar()
        }
    }
}
