//! Keyboard injection for the macOS map (1:1) key mode.
//!
//! The injector writes the modifier state it has seen into every event. rdev derives the flags
//! from the session event source instead, and that state stays dirty after a lock-screen hotkey
//! (see `lock_screen` in `src/server/input_service.rs`), so later keystrokes arrive at the login
//! window with Command and Control held and are dropped as shortcuts.

use hbb_common::{anyhow::anyhow, libc::c_void};

use super::ResultType;

const KVK_SHIFT: u16 = 0x38;
const KVK_RIGHT_SHIFT: u16 = 0x3c;
const KVK_CONTROL: u16 = 0x3b;
const KVK_RIGHT_CONTROL: u16 = 0x3e;
const KVK_OPTION: u16 = 0x3a;
const KVK_RIGHT_OPTION: u16 = 0x3d;
const KVK_COMMAND: u16 = 0x37;
const KVK_RIGHT_COMMAND: u16 = 0x36;

const FLAG_ALPHA_SHIFT: u64 = 0x0001_0000;
const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_CONTROL: u64 = 0x0004_0000;
const FLAG_ALTERNATE: u64 = 0x0008_0000;
const FLAG_COMMAND: u64 = 0x0010_0000;

// kCGEventSourceUserData.
const EVENT_SOURCE_USER_DATA: u32 = 42;
// Mark our events so that the privacy mode filter in `src/platform/macos.mm` lets them through.
const ENIGO_INPUT_EXTRA_VALUE: i64 = 100;
// kCGHIDEventTap.
const HID_EVENT_TAP: u32 = 0;
// kCGEventSourceStateHIDSystemState.
const HID_SYSTEM_STATE: i32 = 1;

pub struct KeyInjector {
    held: u128,
}

impl Default for KeyInjector {
    fn default() -> Self {
        Self { held: 0 }
    }
}

impl KeyInjector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn key(&mut self, keycode: u16, down: bool) -> ResultType<()> {
        let keycode = keycode & 0x7f;
        let bit = 1u128 << keycode;
        if down {
            self.held |= bit;
        } else {
            self.held &= !bit;
        }
        let flags = self.flags();
        let text = if down {
            self.text(keycode, flags)
        } else {
            None
        };
        post(keycode, down, flags, text.as_deref())
    }

    /// Releases the keys this injector still holds down, so that the next session starts clean.
    pub fn reset(&mut self) {
        for keycode in 0u16..128 {
            if self.held & (1 << keycode) != 0 {
                let _ = self.key(keycode, false);
            }
        }
        self.held = 0;
    }

    fn flags(&self) -> u64 {
        Self::flags_of(self.held, system_alpha_shift() != 0)
    }

    fn flags_of(held: u128, alpha_shift: bool) -> u64 {
        let mut flags = 0;
        for keycode in 0u16..128 {
            if held & (1 << keycode) != 0 {
                flags |= modifier_flag(keycode);
            }
        }
        if alpha_shift {
            flags |= FLAG_ALPHA_SHIFT;
        }
        flags
    }

    /// The login window only takes events that carry the characters themselves while a screen
    /// recorder is attached, so keycodes alone are dropped there.
    fn text(&self, keycode: u16, flags: u64) -> Option<String> {
        if flags & (FLAG_COMMAND | FLAG_CONTROL) != 0 || !is_logon_screen() {
            return None;
        }
        let chars = unsafe { keycode_to_string(keycode, carbon_modifiers(flags)) };
        is_printable(&chars).then_some(chars)
    }
}

fn modifier_flag(keycode: u16) -> u64 {
    match keycode {
        KVK_SHIFT | KVK_RIGHT_SHIFT => FLAG_SHIFT,
        KVK_CONTROL | KVK_RIGHT_CONTROL => FLAG_CONTROL,
        KVK_OPTION | KVK_RIGHT_OPTION => FLAG_ALTERNATE,
        KVK_COMMAND | KVK_RIGHT_COMMAND => FLAG_COMMAND,
        _ => 0,
    }
}

fn system_alpha_shift() -> u64 {
    unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) & FLAG_ALPHA_SHIFT }
}

