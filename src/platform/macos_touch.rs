use std::cell::Cell;
use std::time::Instant;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSClickGestureRecognizer, NSEvent, NSEventType, NSGestureRecognizer,
    NSGestureRecognizerDelegate, NSGestureRecognizerState, NSMagnificationGestureRecognizer,
    NSPanGestureRecognizer, NSPressGestureRecognizer, NSView,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSPoint};

use crate::engine::layout::Point2;
use crate::input::gesture::{GesturePhase, RawInputEvent};
use crate::platform::NativeTouchCallback;

struct TouchBridgeIvars {
    callback: NativeTouchCallback,
    epoch: Instant,
    last_pan_pt: Cell<Option<Point2>>,
    last_magnify: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TouchBridgeIvars]
    struct VitaTouchGestureBridge;

    unsafe impl NSObjectProtocol for VitaTouchGestureBridge {}

    unsafe impl NSGestureRecognizerDelegate for VitaTouchGestureBridge {
        /// Allows direct-touch events (macOS 27+ OLED Touch / Sidecar direct touch) while never
        /// delaying or double-firing standard mouse clicks or indirect trackpad pinches/scrolls
        /// (which `winit` delivers directly via `MouseInput`, `MouseWheel`, and `PinchGesture`).
        #[unsafe(method(gestureRecognizer:shouldAttemptToRecognizeWithEvent:))]
        fn should_attempt(
            &self,
            _recognizer: &NSGestureRecognizer,
            event: &NSEvent,
        ) -> bool {
            if event.r#type() == NSEventType::DirectTouch {
                true
            } else if event.respondsToSelector(sel!(isDirectTouch)) {
                // On macOS 27+ OLED Touch / Sidecar, direct finger taps or pinches may synthesize
                // mouse/magnify events with `isDirectTouch == YES`. Probe safely via `respondsToSelector:`.
                // SAFETY: Verified `event` responds to `isDirectTouch` returning Objective-C `BOOL`.
                unsafe { msg_send![event, isDirectTouch] }
            } else {
                false
            }
        }

        #[unsafe(method(gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:))]
        fn should_recognize_simultaneously(
            &self,
            _a: &NSGestureRecognizer,
            _b: &NSGestureRecognizer,
        ) -> bool {
            true
        }
    }

    impl VitaTouchGestureBridge {
        #[unsafe(method(handleClick:))]
        fn handle_click(&self, recognizer: Option<&NSClickGestureRecognizer>) {
            let Some(recognizer) = recognizer else {
                return;
            };
            if recognizer.state() != NSGestureRecognizerState::Ended {
                return;
            }
            if let Some(pos) = top_left_point(recognizer) {
                let time_secs = self.ivars().epoch.elapsed().as_secs_f64();
                (self.ivars().callback)(RawInputEvent::NativeTouchTap { pos, time_secs });
            }
        }

        #[unsafe(method(handlePan:))]
        fn handle_pan(&self, recognizer: Option<&NSPanGestureRecognizer>) {
            let Some(recognizer) = recognizer else {
                return;
            };
            let Some(phase) = map_phase(recognizer.state()) else {
                return;
            };
            let Some(pos) = top_left_point(recognizer) else {
                return;
            };
            let time_secs = self.ivars().epoch.elapsed().as_secs_f64();
            let prev = self.ivars().last_pan_pt.get();
            let delta = match (phase, prev) {
                (GesturePhase::Changed, Some(prev_pt)) => {
                    self.ivars().last_pan_pt.set(Some(pos));
                    Point2::new(pos.x - prev_pt.x, pos.y - prev_pt.y)
                }
                (GesturePhase::Began | GesturePhase::Changed, _) => {
                    self.ivars().last_pan_pt.set(Some(pos));
                    Point2::new(0.0, 0.0)
                }
                (GesturePhase::Ended | GesturePhase::Cancelled, _) => {
                    self.ivars().last_pan_pt.set(None);
                    Point2::new(0.0, 0.0)
                }
            };
            (self.ivars().callback)(RawInputEvent::NativeTouchPan {
                pos,
                delta,
                phase,
                time_secs,
            });
        }

        #[unsafe(method(handleLongPress:))]
        fn handle_long_press(&self, recognizer: Option<&NSPressGestureRecognizer>) {
            let Some(recognizer) = recognizer else {
                return;
            };
            let Some(phase) = map_phase(recognizer.state()) else {
                return;
            };
            let Some(pos) = top_left_point(recognizer) else {
                return;
            };
            let time_secs = self.ivars().epoch.elapsed().as_secs_f64();
            (self.ivars().callback)(RawInputEvent::NativeTouchLongPress {
                pos,
                phase,
                time_secs,
            });
        }

        #[unsafe(method(handleMagnify:))]
        fn handle_magnify(&self, recognizer: Option<&NSMagnificationGestureRecognizer>) {
            let Some(recognizer) = recognizer else {
                return;
            };
            let Some(phase) = map_phase(recognizer.state()) else {
                return;
            };
            // `NSMagnificationGestureRecognizer.magnification` is cumulative across the gesture;
            // convert to incremental delta so `InputRouter` handles AppKit and winit identically.
            let total = recognizer.magnification();
            let prev = self.ivars().last_magnify.get();
            let delta = match phase {
                GesturePhase::Began => {
                    self.ivars().last_magnify.set(total);
                    total
                }
                GesturePhase::Changed => {
                    self.ivars().last_magnify.set(total);
                    total - prev
                }
                GesturePhase::Ended | GesturePhase::Cancelled => {
                    self.ivars().last_magnify.set(0.0);
                    0.0
                }
            };
            let time_secs = self.ivars().epoch.elapsed().as_secs_f64();
            (self.ivars().callback)(RawInputEvent::NativeMagnify {
                magnification: delta,
                phase,
                time_secs,
            });
        }
    }
);

