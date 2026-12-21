//! Closing an app on Windows without killing it.
//!
//! `taskkill` did this before. It blocked for minutes on a window that was not answering (Grok Build,
//! 2026-12-20), and all it can say is "close", which ZCode and many others answer by staying in the tray.
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SendMessageTimeoutW, GWL_EXSTYLE, SMTO_ABORTIFHUNG,
    WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION, WS_EX_TOOLWINDOW,
};

/// "Close so that your files can be updated": the app may save and quit, or answer no.
const ENDSESSION_CLOSEAPP: isize = 1;

/// `firmly`: what Windows itself asks when the person signs out. An app that answers no, because
/// something is unsaved, is left alone. `leftover`: the app's main program is gone already. A helper
/// without any window cannot be asked anything, so then it is ended.
pub fn ask(pids: &[u32], firmly: bool, leftover: bool) {
    let all = windows_of(pids);
    let seen: Vec<HWND> = all.iter().map(|(h, _)| *h).filter(|h| has_close_button(*h)).collect();
    if !firmly && !seen.is_empty() {
        for h in seen {
            unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
        }
        return;
    }
    let send = |h: HWND, msg: u32, yes: usize| {
        let mut answer = 0usize;
        let sent = unsafe { SendMessageTimeoutW(h, msg, yes, ENDSESSION_CLOSEAPP, SMTO_ABORTIFHUNG, 3000, &mut answer) };
        sent != 0 && answer != 0
    };
    for pid in pids {
        let own: Vec<HWND> = all.iter().filter(|(_, p)| p == pid).map(|(h, _)| *h).collect();
        if own.iter().all(|h| send(*h, WM_QUERYENDSESSION, 0)) {
            for h in &own {
                send(*h, WM_ENDSESSION, 1);
            }
        }
        if firmly && leftover && own.is_empty() {
            unsafe {
                let p = OpenProcess(PROCESS_TERMINATE, 0, *pid);
                if !p.is_null() {
                    TerminateProcess(p, 0);
                    CloseHandle(p);
                }
            }
        }
    }
}

/// A window the person sees. Not the empty helper through which OpenCode, Copilot and others get their
/// own events: it counts as visible, the message destroys it, and then the app can no longer quit
/// (OpenCode, 2026-12-20).
fn has_close_button(h: HWND) -> bool {
    unsafe { IsWindowVisible(h) != 0 && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0 }
}

fn windows_of(pids: &[u32]) -> Vec<(HWND, u32)> {
    unsafe extern "system" fn add(h: HWND, to: LPARAM) -> BOOL {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, &mut pid);
            (*(to as *mut Vec<(HWND, u32)>)).push((h, pid));
        }
        1
    }
    let mut v: Vec<(HWND, u32)> = Vec::new();
    unsafe { EnumWindows(Some(add), &mut v as *mut _ as LPARAM) };
    v.retain(|(_, p)| pids.contains(p));
    v
}