fn post(keycode: u16, down: bool, flags: u64, text: Option<&str>) -> ResultType<()> {
    unsafe {
        let event = CGEventCreateKeyboardEvent(std::ptr::null_mut(), keycode, down);
        if event.is_null() {
            return Err(anyhow!("failed to create macOS keyboard event"));
        }
        CGEventSetFlags(event, flags);
        if let Some(text) = text {
            let buf: Vec<u16> = text.encode_utf16().collect();
            CGEventKeyboardSetUnicodeString(event, buf.len(), buf.as_ptr());
        }
        CGEventSetIntegerValueField(event, EVENT_SOURCE_USER_DATA, ENIGO_INPUT_EXTRA_VALUE);
        CGEventPost(HID_EVENT_TAP, event);
        CFRelease(event);
    }
    Ok(())
}

// Same question as `is_logon_screen`, cheap enough to ask on every key event.
// `is_locked` spawns `ioreg`, which costs tens of milliseconds.
fn is_logon_screen() -> bool {
    use core_foundation::{
        base::{CFType, TCFType},
        boolean::CFBoolean,
        dictionary::CFDictionary,
        string::CFString,
    };
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
    }
    unsafe {
        let raw = CGSessionCopyCurrentDictionary();
        if raw.is_null() {
            return true;
        }
        let dict = CFDictionary::<CFString, CFType>::wrap_under_create_rule(raw as _);
        let truthy = |key: &str| {
            dict.find(&CFString::new(key))
                .filter(|value| value.instance_of::<CFBoolean>())
                .is_some_and(|value| {
                    bool::from(CFBoolean::wrap_under_get_rule(
                        value.as_concrete_TypeRef() as *const _
                    ))
                })
        };
        // Locked, or nobody is logged in yet: the login window owns the input in both cases.
        truthy("CGSSessionScreenIsLocked")
            || dict.find(&CFString::new("kCGSSessionUserIDKey")).is_none()
    }
}

fn carbon_modifiers(flags: u64) -> u32 {
    // Carbon modifier masks used by `UCKeyTranslate`.
    let mut modifiers = 0;
    if flags & FLAG_SHIFT != 0 {
        modifiers |= 0x0200;
    }
    if flags & FLAG_ALPHA_SHIFT != 0 {
        modifiers |= 0x0400;
    }
    if flags & FLAG_ALTERNATE != 0 {
        modifiers |= 0x0800;
    }
    modifiers
}

unsafe fn keycode_to_string(keycode: u16, modifiers: u32) -> String {
    extern "C" {
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(
            source: *const c_void,
            property: *const c_void,
        ) -> *const c_void;
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            layout: *const c_void,
            keycode: u16,
            key_action: u16,
            modifiers: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_length: usize,
            length: *mut usize,
            chars: *mut u16,
        ) -> i32;
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    }
    let source = TISCopyCurrentKeyboardLayoutInputSource();
    if source.is_null() {
        return String::new();
    }
    let layout = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    let text = if layout.is_null() {
        String::new()
    } else {
        let mut dead_key_state = 0;
        let mut length = 0;
        let mut chars = [0u16; 8];
        // kUCKeyActionDown
        let status = UCKeyTranslate(
            CFDataGetBytePtr(layout) as *const c_void,
            keycode,
            0,
            modifiers,
            LMGetKbdType() as u32,
            0, // keep dead keys so accents compose
            &mut dead_key_state,
            chars.len(),
            &mut length,
            chars.as_mut_ptr(),
        );
        if status == 0 {
            String::from_utf16_lossy(&chars[..length.min(chars.len())])
        } else {
            String::new()
        }
    };
    CFRelease(source as _);
    text
}

fn is_printable(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c))
}

extern "C" {
    fn CGEventCreateKeyboardEvent(
        source: *mut c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventKeyboardSetUnicodeString(event: *mut c_void, length: usize, string: *const u16);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
    fn CFRelease(cf: *const c_void);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_follow_held_modifiers() {
        let mut held = 0u128;
        assert_eq!(KeyInjector::flags_of(held, false) & FLAG_CONTROL, 0);

        held |= 1 << KVK_CONTROL;
        assert_eq!(
            KeyInjector::flags_of(held, false) & FLAG_CONTROL,
            FLAG_CONTROL
        );

        held &= !(1 << KVK_CONTROL);
        assert_eq!(KeyInjector::flags_of(held, false) & FLAG_CONTROL, 0);
    }
}