impl VitaTouchGestureBridge {
    fn new(mtm: MainThreadMarker, callback: NativeTouchCallback) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(TouchBridgeIvars {
            callback,
            epoch: Instant::now(),
            last_pan_pt: Cell::new(None),
            last_magnify: Cell::new(0.0),
        });
        // SAFETY: `NSObject::init` on freshly allocated subclass instance with initialized ivars.
        unsafe { msg_send![super(this), init] }
    }
}

fn map_phase(state: NSGestureRecognizerState) -> Option<GesturePhase> {
    match state {
        NSGestureRecognizerState::Began => Some(GesturePhase::Began),
        NSGestureRecognizerState::Changed => Some(GesturePhase::Changed),
        NSGestureRecognizerState::Ended => Some(GesturePhase::Ended),
        NSGestureRecognizerState::Cancelled | NSGestureRecognizerState::Failed => {
            Some(GesturePhase::Cancelled)
        }
        _ => None,
    }
}

fn top_left_point(recognizer: &NSGestureRecognizer) -> Option<Point2> {
    let view = recognizer.view()?;
    let pt: NSPoint = recognizer.locationInView(Some(&view));
    let bounds = view.bounds();
    let x = pt.x - bounds.origin.x;
    let y = if view.isFlipped() {
        pt.y - bounds.origin.y
    } else {
        bounds.origin.y + bounds.size.height - pt.y
    };
    Some(Point2::new(x, y))
}

/// Main-thread RAII owner for native AppKit direct-touch gesture recognizers attached to the
/// launcher `NSView`. Detaches recognizers and clears their delegate/target/action on drop while
/// AppKit and main-thread TLS are still alive.
pub struct AttachedTouchState {
    recognizers: Vec<Retained<NSGestureRecognizer>>,
    // Keep bridge last so recognizers detach from their view before `bridge` drops.
    _bridge: Retained<VitaTouchGestureBridge>,
}

impl Drop for AttachedTouchState {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            for rec in &self.recognizers {
                rec.setEnabled(false);
                rec.setDelegate(None);
                // SAFETY: Clearing target and action to `None` is always valid and prevents
                // delayed action dispatch if AppKit briefly retains `rec` during teardown.
                unsafe {
                    rec.setTarget(None);
                    rec.setAction(None);
                }
                if let Some(view) = rec.view() {
                    view.removeGestureRecognizer(rec);
                }
            }
        });
    }
}

fn configure_non_delaying(recognizer: &NSGestureRecognizer) {
    recognizer.setDelaysPrimaryMouseButtonEvents(false);
    recognizer.setDelaysSecondaryMouseButtonEvents(false);
    recognizer.setDelaysOtherMouseButtonEvents(false);
    recognizer.setDelaysKeyEvents(false);
    recognizer.setDelaysMagnificationEvents(false);
    recognizer.setDelaysRotationEvents(false);
}

