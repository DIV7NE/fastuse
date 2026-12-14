//! Background clicks through UI Automation: run a control's click-equivalent
//! pattern (Invoke, Toggle, SelectionItem) without moving the cursor or
//! changing the foreground window. Used where posted mouse messages are
//! ignored (UWP, WPF, WinUI) and by `click_element`.

use fastuse_proto::{Error as ProtoError, ErrorCode};
use uiautomation::patterns::{UIInvokePattern, UISelectionItemPattern, UITogglePattern};
use uiautomation::types::{ControlType, Point};
use uiautomation::{UIAutomation, UIElement};

use crate::uia_pool::UiaPoolHandle;

/// Ancestors checked above the element under the point: the hit is often the
/// label or icon inside the button.
const PARENT_HOPS: usize = 2;

fn clickable(ct: ControlType) -> bool {
    matches!(
        ct,
        ControlType::Button
            | ControlType::SplitButton
            | ControlType::MenuItem
            | ControlType::Hyperlink
            | ControlType::CheckBox
            | ControlType::RadioButton
            | ControlType::TabItem
    )
}

fn uia_err(what: &str, e: impl std::fmt::Display) -> ProtoError {
    ProtoError::new(ErrorCode::Internal, format!("{what}: {e}"))
}

/// Run `el`'s click-equivalent pattern. `Ok(false)` means the control has
/// none and nothing was done; an error after the pattern call is returned
/// as is, because the action may already have happened.
pub fn invoke_element(el: &UIElement) -> Result<bool, ProtoError> {
    let Ok(ct) = el.get_control_type() else { return Ok(false) };
    if !clickable(ct) || !el.is_enabled().unwrap_or(false) {
        return Ok(false);
    }
    if let Ok(p) = el.get_pattern::<UIInvokePattern>() {
        p.invoke().map_err(|e| uia_err("Invoke", e))?;
        return Ok(true);
    }
    if let Ok(p) = el.get_pattern::<UITogglePattern>() {
        p.toggle().map_err(|e| uia_err("Toggle", e))?;
        return Ok(true);
    }
    if let Ok(p) = el.get_pattern::<UISelectionItemPattern>() {
        p.select().map_err(|e| uia_err("SelectionItem.Select", e))?;
        return Ok(true);
    }
    Ok(false)
}

fn invoke_at_point(uia: &UIAutomation, x: i32, y: i32) -> Result<bool, ProtoError> {
    let Ok(mut el) = uia.element_from_point(Point::new(x, y)) else { return Ok(false) };
    let walker = uia.get_raw_view_walker().map_err(|e| uia_err("raw view walker", e))?;
    for hop in 0..=PARENT_HOPS {
        if invoke_element(&el)? {
            return Ok(true);
        }
        if hop == PARENT_HOPS {
            break;
        }
        match walker.get_parent(&el) {
            Ok(p) => el = p,
            Err(_) => break,
        }
    }
    Ok(false)
}

/// Click the control at screen point `(x, y)` through UI Automation.
/// `Ok(false)`: no clickable control there, nothing was done.
pub fn invoke_at(pool: &UiaPoolHandle, x: i32, y: i32) -> Result<bool, ProtoError> {
    pool.run(move |uia| invoke_at_point(uia, x, y))
}
