//! Background input: messages posted to the target window, so the real cursor
//! does not move and the foreground window does not change.
//!
//! Ported from DeepSeek Harness's Windows Computer Use helper
//! (`packages/computer-use/cua-windows/native/entry/Input.cs`, MIT licence).
//!
//! Route selection happens before anything is sent: [`Bg::Skip`] means nothing
//! was dispatched and the caller may fall back to `SendInput`. Once a message
//! is posted there is no fallback, because `PostMessage` cannot report whether
//! the target acted on it and a second route would act twice.

use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use fastuse_proto::{Error as ProtoError, ErrorCode, InputMode, InputRoute};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardState, MapVirtualKeyExW, SetFocus, SetKeyboardState,
    VkKeyScanExW, MAPVK_VK_TO_VSC_EX, VK_CONTROL, VK_F10, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetAncestor, GetClassLongPtrW, GetClassNameW, GetForegroundWindow,
    GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, PostMessageW, WindowFromPoint,
    CS_DBLCLKS, CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT,
    GA_ROOT, GCL_STYLE, GUITHREADINFO,
    WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;

use crate::input::backend::{InputAction, InputBackend, MouseButton, Point, ScrollDirection};

/// Outcome of a background attempt that did not fail.
#[derive(Debug, PartialEq, Eq)]
pub enum Bg {
    /// The input was posted to the target.
    Done,
    /// The target does not accept background input; nothing was sent.
    Skip(String),
}

/// Posted messages carry no keyboard-state snapshot; give the target time to
/// read the state we set before the next message changes it (DSH: 50 ms).
const HOLD: Duration = Duration::from_millis(50);
const DRAG_STEPS: u32 = 20;
const WHEEL_DELTA: i32 = 120;
// MK_* key-state flags for mouse message wParam (WinUser.h).
const MK_LBUTTON: usize = 0x01;
const MK_RBUTTON: usize = 0x02;
const MK_SHIFT: usize = 0x04;
const MK_CONTROL: usize = 0x08;
const MK_MBUTTON: usize = 0x10;

/// Window classes whose mouse handling ignores posted messages: UWP, WPF and
/// WinUI read pointer input from the system (DSH known limits), games read raw
/// input, and the shell and menus run their own tracking loops.
const MOUSE_BLOCKED: &[&str] = &[
    "ApplicationFrameWindow",
    "Windows.UI.Core.CoreWindow",
    "HwndWrapper[",
    "WinUIDesktopWin32WindowClass",
    "Microsoft.UI.Content.DesktopChildSiteBridge",
    "Windows.UI.Composition.DesktopWindowContentBridge",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "#32768",
    "UnityWndClass",
    "UnrealWindow",
    "Valve001",
    "GLFW30",
];

/// Classes where posted mouse input is ignored because of the UI framework,
/// not the app: a plain click there can still go through UI Automation.
const FRAMEWORK_BLOCKED: &[&str] = &[
    "ApplicationFrameWindow",
    "Windows.UI.Core.CoreWindow",
    "HwndWrapper[",
    "WinUIDesktopWin32WindowClass",
    "Microsoft.UI.Content.DesktopChildSiteBridge",
    "Windows.UI.Composition.DesktopWindowContentBridge",
];

/// UWP input threads cannot be attached, and games read raw input.
const KEYBOARD_BLOCKED: &[&str] = &[
    "ApplicationFrameWindow",
    "Windows.UI.Core.CoreWindow",
    "UnityWndClass",
    "UnrealWindow",
    "Valve001",
    "GLFW30",
];

/// Shell drags use OLE drag-and-drop, which reads the real mouse. Chromium and
/// Electron drop a drag whose button is not really down: posted drags report
/// success there but move nothing (verified on an HTML range input).
const DRAG_BLOCKED: &[&str] = &[
    "CabinetWClass",
    "DirectUIHWND",
    "SysListView32",
    "SysTreeView32",
    "Chrome_RenderWidgetHostHWND",
    "Chrome_WidgetWin_1",
];

static DEFAULT_MODE: AtomicU8 = AtomicU8::new(0);
/// Top-level window that received the last background click; keys follow it.
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Processes the caller has steered to system input with `input_mode:
/// foreground`. Kept for the daemon's lifetime.
static FOREGROUND_ONLY: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

fn mode_to_u8(m: InputMode) -> u8 {
    match m {
        InputMode::Auto => 0,
        InputMode::Background => 1,
        InputMode::Foreground => 2,
    }
}

