use std::ffi::CStr;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSImage, NSMenu, NSMenuItem,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSSize, NSString};

use crate::config::i18n::L10n;
use crate::platform::{DockAction, DockActionCallback};

/// Pixel resolution of the runtime blank empty macOS squircle Dock icon (`512×512` for Retina).
pub const DOCK_ICON_SIZE: usize = 512;

// Objective-C type encodings for `NSApplicationDelegate` methods dynamically added to
// `WinitApplicationDelegate`. `BOOL` is `_Bool` (`B`) on Apple Silicon and `signed char` (`c`) on x86_64.
const ENCODING_DOCK_MENU: &CStr = c"@@:@";
const ENCODING_DID_HIDE: &CStr = c"v@:@";
#[cfg(target_arch = "aarch64")]
const ENCODING_SHOULD_HANDLE_REOPEN: &CStr = c"B@:@B";
#[cfg(not(target_arch = "aarch64"))]
const ENCODING_SHOULD_HANDLE_REOPEN: &CStr = c"c@:@c";

struct DockHookState {
    menu: Retained<NSMenu>,
    callback: DockActionCallback,
}

/// Non-owning main-thread pointer to the heap-pinned `DockHookState` owned by `MacOsDockController`.
/// Always cleared to null in `MacOsDockController::drop` (invoked during `exiting()`) before
/// dropping any Objective-C objects or tearing down TLS.
static ACTIVE_DOCK_HOOK: AtomicPtr<DockHookState> = AtomicPtr::new(ptr::null_mut());

struct DockTargetIvars {
    callback: DockActionCallback,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DockTargetIvars]
    struct VitaDockMenuTarget;

    unsafe impl NSObjectProtocol for VitaDockMenuTarget {}

    impl VitaDockMenuTarget {
        #[unsafe(method(dockToggleLauncher:))]
        fn dock_toggle_launcher(&self, _sender: Option<&AnyObject>) {
            (self.ivars().callback)(DockAction::ToggleLauncher);
        }

        #[unsafe(method(dockOpenSettings:))]
        fn dock_open_settings(&self, _sender: Option<&AnyObject>) {
            (self.ivars().callback)(DockAction::OpenSettingsStandalone);
        }

        #[unsafe(method(dockRescanApps:))]
        fn dock_rescan_apps(&self, _sender: Option<&AnyObject>) {
            (self.ivars().callback)(DockAction::RescanApps);
        }

        #[unsafe(method(dockSortAppsAz:))]
        fn dock_sort_apps_az(&self, _sender: Option<&AnyObject>) {
            (self.ivars().callback)(DockAction::SortAppsAz);
        }

        #[unsafe(method(dockResetLayoutOrder:))]
        fn dock_reset_layout_order(&self, _sender: Option<&AnyObject>) {
            (self.ivars().callback)(DockAction::ResetLayoutOrder);
        }
    }
);

impl VitaDockMenuTarget {
    fn new(mtm: MainThreadMarker, callback: DockActionCallback) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(DockTargetIvars { callback });
        // SAFETY: `NSObject::init` on freshly allocated subclass instance with initialized ivars.
        unsafe { msg_send![super(this), init] }
    }
}

/// Objective-C trampoline for `-[WinitApplicationDelegate applicationDockMenu:]`.
///
/// # Safety
/// Invoked strictly by AppKit on the main thread matching `- (NSMenu *)applicationDockMenu:(NSApplication *)sender`.
unsafe extern "C-unwind" fn dock_menu_imp(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
) -> *mut NSMenu {
    if MainThreadMarker::new().is_none() {
        return ptr::null_mut();
    }
    let ptr = ACTIVE_DOCK_HOOK.load(Ordering::Acquire);
    if ptr.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `ptr` points to the live, heap-pinned `DockHookState` owned by `MacOsDockController`
    // on the main thread; `MacOsDockController::drop` atomically clears `ACTIVE_DOCK_HOOK` to null
    // before freeing the allocation.
    let state = unsafe { &*ptr };
    Retained::autorelease_return(state.menu.clone())
}

