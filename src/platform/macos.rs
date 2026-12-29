use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSColor, NSEvent,
    NSImage, NSNormalWindowLevel, NSRunningApplication, NSScreen, NSScreenSaverWindowLevel, NSView,
    NSWindow, NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGInterpolationQuality, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGColorSpaceSRGB, kCGNullWindowID,
    kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSBundle, NSFileManager, NSNumber, NSPoint, NSRect, NSSize,
    NSString, ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::cache::icon_pack::{ICON_BYTE_LEN, ICON_SIZE, unpremultiply_rgba8_in_place};
use crate::config::AppEntry;
use crate::platform::macos_touch::attach_macos_touch_recognizers;
use crate::platform::{
    LaunchedAppHandle, NativeTouchCallback, NativeWindowAttachment, PlatformBackend, PlatformError,
};

pub struct MacOsBackend {
    previous_frontmost_pid: Mutex<Option<i32>>,
}

impl Default for MacOsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MacOsBackend {
    #[must_use]
    pub fn new() -> Self {
        Self {
            previous_frontmost_pid: Mutex::new(None),
        }
    }

    fn make_app_entry(path: &Path) -> Option<AppEntry> {
        autoreleasepool(|_| {
            let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            let resolved_str = resolved.to_string_lossy();
            let ns_resolved = NSString::from_str(&resolved_str);
            let bundle = NSBundle::bundleWithPath(&ns_resolved);

            // Skip background-only helper bundles (`LSBackgroundOnly = true`)
            let info = bundle.as_ref().and_then(|b| b.infoDictionary());
            if let Some(ref info) = info
                && let Some(val) = info.objectForKey(ns_string!("LSBackgroundOnly"))
            {
                let is_background_only = if let Some(num) = val.downcast_ref::<NSNumber>() {
                    num.boolValue()
                } else if let Some(s) = val.downcast_ref::<NSString>() {
                    let text = s.to_string();
                    text == "1"
                        || text.eq_ignore_ascii_case("true")
                        || text.eq_ignore_ascii_case("yes")
                } else {
                    false
                };
                if is_background_only {
                    return None;
                }
            }

            let bundle_id = bundle
                .as_ref()
                .and_then(|b| b.bundleIdentifier())
                .map_or_else(|| resolved_str.into_owned(), |s| s.to_string());

            if bundle_id == "com.github.EETagent.AppArea" {
                return None;
            }

            // Localized macOS display name stripped of `.app`
            let orig_str = path.to_string_lossy();
            let ns_orig = NSString::from_str(&orig_str);
            let fm = NSFileManager::defaultManager();
            let localized = fm.displayNameAtPath(&ns_orig).to_string();
            let clean_name = localized
                .strip_suffix(".app")
                .unwrap_or(&localized)
                .trim()
                .to_owned();
            if clean_name.is_empty() || clean_name == "AppArea" {
                return None;
            }

            let mtime_ns = fs::metadata(&resolved)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64);

            let mut search_terms = Vec::new();
            let mut add = |name: String| {
                if !name.is_empty() && name != clean_name && !search_terms.contains(&name) {
                    search_terms.push(name);
                }
            };
            if let Some(stem) = resolved.file_stem() {
                add(stem.to_string_lossy().into_owned());
            }
            for key in [
                ns_string!("CFBundleName"),
                ns_string!("CFBundleDisplayName"),
            ] {
                if let Some(value) = info.as_ref().and_then(|i| i.objectForKey(key))
                    && let Some(name) = value.downcast_ref::<NSString>()
                {
                    add(name.to_string());
                }
                if objc2::available!(macos = 15.4)
                    && let Some(bundle) = &bundle
                {
                    let english = bundle.localizedStringForKey_value_table_localizations(
                        key,
                        None,
                        Some(ns_string!("InfoPlist")),
                        &NSArray::from_slice(&[ns_string!("en")]),
                    );
                    if &*english != key {
                        add(english.to_string());
                    }
                }
            }

            Some(AppEntry {
                id: bundle_id,
                name: clean_name,
                exec_path: path.to_string_lossy().into_owned(),
                icon_hint: None,
                exec_args: Vec::new(),
                is_terminal: false,
                search_terms,
                aumid: None,
                mtime_ns,
            })
        })
    }

    fn running_pid_for_bundle(bundle_id: &str) -> Option<(u32, bool)> {
        autoreleasepool(|_| {
            let ns_id = NSString::from_str(bundle_id);
            let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
            for app in &running {
                if !app.isTerminated() {
                    let pid = app.processIdentifier();
                    if pid > 0 {
                        return Some((pid as u32, app.isFinishedLaunching()));
                    }
                }
            }
            None
        })
    }

    fn has_visible_layer0_window(pid: u32) -> bool {
        let Some(list) = CGWindowListCopyWindowInfo(
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
            kCGNullWindowID,
        ) else {
            return false;
        };

        // SAFETY: `CGWindowListCopyWindowInfo` returns a `CFArray` of CoreFoundation objects
        // (window-description `CFDictionary` entries); we validate each entry via `downcast`.
        let entries: &CFArray<CFType> = unsafe { list.cast_unchecked() };
        let count = entries.len();

        // SAFETY: CoreGraphics window dictionary key constants are immutable process-lifetime
        // `CFString` statics provided by the CoreGraphics framework.
        let (k_pid, k_layer, k_alpha, k_bounds) = unsafe {
            (
                kCGWindowOwnerPID,
                kCGWindowLayer,
                kCGWindowAlpha,
                kCGWindowBounds,
            )
        };

        for idx in 0..count {
            let Some(item) = entries.get(idx) else {
                continue;
            };
            let Ok(entry_raw) = item.downcast::<CFDictionary>() else {
                continue;
            };
            // SAFETY: Each `CGWindowListCopyWindowInfo` dictionary maps `CFString` keys to `CFType`
            // values (standard `kCFTypeDictionaryKeyCallBacks`/`ValueCallBacks`).
            let entry: &CFDictionary<CFString, CFType> = unsafe { entry_raw.cast_unchecked() };

            let owner_pid = entry
                .get(k_pid)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64());
            if owner_pid != Some(i64::from(pid)) {
                continue;
            }
            let layer = entry
                .get(k_layer)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64())
                .unwrap_or(-1);
            if layer != 0 {
                continue;
            }
            let alpha = entry
                .get(k_alpha)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_f64())
                .unwrap_or(0.0);
            if alpha <= 0.05 {
                continue;
            }
            if let Some(bounds_val) = entry.get(k_bounds)
                && let Ok(bounds_dict) = bounds_val.downcast::<CFDictionary>()
            {
                let mut rect = CGRect::ZERO;
                // SAFETY: `bounds_dict` is a verified `CFDictionary` and `&raw mut rect` points to
                // initialized stack memory for `CGRectMakeWithDictionaryRepresentation`.
                let ok = unsafe {
                    CGRectMakeWithDictionaryRepresentation(Some(&bounds_dict), &raw mut rect)
                };
                if ok && rect.size.width >= 80.0 && rect.size.height >= 80.0 {
                    return true;
                }
            }
        }
        false
    }

    /// Walks on-screen layer-0 windows in front-to-back order to find the topmost external app
    /// behind AppArea (used when AppArea was already activated by a Dock icon click).
    fn topmost_other_layer0_pid(own_pid: i32) -> Option<i32> {
        let list = CGWindowListCopyWindowInfo(
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
            kCGNullWindowID,
        )?;

        // SAFETY: `CGWindowListCopyWindowInfo` returns a `CFArray` of `CFDictionary` window entries.
        let entries: &CFArray<CFType> = unsafe { list.cast_unchecked() };
        // SAFETY: CoreGraphics window dictionary key constants are immutable process-lifetime statics.
        let (k_pid, k_layer, k_alpha, k_bounds) = unsafe {
            (
                kCGWindowOwnerPID,
                kCGWindowLayer,
                kCGWindowAlpha,
                kCGWindowBounds,
            )
        };

        for idx in 0..entries.len() {
            let Some(item) = entries.get(idx) else {
                continue;
            };
            let Ok(entry_raw) = item.downcast::<CFDictionary>() else {
                continue;
            };
            // SAFETY: Standard CoreGraphics window dictionary mapping `CFString` -> `CFType`.
            let entry: &CFDictionary<CFString, CFType> = unsafe { entry_raw.cast_unchecked() };

            let Some(owner_pid) = entry
                .get(k_pid)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64())
                .and_then(|p| i32::try_from(p).ok())
            else {
                continue;
            };
            if owner_pid <= 0 || owner_pid == own_pid {
                continue;
            }
            let layer = entry
                .get(k_layer)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i64())
                .unwrap_or(-1);
            if layer != 0 {
                continue;
            }
            let alpha = entry
                .get(k_alpha)
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_f64())
                .unwrap_or(0.0);
            if alpha <= 0.05 {
                continue;
            }
            if let Some(bounds_val) = entry.get(k_bounds)
                && let Ok(bounds_dict) = bounds_val.downcast::<CFDictionary>()
            {
                let mut rect = CGRect::ZERO;
                // SAFETY: Verified `CFDictionary` and initialized stack `CGRect`.
                let ok = unsafe {
                    CGRectMakeWithDictionaryRepresentation(Some(&bounds_dict), &raw mut rect)
                };
                if ok && rect.size.width >= 80.0 && rect.size.height >= 80.0 {
                    return Some(owner_pid);
                }
            }
        }
        None
    }

    fn ns_view_and_window(
        _mtm: MainThreadMarker,
        window: &Window,
    ) -> Option<(Retained<NSView>, Retained<NSWindow>)> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view_ptr = appkit.ns_view.as_ptr().cast::<NSView>();
        // SAFETY:
        // - `_mtm` statically guarantees execution on the main thread (`NSView: MainThreadOnly`).
        // - `winit` guarantees `appkit.ns_view` is a valid live `NSView` for the lifetime of `window`.
        let ns_view: Retained<NSView> = unsafe { Retained::retain(view_ptr)? };
        let ns_window = ns_view.window()?;
        Some((ns_view, ns_window))
    }
}