/// Mode used by requests that carry none (legacy CLI requests, click-element).
pub fn set_default_mode(m: InputMode) {
    DEFAULT_MODE.store(mode_to_u8(m), Ordering::Relaxed);
}

/// See [`set_default_mode`].
pub fn default_mode() -> InputMode {
    match DEFAULT_MODE.load(Ordering::Relaxed) {
        1 => InputMode::Background,
        2 => InputMode::Foreground,
        _ => InputMode::Auto,
    }
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// Remember the window keys should go to.
pub fn set_target(top: HWND) {
    TARGET.store(top.0 as isize, Ordering::Relaxed);
}

/// Forget the background target; keys then go to the foreground window.
/// Call whenever the foreground is set on purpose (focus, launch, system click).
pub fn clear_target() {
    TARGET.store(0, Ordering::Relaxed);
}

/// The remembered background target, if that window still exists.
pub fn target() -> Option<HWND> {
    let raw = TARGET.load(Ordering::Relaxed);
    if raw == 0 {
        return None;
    }
    let h = hwnd(raw);
    if unsafe { IsWindow(Some(h)) }.as_bool() {
        Some(h)
    } else {
        clear_target();
        None
    }
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Record an explicit mode choice for the process owning `h`: `foreground`
/// marks it system-input only for the rest of the session (the caller saw a
/// background action have no effect), `background` clears the mark.
pub fn remember_mode(mode: InputMode, h: HWND) {
    let pid = pid_of(h);
    if pid == 0 {
        return;
    }
    let mut set = FOREGROUND_ONLY.lock().unwrap();
    let set = set.get_or_insert_with(HashSet::new);
    match mode {
        InputMode::Foreground => {
            set.insert(pid);
        }
        InputMode::Background => {
            set.remove(&pid);
        }
        InputMode::Auto => {}
    }
}

fn foreground_only(h: HWND) -> bool {
    let pid = pid_of(h);
    FOREGROUND_ONLY
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.contains(&pid))
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// True when `class` matches an entry of `list` (an entry ending in `[` is a prefix).
pub fn class_matches(class: &str, list: &[&str]) -> bool {
    list.iter()
        .any(|e| if e.ends_with('[') { class.starts_with(e) } else { class == *e })
}

/// Top-level window under a screen point.
pub fn root_at(at: Point) -> Option<HWND> {
    let hit = unsafe { WindowFromPoint(POINT { x: at.x, y: at.y }) };
    if hit.0.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    (!root.0.is_null()).then_some(root)
}

/// Where a background mouse message for `at` goes.
pub struct MouseTarget {
    /// Top-level window under the point.
    pub root: HWND,
    /// Deepest enabled, visible child of `root` under the point.
    pub recipient: HWND,
}

/// Decide whether a mouse action at `at` can go by window messages.
pub fn mouse_target(at: Point) -> Result<MouseTarget, String> {
    let root = root_at(at).ok_or("no window under the point")?;
    if foreground_only(root) {
        return Err("process was switched to input_mode foreground".into());
    }
    let mut recipient = root;
    loop {
        let rc = class_name(recipient);
        if class_matches(&rc, MOUSE_BLOCKED) {
            return Err(format!("window class {rc} ignores posted mouse input"));
        }
        let mut p = POINT { x: at.x, y: at.y };
        if !unsafe { ScreenToClient(recipient, &mut p) }.as_bool() {
            return Err("window coordinates unavailable".into());
        }
        let child = unsafe {
            ChildWindowFromPointEx(
                recipient,
                p,
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            )
        };
        if child.0.is_null() {
            // Title bar, borders and caption buttons are handled by the
            // system from real input only.
            return Err("point is outside the window's client area".into());
        }
        if child == recipient {
            return Ok(MouseTarget { root, recipient });
        }
        recipient = child;
    }
}

/// True when posted mouse input at `at` is refused only because of the UI
/// framework, so a plain click may still go through UI Automation.
pub fn framework_blocks_mouse(at: Point) -> bool {
    let Some(root) = root_at(at) else { return false };
    if foreground_only(root) {
        return false;
    }
    let hit = unsafe { WindowFromPoint(POINT { x: at.x, y: at.y }) };
    class_matches(&class_name(root), FRAMEWORK_BLOCKED)
        || class_matches(&class_name(hit), FRAMEWORK_BLOCKED)
}

fn client_lparam(recipient: HWND, at: Point) -> Result<LPARAM, ProtoError> {
    let mut p = POINT { x: at.x, y: at.y };
    if !unsafe { ScreenToClient(recipient, &mut p) }.as_bool() {
        return Err(ProtoError::new(ErrorCode::WindowNotFound, "target window closed during input"));
    }
    Ok(point_lparam(p.x, p.y))
}

/// `MAKELPARAM(x, y)` with each coordinate truncated to 16 bits.
pub fn point_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as i32 as isize)
}

