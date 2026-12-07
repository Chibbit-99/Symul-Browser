//! Window UI access to the real CEF per-WebContents audio mute flag.

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;

const KEY_M: i32 = 77;
const REQUIRED: u32 =
    EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0 | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0;
const MODIFIER_MASK: u32 = REQUIRED
    | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AudioKey {
    Toggle,
    IgnoreRepeat,
}

/// Only the active BrowserView InputHandler should call this. Unmatched keys,
/// editable documents and Chromium's char/release presentations are untouched.
pub(super) fn shortcut(event: &KeyboardInputEvent, editable: bool) -> Option<AudioKey> {
    if editable
        || event.type_ != KeyEventType::RAWKEYDOWN
        || event.windows_key_code != KEY_M
        || event.modifiers & MODIFIER_MASK != REQUIRED
    {
        return None;
    }
    Some(
        if event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 != 0 {
            AudioKey::IgnoreRepeat
        } else {
            AudioKey::Toggle
        },
    )
}

/// Legacy CEF Views keyboard presentation; it is a separate scope from
/// the active BrowserView shortcut and never dispatches to that route.
pub(super) fn live_search_shortcut(event: &KeyEvent) -> Option<AudioKey> {
    if event.type_ != KeyEventType::RAWKEYDOWN
        || event.is_system_key != 0
        || event.windows_key_code != KEY_M
        || event.modifiers & MODIFIER_MASK != REQUIRED
        || event.modifiers & EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0 != 0
    {
        return None;
    }
    Some(
        if event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 != 0 {
            AudioKey::IgnoreRepeat
        } else {
            AudioKey::Toggle
        },
    )
}

/// The caller authenticated this exact host, freshly committed background
/// document and current displayed selection. Never reverse a changed flag.
pub(super) fn toggle_reviewed_host(host: &BrowserHost, shown_muted: bool) -> bool {
    if currently_on(ThreadId::UI) == 0 || (host.is_audio_muted() != 0) != shown_muted {
        return false;
    }
    let next = !shown_muted;
    host.set_audio_muted(i32::from(next));
    (host.is_audio_muted() != 0) == next
}

fn live_host(browser: &Browser) -> Option<BrowserHost> {
    if currently_on(ThreadId::UI) == 0 || browser.is_valid() == 0 {
        return None;
    }
    browser.host()
}

/// Browser-controlled mute for the current page, not an audibility measurement.
/// A new primary document can reset the CEF flag; do not reapply it.
pub(super) fn read(browser: &Browser) -> Option<bool> {
    Some(live_host(browser)?.is_audio_muted() != 0)
}

pub(super) fn toggle(browser: &Browser) -> Option<bool> {
    let host = live_host(browser)?;
    let next = host.is_audio_muted() == 0;
    host.set_audio_muted(i32::from(next));
    Some(host.is_audio_muted() != 0)
}

/// Keep the old visual label for unmuted/unavailable hosts and reserve the
/// mute prefix within the existing title budget at narrow window widths.
pub(super) fn summary(title: &str, count: usize, muted: Option<bool>) -> (String, String) {
    let tabs = if count == 1 { "tab" } else { "tabs" };
    let (prefix, title_chars) = if muted == Some(true) {
        ("Muted · ", 12)
    } else {
        ("", 20)
    };
    let compact: String = title.chars().take(title_chars).collect();
    let visible = format!("{prefix}{compact} · {count} {tabs}");
    let status = match muted {
        Some(true) => "; sound muted for this page",
        Some(false) => "; sound unmuted for this page",
        None => "",
    };
    let accessible = format!("Current tab: {title}; {count} {tabs}{status}; search tabs");
    (visible, accessible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_requires_the_exact_initial_page_key_and_does_not_repeat() {
        let mut event = KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_M,
            modifiers: REQUIRED,
            ..KeyboardInputEvent::default()
        };
        assert_eq!(shortcut(&event, false), Some(AudioKey::Toggle));
        assert_eq!(shortcut(&event, true), None);
        event.modifiers |= EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(shortcut(&event, false), Some(AudioKey::IgnoreRepeat));
        for phase in [
            KeyEventType::KEYUP,
            KeyEventType::KEYDOWN,
            KeyEventType::CHAR,
        ] {
            event.type_ = phase;
            assert_eq!(shortcut(&event, false), None);
        }
        event.type_ = KeyEventType::RAWKEYDOWN;
        for extra in [
            EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
        ] {
            event.modifiers = REQUIRED | extra;
            assert_eq!(shortcut(&event, false), None);
        }
        event.modifiers = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        assert_eq!(shortcut(&event, false), None);
        event.modifiers = REQUIRED;
        event.windows_key_code = KEY_M + 1;
        assert_eq!(shortcut(&event, false), None);
    }

    #[test]
    fn search_audio_key_requires_initial_owned_views_presentation() {
        let mut event = KeyEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_M,
            modifiers: REQUIRED,
            ..Default::default()
        };
        assert_eq!(live_search_shortcut(&event), Some(AudioKey::Toggle));
        event.modifiers = REQUIRED | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(live_search_shortcut(&event), Some(AudioKey::IgnoreRepeat));
        for blocked in [
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
        ] {
            event.modifiers = REQUIRED | blocked.0;
            assert_eq!(live_search_shortcut(&event), None);
        }
        event.modifiers = REQUIRED;
        event.is_system_key = 1;
        assert_eq!(live_search_shortcut(&event), None);
        event.is_system_key = 0;
        for phase in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = phase;
            assert_eq!(live_search_shortcut(&event), None);
        }
    }

    #[test]
    fn summary_only_spends_existing_visual_budget_and_keeps_full_accessible_title() {
        let title = "An independent fixture tab with a long title";
        let (visible, accessible) = summary(title, 2, Some(true));
        assert_eq!(visible, "Muted · An independe · 2 tabs");
        assert!(accessible.contains(title));
        assert!(accessible.contains("sound muted for this page"));
        let (visible, accessible) = summary(title, 1, Some(false));
        assert_eq!(visible, "An independent fixtu · 1 tab");
        assert!(accessible.contains("sound unmuted for this page"));
        let (_, unavailable) = summary(title, 1, None);
        assert!(!unavailable.contains("sound"));
    }
}
