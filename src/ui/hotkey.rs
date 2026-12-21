use global_hotkey::hotkey::{HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use winit::keyboard::{KeyCode, ModifiersState};

/// Keep one event handler for the lifetime of the app, even with both shortcuts off.
pub struct HotkeyManager {
    manager: GlobalHotKeyManager,
    pub active: Vec<HotKey>,
}

impl HotkeyManager {
    pub fn start(keys: &[Option<HotKey>], on_press: impl Fn(u32) + Send + Sync + 'static) -> Option<Self> {
        let manager = GlobalHotKeyManager::new().ok()?;
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state == HotKeyState::Pressed {
                on_press(ev.id);
            }
        }));
        let mut this = Self { manager, active: Vec::new() };
        this.sync(keys, keys);
        Some(this)
    }

    /// Claim replacements first. A rejected edit leaves the previous bindings intact.
    pub fn sync(&mut self, keys: &[Option<HotKey>], previous: &[Option<HotKey>]) -> bool {
        sync_active(
            &mut self.active,
            keys,
            previous,
            |key| self.manager.register(key),
            |key| self.manager.unregister(key),
        )
    }
}

fn sync_active<E: std::fmt::Display>(
    active: &mut Vec<HotKey>,
    keys: &[Option<HotKey>],
    previous: &[Option<HotKey>],
    mut register: impl FnMut(HotKey) -> Result<(), E>,
    mut unregister: impl FnMut(HotKey) -> Result<(), E>,
) -> bool {
    let mut accepted = true;
    for &key in keys.iter().flatten() {
        if !active.contains(&key) {
            match register(key) {
                Ok(()) => active.push(key),
                Err(e) => {
                    tracing::warn!("Failed to register {key}: {e}");
                    accepted &= previous.contains(&Some(key));
                }
            }
        }
    }
    let keep = if accepted { keys } else { previous };
    active.retain(|key| {
        if keep.contains(&Some(*key)) {
            return true;
        }
        if let Err(e) = unregister(*key) {
            tracing::warn!("Failed to unregister {key}: {e}");
        }
        false
    });
    accepted
}

/// Both libraries use physical W3C key names. Only accept keys the settings
/// serializer can round-trip, and never reserve plain typing keys system-wide.
fn shortcut(code: KeyCode, state: ModifiersState) -> Option<HotKey> {
    let name = format!("{code:?}");
    let key = name.parse::<HotKey>().ok()?.key;
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, state.control_key());
    mods.set(Modifiers::ALT, state.alt_key());
    mods.set(Modifiers::META, state.super_key());
    mods.set(Modifiers::SHIFT, state.shift_key());
    let function_key = name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
    (function_key || mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META))
        .then(|| HotKey::new(Some(mods), key))
}

pub(crate) fn label(key: HotKey) -> String {
    let mac = cfg!(target_os = "macos");
    let mut label = String::new();
    for (flag, text) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, if mac { "Option" } else { "Alt" }),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::META, if mac { "Cmd" } else { "Super" }),
    ] {
        if key.mods.contains(flag) {
            label.push_str(text);
            label.push_str(" + ");
        }
    }
    let code = key.key.to_string();
    label.push_str(code.strip_prefix("Key").or_else(|| code.strip_prefix("Digit")).unwrap_or(&code));
    label
}

#[derive(Debug, Default)]
pub(crate) struct ShortcutEditor {
    pub active: Vec<HotKey>,
    pub recording: Option<usize>,
    pub modifiers: ModifiersState,
    pub invalid: bool,
    pub conflict: bool,
    pub pending: Option<(usize, Option<HotKey>)>,
}

impl ShortcutEditor {
    pub fn capture(&mut self, key: Option<HotKey>) {
        if let Some(slot) = self.recording.take() {
            self.invalid = false;
            self.conflict = false;
            self.pending = Some((slot, key));
        }
    }

    pub fn press(&mut self, code: KeyCode) {
        use KeyCode::{AltLeft, AltRight, Backspace, ControlLeft, ControlRight, Delete, Escape, Fn, ShiftLeft, ShiftRight, SuperLeft, SuperRight};
        self.conflict = false;
        match code {
            Escape => {
                self.recording = None;
                self.invalid = false;
            }
            Backspace | Delete => self.capture(None),
            AltLeft | AltRight | ControlLeft | ControlRight | SuperLeft | SuperRight
            | ShiftLeft | ShiftRight | Fn => {}
            _ => match shortcut(code, self.modifiers) {
                Some(key) => self.capture(Some(key)),
                None => self.invalid = true,
            },
        }
    }
}