fn post(h: HWND, msg: u32, wp: usize, lp: LPARAM) -> bool {
    unsafe { PostMessageW(Some(h), msg, WPARAM(wp), lp) }.is_ok()
}

/// Modifier VKs as they appear in a chord or click modifier list.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Mods {
    /// Ctrl held.
    pub ctrl: bool,
    /// Shift held.
    pub shift: bool,
    /// Alt held.
    pub alt: bool,
    /// Win held. Not deliverable by window messages.
    pub win: bool,
}

impl From<crate::input::sendinput::Modifiers> for Mods {
    fn from(m: crate::input::sendinput::Modifiers) -> Self {
        Self { ctrl: m.ctrl, shift: m.shift, alt: m.alt, win: m.win }
    }
}

/// Generic VK for a sided modifier: key messages from a real keyboard carry
/// `VK_CONTROL`/`VK_SHIFT`/`VK_MENU`, never the left/right variants.
pub fn generic_vk(vk: u16) -> u16 {
    match vk {
        0xA0 | 0xA1 => VK_SHIFT.0,
        0xA2 | 0xA3 => VK_CONTROL.0,
        0xA4 | 0xA5 => VK_MENU.0,
        _ => vk,
    }
}

fn set_state(state: &mut [u8; 256], vk: u16, down: bool) {
    let codes: &[u16] = match generic_vk(vk) {
        x if x == VK_SHIFT.0 => &[VK_SHIFT.0, VK_LSHIFT.0],
        x if x == VK_CONTROL.0 => &[VK_CONTROL.0, VK_LCONTROL.0],
        x if x == VK_MENU.0 => &[VK_MENU.0, VK_LMENU.0],
        _ => std::slice::from_ref(&vk),
    };
    for &c in codes {
        let b = &mut state[c as usize & 0xFF];
        *b = if down { *b | 0x80 } else { *b & 0x7F };
    }
}

/// Run `f` with this thread attached to `top`'s input queue. `f` gets the
/// target thread id and the control that has keyboard focus in that thread.
/// Fails before anything is sent when the queue cannot be attached (UWP,
/// another desktop, a hung or exiting thread).
fn with_attached<T>(
    top: HWND,
    f: impl FnOnce(u32, HWND, &mut [u8; 256]) -> T,
) -> Result<T, String> {
    let target_thread = unsafe { GetWindowThreadProcessId(top, None) };
    if target_thread == 0 {
        return Err("target window is gone".into());
    }
    let me = unsafe { GetCurrentThreadId() };
    if !unsafe { AttachThreadInput(me, target_thread, true) }.as_bool() {
        return Err("could not attach to the target's input thread".into());
    }
    let out = (|| {
        // The top-level's WM_SETFOCUS restores focus to its last focused child.
        let _ = unsafe { SetFocus(Some(top)) };
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let recipient = if unsafe { GetGUIThreadInfo(target_thread, &mut info) }.is_ok()
            && !info.hwndFocus.0.is_null()
        {
            info.hwndFocus
        } else {
            top
        };
        let mut state = [0u8; 256];
        if unsafe { GetKeyboardState(&mut state) }.is_err() {
            return Err("could not read the attached keyboard state".to_string());
        }
        Ok(f(target_thread, recipient, &mut state))
    })();
    unsafe {
        let _ = AttachThreadInput(me, target_thread, false);
    }
    out
}

/// Some targets activate themselves when they handle a background click
/// (Chromium on a posted button-down, UWP apps on a UIA pattern call). The
/// action has already been delivered, so give the foreground back to the
/// window the user had. Posted messages are handled asynchronously, hence
/// the short watch instead of a single check, run off the caller's thread so
/// the action returns at once. A popup the click opened (menu, dropdown) is
/// left in front: taking focus away would close it.
pub fn hand_back_foreground(before: HWND, target_root: HWND) {
    if before.0.is_null() || before == target_root {
        return;
    }
    let (before, target_root) = (before.0 as usize, target_root.0 as usize);
    std::thread::spawn(move || {
        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(10));
            let now = unsafe { GetForegroundWindow() }.0 as usize;
            if now != before {
                if now == target_root {
                    let _ = crate::window::focus::bring_to_front(before as u64);
                }
                return;
            }
        }
    });
}