/// Objective-C trampoline for `-[WinitApplicationDelegate applicationShouldHandleReopen:hasVisibleWindows:]`.
///
/// # Safety
/// Invoked strictly by AppKit on the main thread matching
/// `- (BOOL)applicationShouldHandleReopen:(NSApplication *)sender hasVisibleWindows:(BOOL)flag`.
unsafe extern "C-unwind" fn handle_reopen_imp(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
    _has_visible_windows: Bool,
) -> Bool {
    if MainThreadMarker::new().is_none() {
        return Bool::NO;
    }
    let ptr = ACTIVE_DOCK_HOOK.load(Ordering::Acquire);
    if !ptr.is_null() {
        // SAFETY: `ptr` points to the live, heap-pinned `DockHookState` on the main thread.
        let state = unsafe { &*ptr };
        (state.callback)(DockAction::ToggleLauncher);
    }
    // Return `NO` so AppKit does not interfere with our custom Frame-0 presentation or dismiss flow.
    Bool::NO
}

/// Objective-C trampoline for `-[WinitApplicationDelegate applicationDidHide:]`.
///
/// # Safety
/// Invoked strictly by AppKit on the main thread matching `- (void)applicationDidHide:(NSNotification *)notification`.
unsafe extern "C-unwind" fn app_did_hide_imp(
    _this: *mut AnyObject,
    _cmd: Sel,
    _notification: *mut AnyObject,
) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let ptr = ACTIVE_DOCK_HOOK.load(Ordering::Acquire);
    if !ptr.is_null() {
        // SAFETY: `ptr` points to the live, heap-pinned `DockHookState` on the main thread.
        let state = unsafe { &*ptr };
        (state.callback)(DockAction::AppDidHide);
    }
}

fn install_delegate_methods_on_class(cls: &AnyClass) {
    let cls_ptr = ptr::from_ref(cls).cast_mut();

    // SAFETY: `dock_menu_imp` has the exact C-unwind ABI for `applicationDockMenu:` (`@@:@`),
    // and `class_addMethod` safely adds the method if absent (returning `NO` if already present).
    unsafe {
        let imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut NSMenu,
            Imp,
        >(dock_menu_imp);
        let _ = objc2::ffi::class_addMethod(
            cls_ptr,
            sel!(applicationDockMenu:),
            imp,
            ENCODING_DOCK_MENU.as_ptr(),
        );
    }

    // SAFETY: `handle_reopen_imp` has the exact C-unwind ABI for
    // `applicationShouldHandleReopen:hasVisibleWindows:` (`B@:@B` on arm64 / `c@:@c` on x86_64).
    unsafe {
        let imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, Bool) -> Bool,
            Imp,
        >(handle_reopen_imp);
        let _ = objc2::ffi::class_addMethod(
            cls_ptr,
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            imp,
            ENCODING_SHOULD_HANDLE_REOPEN.as_ptr(),
        );
    }

    // SAFETY: `app_did_hide_imp` has the exact C-unwind ABI for `applicationDidHide:` (`v@:@`).
    unsafe {
        let imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            Imp,
        >(app_did_hide_imp);
        let _ = objc2::ffi::class_addMethod(
            cls_ptr,
            sel!(applicationDidHide:),
            imp,
            ENCODING_DID_HIDE.as_ptr(),
        );
    }
}

fn make_menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Sel,
    target: &AnyObject,
) -> Retained<NSMenuItem> {
    let ns_title = NSString::from_str(title);
    let empty_equiv = NSString::from_str("");
    // SAFETY: `action` matches an Objective-C method defined on `VitaDockMenuTarget`, and
    // `MacOsDockController::drop` clears target/action before dropping `_target`.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &ns_title,
            Some(action),
            &empty_equiv,
        )
    };
    // SAFETY: `target` is kept alive by `MacOsDockController::_target` for as long as the item
    // holds this target reference; `Drop` clears target to `None` before `_target` drops.
    unsafe {
        item.setTarget(Some(target));
    }
    item.setEnabled(true);
    item
}

