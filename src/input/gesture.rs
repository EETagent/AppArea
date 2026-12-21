use std::collections::HashMap;

use crate::config::settings::VitaSettings;
use crate::engine::folder::TitleEditKey;
use crate::engine::layout::{FocusDir, Point2, Size2};
use crate::engine::physics::{TouchPressTarget, VitaPhysicsEngine};
use crate::engine::search::SearchKey;

/// Logical-point travel threshold separating tap/long-press from direct 1-finger pan/scroll.
pub const TOUCH_SLOP_PT: f64 = 8.0;
/// Long-press duration on a bubble to lift it into reorder drag mode.
pub const TOUCH_BUBBLE_LONG_PRESS_SECS: f64 = 0.30;
/// Long-press duration on empty background to open compact Settings / Theme trigger.
pub const TOUCH_BG_LONG_PRESS_SECS: f64 = 0.45;
/// Overscroll page threshold (negative pages above Page 0) that dismisses when enabled.
pub const TOUCH_OVERSCROLL_DISMISS_PAGES: f64 = -0.24;
/// Two-finger pinch scale ratio below which direct touch dismisses the launcher.
pub const PINCH_DISMISS_RATIO: f64 = 0.78;
/// Deduplication window preventing native macOS AppKit touch recognizers & synthetic mouse events from double-firing.
pub const TOUCH_MOUSE_DEDUP_WINDOW_SECS: f64 = 0.035;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputModality {
    Pointer,
    DirectTouch,
    Keyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GesturePhase {
    Began,
    Changed,
    Ended,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Escape,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    Tab,
    ShiftTab,
    Enter,
    Space,
    Comma,
    KeyE,
    KeyR,
    KeyQ,
}

/// Platform-normalized logical-point input events fed into `InputRouter`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawInputEvent {
    PointerMoved {
        pos: Point2,
        time_secs: f64,
    },
    PointerDown {
        pos: Point2,
        button: PointerButton,
        time_secs: f64,
    },
    PointerUp {
        pos: Point2,
        button: PointerButton,
        time_secs: f64,
    },
    WheelScroll {
        delta_y: f64,
        is_precise: bool,
        phase: ScrollPhase,
    },
    TouchStart {
        id: u64,
        pos: Point2,
        time_secs: f64,
    },
    TouchMove {
        id: u64,
        pos: Point2,
        time_secs: f64,
    },
    TouchEnd {
        id: u64,
        pos: Point2,
        time_secs: f64,
    },
    TouchCancel {
        id: u64,
        time_secs: f64,
    },
    /// Native macOS AppKit gesture recognizer bridges (macOS 27 OLED Touch & Sidecar).
    NativeTouchTap {
        pos: Point2,
        time_secs: f64,
    },
    NativeTouchPan {
        pos: Point2,
        delta: Point2,
        phase: GesturePhase,
        time_secs: f64,
    },
    NativeTouchLongPress {
        pos: Point2,
        phase: GesturePhase,
        time_secs: f64,
    },
    NativeMagnify {
        magnification: f64,
        phase: GesturePhase,
        time_secs: f64,
    },
    KeyPressed {
        key: NavKey,
        cmd_or_ctrl: bool,
    },
    TitleEdit(TitleEditKey),
    SearchInput(SearchKey),
    Tick {
        time_secs: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterAction {
    OpenSettings { floating: bool },
    RequestRescan,
    RequestQuit,
}

#[derive(Debug, Clone)]
enum PrimaryTouchMode {
    PendingBubble {
        app_id: String,
        start_pos: Point2,
        start_time: f64,
    },
    PendingBackground {
        start_pos: Point2,
        start_time: f64,
    },
    Scrolling {
        last_y: f64,
    },
    DraggingBubble {
        start_pos: Point2,
    },
    SettingsTriggered,
    Consumed,
}

/// Pure deterministic unified Mouse + Precision Trackpad + Keyboard + Multi-Touch router.
/// Operates exclusively in logical points (`pt`) with zero OS/windowing dependencies.
pub struct InputRouter {
    pub modality: InputModality,
    // Mouse state
    mouse_down_pos: Option<Point2>,
    mouse_down_time: Option<f64>,
    mouse_last_pos: Option<Point2>,
    mouse_bg_long_press_triggered: bool,
    mouse_down_hit_interactive: bool,
    mouse_bg_scrolling: bool,
    mouse_last_y: Option<f64>,

    // Multi-touch state
    active_touches: HashMap<u64, Point2>,
    primary_touch_id: Option<u64>,
    primary_touch_mode: Option<PrimaryTouchMode>,
    pinch_initial_dist: Option<f64>,
    pinch_dismissed: bool,

    // Native gesture recognizer state & deduplication
    last_native_touch_time: f64,
    last_native_touch_pos: Option<Point2>,
    native_pan_dragging_bubble: bool,
    native_pan_start: Option<Point2>,
    native_magnify_accum: f64,

    actions: Vec<RouterAction>,
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputRouter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            modality: InputModality::Pointer,
            mouse_down_pos: None,
            mouse_down_time: None,
            mouse_last_pos: None,
            mouse_bg_long_press_triggered: false,
            mouse_down_hit_interactive: false,
            mouse_bg_scrolling: false,
            mouse_last_y: None,
            active_touches: HashMap::new(),
            primary_touch_id: None,
            primary_touch_mode: None,
            pinch_initial_dist: None,
            pinch_dismissed: false,
            last_native_touch_time: -10.0,
            last_native_touch_pos: None,
            native_pan_dragging_bubble: false,
            native_pan_start: None,
            native_magnify_accum: 0.0,
            actions: Vec::new(),
        }
    }

    pub fn drain_actions(&mut self) -> Vec<RouterAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn reset(&mut self) {
        self.mouse_down_pos = None;
        self.mouse_down_time = None;
        self.mouse_last_pos = None;
        self.mouse_bg_long_press_triggered = false;
        self.mouse_down_hit_interactive = false;
        self.mouse_bg_scrolling = false;
        self.mouse_last_y = None;
        self.active_touches.clear();
        self.primary_touch_id = None;
        self.primary_touch_mode = None;
        self.pinch_initial_dist = None;
        self.pinch_dismissed = false;
        self.native_pan_dragging_bubble = false;
        self.native_pan_start = None;
        self.native_magnify_accum = 0.0;
    }

    fn is_duplicate_mouse_from_native_touch(&self, pos: Point2, time_secs: f64) -> bool {
        if (time_secs - self.last_native_touch_time).abs() <= TOUCH_MOUSE_DEDUP_WINDOW_SECS
            && let Some(nt_pos) = self.last_native_touch_pos
            && pos.dist(nt_pos) <= 18.0
        {
            return true;
        }
        false
    }

    fn record_native_touch(&mut self, pos: Point2, time_secs: f64) {
        self.modality = InputModality::DirectTouch;
        self.last_native_touch_time = time_secs;
        self.last_native_touch_pos = Some(pos);
    }

    pub fn handle_event(
        &mut self,
        event: RawInputEvent,
        engine: &mut VitaPhysicsEngine,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        match event {
            RawInputEvent::PointerMoved { pos, time_secs } => {
                if !self.active_touches.is_empty()
                    || self.is_duplicate_mouse_from_native_touch(pos, time_secs)
                {
                    return;
                }
                self.modality = InputModality::Pointer;

                if let Some(start) = self.mouse_down_pos {
                    self.mouse_last_pos = Some(pos);
                    if self.mouse_down_hit_interactive {
                        engine.handle_drag_move(pos, start, viewport, settings);
                    } else {
                        if !self.mouse_bg_scrolling && (pos.y - start.y).abs() > 7.0 {
                            self.mouse_bg_scrolling = true;
                        }
                        if self.mouse_bg_scrolling
                            && let Some(prev_y) = self.mouse_last_y
                        {
                            engine.handle_scroll(pos.y - prev_y, true, false, viewport, settings);
                        }
                        self.mouse_last_y = Some(pos.y);
                    }
                } else {
                    engine.handle_pointer_moved(pos, viewport, settings);
                }
            }

            RawInputEvent::PointerDown {
                pos,
                button,
                time_secs,
            } => {
                if !self.active_touches.is_empty()
                    || self.is_duplicate_mouse_from_native_touch(pos, time_secs)
                {
                    return;
                }
                self.modality = InputModality::Pointer;

                match button {
                    PointerButton::Secondary => {
                        if !engine.handle_secondary_click(pos, viewport, settings) {
                            self.actions.push(RouterAction::OpenSettings {
                                floating: !engine.is_hidden,
                            });
                        }
                    }
                    PointerButton::Primary => {
                        if engine.is_dismissing || engine.launch_state.is_some() {
                            return;
                        }
                        self.mouse_down_pos = Some(pos);
                        self.mouse_down_time = Some(time_secs);
                        self.mouse_last_pos = Some(pos);
                        self.mouse_bg_long_press_triggered = false;
                        self.mouse_last_y = Some(pos.y);
                        self.mouse_bg_scrolling = false;
                        self.mouse_down_hit_interactive =
                            engine.handle_mouse_down(pos, viewport, settings);
                    }
                }
            }

            RawInputEvent::PointerUp {
                pos,
                button,
                time_secs,
            } => {
                if button != PointerButton::Primary {
                    return;
                }
                if self.is_duplicate_mouse_from_native_touch(pos, time_secs)
                    && self.mouse_down_pos.is_none()
                {
                    return;
                }
                let start = self.mouse_down_pos.take();
                self.mouse_down_time = None;
                self.mouse_last_pos = None;
                let was_bg_long_press = self.mouse_bg_long_press_triggered;
                self.mouse_bg_long_press_triggered = false;
                let hit_interactive = self.mouse_down_hit_interactive;
                let was_bg_scroll = self.mouse_bg_scrolling;
                self.mouse_down_hit_interactive = false;
                self.mouse_bg_scrolling = false;
                self.mouse_last_y = None;

                if hit_interactive {
                    engine.handle_release(pos, true, viewport, settings);
                } else if was_bg_long_press {
                    // Long-press on empty background already toggled PS Vita Edit Mode
                } else if was_bg_scroll {
                    engine.handle_scroll(0.0, true, true, viewport, settings);
                } else if let Some(s) = start
                    && pos.dist(s) < 6.0
                    && !engine.is_folder_open()
                    && !engine.edit_mode
                {
                    engine.spawn_ripple(pos, 8.0, 120.0, 0.42, 0.62);
                    if engine.is_searching() {
                        engine.exit_search();
                    } else {
                        engine.begin_dismiss();
                    }
                }
            }

            RawInputEvent::WheelScroll {
                delta_y,
                is_precise,
                phase,
            } => {
                self.modality = InputModality::Pointer;
                let ended = matches!(phase, ScrollPhase::Ended | ScrollPhase::Cancelled);
                engine.handle_scroll(delta_y, is_precise, ended, viewport, settings);
            }

            // ---- Direct Multi-Touch (Linux wl_touch/XInput2, Windows WM_POINTER/WM_TOUCH) ----
            RawInputEvent::TouchStart { id, pos, time_secs } => {
                self.modality = InputModality::DirectTouch;
                engine.set_hover_enabled(false);
                engine.clear_keyboard_focus();

                self.active_touches.insert(id, pos);

                if self.active_touches.len() == 1 {
                    self.primary_touch_id = Some(id);
                    self.pinch_initial_dist = None;
                    self.pinch_dismissed = false;

                    match engine.begin_touch_press(pos, viewport, settings) {
                        TouchPressTarget::Bubble { app_id, .. } => {
                            self.primary_touch_mode = Some(PrimaryTouchMode::PendingBubble {
                                app_id,
                                start_pos: pos,
                                start_time: time_secs,
                            });
                        }
                        TouchPressTarget::PageDot { .. }
                        | TouchPressTarget::ChromeConsumed
                        | TouchPressTarget::Ignored => {
                            self.primary_touch_mode = Some(PrimaryTouchMode::Consumed);
                        }
                        TouchPressTarget::Background => {
                            self.primary_touch_mode = Some(PrimaryTouchMode::PendingBackground {
                                start_pos: pos,
                                start_time: time_secs,
                            });
                        }
                    }
                } else if self.active_touches.len() == 2 {
                    // Second finger down: cancel any single-finger tap/scroll/drag and arm 2-finger pinch-in dismiss
                    engine.cancel_active_interactions();
                    self.primary_touch_mode = None;
                    let mut pts = self.active_touches.values().copied();
                    if let (Some(a), Some(b)) = (pts.next(), pts.next()) {
                        let d = a.dist(b);
                        if d > 10.0 {
                            self.pinch_initial_dist = Some(d);
                        }
                    }
                }
            }

            RawInputEvent::TouchMove { id, pos, .. } => {
                self.modality = InputModality::DirectTouch;
                if !self.active_touches.contains_key(&id) {
                    return;
                }
                self.active_touches.insert(id, pos);

                // Handle 2-finger pinch-in dismiss
                if self.active_touches.len() == 2 && !self.pinch_dismissed {
                    let mut pts = self.active_touches.values().copied();
                    if let (Some(a), Some(b)) = (pts.next(), pts.next())
                        && let Some(init_d) = self.pinch_initial_dist
                        && init_d > 10.0
                    {
                        let ratio = a.dist(b) / init_d;
                        if ratio <= PINCH_DISMISS_RATIO {
                            self.pinch_dismissed = true;
                            engine.begin_dismiss();
                        }
                    }
                    return;
                }

                if self.primary_touch_id != Some(id) {
                    return;
                }

                let mut next_mode = None;
                if let Some(mode) = &mut self.primary_touch_mode {
                    match mode {
                        PrimaryTouchMode::PendingBubble { start_pos, .. } => {
                            // Crossing > 8pt travel cancels tap highlight immediately & transitions into 1:1 vertical scroll
                            if pos.dist(*start_pos) > TOUCH_SLOP_PT {
                                engine.cancel_touch_press_highlight();
                                let dy = pos.y - start_pos.y;
                                engine.handle_scroll(dy, true, false, viewport, settings);
                                next_mode = Some(PrimaryTouchMode::Scrolling { last_y: pos.y });
                            }
                        }
                        PrimaryTouchMode::PendingBackground { start_pos, .. } => {
                            if pos.dist(*start_pos) > TOUCH_SLOP_PT {
                                let dy = pos.y - start_pos.y;
                                engine.handle_scroll(dy, true, false, viewport, settings);
                                next_mode = Some(PrimaryTouchMode::Scrolling { last_y: pos.y });
                            }
                        }
                        PrimaryTouchMode::Scrolling { last_y } => {
                            let dy = pos.y - *last_y;
                            *last_y = pos.y;
                            engine.handle_scroll(dy, true, false, viewport, settings);
                        }
                        PrimaryTouchMode::DraggingBubble { start_pos } => {
                            engine.handle_drag_move(pos, *start_pos, viewport, settings);
                        }
                        PrimaryTouchMode::SettingsTriggered | PrimaryTouchMode::Consumed => {}
                    }
                }
                if let Some(m) = next_mode {
                    self.primary_touch_mode = Some(m);
                }
            }

            RawInputEvent::TouchEnd { id, pos, time_secs } => {
                self.active_touches.remove(&id);

                if self.primary_touch_id == Some(id) {
                    let mode = self.primary_touch_mode.take();
                    self.primary_touch_id = None;

                    match mode {
                        Some(PrimaryTouchMode::PendingBubble {
                            start_pos,
                            start_time,
                            ..
                        }) => {
                            let is_clean_tap = pos.dist(start_pos) < TOUCH_SLOP_PT
                                && (time_secs - start_time) < TOUCH_BUBBLE_LONG_PRESS_SECS;
                            engine.handle_release(pos, is_clean_tap, viewport, settings);
                        }
                        Some(PrimaryTouchMode::PendingBackground {
                            start_pos,
                            start_time,
                        }) => {
                            if pos.dist(start_pos) < TOUCH_SLOP_PT
                                && (time_secs - start_time) < TOUCH_BG_LONG_PRESS_SECS
                                && !engine.is_folder_open()
                                && !engine.edit_mode
                            {
                                engine.spawn_ripple(pos, 8.0, 120.0, 0.42, 0.62);
                                if engine.is_searching() {
                                    engine.exit_search();
                                } else {
                                    engine.begin_dismiss();
                                }
                            }
                        }
                        Some(PrimaryTouchMode::Scrolling { .. }) => {
                            if settings.touch_overscroll_dismiss
                                && engine.current_page == 0
                                && engine.scroll_offset <= TOUCH_OVERSCROLL_DISMISS_PAGES
                            {
                                engine.cancel_active_interactions();
                                engine.begin_dismiss();
                            } else {
                                engine.handle_scroll(0.0, true, true, viewport, settings);
                            }
                        }
                        Some(PrimaryTouchMode::DraggingBubble { .. }) => {
                            engine.handle_release(pos, false, viewport, settings);
                        }
                        Some(PrimaryTouchMode::SettingsTriggered | PrimaryTouchMode::Consumed)
                        | None => {}
                    }
                }

                if self.active_touches.is_empty() {
                    self.pinch_initial_dist = None;
                    self.pinch_dismissed = false;
                }
            }

            RawInputEvent::TouchCancel { id, .. } => {
                self.active_touches.remove(&id);
                if self.primary_touch_id == Some(id) || self.active_touches.is_empty() {
                    self.primary_touch_id = None;
                    self.primary_touch_mode = None;
                    self.pinch_initial_dist = None;
                    self.pinch_dismissed = false;
                    engine.cancel_active_interactions();
                }
            }

            // ---- Native macOS AppKit Gesture Recognizer Bridges (Deduplicated) ----
            RawInputEvent::NativeTouchTap { pos, time_secs } => {
                self.record_native_touch(pos, time_secs);
                engine.set_hover_enabled(false);
                engine.clear_keyboard_focus();

                match engine.begin_touch_press(pos, viewport, settings) {
                    TouchPressTarget::Bubble { .. } => {
                        engine.handle_release(pos, true, viewport, settings);
                    }
                    TouchPressTarget::PageDot { .. }
                    | TouchPressTarget::ChromeConsumed
                    | TouchPressTarget::Ignored => {}
                    TouchPressTarget::Background => {
                        if !engine.is_folder_open() && !engine.edit_mode {
                            engine.spawn_ripple(pos, 8.0, 120.0, 0.42, 0.62);
                            if engine.is_searching() {
                                engine.exit_search();
                            } else {
                                engine.begin_dismiss();
                            }
                        }
                    }
                }
            }

            RawInputEvent::NativeTouchLongPress {
                pos,
                phase,
                time_secs,
            } => {
                self.record_native_touch(pos, time_secs);
                match phase {
                    GesturePhase::Began => {
                        let bubble_hit = if engine.is_folder_open() {
                            engine.hit_test_open_folder_bubble(pos, viewport, settings)
                        } else {
                            engine.hit_test_bubble(pos, viewport, settings)
                        };
                        if let Some((app_id, _)) = bubble_hit {
                            let _ = engine.begin_touch_drag_lift(&app_id, pos, viewport, settings);
                            self.native_pan_dragging_bubble = true;
                            self.native_pan_start = Some(pos);
                        } else if !engine.is_searching() {
                            engine.spawn_ripple(pos, 10.0, 95.0, 0.45, 0.72);
                            engine.toggle_edit_mode();
                        }
                    }
                    GesturePhase::Changed => {
                        if self.native_pan_dragging_bubble
                            && let Some(start) = self.native_pan_start
                        {
                            engine.handle_drag_move(pos, start, viewport, settings);
                        }
                    }
                    GesturePhase::Ended => {
                        if self.native_pan_dragging_bubble {
                            self.native_pan_dragging_bubble = false;
                            self.native_pan_start = None;
                            engine.handle_release(pos, false, viewport, settings);
                        }
                    }
                    GesturePhase::Cancelled => {
                        self.native_pan_dragging_bubble = false;
                        self.native_pan_start = None;
                        engine.cancel_active_interactions();
                    }
                }
            }

            RawInputEvent::NativeTouchPan {
                pos,
                delta,
                phase,
                time_secs,
            } => {
                self.record_native_touch(pos, time_secs);
                if self.native_pan_dragging_bubble {
                    if let Some(start) = self.native_pan_start {
                        match phase {
                            GesturePhase::Began | GesturePhase::Changed => {
                                engine.handle_drag_move(pos, start, viewport, settings);
                            }
                            GesturePhase::Ended => {
                                self.native_pan_dragging_bubble = false;
                                self.native_pan_start = None;
                                engine.handle_release(pos, false, viewport, settings);
                            }
                            GesturePhase::Cancelled => {
                                self.native_pan_dragging_bubble = false;
                                self.native_pan_start = None;
                                engine.cancel_active_interactions();
                            }
                        }
                    }
                    return;
                }

                match phase {
                    GesturePhase::Began | GesturePhase::Changed => {
                        engine.cancel_touch_press_highlight();
                        engine.handle_scroll(delta.y, true, false, viewport, settings);
                    }
                    GesturePhase::Ended => {
                        if settings.touch_overscroll_dismiss
                            && engine.current_page == 0
                            && engine.scroll_offset <= TOUCH_OVERSCROLL_DISMISS_PAGES
                        {
                            engine.cancel_active_interactions();
                            engine.begin_dismiss();
                        } else {
                            engine.handle_scroll(0.0, true, true, viewport, settings);
                        }
                    }
                    GesturePhase::Cancelled => {
                        engine.cancel_active_interactions();
                    }
                }
            }

            RawInputEvent::NativeMagnify {
                magnification,
                phase,
                ..
            } => {
                self.modality = InputModality::DirectTouch;
                match phase {
                    GesturePhase::Began => {
                        self.native_magnify_accum = magnification;
                    }
                    GesturePhase::Changed => {
                        self.native_magnify_accum += magnification;
                        if self.native_magnify_accum <= -(1.0 - PINCH_DISMISS_RATIO) {
                            self.native_magnify_accum = 0.0;
                            engine.begin_dismiss();
                        }
                    }
                    GesturePhase::Ended | GesturePhase::Cancelled => {
                        self.native_magnify_accum = 0.0;
                    }
                }
            }

            // ---- Inline Folder Title Typing ----
            RawInputEvent::TitleEdit(edit_key) => {
                self.modality = InputModality::Keyboard;
                let _ = engine.handle_title_edit_key(edit_key);
            }

            // ---- Quick Fuzzy Search Typing ----
            RawInputEvent::SearchInput(search_key) => {
                self.modality = InputModality::Keyboard;
                let _ = engine.handle_search_key(search_key, viewport, settings);
            }

            // ---- Keyboard Navigation ----
            RawInputEvent::KeyPressed { key, cmd_or_ctrl } => {
                self.modality = InputModality::Keyboard;
                if cmd_or_ctrl {
                    match key {
                        NavKey::Comma => {
                            self.actions.push(RouterAction::OpenSettings {
                                floating: !engine.is_hidden,
                            });
                            return;
                        }
                        NavKey::KeyE => {
                            engine.toggle_edit_mode();
                            return;
                        }
                        NavKey::KeyR => {
                            self.actions.push(RouterAction::RequestRescan);
                            return;
                        }
                        NavKey::KeyQ => {
                            self.actions.push(RouterAction::RequestQuit);
                            return;
                        }
                        _ => {}
                    }
                }

                match key {
                    NavKey::Escape => engine.handle_escape_or_back(),
                    NavKey::KeyE if !settings.fuzzy_search_enabled => engine.toggle_edit_mode(),
                    NavKey::Left => engine.move_keyboard_focus(FocusDir::Left, viewport, settings),
                    NavKey::Right => {
                        engine.move_keyboard_focus(FocusDir::Right, viewport, settings);
                    }
                    NavKey::Up => engine.move_keyboard_focus(FocusDir::Up, viewport, settings),
                    NavKey::Down => engine.move_keyboard_focus(FocusDir::Down, viewport, settings),
                    NavKey::Tab => engine.cycle_keyboard_focus(false, viewport, settings),
                    NavKey::ShiftTab => engine.cycle_keyboard_focus(true, viewport, settings),
                    NavKey::PageUp => engine.step_page(-1, viewport, settings),
                    NavKey::PageDown => engine.step_page(1, viewport, settings),
                    NavKey::Home => engine.jump_to_page(0, viewport, settings),
                    NavKey::Enter => {
                        let _ = engine.activate_focused_bubble(viewport, settings);
                    }
                    NavKey::Space => {
                        if !engine.activate_focused_bubble(viewport, settings) {
                            engine.step_page(1, viewport, settings);
                        }
                    }
                    NavKey::KeyE | NavKey::Comma | NavKey::KeyR | NavKey::KeyQ => {}
                }
            }

            // ---- Deterministic Long-Press Timers ----
            RawInputEvent::Tick { time_secs } => {
                // Mouse long-press on empty background enters/toggles PS Vita Edit Mode
                if let (Some(start_pos), Some(start_time)) =
                    (self.mouse_down_pos, self.mouse_down_time)
                    && !self.mouse_down_hit_interactive
                    && !self.mouse_bg_scrolling
                    && !self.mouse_bg_long_press_triggered
                    && !engine.is_searching()
                    && time_secs - start_time >= TOUCH_BG_LONG_PRESS_SECS
                {
                    let cur_pos = self.mouse_last_pos.unwrap_or(start_pos);
                    if cur_pos.dist(start_pos) < TOUCH_SLOP_PT {
                        self.mouse_bg_long_press_triggered = true;
                        engine.spawn_ripple(cur_pos, 10.0, 95.0, 0.45, 0.72);
                        engine.toggle_edit_mode();
                    }
                }

                if let Some(id) = self.primary_touch_id
                    && let Some(&cur_pos) = self.active_touches.get(&id)
                {
                    let mut transition = None;
                    if let Some(mode) = &self.primary_touch_mode {
                        match mode {
                            PrimaryTouchMode::PendingBubble {
                                app_id,
                                start_pos,
                                start_time,
                            } if time_secs - *start_time >= TOUCH_BUBBLE_LONG_PRESS_SECS
                                && cur_pos.dist(*start_pos) < TOUCH_SLOP_PT =>
                            {
                                if engine.begin_touch_drag_lift(app_id, cur_pos, viewport, settings)
                                {
                                    transition = Some(PrimaryTouchMode::DraggingBubble {
                                        start_pos: *start_pos,
                                    });
                                }
                            }
                            PrimaryTouchMode::PendingBackground {
                                start_pos,
                                start_time,
                            } if time_secs - *start_time >= TOUCH_BG_LONG_PRESS_SECS
                                && cur_pos.dist(*start_pos) < TOUCH_SLOP_PT =>
                            {
                                engine.spawn_ripple(cur_pos, 10.0, 95.0, 0.45, 0.72);
                                engine.toggle_edit_mode();
                                transition = Some(PrimaryTouchMode::SettingsTriggered);
                            }
                            _ => {}
                        }
                    }
                    if let Some(next) = transition {
                        self.primary_touch_mode = Some(next);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppEntry;
    use crate::engine::layout::VitaGridMetrics;
    use crate::engine::physics::EngineEvent;

    fn setup() -> (InputRouter, VitaPhysicsEngine, Size2, VitaSettings) {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        let apps = (0..44)
            .map(|i| AppEntry {
                id: format!("app.{i}"),
                name: format!("App {i}"),
                exec_path: format!("/mock/{i}"),
                icon_hint: None,
                exec_args: Vec::new(),
                is_terminal: false,
                search_terms: Vec::new(),
                aumid: None,
                mtime_ns: 1,
            })
            .collect();
        engine.set_apps(apps);
        engine.snap_to_steady_state(0, vp, &settings);
        (InputRouter::new(), engine, vp, settings)
    }

    #[test]
    fn direct_touch_pan_over_bubble_cancels_tap_and_scrolls() {
        let (mut router, mut engine, vp, settings) = setup();
        let b0 = VitaGridMetrics::new(vp, &settings).geometry(0).position;

        router.handle_event(
            RawInputEvent::TouchStart {
                id: 1,
                pos: b0,
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert_eq!(engine.pressed_app_id.as_deref(), Some("app.0"));

        // Move > 8pt vertically: should cancel tap highlight and scroll
        router.handle_event(
            RawInputEvent::TouchMove {
                id: 1,
                pos: Point2::new(b0.x, b0.y - 40.0),
                time_secs: 1.05,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.pressed_app_id.is_none());
        assert!(engine.is_actively_scrolling);
        assert!(engine.scroll_offset > 0.0);

        router.handle_event(
            RawInputEvent::TouchEnd {
                id: 1,
                pos: Point2::new(b0.x, b0.y - 40.0),
                time_secs: 1.10,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.launch_state.is_none());
    }

    #[test]
    fn direct_touch_long_press_lifts_bubble_for_reorder() {
        let (mut router, mut engine, vp, settings) = setup();
        let metrics = VitaGridMetrics::new(vp, &settings);
        let b0 = metrics.geometry(0).position;
        let b1 = metrics.geometry(1).position;

        router.handle_event(
            RawInputEvent::TouchStart {
                id: 7,
                pos: b0,
                time_secs: 2.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        // Advance past 300ms long-press threshold
        router.handle_event(
            RawInputEvent::Tick { time_secs: 2.35 },
            &mut engine,
            vp,
            &settings,
        );
        assert_eq!(engine.dragging_app_id.as_deref(), Some("app.0"));

        // Drag into gap beside slot 1 (outside merge core) to reorder cleanly
        let gap_slot1 = Point2::new(b1.x + metrics.bubble_radius * 1.15, b1.y);
        router.handle_event(
            RawInputEvent::TouchMove {
                id: 7,
                pos: gap_slot1,
                time_secs: 2.45,
            },
            &mut engine,
            vp,
            &settings,
        );
        // Release commits pending reorder cleanly
        router.handle_event(
            RawInputEvent::TouchEnd {
                id: 7,
                pos: gap_slot1,
                time_secs: 2.55,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert_eq!(engine.items[1].id(), "app.0");
        assert!(engine.dragging_app_id.is_none());
    }

    #[test]
    fn background_long_press_toggles_vita_edit_mode_and_escape_exits() {
        let (mut router, mut engine, vp, settings) = setup();
        let bg = Point2::new(30.0, 30.0);

        router.handle_event(
            RawInputEvent::PointerDown {
                pos: bg,
                button: PointerButton::Primary,
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::Tick { time_secs: 1.50 },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.edit_mode);
        router.handle_event(
            RawInputEvent::PointerUp {
                pos: bg,
                button: PointerButton::Primary,
                time_secs: 1.55,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.edit_mode);
        assert!(!engine.is_dismissing);

        // Escape exits Edit Mode first without dismissing launcher
        router.handle_event(
            RawInputEvent::KeyPressed {
                key: NavKey::Escape,
                cmd_or_ctrl: false,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(!engine.edit_mode);
        assert!(!engine.is_dismissing);
    }

    #[test]
    fn two_finger_pinch_in_dismisses_launcher() {
        let (mut router, mut engine, vp, settings) = setup();
        router.handle_event(
            RawInputEvent::TouchStart {
                id: 1,
                pos: Point2::new(400.0, 450.0),
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::TouchStart {
                id: 2,
                pos: Point2::new(900.0, 450.0),
                time_secs: 1.01,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::TouchMove {
                id: 2,
                pos: Point2::new(700.0, 450.0),
                time_secs: 1.05,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.is_dismissing);
    }

    #[test]
    fn touch_cancel_clears_stuck_states() {
        let (mut router, mut engine, vp, settings) = setup();
        let b0 = VitaGridMetrics::new(vp, &settings).geometry(0).position;
        router.handle_event(
            RawInputEvent::TouchStart {
                id: 9,
                pos: b0,
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::Tick { time_secs: 1.40 },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.dragging_app_id.is_some());
        router.handle_event(
            RawInputEvent::TouchCancel {
                id: 9,
                time_secs: 1.45,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.dragging_app_id.is_none());
        assert!(engine.pressed_app_id.is_none());
    }

    #[test]
    fn native_touch_tap_deduplicates_subsequent_mouse_click() {
        let (mut router, mut engine, vp, settings) = setup();
        let b0 = VitaGridMetrics::new(vp, &settings).geometry(0).position;

        router.handle_event(
            RawInputEvent::NativeTouchTap {
                pos: b0,
                time_secs: 5.00,
            },
            &mut engine,
            vp,
            &settings,
        );
        let events_after_tap = engine.drain_events();
        let launch_count_1 = events_after_tap
            .iter()
            .filter(|e| matches!(e, EngineEvent::LaunchApp(_)))
            .count();
        assert_eq!(launch_count_1, 1);

        // Synthetic mouse event arriving 10ms later at same spot must be ignored
        router.handle_event(
            RawInputEvent::PointerDown {
                pos: b0,
                button: PointerButton::Primary,
                time_secs: 5.01,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::PointerUp {
                pos: b0,
                button: PointerButton::Primary,
                time_secs: 5.02,
            },
            &mut engine,
            vp,
            &settings,
        );
        let events_after_mouse = engine.drain_events();
        assert!(events_after_mouse.is_empty());
    }

    #[test]
    fn touching_page_dot_switches_page_without_dismissing() {
        let (mut router, mut engine, vp, settings) = setup();
        let metrics = VitaGridMetrics::new(vp, &settings);
        let dot1 = metrics.dot_center(1, 2);

        router.handle_event(
            RawInputEvent::TouchStart {
                id: 1,
                pos: dot1,
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::TouchEnd {
                id: 1,
                pos: dot1,
                time_secs: 1.05,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert_eq!(engine.current_page, 1);
        assert!(!engine.is_dismissing);

        // NativeTouchTap on dot 0 should jump back without dismissing
        let dot0 = metrics.dot_center(0, 2);
        router.handle_event(
            RawInputEvent::NativeTouchTap {
                pos: dot0,
                time_secs: 2.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert_eq!(engine.current_page, 0);
        assert!(!engine.is_dismissing);
    }

    #[test]
    fn search_input_empty_click_and_edit_shortcut_rules() {
        let (mut router, mut engine, vp, mut settings) = setup();

        // Bare E does NOT toggle Edit Mode while fuzzy search is enabled; Cmd/Ctrl+E still does
        router.handle_event(
            RawInputEvent::KeyPressed {
                key: NavKey::KeyE,
                cmd_or_ctrl: false,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(!engine.edit_mode);

        router.handle_event(
            RawInputEvent::KeyPressed {
                key: NavKey::KeyE,
                cmd_or_ctrl: true,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.edit_mode);
        engine.set_edit_mode(false);

        // Typing enters search; clicking empty space exits search without dismissing launcher
        router.handle_event(
            RawInputEvent::SearchInput(SearchKey::Char('a')),
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.is_searching());

        let empty = Point2::new(30.0, 30.0);
        router.handle_event(
            RawInputEvent::PointerDown {
                pos: empty,
                button: PointerButton::Primary,
                time_secs: 1.0,
            },
            &mut engine,
            vp,
            &settings,
        );
        router.handle_event(
            RawInputEvent::PointerUp {
                pos: empty,
                button: PointerButton::Primary,
                time_secs: 1.05,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(!engine.is_searching());
        assert!(!engine.is_dismissing);

        // When fuzzy search is disabled, bare E restores Edit Mode shortcut
        settings.fuzzy_search_enabled = false;
        router.handle_event(
            RawInputEvent::KeyPressed {
                key: NavKey::KeyE,
                cmd_or_ctrl: false,
            },
            &mut engine,
            vp,
            &settings,
        );
        assert!(engine.edit_mode);
    }
}