fn button_msgs(b: MouseButton) -> (u32, u32, u32, usize) {
    match b {
        MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, MK_LBUTTON),
        MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, WM_RBUTTONDBLCLK, MK_RBUTTON),
        MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MBUTTONDBLCLK, MK_MBUTTON),
    }
}

/// Post a click at `at`.
pub fn click(at: Point, button: MouseButton, count: u8, mods: Mods) -> Result<Bg, ProtoError> {
    if mods.win {
        return Ok(Bg::Skip("the Win modifier needs system input".into()));
    }
    let t = match mouse_target(at) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    let before = unsafe { GetForegroundWindow() };
    let lp = client_lparam(t.recipient, at)?;
    let (down, up, dbl, mask) = button_msgs(button);
    let dblclks = unsafe { GetClassLongPtrW(t.recipient, GCL_STYLE) } & CS_DBLCLKS.0 as usize != 0;
    let mk = mod_mask(mods);
    let body = |state: Option<&mut [u8; 256]>| -> Result<Bg, ProtoError> {
        if let Some(state) = state {
            hold_mods(state, mods);
        }
        // The first post doubles as the access check: when it fails nothing
        // has reached the target yet, so system input may still be used.
        if !post(t.recipient, WM_MOUSEMOVE, mk, lp) {
            return Ok(Bg::Skip("the target refused posted messages".into()));
        }
        for i in 0..count.max(1) {
            let d = if dblclks && i % 2 == 1 { dbl } else { down };
            post(t.recipient, d, mask | mk, lp);
            post(t.recipient, up, mk, lp);
            if i + 1 < count {
                std::thread::sleep(HOLD);
            }
        }
        Ok(Bg::Done)
    };
    let result = if mods == Mods::default() {
        body(None)
    } else {
        match with_attached(t.root, |_, _, state| {
            let r = body(Some(state));
            std::thread::sleep(HOLD);
            release_mods(state, mods);
            r
        }) {
            Ok(r) => r,
            Err(reason) => return Ok(Bg::Skip(reason)),
        }
    };
    if result == Ok(Bg::Done) {
        // A right click usually opens a context menu, which needs the focus.
        if button != MouseButton::Right {
            hand_back_foreground(before, t.root);
        }
        set_target(t.root);
    }
    result
}

fn mod_mask(m: Mods) -> usize {
    (if m.shift { MK_SHIFT } else { 0 }) | (if m.ctrl { MK_CONTROL } else { 0 })
}

fn hold_mods(state: &mut [u8; 256], m: Mods) {
    for (on, vk) in [(m.ctrl, VK_CONTROL.0), (m.shift, VK_SHIFT.0), (m.alt, VK_MENU.0)] {
        if on {
            set_state(state, vk, true);
        }
    }
    let _ = unsafe { SetKeyboardState(state) };
}

fn release_mods(state: &mut [u8; 256], m: Mods) {
    for (on, vk) in [(m.ctrl, VK_CONTROL.0), (m.shift, VK_SHIFT.0), (m.alt, VK_MENU.0)] {
        if on {
            set_state(state, vk, false);
        }
    }
    let _ = unsafe { SetKeyboardState(state) };
}

/// Post a hover move to `at`. Does not change the keyboard target.
pub fn mouse_move(at: Point) -> Result<Bg, ProtoError> {
    let t = match mouse_target(at) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    let lp = client_lparam(t.recipient, at)?;
    if !post(t.recipient, WM_MOUSEMOVE, 0, lp) {
        return Ok(Bg::Skip("the target refused posted messages".into()));
    }
    Ok(Bg::Done)
}