/// Native macOS Dock integration:
/// - Renders and applies a clean blank empty macOS squircle icon tile
/// - Hooks `applicationDockMenu:` on `WinitApplicationDelegate` with AppArea actions above
///   macOS's native Options / Show All Windows / Hide / Quit items
/// - Hooks `applicationShouldHandleReopen:hasVisibleWindows:` so clicking the Dock icon toggles AppArea
/// - Hooks `applicationDidHide:` so Cmd+H or Dock -> Hide cleanly syncs launcher state to 0.0% idle
/// - Supports live runtime toggling of Dock icon visibility (`Regular` vs `Accessory` activation policy)
pub struct MacOsDockController {
    visible: bool,
    item_toggle: Retained<NSMenuItem>,
    item_settings: Retained<NSMenuItem>,
    item_rescan: Retained<NSMenuItem>,
    item_sort_az: Retained<NSMenuItem>,
    item_reset_order: Retained<NSMenuItem>,
    icon: Option<Retained<NSImage>>,
    // Heap-pinned so `ACTIVE_DOCK_HOOK` remains valid after `MacOsDockController` moves into `AppAreaApp`.
    hook_state: Box<DockHookState>,
    // Keep `target` after menu items and `hook_state` so items detach target before `target` drops.
    #[cfg_attr(not(test), allow(dead_code))]
    target: Retained<VitaDockMenuTarget>,
}

impl MacOsDockController {
    pub fn start(l10n: L10n, visible: bool, callback: DockActionCallback) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        autoreleasepool(|_| {
            let target = VitaDockMenuTarget::new(mtm, Arc::clone(&callback));
            let target_obj: &AnyObject = &target;

            let menu_title = NSString::from_str("AppArea");
            let menu = NSMenu::initWithTitle(mtm.alloc(), &menu_title);
            menu.setAutoenablesItems(false);

            let item_toggle = make_menu_item(
                mtm,
                l10n.menu_show_apparea(),
                sel!(dockToggleLauncher:),
                target_obj,
            );
            let item_settings = make_menu_item(
                mtm,
                l10n.menu_settings(),
                sel!(dockOpenSettings:),
                target_obj,
            );
            let item_rescan = make_menu_item(
                mtm,
                l10n.menu_rescan_apps(),
                sel!(dockRescanApps:),
                target_obj,
            );
            let item_sort_az = make_menu_item(
                mtm,
                l10n.menu_sort_az(),
                sel!(dockSortAppsAz:),
                target_obj,
            );
            let item_reset_order = make_menu_item(
                mtm,
                l10n.menu_reset_layout_order(),
                sel!(dockResetLayoutOrder:),
                target_obj,
            );

            menu.addItem(&item_toggle);
            menu.addItem(&item_settings);
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            menu.addItem(&item_rescan);
            menu.addItem(&item_sort_az);
            menu.addItem(&item_reset_order);

            let hook_state = Box::new(DockHookState { menu, callback });
            let hook_ptr = ptr::from_ref(&*hook_state).cast_mut();
            ACTIVE_DOCK_HOOK.store(hook_ptr, Ordering::Release);

            let app = NSApplication::sharedApplication(mtm);
            if let Some(delegate) = app.delegate() {
                let delegate_obj: &AnyObject = (*delegate).as_ref();
                install_delegate_methods_on_class(delegate_obj.class());
                // Refresh `NSApplication`'s cached optional-delegate selector flags while keeping
                // the exact same `WinitApplicationDelegate` instance alive.
                app.setDelegate(None);
                app.setDelegate(Some(&delegate));
            }

            let icon = build_empty_macos_dock_ns_image(DOCK_ICON_SIZE);
            let controller = Self {
                visible,
                item_toggle,
                item_settings,
                item_rescan,
                item_sort_az,
                item_reset_order,
                icon,
                hook_state,
                target,
            };

            controller.apply_icon_image(&app);
            Some(controller)
        })
    }

    /// Re-applies the blank empty macOS squircle Dock icon after `applicationDidFinishLaunching:`
    /// so macOS and `winit`'s launch sequence never leave a stale default icon.
    pub fn apply_after_launch(&self) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        autoreleasepool(|_| {
            let app = NSApplication::sharedApplication(mtm);
            if self.visible {
                self.apply_icon_image(&app);
            }
        });
    }

    pub fn refresh_labels(&self, l10n: L10n, launcher_visible: bool) {
        autoreleasepool(|_| {
            let toggle_text = if launcher_visible {
                l10n.menu_hide_apparea()
            } else {
                l10n.menu_show_apparea()
            };
            self.item_toggle.setTitle(&NSString::from_str(toggle_text));
            self.item_settings
                .setTitle(&NSString::from_str(l10n.menu_settings()));
            self.item_rescan
                .setTitle(&NSString::from_str(l10n.menu_rescan_apps()));
            self.item_sort_az
                .setTitle(&NSString::from_str(l10n.menu_sort_az()));
            self.item_reset_order
                .setTitle(&NSString::from_str(l10n.menu_reset_layout_order()));
        });
    }

    /// Live-toggles macOS Dock icon visibility by switching between `Regular` and `Accessory`
    /// activation policies while keeping the currently open Settings window focused.
    pub fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        autoreleasepool(|_| {
            let app = NSApplication::sharedApplication(mtm);
            let policy = if visible {
                NSApplicationActivationPolicy::Regular
            } else {
                NSApplicationActivationPolicy::Accessory
            };
            let _ = app.setActivationPolicy(policy);
            if visible {
                self.apply_icon_image(&app);
            }
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        });
    }

    fn apply_icon_image(&self, app: &NSApplication) {
        if let Some(ref icon) = self.icon {
            // SAFETY: `icon` is a valid `NSImage` created on the main thread; `NSApplication`
            // retains the image internally.
            unsafe {
                app.setApplicationIconImage(Some(icon));
            }
        }
    }
}