fn is_app_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

impl PlatformBackend for MacOsBackend {
    fn application_dirs(&self) -> Vec<PathBuf> {
        let mut roots = vec![PathBuf::from("/Applications")];
        // Some vendors install apps one level down. Never descend into bundles.
        if let Ok(entries) = fs::read_dir("/Applications") {
            roots.extend(
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|path| !is_app_bundle(path) && path.is_dir()),
            );
        }
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Applications"));
        }
        roots
    }

    fn scan_applications(&self) -> Vec<AppEntry> {
        let mut roots = self.application_dirs();
        roots.extend([
            PathBuf::from("/System/Applications"),
            PathBuf::from("/System/Applications/Utilities"),
            PathBuf::from("/System/Volumes/Preboot/Cryptexes/App/System/Applications"),
        ]);

        let mut seen_ids = HashSet::new();
        let mut results = Vec::new();
        for root in roots {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for item in entries.flatten() {
                let path = item.path();
                if is_app_bundle(&path)
                    && let Some(app) = Self::make_app_entry(&path)
                    && seen_ids.insert(app.id.clone())
                {
                    results.push(app);
                }
            }
        }

        results.sort_by_key(|a| a.name.to_lowercase());
        results
    }

    fn extract_icon_rgba8(&self, app: &AppEntry) -> Option<Vec<u8>> {
        autoreleasepool(|_| {
            let workspace = NSWorkspace::sharedWorkspace();
            let ns_path = NSString::from_str(&app.exec_path);
            let ns_image: Retained<NSImage> = workspace.iconForFile(&ns_path);

            let size = ICON_SIZE as usize;
            let size_f = size as f64;
            let bytes_per_row = size * 4;
            let mut pixels = vec![0_u8; ICON_BYTE_LEN];

            ns_image.setSize(NSSize::new(size_f, size_f));
            let mut proposed = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size_f, size_f));
            // SAFETY: `&raw mut proposed` points to a valid stack `NSRect`; `reference_context`
            // and `hints` are `None` (default AppKit context, no hints dictionary).
            let cg_img = unsafe {
                ns_image.CGImageForProposedRect_context_hints(&raw mut proposed, None, None)
            }?;

            // SAFETY: `kCGColorSpaceSRGB` is an immutable process-lifetime CoreGraphics `CFString`.
            let srgb_name = unsafe { kCGColorSpaceSRGB };
            let color_space =
                CGColorSpace::with_name(Some(srgb_name)).or_else(CGColorSpace::new_device_rgb)?;

            // Explicit big-endian 32-bit RGBA (`[R, G, B, A]`) premultiplied alpha in sRGB.
            let bitmap_info =
                CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;

            // SAFETY: `pixels` holds `bytes_per_row * size` writable bytes and remains alive and
            // unmoved until `ctx` is explicitly dropped below.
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

            CGContext::set_interpolation_quality(Some(&ctx), CGInterpolationQuality::High);

            let src_w = CGImage::width(Some(&cg_img)) as f64;
            let src_h = CGImage::height(Some(&cg_img)) as f64;
            let draw_rect = if src_w > 0.0 && src_h > 0.0 && (src_w - src_h).abs() > 0.5 {
                let scale = (size_f / src_w).min(size_f / src_h);
                let w = src_w * scale;
                let h = src_h * scale;
                CGRect::new(
                    CGPoint::new((size_f - w) * 0.5, (size_f - h) * 0.5),
                    CGSize::new(w, h),
                )
            } else {
                CGRect::new(CGPoint::ZERO, CGSize::new(size_f, size_f))
            };

            CGContext::draw_image(Some(&ctx), draw_rect, Some(&cg_img));
            // Drop `CGContext` (flushing rasterization into `pixels`) before mutating `pixels`.
            drop(ctx);

            // Normalize CoreGraphics premultiplied RGBA8 -> canonical straight-alpha RGBA8 sRGB
            unpremultiply_rgba8_in_place(&mut pixels);
            Some(pixels)
        })
    }

    fn launch_app(&self, app: &AppEntry) -> Result<LaunchedAppHandle, PlatformError> {
        let was_already_running = Self::running_pid_for_bundle(&app.id).is_some_and(|(_, fin)| fin);

        // Launch behind the overlay (`-g`) so the launcher retains Escape focus during WaitingSpin;
        // `activate_launched_app` brings it to the foreground right as FlyOut begins.
        let status = Command::new("/usr/bin/open")
            .arg("-g")
            .arg("-a")
            .arg(&app.exec_path)
            .status()
            .map_err(|e| PlatformError::LaunchFailed {
                app_id: app.id.clone(),
                reason: e.to_string(),
            })?;

        if !status.success() {
            return Err(PlatformError::LaunchFailed {
                app_id: app.id.clone(),
                reason: format!("open exited with {status}"),
            });
        }

        let pid = Self::running_pid_for_bundle(&app.id).map(|(p, _)| p);
        Ok(LaunchedAppHandle {
            app_id: app.id.clone(),
            pid,
            was_already_running,
            launched_at: Instant::now(),
            mock_ready_delay_secs: None,
        })
    }

    fn poll_app_window_ready(&self, handle: &LaunchedAppHandle) -> bool {
        let elapsed = handle.launched_at.elapsed().as_secs_f64();
        if handle.was_already_running && elapsed >= 0.55 {
            return true;
        }

        let bundle_state = Self::running_pid_for_bundle(&handle.app_id);
        let Some(pid) = handle.pid.or_else(|| bundle_state.map(|(p, _)| p)) else {
            return false;
        };
        let is_finished = bundle_state.is_some_and(|(_, fin)| fin);
        if is_finished && Self::has_visible_layer0_window(pid) {
            return elapsed >= 0.09;
        }
        false
    }

    fn activate_launched_app(&self, handle: &LaunchedAppHandle) {
        autoreleasepool(|_| {
            if let Some(pid) = handle.pid
                && let Ok(pid_i32) = i32::try_from(pid)
                && let Some(app) =
                    NSRunningApplication::runningApplicationWithProcessIdentifier(pid_i32)
                && !app.isTerminated()
            {
                #[allow(deprecated)]
                let _ = app
                    .activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
                return;
            }
            let ns_id = NSString::from_str(&handle.app_id);
            let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
            if let Some(app) = running.iter().find(|a| !a.isTerminated()) {
                #[allow(deprecated)]
                let _ = app
                    .activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
            }
        });
    }

    fn capture_previous_frontmost_app(&self) {
        autoreleasepool(|_| {
            let workspace = NSWorkspace::sharedWorkspace();
            let own_pid = std::process::id() as i32;
            let captured = workspace
                .frontmostApplication()
                .map(|front| front.processIdentifier())
                .filter(|&pid| pid > 0 && pid != own_pid)
                .or_else(|| Self::topmost_other_layer0_pid(own_pid));
            if let Some(pid) = captured
                && let Ok(mut guard) = self.previous_frontmost_pid.lock()
            {
                *guard = Some(pid);
            }
        });
    }

    fn restore_previous_frontmost_app(&self) {
        let pid_opt = self
            .previous_frontmost_pid
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(pid) = pid_opt {
            autoreleasepool(|_| {
                if let Some(app) =
                    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    && !app.isTerminated()
                {
                    #[allow(deprecated)]
                    let _ = app.activateWithOptions(
                        NSApplicationActivationOptions::ActivateIgnoringOtherApps,
                    );
                }
            });
        }
    }

    fn configure_process_policy(&self, show_dock_icon: bool) {
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            let policy = if show_dock_icon {
                NSApplicationActivationPolicy::Regular
            } else {
                NSApplicationActivationPolicy::Accessory
            };
            let _ = app.setActivationPolicy(policy);
        }
    }

    fn configure_launcher_window(
        &self,
        window: &Window,
        on_native_touch: Option<NativeTouchCallback>,
    ) -> Option<NativeWindowAttachment> {
        let mtm = MainThreadMarker::new()?;
        let (ns_view, ns_window) = Self::ns_view_and_window(mtm, window)?;

        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
        ns_window.setHasShadow(false);
        ns_window.setIgnoresMouseEvents(false);
        ns_window.setAcceptsMouseMovedEvents(true);
        ns_window.setLevel(NSScreenSaverWindowLevel - 2);
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        ns_view.setWantsLayer(true);
        if let Some(layer) = ns_view.layer() {
            layer.setOpaque(false);
        }

        on_native_touch.map(|cb| {
            NativeWindowAttachment::new(attach_macos_touch_recognizers(mtm, &ns_view, cb))
        })
    }

    fn configure_settings_window(&self, window: &Window, above_launcher: bool) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some((_, ns_window)) = Self::ns_view_and_window(mtm, window) else {
            return;
        };
        ns_window.setLevel(if above_launcher {
            NSScreenSaverWindowLevel
        } else {
            NSNormalWindowLevel
        });
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }

    fn present_settings_window(&self, window: &Window) {
        window.set_visible(true);
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            if app.isHidden() {
                app.unhideWithoutActivation();
            }
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            if let Some((_, ns_window)) = Self::ns_view_and_window(mtm, window) {
                ns_window.makeKeyAndOrderFront(None);
            }
        }
        window.focus_window();
    }

    fn present_launcher_window(&self, window: &Window) {
        window.set_visible(true);
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            if app.isHidden() {
                app.unhideWithoutActivation();
            }
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            if let Some((_, ns_window)) = Self::ns_view_and_window(mtm, window) {
                ns_window.orderFrontRegardless();
                ns_window.makeKeyAndOrderFront(None);
            }
        }
        window.focus_window();
    }

    fn hide_launcher_window(&self, window: &Window) {
        if let Some(mtm) = MainThreadMarker::new()
            && let Some((_, ns_window)) = Self::ns_view_and_window(mtm, window)
        {
            ns_window.orderOut(None);
        }
        window.set_visible(false);
    }

    fn fit_launcher_to_active_monitor(&self, window: &Window) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let Some((ns_view, ns_window)) = Self::ns_view_and_window(mtm, window) else {
            return false;
        };

        let mouse = NSEvent::mouseLocation();
        let screens = NSScreen::screens(mtm);
        let target_screen = screens
            .iter()
            .find(|s| {
                let f = s.frame();
                mouse.x >= f.origin.x
                    && mouse.x < f.origin.x + f.size.width
                    && mouse.y >= f.origin.y
                    && mouse.y < f.origin.y + f.size.height
            })
            .or_else(|| NSScreen::mainScreen(mtm))
            .or_else(|| screens.firstObject());

        let Some(screen) = target_screen else {
            return false;
        };

        let frame = screen.frame();
        ns_window.setLevel(NSScreenSaverWindowLevel - 2);
        if ns_window.frame() != frame {
            ns_window.setFrame_display(frame, false);
            ns_view.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
        }
        true
    }

    fn cursor_screen_position(&self) -> Option<(f64, f64)> {
        let mtm = MainThreadMarker::new()?;
        let pt = NSEvent::mouseLocation();
        // Convert AppKit bottom-left origin to top-left primary-display origin matching winit
        let screens = NSScreen::screens(mtm);
        let primary_h = screens
            .firstObject()
            .map_or(900.0, |s| s.frame().size.height);
        Some((pt.x, primary_h - pt.y))
    }

    fn open_directory_in_file_manager(&self, path: &Path) {
        let _ = fs::create_dir_all(path);
        let _ = Command::new("/usr/bin/open").arg(path).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_name_is_searchable_alongside_filename() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Demo.app");
        fs::create_dir_all(app.join("Contents")).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            "<plist><dict><key>CFBundleName</key><string>Example</string></dict></plist>",
        )
        .unwrap();
        let entry = MacOsBackend::make_app_entry(&app).unwrap();
        assert!(entry.search_terms.iter().any(|name| name == "Example"));
    }

    #[test]
    fn macos_extracts_real_system_app_icon_without_objc_type_mismatch() {
        let backend = MacOsBackend::new();
        let candidates = [
            "/System/Applications/Calculator.app",
            "/System/Applications/Utilities/Terminal.app",
            "/System/Applications/TextEdit.app",
        ];
        let Some(path) = candidates.iter().find(|p| Path::new(p).exists()) else {
            return;
        };
        let entry = AppEntry {
            id: "com.apple.test".to_owned(),
            name: "Test".to_owned(),
            exec_path: (*path).to_owned(),
            icon_hint: None,
            exec_args: Vec::new(),
            is_terminal: false,
            search_terms: Vec::new(),
            aumid: None,
            mtime_ns: 1,
        };
        let rgba = backend
            .extract_icon_rgba8(&entry)
            .expect("should extract 256x256 straight-alpha RGBA8 icon");
        assert_eq!(rgba.len(), ICON_BYTE_LEN);
        let lit_pixels = rgba.chunks_exact(4).filter(|px| px[3] > 200).count();
        assert!(
            lit_pixels > 1000,
            "expected opaque icon pixels, got {lit_pixels}"
        );
    }

    #[test]
    fn macos_scans_system_apps_and_checks_window_list_safely() {
        let backend = MacOsBackend::new();
        let apps = backend.scan_applications();
        assert!(
            !apps.is_empty(),
            "expected at least one installed macOS application"
        );
        // Verify CoreGraphics window list query executes safely on non-existent PID
        assert!(!MacOsBackend::has_visible_layer0_window(u32::MAX));
    }
}