/// Post a drag from `from` to `to` inside one window.
pub fn drag(from: Point, to: Point, button: MouseButton, mods: Mods) -> Result<Bg, ProtoError> {
    if mods != Mods::default() {
        return Ok(Bg::Skip("modifier drags need system input".into()));
    }
    let t = match mouse_target(from) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    if root_at(to) != Some(t.root) {
        return Ok(Bg::Skip("drag crosses windows (OLE drag-and-drop reads the real mouse)".into()));
    }
    let mut h = t.recipient;
    loop {
        if class_matches(&class_name(h), DRAG_BLOCKED) {
            return Ok(Bg::Skip(format!("window class {} drags through OLE", class_name(h))));
        }
        if h == t.root {
            break;
        }
        h = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(h) }.unwrap_or(t.root);
    }
    let before = unsafe { GetForegroundWindow() };
    let (down, up, _, mask) = button_msgs(button);
    let lp0 = client_lparam(t.recipient, from)?;
    if !post(t.recipient, WM_MOUSEMOVE, 0, lp0) {
        return Ok(Bg::Skip("the target refused posted messages".into()));
    }
    post(t.recipient, down, mask, lp0);
    let step = Duration::from_millis(10);
    for i in 1..=DRAG_STEPS {
        std::thread::sleep(step);
        let p = Point {
            x: from.x + (to.x - from.x) * i as i32 / DRAG_STEPS as i32,
            y: from.y + (to.y - from.y) * i as i32 / DRAG_STEPS as i32,
        };
        // Coordinates may leave the recipient; mouse capture semantics apply.
        let mut c = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(t.recipient, &mut c);
        }
        post(t.recipient, WM_MOUSEMOVE, mask, point_lparam(c.x, c.y));
    }
    let mut c = POINT { x: to.x, y: to.y };
    unsafe {
        let _ = ScreenToClient(t.recipient, &mut c);
    }
    post(t.recipient, up, 0, point_lparam(c.x, c.y));
    hand_back_foreground(before, t.root);
    set_target(t.root);
    Ok(Bg::Done)
}

/// Post wheel ticks at `at`. Wheel messages carry screen coordinates.
pub fn scroll(at: Point, direction: ScrollDirection, amount: i32, mods: Mods) -> Result<Bg, ProtoError> {
    if mods != Mods::default() {
        return Ok(Bg::Skip("modifier scrolls need system input".into()));
    }
    let t = match mouse_target(at) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    let (msg, sign) = match direction {
        ScrollDirection::Up => (WM_MOUSEWHEEL, 1),
        ScrollDirection::Down => (WM_MOUSEWHEEL, -1),
        ScrollDirection::Right => (WM_MOUSEHWHEEL, 1),
        ScrollDirection::Left => (WM_MOUSEHWHEEL, -1),
    };
    let lp = point_lparam(at.x, at.y);
    let wp = (((sign * WHEEL_DELTA) as u16 as usize) << 16) as usize;
    for i in 0..amount.max(1) {
        if !post(t.recipient, msg, wp, lp) {
            if i == 0 {
                return Ok(Bg::Skip("the target refused posted messages".into()));
            }
            return Err(ProtoError::new(ErrorCode::Internal, "target stopped accepting wheel messages"));
        }
    }
    Ok(Bg::Done)
}

/// Window that background keys go to: the remembered target, or with
/// `input_mode: background` the foreground window.
fn keyboard_window(mode: InputMode) -> Result<HWND, String> {
    let top = match target() {
        Some(t) => t,
        None if mode == InputMode::Background => {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() {
                return Err("no window to send keys to".into());
            }
            fg
        }
        None => return Err("no background target; keys go to the foreground window".into()),
    };
    let class = class_name(top);
    if class_matches(&class, KEYBOARD_BLOCKED) {
        return Err(format!("window class {class} ignores posted keyboard input"));
    }
    if foreground_only(top) {
        return Err("process was switched to input_mode foreground".into());
    }
    Ok(top)
}

/// Text as `WM_CHAR` units: one per UTF-16 code unit, newlines as CR.
pub fn char_units(text: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut prev_cr = false;
    for u in text.encode_utf16() {
        match u {
            0x0A if prev_cr => {}
            0x0A => out.push(0x0D),
            _ => out.push(u),
        }
        prev_cr = u == 0x0D;
    }
    out
}