/// Attaches native AppKit direct-touch gesture recognizers (macOS 27 OLED Touch & Sidecar iPad)
/// and safely probes macOS 27+ `directTouchSystemGesturesDisabled` via `respondsToSelector:`.
///
/// The caller must keep the returned [`AttachedTouchState`] alive for as long as touch callbacks
/// should be delivered and drop it on the main thread before window/event-loop teardown.
#[must_use]
pub fn attach_macos_touch_recognizers(
    mtm: MainThreadMarker,
    ns_view: &NSView,
    callback: NativeTouchCallback,
) -> AttachedTouchState {
    // Runtime-probe macOS 27+ API (`setDirectTouchSystemGesturesDisabled:`) safely without SDK lock.
    let sel_disable = sel!(setDirectTouchSystemGesturesDisabled:);
    if ns_view.respondsToSelector(sel_disable) {
        // SAFETY: Verified `ns_view` responds to `setDirectTouchSystemGesturesDisabled:` taking `BOOL`.
        let _: () = unsafe { msg_send![ns_view, setDirectTouchSystemGesturesDisabled: true] };
    }

    let bridge = VitaTouchGestureBridge::new(mtm, callback);
    let target_obj: &AnyObject = &bridge;
    let delegate = objc2::runtime::ProtocolObject::from_ref(&*bridge);

    // 1. Direct Tap (`NSClickGestureRecognizer`)
    // SAFETY: `AttachedTouchState::drop` detaches and clears target/action on `recognizers` before
    // `_bridge` drops, and selector matches `handleClick:`.
    let click = unsafe {
        NSClickGestureRecognizer::initWithTarget_action(
            mtm.alloc(),
            Some(target_obj),
            Some(sel!(handleClick:)),
        )
    };
    configure_non_delaying(&click);
    click.setDelegate(Some(delegate));
    ns_view.addGestureRecognizer(&click);

    // 2. Direct 1-Finger Pan (`NSPanGestureRecognizer`)
    // SAFETY: `AttachedTouchState::drop` detaches and clears target/action on `recognizers` before
    // `_bridge` drops, and selector matches `handlePan:`.
    let pan = unsafe {
        NSPanGestureRecognizer::initWithTarget_action(
            mtm.alloc(),
            Some(target_obj),
            Some(sel!(handlePan:)),
        )
    };
    configure_non_delaying(&pan);
    pan.setDelegate(Some(delegate));
    ns_view.addGestureRecognizer(&pan);

    // 3. Direct Long-Press (`NSPressGestureRecognizer`, ~300ms bubble lift / background settings)
    // SAFETY: `AttachedTouchState::drop` detaches and clears target/action on `recognizers` before
    // `_bridge` drops, and selector matches `handleLongPress:`.
    let press = unsafe {
        NSPressGestureRecognizer::initWithTarget_action(
            mtm.alloc(),
            Some(target_obj),
            Some(sel!(handleLongPress:)),
        )
    };
    press.setMinimumPressDuration(0.30);
    press.setAllowableMovement(8.0);
    configure_non_delaying(&press);
    press.setDelegate(Some(delegate));
    ns_view.addGestureRecognizer(&press);

    // 4. Direct 2-Finger Pinch-In Dismiss (`NSMagnificationGestureRecognizer`)
    // SAFETY: `AttachedTouchState::drop` detaches and clears target/action on `recognizers` before
    // `_bridge` drops, and selector matches `handleMagnify:`.
    let magnify = unsafe {
        NSMagnificationGestureRecognizer::initWithTarget_action(
            mtm.alloc(),
            Some(target_obj),
            Some(sel!(handleMagnify:)),
        )
    };
    configure_non_delaying(&magnify);
    magnify.setDelegate(Some(delegate));
    ns_view.addGestureRecognizer(&magnify);

    let recognizers: Vec<Retained<NSGestureRecognizer>> = vec![
        Retained::into_super(click),
        Retained::into_super(pan),
        Retained::into_super(press),
        Retained::into_super(magnify),
    ];

    AttachedTouchState {
        recognizers,
        _bridge: bridge,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_appkit_gesture_states_accurately() {
        assert_eq!(map_phase(NSGestureRecognizerState::Possible), None);
        assert_eq!(
            map_phase(NSGestureRecognizerState::Began),
            Some(GesturePhase::Began)
        );
        assert_eq!(
            map_phase(NSGestureRecognizerState::Changed),
            Some(GesturePhase::Changed)
        );
        assert_eq!(
            map_phase(NSGestureRecognizerState::Ended),
            Some(GesturePhase::Ended)
        );
        assert_eq!(
            map_phase(NSGestureRecognizerState::Cancelled),
            Some(GesturePhase::Cancelled)
        );
        assert_eq!(
            map_phase(NSGestureRecognizerState::Failed),
            Some(GesturePhase::Cancelled)
        );
    }

    #[test]
    fn attaches_and_detaches_recognizers_without_tls_drop_panic() {
        let Some(mtm) = MainThreadMarker::new() else {
            // AppKit `NSView` / gesture recognizers require the main thread (`--test-threads=1`).
            return;
        };
        let view = NSView::new(mtm);
        let callback: NativeTouchCallback = std::sync::Arc::new(|_| {});
        let attached = attach_macos_touch_recognizers(mtm, &view, callback);
        // Exercise `objc2::rc::autoreleasepool` after attachment (the exact sequence that used to
        // invert TLS destruction order when `AttachedTouchState` lived in a `thread_local!`).
        autoreleasepool(|_| {
            assert_eq!(view.gestureRecognizers().count(), 4);
        });
        drop(attached);
        assert_eq!(view.gestureRecognizers().count(), 0);
    }
}