impl Drop for MacOsDockController {
    fn drop(&mut self) {
        // Atomically unregister before detaching menu items or dropping `hook_state`.
        let self_ptr = ptr::from_ref(&*self.hook_state).cast_mut();
        let _ = ACTIVE_DOCK_HOOK.compare_exchange(
            self_ptr,
            ptr::null_mut(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );

        autoreleasepool(|_| {
            for item in [
                &self.item_toggle,
                &self.item_settings,
                &self.item_rescan,
                &self.item_sort_az,
                &self.item_reset_order,
            ] {
                item.setEnabled(false);
                // SAFETY: Clearing target and action to `None` is always valid and prevents
                // delayed action dispatch during AppKit termination.
                unsafe {
                    item.setTarget(None);
                    item.setAction(None);
                }
            }
        });
    }
}

/// Signed distance to Apple's flat-sided C² continuous macOS app icon squircle in normalized
/// tile coordinates (`[-1, 1]`). Straight edges span the central `38%` of each side (`b = 0.38`),
/// transitioning continuously into cubic L3 superellipse corners (`(|qx/r|^3 + |qy/r|^3)^(1/3) - 1`)
/// that match the straight-side distance identically at `dx = 0` and `dy = 0` (zero shadow seam).
#[inline]
fn squircle_sdf(nx: f32, ny: f32) -> f32 {
    const B: f32 = 0.38;
    const R: f32 = 1.0 - B;
    let dx = nx.abs() - B;
    let dy = ny.abs() - B;
    if dx > 0.0 && dy > 0.0 {
        let ux = dx / R;
        let uy = dy / R;
        ((ux * ux * ux + uy * uy * uy).cbrt() - 1.0) * R
    } else {
        dx.max(dy) - R
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Renders a clean, blank empty macOS squircle app icon (`size × size`, straight-alpha RGBA8 sRGB)
/// following Apple's standard macOS icon grid (`824/1024` tile inset, continuous squircle contour,
/// soft drop shadow inside the canvas margin, subtle alabaster-to-silver surface gradient, and
/// crisp hairline edge bevel with no inner artwork).
#[must_use]
pub fn render_empty_macos_dock_icon_rgba8(size: usize) -> Vec<u8> {
    let mut rgba = vec![0_u8; size * size * 4];
    if size == 0 {
        return rgba;
    }

    let size_f = size as f32;
    // Standard Apple macOS app icon tile proportion (`824 / 1024 = 0.8046875`)
    let tile_half = 824.0_f32 / 1024.0_f32;
    let px_per_tile_unit = tile_half * 0.5 * size_f;

    // Subtle macOS icon drop shadow inside the ~100/1024 margin
    let shadow_offset_v = (14.0_f32 / 1024.0_f32) * 2.0;
    let shadow_blur_px = (26.0_f32 / 1024.0_f32 * size_f).max(1.5);
    let edge_fade_px = (12.0_f32 / 1024.0_f32 * size_f).max(1.0);

    for y in 0..size {
        let v = ((y as f32 + 0.5) / size_f) * 2.0 - 1.0;
        let dist_y_edge = (y as f32).min((size - 1 - y) as f32);
        for x in 0..size {
            let u = ((x as f32 + 0.5) / size_f) * 2.0 - 1.0;
            let dist_x_edge = (x as f32).min((size - 1 - x) as f32);
            let edge_fade = (dist_x_edge.min(dist_y_edge) / edge_fade_px).clamp(0.0, 1.0);

            let nx = u / tile_half;
            let ny = v / tile_half;
            let d_px = squircle_sdf(nx, ny) * px_per_tile_unit;

            // Analytic 1px anti-aliased coverage for the squircle tile
            let tile_alpha = smoothstep(0.6, -0.6, d_px);

            // Soft downward drop shadow behind the tile
            let sh_ny = (v - shadow_offset_v) / tile_half;
            let d_sh_px = squircle_sdf(nx, sh_ny) * px_per_tile_unit;
            let shadow_alpha = if d_sh_px > -shadow_blur_px * 0.6 {
                let spread = (d_sh_px / shadow_blur_px).max(0.0);
                (-spread * spread * 2.1).exp() * 0.24 * edge_fade
            } else {
                0.24 * edge_fade
            };

            // Blank neutral macOS alabaster-to-cool-silver surface gradient
            let t = f32::midpoint(ny, 1.0).clamp(0.0, 1.0);
            let mut tr = 247.0 + (225.0 - 247.0) * t;
            let mut tg = 248.0 + (229.0 - 248.0) * t;
            let mut tb = 250.0 + (236.0 - 250.0) * t;

            // Subtle inner top specular bevel (~3px @ 512px) for authentic macOS tile depth
            let bevel_w = (4.0_f32 / 512.0_f32 * size_f).max(1.2);
            let rim_band = (1.0 - ((-d_px).max(0.0) / bevel_w).clamp(0.0, 1.0)).powi(2);
            let top_weight = smoothstep(0.15, -0.85, ny);
            let top_sheen = rim_band * top_weight * 10.0;
            tr = (tr + top_sheen).min(255.0);
            tg = (tg + top_sheen).min(255.0);
            tb = (tb + top_sheen).min(255.0);

            // Crisp hairline outer contour darken (~1.2px) so blank tile stays legible on light & dark Docks
            let stroke_w = (1.6_f32 / 512.0_f32 * size_f).max(0.8);
            let outer_rim = 1.0 - ((-d_px).max(0.0) / stroke_w).clamp(0.0, 1.0);
            let stroke_darken = outer_rim * (0.055 + 0.045 * t);
            tr *= 1.0 - stroke_darken;
            tg *= 1.0 - stroke_darken;
            tb *= 1.0 - stroke_darken;

            // Porter-Duff `tile over shadow` in straight alpha
            let out_a = tile_alpha + shadow_alpha * (1.0 - tile_alpha);
            let off = (y * size + x) * 4;
            if out_a > 1e-4 {
                // Shadow color is pure neutral dark `(12, 16, 24)`
                let bg_factor = shadow_alpha * (1.0 - tile_alpha);
                let out_r = (tr * tile_alpha + 12.0 * bg_factor) / out_a;
                let out_g = (tg * tile_alpha + 16.0 * bg_factor) / out_a;
                let out_b = (tb * tile_alpha + 24.0 * bg_factor) / out_a;
                rgba[off] = out_r.clamp(0.0, 255.0).round() as u8;
                rgba[off + 1] = out_g.clamp(0.0, 255.0).round() as u8;
                rgba[off + 2] = out_b.clamp(0.0, 255.0).round() as u8;
                rgba[off + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }

    rgba
}

fn build_empty_macos_dock_ns_image(size: usize) -> Option<Retained<NSImage>> {
    let mut pixels = render_empty_macos_dock_icon_rgba8(size);
    // CoreGraphics `PremultipliedLast` expects premultiplied RGBA8 pixels.
    for px in pixels.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        if a < 255 {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }

    // SAFETY: `kCGColorSpaceSRGB` is an immutable process-lifetime CoreGraphics `CFString`.
    let srgb_name = unsafe { kCGColorSpaceSRGB };
    let color_space =
        CGColorSpace::with_name(Some(srgb_name)).or_else(CGColorSpace::new_device_rgb)?;
    let bitmap_info =
        CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    let bytes_per_row = size * 4;

    // SAFETY: `pixels` holds `bytes_per_row * size` writable bytes and remains alive and unmoved
    // until `ctx` is dropped immediately after creating the immutable `CGImage` snapshot.
    let ctx = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            size,
            size,
            8,
            bytes_per_row,
            Some(&color_space),
            bitmap_info,
        )
    }?;
    let cg_image = CGBitmapContextCreateImage(Some(&ctx))?;
    drop(ctx);

    let size_f = size as f64;
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg_image,
        NSSize::new(size_f, size_f),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::config::i18n::AppLanguage;

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        struct DummyDockDelegate;

        unsafe impl NSObjectProtocol for DummyDockDelegate {}
    );

    impl DummyDockDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = mtm.alloc::<Self>().set_ivars(());
            // SAFETY: `NSObject::init` on freshly allocated subclass instance.
            unsafe { msg_send![super(this), init] }
        }
    }

    #[test]
    fn empty_macos_squircle_icon_geometry_and_preview() {
        let size = 256usize;
        let rgba = render_empty_macos_dock_icon_rgba8(size);
        assert_eq!(rgba.len(), size * size * 4);

        // Outer corners are transparent margin
        assert_eq!(rgba[3], 0, "top-left corner must be transparent");
        let br_off = ((size - 1) * size + (size - 1)) * 4;
        assert_eq!(rgba[br_off + 3], 0, "bottom-right corner must be transparent");

        // Center pixel is solid neutral light alabaster/silver (blank tile, no artwork)
        let center_off = ((size / 2) * size + (size / 2)) * 4;
        assert_eq!(rgba[center_off + 3], 255);
        assert!(rgba[center_off] > 225 && rgba[center_off + 1] > 225 && rgba[center_off + 2] > 225);

        // Verify subtle vertical gradient from top interior to bottom interior
        let top_in_off = ((size / 4) * size + (size / 2)) * 4;
        let bot_in_off = ((size * 3 / 4) * size + (size / 2)) * 4;
        assert!(rgba[top_in_off] > rgba[bot_in_off]);

        // Export preview strip (light Dock & dark Dock backdrops) for visual inspection
        let out_dir = std::path::Path::new("out/verify");
        if std::fs::create_dir_all(out_dir).is_ok() {
            let w = size * 2;
            let h = size;
            let mut img = vec![0_u8; w * h * 4];
            let bgs: [[u8; 3]; 2] = [[236, 238, 242], [28, 30, 36]];
            for (panel, bg) in bgs.iter().enumerate() {
                for y in 0..size {
                    for x in 0..size {
                        let sp = (y * size + x) * 4;
                        let a = f32::from(rgba[sp + 3]) / 255.0;
                        let dp = (y * w + (panel * size + x)) * 4;
                        for c in 0..3 {
                            img[dp + c] =
                                (f32::from(rgba[sp + c]) * a + f32::from(bg[c]) * (1.0 - a)).round()
                                    as u8;
                        }
                        img[dp + 3] = 255;
                    }
                }
            }
            let _ = image::save_buffer(
                out_dir.join("dock_icon_preview.png"),
                &img,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            );
        }
    }

    #[test]
    fn dock_delegate_hooks_menu_reopen_and_l10n_work_cleanly() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        autoreleasepool(|_| {
            let received = Arc::new(Mutex::new(Vec::<DockAction>::new()));
            let recv_clone = Arc::clone(&received);
            let cb: DockActionCallback = Arc::new(move |action| {
                if let Ok(mut guard) = recv_clone.lock() {
                    guard.push(action);
                }
            });

            let controller =
                MacOsDockController::start(L10n::new(AppLanguage::En), true, cb)
                    .expect("controller should start on main thread");

            let dummy = DummyDockDelegate::new(mtm);
            let dummy_obj: &AnyObject = &dummy;
            install_delegate_methods_on_class(dummy_obj.class());
            assert!(dummy.respondsToSelector(sel!(applicationDockMenu:)));
            assert!(dummy.respondsToSelector(sel!(applicationShouldHandleReopen:hasVisibleWindows:)));
            assert!(dummy.respondsToSelector(sel!(applicationDidHide:)));

            let app = NSApplication::sharedApplication(mtm);
            // SAFETY: Installed `applicationDockMenu:` returning autoreleased `NSMenu*`.
            let menu_ptr: *mut NSMenu =
                unsafe { msg_send![&*dummy, applicationDockMenu: &*app] };
            assert!(!menu_ptr.is_null());
            // SAFETY: Non-null valid autoreleased `NSMenu` returned by `dock_menu_imp`.
            let menu: &NSMenu = unsafe { &*menu_ptr };
            // 5 custom actions + 1 separator (no duplicate Quit — macOS appends Options/Hide/Quit)
            assert_eq!(menu.numberOfItems(), 6);
            assert_eq!(
                controller.item_toggle.title().to_string(),
                "Show AppArea"
            );

            // Refresh labels -> visible + Czech
            controller.refresh_labels(L10n::new(AppLanguage::Cs), true);
            assert_eq!(
                controller.item_toggle.title().to_string(),
                "Skrýt AppArea"
            );
            assert_eq!(
                controller.item_settings.title().to_string(),
                "Nastavení AppArea..."
            );

            // Simulate Dock click (`applicationShouldHandleReopen:hasVisibleWindows:`)
            // SAFETY: Installed `applicationShouldHandleReopen:hasVisibleWindows:` returning `Bool`.
            let reopen_res: Bool = unsafe {
                msg_send![&*dummy, applicationShouldHandleReopen: &*app, hasVisibleWindows: Bool::NO]
            };
            assert_eq!(reopen_res, Bool::NO);

            // Simulate Dock -> Hide (`applicationDidHide:`)
            // SAFETY: Installed `applicationDidHide:` accepting nullable notification object.
            unsafe {
                let (): () = msg_send![&*dummy, applicationDidHide: ptr::null::<AnyObject>()];
            }

            // Simulate clicking each Dock menu item target selector
            // SAFETY: Selectors are defined on `VitaDockMenuTarget`.
            unsafe {
                let (): () = msg_send![&*controller.target, dockOpenSettings: ptr::null::<AnyObject>()];
                let (): () = msg_send![&*controller.target, dockRescanApps: ptr::null::<AnyObject>()];
                let (): () = msg_send![&*controller.target, dockSortAppsAz: ptr::null::<AnyObject>()];
                let (): () = msg_send![&*controller.target, dockResetLayoutOrder: ptr::null::<AnyObject>()];
            }

            {
                let events = received.lock().expect("lock");
                assert_eq!(
                    *events,
                    vec![
                        DockAction::ToggleLauncher,
                        DockAction::AppDidHide,
                        DockAction::OpenSettingsStandalone,
                        DockAction::RescanApps,
                        DockAction::SortAppsAz,
                        DockAction::ResetLayoutOrder,
                    ]
                );
            }

            // Drop clears global hook safely; subsequent delegate calls must be harmless no-ops
            drop(controller);
            // SAFETY: Installed `applicationDockMenu:` safely returns null once detached.
            let after_drop_menu: *mut NSMenu =
                unsafe { msg_send![&*dummy, applicationDockMenu: &*app] };
            assert!(after_drop_menu.is_null());
        });
    }
}