/// Post `text` to the keyboard window. `interval` returns the pause after each unit.
pub fn type_text(
    text: &str,
    mode: InputMode,
    mut interval: impl FnMut(usize) -> Duration,
) -> Result<Bg, ProtoError> {
    if text.contains('\0') {
        return Err(ProtoError::new(ErrorCode::Internal, "text cannot contain NUL"));
    }
    let top = match keyboard_window(mode) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    let recipient = match with_attached(top, |_, recipient, _| recipient) {
        Ok(r) => r,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    for (i, u) in char_units(text).into_iter().enumerate() {
        if !post(recipient, WM_CHAR, u as usize, LPARAM(1)) {
            if i == 0 {
                return Ok(Bg::Skip("the target refused posted messages".into()));
            }
            return Err(ProtoError::new(ErrorCode::Internal, "target stopped accepting typed text"));
        }
        let d = interval(i);
        if !d.is_zero() {
            std::thread::sleep(d);
        }
    }
    Ok(Bg::Done)
}

/// `lParam` for key messages: repeat 1, scan code, extended bit, the context
/// bit while Alt is held (DefWindowProc acts on Alt+F4 and Alt+Space only with
/// it set), and for key-up the previous-state and transition bits.
pub fn key_lparam(scan_ex: u32, extended: bool, up: bool, alt_held: bool) -> LPARAM {
    let mut p = 1u32 | ((scan_ex & 0xFF) << 16);
    if extended || (scan_ex & 0xFF00) == 0xE000 {
        p |= 1 << 24;
    }
    if alt_held {
        p |= 1 << 29;
    }
    if up {
        p |= (1 << 30) | (1 << 31);
    }
    LPARAM(p as i32 as isize)
}

/// Chords the shell or a system hook handles from the real keyboard; posting
/// them to a window does nothing.
pub fn shell_hotkey(vks: &[u16]) -> Option<&'static str> {
    const TAB: u16 = 0x09;
    const ESC: u16 = 0x1B;
    const SNAPSHOT: u16 = 0x2C;
    let has = |v: u16| vks.iter().any(|&k| generic_vk(k) == v);
    if has(VK_MENU.0) && has(TAB) {
        Some("Alt+Tab")
    } else if has(VK_MENU.0) && has(ESC) {
        Some("Alt+Esc")
    } else if has(VK_CONTROL.0) && has(ESC) {
        Some("Ctrl+Esc")
    } else if has(SNAPSHOT) {
        Some("PrintScreen")
    } else {
        None
    }
}

fn is_extended_vk(vk: u16) -> bool {
    // PageUp..Delete arrows/navigation block and Num Lock (DSH ResolveKey).
    (0x21..=0x2E).contains(&vk) || vk == 0x90
}

/// Post a chord: VKs pressed in order, released in reverse, `repeat` times.
pub fn key_chord(vks: &[u16], repeat: u32, mode: InputMode) -> Result<Bg, ProtoError> {
    if vks.iter().any(|&v| v == VK_LWIN.0 || v == VK_RWIN.0) {
        return Ok(Bg::Skip("Win key chords are handled by the shell from system input".into()));
    }
    if let Some(name) = shell_hotkey(vks) {
        return Ok(Bg::Skip(format!("{name} is handled by the shell from system input")));
    }
    let top = match keyboard_window(mode) {
        Ok(t) => t,
        Err(r) => return Ok(Bg::Skip(r)),
    };
    let r = with_attached(top, |thread, recipient, state| {
        let layout = unsafe { GetKeyboardLayout(thread) };
        let vks: Vec<u16> = vks.iter().map(|&v| generic_vk(v)).collect();
        let repeats = repeat.max(1);
        let per_repeat = vks.len() * 2;
        for rep in 0..repeats {
            let events = vks.iter().map(|&v| (v, true)).chain(vks.iter().rev().map(|&v| (v, false)));
            let mut alt_held = false;
            for (i, (vk, down)) in events.enumerate() {
                if vk == VK_MENU.0 {
                    alt_held = down;
                }
                set_state(state, vk, down);
                let _ = unsafe { SetKeyboardState(state) };
                let scan = unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC_EX, Some(layout)) };
                let sys = alt_held || vk == VK_F10.0;
                let msg = match (down, sys) {
                    (true, false) => WM_KEYDOWN,
                    (false, false) => WM_KEYUP,
                    (true, true) => WM_SYSKEYDOWN,
                    (false, true) => WM_SYSKEYUP,
                };
                post(recipient, msg, vk as usize, key_lparam(scan, is_extended_vk(vk), !down, alt_held));
                // After the final key-up the state we set equals the released
                // state, so nothing is left for the target to read.
                if !(rep + 1 == repeats && i + 1 == per_repeat) {
                    std::thread::sleep(HOLD);
                }
            }
        }
    });
    match r {
        Ok(()) => Ok(Bg::Done),
        Err(reason) => Ok(Bg::Skip(reason)),
    }
}

/// VKs for a parsed chord. A character key resolves through the target
/// window's keyboard layout and may add Shift/Ctrl/Alt.
pub fn chord_vks(chord: &fastuse_proto::Chord) -> Option<Vec<u16>> {
    let mut vks: Vec<u16> = chord.mods.iter().map(|m| m.vk()).collect();
    match chord.key {
        fastuse_proto::ChordKey::Vk(vk) => vks.push(vk),
        fastuse_proto::ChordKey::Unicode(c) => {
            let mut buf = [0u16; 2];
            let units = c.encode_utf16(&mut buf);
            if units.len() != 1 {
                return None;
            }
            let thread = target().map(|t| unsafe { GetWindowThreadProcessId(t, None) }).unwrap_or(0);
            let layout = unsafe { GetKeyboardLayout(thread) };
            let mapped = unsafe { VkKeyScanExW(units[0], layout) };
            if mapped == -1 {
                return None;
            }
            for (bit, vk) in [(0x100, VK_SHIFT.0), (0x200, VK_CONTROL.0), (0x400, VK_MENU.0)] {
                if mapped as u16 & bit != 0 && !vks.contains(&vk) {
                    vks.push(vk);
                }
            }
            vks.push(mapped as u16 & 0xFF);
        }
    }
    Some(vks)
}

