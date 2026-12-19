use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

/// Manages system-wide global hotkeys (`Alt/Option+Space` and `F4`) wired directly into
/// `EventLoopProxy<UserEvent>` via `GlobalHotKeyEvent::set_event_handler` for zero-idle wakeup.
pub struct HotkeyManager {
    _manager: GlobalHotKeyManager,
    toggle_ids: Vec<u32>,
}

impl HotkeyManager {
    /// Registers global hotkeys and installs the zero-polling wakeup handler.
    /// Gracefully returns `None` on headless or Wayland environments without X11 hotkey grabs
    /// (where `--toggle` single-instance IPC serves as the compositor shortcut entrypoint).
    pub fn start<F>(on_toggle: F) -> Option<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let manager = GlobalHotKeyManager::new().ok()?;
        let mut toggle_ids = Vec::new();

        let alt_space = HotKey::new(Some(Modifiers::ALT), Code::Space);
        if manager.register(alt_space).is_ok() {
            toggle_ids.push(alt_space.id());
        }

        let f4 = HotKey::new(None, Code::F4);
        if manager.register(f4).is_ok() {
            toggle_ids.push(f4.id());
        }

        if toggle_ids.is_empty() {
            return None;
        }

        let valid_ids = toggle_ids.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state == HotKeyState::Pressed && valid_ids.contains(&ev.id) {
                on_toggle();
            }
        }));

        Some(Self {
            _manager: manager,
            toggle_ids,
        })
    }

    #[must_use]
    pub fn registered_count(&self) -> usize {
        self.toggle_ids.len()
    }
}