/// Choose and run a route. Falls back to `system` only when the background
/// attempt sent nothing; a background error is returned as is.
pub fn route(
    mode: InputMode,
    background: impl FnOnce() -> Result<Bg, ProtoError>,
    system: impl FnOnce() -> Result<(), ProtoError>,
) -> Result<InputRoute, ProtoError> {
    if mode == InputMode::Foreground {
        system()?;
        return Ok(InputRoute::System);
    }
    match background()? {
        Bg::Done => Ok(InputRoute::WindowMessage),
        Bg::Skip(reason) if mode == InputMode::Background => Err(ProtoError::new(
            ErrorCode::BackgroundUnavailable,
            format!("background input unavailable: {reason}"),
        )
        .with_hint("retry with input_mode auto or foreground")),
        Bg::Skip(reason) => {
            tracing::debug!(%reason, "background input skipped; using system input");
            system()?;
            Ok(InputRoute::System)
        }
    }
}

/// Keyboard route: when the remembered target cannot take posted keys, bring
/// it to the front first so system input still reaches the intended window.
pub fn route_keys(
    mode: InputMode,
    background: impl FnOnce() -> Result<Bg, ProtoError>,
    system: impl FnOnce() -> Result<(), ProtoError>,
) -> Result<InputRoute, ProtoError> {
    let pending = target();
    route(mode, background, || {
        if let Some(t) = pending {
            crate::window::focus::focus_window(t.0 as u64)?;
            clear_target();
        }
        system()
    })
}

/// Run one backend action with background-first routing.
pub fn dispatch(
    action: InputAction,
    mode: InputMode,
    backend: &dyn InputBackend,
) -> Result<InputRoute, ProtoError> {
    let sys = |a: InputAction| {
        move || {
            backend
                .dispatch(a)
                .map_err(|e| ProtoError::new(ErrorCode::Internal, format!("backend dispatch: {e}")))
        }
    };
    let mouse_sys = |a: InputAction| {
        let run = sys(a);
        move || {
            clear_target();
            run()
        }
    };
    match &action {
        InputAction::MouseClick { at, button, count, modifiers, .. } => {
            let (at, button, count, mods) = (*at, *button, *count, Mods::from(modifiers.clone()));
            route(mode, || click(at, button, count, mods), mouse_sys(action))
        }
        InputAction::MouseMove { to, .. } => {
            let to = *to;
            route(mode, || mouse_move(to), sys(action))
        }
        InputAction::Drag { from, to, button, modifiers, .. } => {
            let (from, to, button, mods) = (*from, *to, *button, Mods::from(modifiers.clone()));
            route(mode, || drag(from, to, button, mods), mouse_sys(action))
        }
        InputAction::Scroll { at, direction, amount } => {
            let (at, direction, amount) = (*at, *direction, *amount);
            route(mode, || scroll(at, direction, amount, Mods::default()), sys(action))
        }
        InputAction::KeyType { text, profile } => {
            let text = text.clone();
            let intervals = if profile.humanize {
                crate::input::humanize::typing_intervals(
                    text.encode_utf16().count(),
                    profile.mean_interval_ms,
                    profile.interval_stddev_ms,
                )
            } else {
                Vec::new()
            };
            route_keys(
                mode,
                || {
                    type_text(&text, mode, |i| {
                        Duration::from_millis(intervals.get(i).copied().unwrap_or(0) as u64)
                    })
                },
                sys(action),
            )
        }
        InputAction::KeyChord { keys, hold_ms: None } => {
            let keys = keys.clone();
            route_keys(mode, || key_chord(&keys, 1, mode), sys(action))
        }
        // Held keys and split button presses keep their state in the real
        // input queue between calls; they stay on system input.
        InputAction::KeyChord { .. } | InputAction::MouseDown { .. } | InputAction::MouseUp { .. } => {
            if mode == InputMode::Background {
                return Err(ProtoError::new(
                    ErrorCode::BackgroundUnavailable,
                    "held keys and separate mouse down/up have no background route",
                ));
            }
            sys(action)()?;
            Ok(InputRoute::System)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn route_falls_back_only_on_skip() {
        let sys_ran = Cell::new(false);
        let r = route(InputMode::Auto, || Ok(Bg::Skip("x".into())), || {
            sys_ran.set(true);
            Ok(())
        });
        assert_eq!(r.unwrap(), InputRoute::System);
        assert!(sys_ran.get());

        let sys_ran = Cell::new(false);
        let r = route(InputMode::Auto, || Ok(Bg::Done), || {
            sys_ran.set(true);
            Ok(())
        });
        assert_eq!(r.unwrap(), InputRoute::WindowMessage);
        assert!(!sys_ran.get(), "system input after a posted action would act twice");
    }

    #[test]
    fn route_never_falls_back_after_background_error() {
        let sys_ran = Cell::new(false);
        let r = route(
            InputMode::Auto,
            || Err(ProtoError::new(ErrorCode::Internal, "partial")),
            || {
                sys_ran.set(true);
                Ok(())
            },
        );
        assert!(r.is_err());
        assert!(!sys_ran.get());
    }

    #[test]
    fn route_modes() {
        let r = route(InputMode::Background, || Ok(Bg::Skip("uwp".into())), || panic!("system used"));
        assert_eq!(r.unwrap_err().code, ErrorCode::BackgroundUnavailable);
        let r = route(InputMode::Foreground, || panic!("background used"), || Ok(()));
        assert_eq!(r.unwrap(), InputRoute::System);
    }

    #[test]
    fn class_lists() {
        assert!(class_matches("HwndWrapper[App;;1234]", MOUSE_BLOCKED));
        assert!(class_matches("ApplicationFrameWindow", MOUSE_BLOCKED));
        assert!(!class_matches("Notepad", MOUSE_BLOCKED));
        assert!(!class_matches("Chrome_RenderWidgetHostHWND", MOUSE_BLOCKED));
        assert!(!class_matches("HwndWrapper", MOUSE_BLOCKED));
        assert!(class_matches("Chrome_WidgetWin_1", DRAG_BLOCKED));
        assert!(!class_matches("Chrome_WidgetWin_1", MOUSE_BLOCKED));
    }

    #[test]
    fn key_lparam_bits() {
        assert_eq!(key_lparam(0x1E, false, false, false).0, 0x001E_0001);
        assert_eq!(key_lparam(0x1E, false, true, false).0 as u32, 0xC01E_0001);
        assert_eq!(key_lparam(0xE04B, false, false, false).0, 0x014B_0001);
        assert_eq!(key_lparam(0x3E, false, false, true).0, 0x203E_0001);
    }

    #[test]
    fn shell_hotkeys_skip_posting() {
        let alt = fastuse_proto::ModKey::Alt.vk();
        let ctrl = fastuse_proto::ModKey::Ctrl.vk();
        assert_eq!(shell_hotkey(&[alt, 0x09]), Some("Alt+Tab"));
        assert_eq!(shell_hotkey(&[ctrl, 0x1B]), Some("Ctrl+Esc"));
        assert_eq!(shell_hotkey(&[0x2C]), Some("PrintScreen"));
        assert_eq!(shell_hotkey(&[alt, 0x73]), None);
        assert_eq!(shell_hotkey(&[ctrl, 0x41]), None);
    }

    #[test]
    fn point_lparam_packs_signed_coordinates() {
        assert_eq!(point_lparam(10, 20).0, 0x0014_000A);
        assert_eq!(point_lparam(-1, 0).0, 0x0000_FFFF);
    }

    #[test]
    fn sided_modifiers_post_generic_vks() {
        assert_eq!(generic_vk(fastuse_proto::ModKey::Ctrl.vk()), VK_CONTROL.0);
        assert_eq!(generic_vk(fastuse_proto::ModKey::Shift.vk()), VK_SHIFT.0);
        assert_eq!(generic_vk(fastuse_proto::ModKey::Alt.vk()), VK_MENU.0);
        assert_eq!(generic_vk(0x41), 0x41);
        let mut s = [0u8; 256];
        set_state(&mut s, fastuse_proto::ModKey::Ctrl.vk(), true);
        assert_eq!(s[VK_CONTROL.0 as usize] & 0x80, 0x80);
    }

    #[test]
    fn newlines_become_carriage_returns() {
        assert_eq!(char_units("a\nb"), vec![0x61, 0x0D, 0x62]);
        assert_eq!(char_units("a\r\nb"), vec![0x61, 0x0D, 0x62]);
        assert_eq!(char_units("é"), vec![0xE9]);
    }
}
