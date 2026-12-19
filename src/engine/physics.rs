use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use crate::config::settings::VitaSettings;
use crate::config::{AppEntry, FolderEntry, GridItem, LayoutState, MAX_FOLDER_ITEMS};
use crate::engine::animation::{
    LaunchAnimationPhase, LaunchAnimationState, build_launching_bubble_state, smootherstep,
    smoothstep, solve_c1_settle_target,
};
use crate::engine::folder::{
    ContextMenuAction, ContextMenuState, FolderBubbleRenderState, FrameRenderSnapshot,
    OpenFolderRenderState, OpenFolderState, TitleEditKey,
};
use crate::engine::layout::{
    EditChromeMetrics, FocusDir, FolderViewMetrics, Point2, Size2, VitaGridMetrics,
};

const MAX_FRAME_DT: f64 = 0.033;
const MAX_SUBSTEP_DT: f64 = 1.0 / 240.0;
const TOUCH_LIFT_VISUAL_OFFSET_Y: f64 = -12.0; // +12pt upward so finger does not obscure drop slot
const REORDER_GAP_DWELL_SECS: f64 = 0.14;
const FOLDER_DRAG_OUT_DWELL_SECS: f64 = 0.18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundCue {
    OpenBoard,
    DismissBoard,
    HoverTick,
    PageTurn,
    BubblePick,
    BubbleDrop,
    BubbleLaunch,
    FlyOutWhoosh,
    CancelWait,
    FolderOpen,
    FolderClose,
    FolderCreate,
    EditModeToggle,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    LayoutChanged(LayoutState),
    LaunchApp(AppEntry),
    FocusLaunchedApp,
    CancelLaunchWait,
    DismissComplete { via_launch: bool },
    Sound(SoundCue),
    OpenSettings,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TouchPressTarget {
    Bubble { app_id: String, center: Point2 },
    PageDot { page: usize },
    ChromeConsumed,
    Background,
    Ignored,
}

#[derive(Debug, Clone, Copy)]
pub struct RipplePulse {
    pub center: Point2,
    pub start_radius: f64,
    pub end_radius: f64,
    pub progress: f32,
    pub intensity: f32,
}

#[derive(Debug, Clone)]
pub struct BubbleRenderState {
    pub app_id: String,
    pub global_index: usize,
    pub page: usize,
    pub screen_center: Point2,
    pub radius: f64,
    pub scale: f32,
    pub squash_x: f32,
    pub squash_y: f32,
    pub hover_glow: f32,
    pub alpha: f32,
    pub label_alpha: f32,
    pub rot_x: f32,
    pub rot_y: f32,
    pub rot_z: f32,
    pub shadow_boost: f32,
    pub zoom_blur_amount: f32,
    pub is_dragging: bool,
    pub is_launching: bool,
    pub is_focused: bool,
}

#[derive(Debug, Clone)]
struct BubbleBody {
    pos: [f64; 2],
    vel: [f64; 2],
    prev_vel: [f64; 2],
    scale: f64,
    scale_vel: f64,
    squash: f64,
    squash_vel: f64,
    hover_glow: f64,
    rot_x: f64,
    rot_x_vel: f64,
    rot_y: f64,
    rot_y_vel: f64,
    rot_z: f64,
    rot_z_vel: f64,
    enter_alpha: f64,
    dismiss_start_pos: [f64; 2],
    dismiss_start_scale: f64,
    dismiss_start_rot_x: f64,
    dismiss_start_rot_y: f64,
    dismiss_alpha: f64,
    dismiss_shadow_alpha: f64,
    dismiss_label_alpha: f64,
    phase_offset: f64,
    inertia_weight: f64,
    initialized: bool,
}

#[derive(Debug, Clone)]
struct ActiveRipple {
    center: Point2,
    start_radius: f64,
    end_radius: f64,
    elapsed: f64,
    duration: f64,
    intensity: f32,
}

/// Pure, deterministic 120Hz+ substepped PS Vita LiveArea physics & animation engine.
/// Operates exclusively in logical points (`pt`) with zero GPU or platform dependencies.
pub struct VitaPhysicsEngine {
    pub items: Vec<GridItem>,
    pending_rescan: Option<Vec<GridItem>>,
    pub current_page: usize,
    pub scroll_offset: f64,
    pub scroll_velocity: f64,
    pub is_actively_scrolling: bool,
    last_scroll_time: f64,

    pub elapsed_time: f64,
    pub background_alpha: f32,
    pub ui_chrome_alpha: f32,

    pub gyro_offset: [f32; 2],
    gyro_smooth: [f64; 2],

    // Presentation / dismiss flags
    pub is_hidden: bool,
    pub is_opening: bool,
    pub is_dismissing: bool,
    open_elapsed: f64,
    open_start_bg_alpha: f64,
    dismiss_elapsed: f64,
    dismiss_start_bg_alpha: f64,
    pending_dismiss_finish_frames: u8,
    pub dismissed_via_launch: bool,

    // Folder & PS Vita Edit Mode state
    pub open_folder: Option<OpenFolderState>,
    pub edit_mode: bool,
    pub edit_mode_alpha: f32,
    pub context_menu: Option<ContextMenuState>,
    pub back_btn_hovered: bool,
    pub theme_btn_hovered: bool,
    pub new_folder_btn_hovered: bool,
    pub hovered_ellipsis_id: Option<String>,
    pub merge_target_id: Option<String>,
    merge_preview_progress: f64,
    merge_preview_center: Point2,
    dragging_from_folder: Option<String>,
    drag_outside_folder_elapsed: f64,
    pending_reorder_idx: Option<usize>,
    pending_reorder_elapsed: f64,
    next_folder_seq: u64,
    default_folder_prefix: String,

    // Pointer, Touch, Hover & Drag state
    pub pointer_location: Option<Point2>,
    hover_enabled: bool,
    last_pointer_location: Option<Point2>,
    last_pointer_time: f64,
    pointer_velocity: [f64; 2],
    pub hovered_app_id: Option<String>,
    pub pressed_app_id: Option<String>,
    pub dragging_app_id: Option<String>,
    dragging_via_touch: bool,
    drag_grab_offset: Point2,
    drag_current_pointer: Point2,
    edge_flip_cooldown: f64,

    // Keyboard navigation focus ring (hidden automatically on pointer/touch activity)
    pub focused_index: Option<usize>,

    // Launch animation state
    pub launch_state: Option<LaunchAnimationState>,
    launching_app: Option<AppEntry>,

    bodies: HashMap<String, BubbleBody>,
    ripples: Vec<ActiveRipple>,
    events: Vec<EngineEvent>,
}

impl Default for VitaPhysicsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VitaPhysicsEngine {
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            pending_rescan: None,
            current_page: 0,
            scroll_offset: 0.0,
            scroll_velocity: 0.0,
            is_actively_scrolling: false,
            last_scroll_time: -1.0,
            elapsed_time: 0.0,
            background_alpha: 0.0,
            ui_chrome_alpha: 1.0,
            gyro_offset: [0.0, 0.0],
            gyro_smooth: [0.0, 0.0],
            is_hidden: true,
            is_opening: false,
            is_dismissing: false,
            open_elapsed: 0.0,
            open_start_bg_alpha: 0.0,
            dismiss_elapsed: 0.0,
            dismiss_start_bg_alpha: 1.0,
            pending_dismiss_finish_frames: 0,
            dismissed_via_launch: false,
            open_folder: None,
            edit_mode: false,
            edit_mode_alpha: 0.0,
            context_menu: None,
            back_btn_hovered: false,
            theme_btn_hovered: false,
            new_folder_btn_hovered: false,
            hovered_ellipsis_id: None,
            merge_target_id: None,
            merge_preview_progress: 0.0,
            merge_preview_center: Point2::default(),
            dragging_from_folder: None,
            drag_outside_folder_elapsed: 0.0,
            pending_reorder_idx: None,
            pending_reorder_elapsed: 0.0,
            next_folder_seq: 1,
            default_folder_prefix: "Folder".to_owned(),
            pointer_location: None,
            hover_enabled: true,
            last_pointer_location: None,
            last_pointer_time: 0.0,
            pointer_velocity: [0.0, 0.0],
            hovered_app_id: None,
            pressed_app_id: None,
            dragging_app_id: None,
            dragging_via_touch: false,
            drag_grab_offset: Point2::default(),
            drag_current_pointer: Point2::default(),
            edge_flip_cooldown: 0.0,
            focused_index: None,
            launch_state: None,
            launching_app: None,
            bodies: HashMap::new(),
            ripples: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn set_default_folder_prefix(&mut self, prefix: &str) {
        if !prefix.trim().is_empty() {
            prefix.clone_into(&mut self.default_folder_prefix);
        }
    }

    pub fn drain_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.events)
    }

    #[must_use]
    pub fn to_layout_state(&self) -> LayoutState {
        LayoutState::from_grid_items(&self.items, self.current_page)
    }

    #[must_use]
    pub fn is_folder_open(&self) -> bool {
        self.open_folder.as_ref().is_some_and(|f| !f.is_closing)
    }

    #[must_use]
    pub fn is_editing_folder_title(&self) -> bool {
        self.open_folder
            .as_ref()
            .is_some_and(|f| !f.is_closing && f.is_editing_title)
    }

    #[must_use]
    pub fn is_busy_for_rescan(&self) -> bool {
        self.dragging_app_id.is_some()
            || self.launch_state.is_some()
            || self.is_editing_folder_title()
    }

    /// Commits a reconciled folder-aware grid immediately if idle, or defers until drag/launch/rename completes.
    pub fn queue_or_apply_grid_items(&mut self, new_items: Vec<GridItem>) {
        if self.is_busy_for_rescan() {
            self.pending_rescan = Some(new_items);
        } else {
            self.set_grid_items(new_items);
        }
    }

    /// Convenience wrapper accepting flat apps (converts each into a top-level `GridItem::App`).
    pub fn queue_or_apply_apps(&mut self, new_apps: Vec<AppEntry>) {
        let items = new_apps.into_iter().map(GridItem::App).collect();
        self.queue_or_apply_grid_items(items);
    }

    /// Convenience wrapper accepting flat apps (used by tests & headless CLI snapshots).
    pub fn set_apps(&mut self, new_apps: Vec<AppEntry>) {
        let items = new_apps.into_iter().map(GridItem::App).collect();
        self.set_grid_items(items);
    }

    fn make_fresh_body(seed_idx: usize) -> BubbleBody {
        let golden = (seed_idx as f64 * 0.618_033_988_75).fract();
        let hash = ((seed_idx.wrapping_mul(2_654_435_761)) & 0xFFFF) as f64 / 65_535.0;
        BubbleBody {
            pos: [0.0, 0.0],
            vel: [0.0, 0.0],
            prev_vel: [0.0, 0.0],
            scale: 1.0,
            scale_vel: 0.0,
            squash: 0.0,
            squash_vel: 0.0,
            hover_glow: 0.0,
            rot_x: 0.0,
            rot_x_vel: 0.0,
            rot_y: 0.0,
            rot_y_vel: 0.0,
            rot_z: 0.0,
            rot_z_vel: 0.0,
            enter_alpha: 1.0,
            dismiss_start_pos: [0.0, 0.0],
            dismiss_start_scale: 1.0,
            dismiss_start_rot_x: 0.0,
            dismiss_start_rot_y: 0.0,
            dismiss_alpha: 1.0,
            dismiss_shadow_alpha: 1.0,
            dismiss_label_alpha: 1.0,
            phase_offset: golden * PI * 2.0,
            inertia_weight: 0.72 + hash * 0.56,
            initialized: false,
        }
    }

    pub fn set_grid_items(&mut self, new_items: Vec<GridItem>) {
        let mut next_bodies = HashMap::with_capacity(new_items.len() * 2);
        let mut seed_idx = 0usize;

        for item in &new_items {
            let id = item.id();
            if let Some(existing) = self.bodies.remove(id) {
                next_bodies.insert(id.to_owned(), existing);
            } else {
                next_bodies.insert(id.to_owned(), Self::make_fresh_body(seed_idx));
            }
            seed_idx += 1;

            if let GridItem::Folder(folder) = item {
                if let Some(num_str) = folder.id.strip_prefix("folder.")
                    && let Ok(n) = num_str.parse::<u64>()
                {
                    self.next_folder_seq = self.next_folder_seq.max(n.saturating_add(1));
                }
                for app in &folder.apps {
                    if let Some(existing) = self.bodies.remove(&app.id) {
                        next_bodies.insert(app.id.clone(), existing);
                    } else {
                        next_bodies.insert(app.id.clone(), Self::make_fresh_body(seed_idx));
                    }
                    seed_idx += 1;
                }
            }
        }

        self.items = new_items;
        self.bodies = next_bodies;

        // Close opened folder cleanly if it vanished on rescan
        if let Some(ref open) = self.open_folder
            && !self
                .items
                .iter()
                .any(|it| it.as_folder().is_some_and(|f| f.id == open.folder_id))
        {
            self.open_folder = None;
        }
        if let Some(ref hov) = self.hovered_app_id
            && !self.bodies.contains_key(hov)
        {
            self.hovered_app_id = None;
        }
        if let Some(ref pressed) = self.pressed_app_id
            && !self.bodies.contains_key(pressed)
        {
            self.pressed_app_id = None;
        }
        if let Some(fi) = self.focused_index
            && fi >= self.items.len()
        {
            self.focused_index = if self.items.is_empty() {
                None
            } else {
                Some(self.items.len() - 1)
            };
        }
    }

    #[must_use]
    pub fn find_folder(&self, folder_id: &str) -> Option<&FolderEntry> {
        self.items
            .iter()
            .find_map(|it| it.as_folder().filter(|f| f.id == folder_id))
    }

    fn find_folder_mut(&mut self, folder_id: &str) -> Option<&mut FolderEntry> {
        self.items
            .iter_mut()
            .find_map(|it| it.as_folder_mut().filter(|f| f.id == folder_id))
    }

    #[must_use]
    pub fn find_app_anywhere(&self, app_id: &str) -> Option<&AppEntry> {
        for item in &self.items {
            match item {
                GridItem::App(app) if app.id == app_id => return Some(app),
                GridItem::Folder(folder) => {
                    if let Some(app) = folder.apps.iter().find(|a| a.id == app_id) {
                        return Some(app);
                    }
                }
                GridItem::App(_) => {}
            }
        }
        self.launching_app.as_ref().filter(|a| a.id == app_id)
    }

    #[must_use]
    pub fn all_apps_flat(&self) -> Vec<AppEntry> {
        let mut out = Vec::new();
        for item in &self.items {
            match item {
                GridItem::App(app) => out.push(app.clone()),
                GridItem::Folder(folder) => out.extend(folder.apps.iter().cloned()),
            }
        }
        out
    }

    fn allocate_folder_id_and_name(&mut self) -> (String, String) {
        let existing_ids: HashSet<&str> = self
            .items
            .iter()
            .filter_map(|i| i.as_folder().map(|f| f.id.as_str()))
            .collect();
        let existing_names: HashSet<String> = self
            .items
            .iter()
            .filter_map(|i| i.as_folder().map(|f| f.name.to_lowercase()))
            .collect();

        let mut seq = self.next_folder_seq.max(1);
        let id = loop {
            let cand = format!("folder.{seq}");
            if !existing_ids.contains(cand.as_str()) {
                self.next_folder_seq = seq + 1;
                break cand;
            }
            seq += 1;
        };

        let mut name_num = 1u64;
        let name = loop {
            let cand = format!("{} {name_num}", self.default_folder_prefix);
            if !existing_names.contains(&cand.to_lowercase()) {
                break cand;
            }
            name_num += 1;
        };

        (id, name)
    }

    fn emit_layout_changed(&mut self) {
        let state = self.to_layout_state();
        self.events.push(EngineEvent::LayoutChanged(state));
    }

    pub fn set_initial_page(&mut self, page: usize, viewport: Size2, settings: &VitaSettings) {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let max_page = metrics.page_count(self.items.len()).saturating_sub(1);
        self.current_page = page.min(max_page);
        self.scroll_offset = self.current_page as f64;
    }

    pub fn set_hover_enabled(&mut self, enabled: bool) {
        self.hover_enabled = enabled;
        if !enabled {
            self.hovered_app_id = None;
            self.hovered_ellipsis_id = None;
            self.back_btn_hovered = false;
            self.theme_btn_hovered = false;
            self.new_folder_btn_hovered = false;
            self.pointer_location = None;
        }
    }

    pub fn clear_keyboard_focus(&mut self) {
        self.focused_index = None;
        if let Some(open) = &mut self.open_folder {
            open.focused_member_idx = None;
        }
    }

    // ---- PS Vita Edit Mode & Folder Operations ----

    pub fn set_edit_mode(&mut self, enabled: bool) {
        if self.edit_mode == enabled {
            return;
        }
        self.edit_mode = enabled;
        self.context_menu = None;
        if !enabled {
            self.commit_folder_title_edit();
            self.hovered_ellipsis_id = None;
            self.theme_btn_hovered = false;
            self.new_folder_btn_hovered = false;
        }
        self.events
            .push(EngineEvent::Sound(SoundCue::EditModeToggle));
    }

    pub fn toggle_edit_mode(&mut self) {
        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }
        self.set_edit_mode(!self.edit_mode);
    }

    /// Snaps Edit Mode active immediately (for deterministic offscreen verification & tests).
    pub fn snap_edit_mode(&mut self, enabled: bool) {
        self.edit_mode = enabled;
        self.edit_mode_alpha = if enabled { 1.0 } else { 0.0 };
        self.context_menu = None;
    }

    /// Snaps Edit Mode active AND snaps all home bubbles immediately into their Edit Mode page-card positions.
    pub fn snap_edit_mode_steady(
        &mut self,
        enabled: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        self.snap_edit_mode(enabled);
        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let edit_a = f64::from(self.edit_mode_alpha);
        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            let page_delta = geom.page as f64 - self.scroll_offset;
            let (target_pt, edit_scale) =
                chrome.home_slot_transform(geom.position, page_delta, &metrics, edit_a);
            if let Some(body) = self.bodies.get_mut(item.id()) {
                body.pos = [target_pt.x, target_pt.y];
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = edit_scale;
                body.scale_vel = 0.0;
                body.initialized = true;
            }
        }
    }

    pub fn open_folder_by_id(
        &mut self,
        folder_id: &str,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return false;
        }
        let Some(folder_idx) = self
            .items
            .iter()
            .position(|it| it.as_folder().is_some_and(|f| f.id == folder_id))
        else {
            return false;
        };

        let metrics = VitaGridMetrics::new(viewport, settings);
        let geom = metrics.geometry(folder_idx);
        let page_delta = geom.page as f64 - self.scroll_offset;
        let origin_center = self
            .bodies
            .get(folder_id)
            .filter(|b| b.initialized)
            .map_or_else(
                || {
                    Point2::new(
                        geom.position.x,
                        geom.position.y + page_delta * metrics.page_pitch(),
                    )
                },
                |b| Point2::new(b.pos[0], b.pos[1]),
            );

        // Seed each member bubble at its exact miniature 3-4-3 position inside the closed folder orb
        if let Some(folder) = self.items[folder_idx].as_folder() {
            let member_ids: Vec<String> = folder.apps.iter().map(|a| a.id.clone()).collect();
            for (slot, app_id) in member_ids.into_iter().enumerate() {
                let mini_off = FolderViewMetrics::mini_slot_screen_offset(slot);
                let start_x = origin_center.x + mini_off.x * metrics.bubble_radius * 0.88;
                let start_y = origin_center.y + mini_off.y * metrics.bubble_radius * 0.88;
                let entry = self
                    .bodies
                    .entry(app_id)
                    .or_insert_with(|| Self::make_fresh_body(slot + 100));
                entry.pos = [start_x, start_y];
                entry.vel = [0.0, 0.0];
                entry.prev_vel = [0.0, 0.0];
                entry.scale = 0.24;
                entry.scale_vel = 2.4;
                entry.squash = 0.0;
                entry.squash_vel = 0.0;
                entry.rot_x = 0.0;
                entry.rot_y = 0.0;
                entry.rot_z = 0.0;
                entry.enter_alpha = 1.0;
                entry.dismiss_alpha = 1.0;
                entry.initialized = true;
            }
        }

        self.context_menu = None;
        self.hovered_app_id = None;
        self.hovered_ellipsis_id = None;
        self.pressed_app_id = None;
        self.open_folder = Some(OpenFolderState::opening(
            folder_id.to_owned(),
            origin_center,
            metrics.bubble_radius,
        ));
        self.spawn_ripple(
            origin_center,
            metrics.bubble_radius * 0.65,
            metrics.bubble_radius * 3.2,
            0.52,
            0.82,
        );
        self.events.push(EngineEvent::Sound(SoundCue::FolderOpen));
        true
    }

    /// Snaps a folder fully open immediately (used for deterministic headless rendering & unit tests).
    pub fn snap_folder_open(
        &mut self,
        folder_id: &str,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        let Some(folder_idx) = self
            .items
            .iter()
            .position(|it| it.as_folder().is_some_and(|f| f.id == folder_id))
        else {
            return false;
        };
        let metrics = VitaGridMetrics::new(viewport, settings);
        let fm = FolderViewMetrics::new(viewport, settings);
        let geom = metrics.geometry(folder_idx);

        if let Some(folder) = self.items[folder_idx].as_folder() {
            let member_ids: Vec<String> = folder.apps.iter().map(|a| a.id.clone()).collect();
            for (slot, app_id) in member_ids.into_iter().enumerate() {
                let (_, _, pos) = fm.slot_position(slot);
                let entry = self
                    .bodies
                    .entry(app_id)
                    .or_insert_with(|| Self::make_fresh_body(slot + 100));
                entry.pos = [pos.x, pos.y];
                entry.vel = [0.0, 0.0];
                entry.prev_vel = [0.0, 0.0];
                entry.scale = 1.0;
                entry.scale_vel = 0.0;
                entry.squash = 0.0;
                entry.squash_vel = 0.0;
                entry.hover_glow = 0.0;
                entry.rot_x = 0.0;
                entry.rot_y = 0.0;
                entry.rot_z = 0.0;
                entry.enter_alpha = 1.0;
                entry.dismiss_alpha = 1.0;
                entry.initialized = true;
            }
        }

        self.open_folder = Some(OpenFolderState::snapped_open(
            folder_id.to_owned(),
            geom.position,
            metrics.bubble_radius,
        ));
        true
    }

    pub fn close_open_folder(&mut self) {
        self.commit_folder_title_edit();
        self.context_menu = None;
        self.hovered_app_id = None;
        self.hovered_ellipsis_id = None;
        if let Some(open) = &mut self.open_folder
            && !open.is_closing
        {
            open.is_closing = true;
            open.progress_vel = -2.6;
            open.focused_member_idx = None;
            self.events.push(EngineEvent::Sound(SoundCue::FolderClose));
        }
    }

    pub fn begin_folder_title_edit(&mut self) -> bool {
        let Some(folder_id) = self
            .open_folder
            .as_ref()
            .filter(|f| !f.is_closing)
            .map(|f| f.folder_id.clone())
        else {
            return false;
        };
        let Some(name) = self.find_folder(&folder_id).map(|f| f.name.clone()) else {
            return false;
        };
        self.context_menu = None;
        if let Some(open) = &mut self.open_folder {
            open.begin_title_edit(&name);
            return true;
        }
        false
    }

    pub fn commit_folder_title_edit(&mut self) {
        let Some((folder_id, draft, prev)) = self.open_folder.as_mut().and_then(|open| {
            if !open.is_editing_title {
                return None;
            }
            open.is_editing_title = false;
            Some((
                open.folder_id.clone(),
                open.title_draft.clone(),
                open.title_before_edit.clone(),
            ))
        }) else {
            return;
        };

        let trimmed = draft.trim();
        let final_name = if trimmed.is_empty() {
            if prev.trim().is_empty() {
                self.default_folder_prefix.clone()
            } else {
                prev
            }
        } else {
            trimmed.to_owned()
        };

        let mut changed = false;
        if let Some(folder) = self.find_folder_mut(&folder_id)
            && folder.name != final_name
        {
            folder.name = final_name;
            changed = true;
        }
        if changed {
            self.emit_layout_changed();
        }
    }

    pub fn cancel_folder_title_edit(&mut self) {
        if let Some(open) = &mut self.open_folder
            && open.is_editing_title
        {
            open.is_editing_title = false;
            open.title_draft = open.title_before_edit.clone();
        }
    }

    pub fn handle_title_edit_key(&mut self, key: TitleEditKey) -> bool {
        let Some(open) = &mut self.open_folder else {
            return false;
        };
        if !open.is_editing_title || open.is_closing {
            return false;
        }
        match key {
            TitleEditKey::Char(ch) => open.insert_char(ch),
            TitleEditKey::Backspace => open.backspace(),
            TitleEditKey::Delete => open.delete_forward(),
            TitleEditKey::Left => open.move_left(),
            TitleEditKey::Right => open.move_right(),
            TitleEditKey::Home => open.move_home(),
            TitleEditKey::End => open.move_end(),
            TitleEditKey::ClearAll => open.clear_all(),
            TitleEditKey::Confirm => {
                self.commit_folder_title_edit();
                self.events.push(EngineEvent::Sound(SoundCue::BubbleDrop));
            }
            TitleEditKey::Cancel => {
                self.cancel_folder_title_edit();
                self.events.push(EngineEvent::Sound(SoundCue::CancelWait));
            }
        }
        true
    }

    /// Creates a new folder wrapping a single app at its exact top-level slot (PS Vita `... -> Create Folder`).
    pub fn create_folder_from_app(
        &mut self,
        app_id: &str,
        open_and_rename: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<String> {
        let idx = self
            .items
            .iter()
            .position(|it| it.as_app().is_some_and(|a| a.id == app_id))?;
        let GridItem::App(app) = self.items.remove(idx) else {
            return None;
        };
        let (folder_id, folder_name) = self.allocate_folder_id_and_name();
        let prev_body = self.bodies.get(&app.id).cloned();

        self.items.insert(
            idx,
            GridItem::Folder(FolderEntry {
                id: folder_id.clone(),
                name: folder_name,
                apps: vec![app],
            }),
        );

        let mut folder_body = prev_body.unwrap_or_else(|| Self::make_fresh_body(idx));
        folder_body.squash_vel += 3.8 * settings.jelly_squash_strength;
        folder_body.scale_vel += 2.2;
        let ripple_center = Point2::new(folder_body.pos[0], folder_body.pos[1]);
        self.bodies.insert(folder_id.clone(), folder_body);

        let metrics = VitaGridMetrics::new(viewport, settings);
        self.spawn_ripple(
            ripple_center,
            metrics.bubble_radius * 0.55,
            metrics.bubble_radius * 2.5,
            0.48,
            0.85,
        );
        self.events.push(EngineEvent::Sound(SoundCue::FolderCreate));
        self.emit_layout_changed();

        if open_and_rename {
            self.open_folder_by_id(&folder_id, viewport, settings);
            self.begin_folder_title_edit();
        }
        Some(folder_id)
    }

    /// Combines `dragged_app_id` into `target_id` (adding to an existing folder if `< 10` apps,
    /// or creating a brand new folder containing `[target_app, dragged_app]`).
    pub fn merge_app_into_target(
        &mut self,
        dragged_app_id: &str,
        target_id: &str,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<String> {
        if dragged_app_id == target_id {
            return None;
        }
        let drag_idx = self
            .items
            .iter()
            .position(|it| it.as_app().is_some_and(|a| a.id == dragged_app_id))?;
        let target_is_full_folder = self.items.iter().any(|it| {
            it.as_folder()
                .is_some_and(|f| f.id == target_id && f.apps.len() >= MAX_FOLDER_ITEMS)
        });
        if target_is_full_folder {
            return None;
        }
        let target_exists = self.items.iter().any(|it| it.id() == target_id);
        if !target_exists {
            return None;
        }

        let GridItem::App(dragged_app) = self.items.remove(drag_idx) else {
            return None;
        };
        let target_idx = self.items.iter().position(|it| it.id() == target_id)?;

        let metrics = VitaGridMetrics::new(viewport, settings);
        let result_folder_id = match &mut self.items[target_idx] {
            GridItem::Folder(folder) => {
                folder.apps.push(dragged_app);
                folder.id.clone()
            }
            GridItem::App(_) => {
                let GridItem::App(target_app) = self.items.remove(target_idx) else {
                    return None;
                };
                let prev_body = self.bodies.get(&target_app.id).cloned();
                let (folder_id, folder_name) = self.allocate_folder_id_and_name();
                self.items.insert(
                    target_idx,
                    GridItem::Folder(FolderEntry {
                        id: folder_id.clone(),
                        name: folder_name,
                        apps: vec![target_app, dragged_app],
                    }),
                );
                let mut fb = prev_body.unwrap_or_else(|| Self::make_fresh_body(target_idx));
                fb.initialized = true;
                self.bodies.insert(folder_id.clone(), fb);
                folder_id
            }
        };

        let ripple_center = if let Some(body) = self.bodies.get_mut(&result_folder_id) {
            body.squash_vel -= 4.6 * settings.jelly_squash_strength;
            body.scale_vel += 2.6;
            Point2::new(body.pos[0], body.pos[1])
        } else {
            metrics.geometry(target_idx).position
        };

        self.spawn_ripple(
            ripple_center,
            metrics.bubble_radius * 0.65,
            metrics.bubble_radius * 2.65,
            0.50,
            0.88,
        );
        self.events.push(EngineEvent::Sound(SoundCue::FolderCreate));
        self.emit_layout_changed();
        Some(result_folder_id)
    }

    /// Removes `app_id` from `folder_id` and places it back onto the Home Grid.
    /// Automatically dissolves the folder if it becomes empty!
    pub fn remove_app_from_folder(
        &mut self,
        folder_id: &str,
        app_id: &str,
        insert_at_current_page: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        let Some(folder_idx) = self
            .items
            .iter()
            .position(|it| it.as_folder().is_some_and(|f| f.id == folder_id))
        else {
            return false;
        };

        let (removed_app, folder_now_empty) = {
            let Some(folder) = self.items[folder_idx].as_folder_mut() else {
                return false;
            };
            let Some(member_idx) = folder.apps.iter().position(|a| a.id == app_id) else {
                return false;
            };
            let app = folder.apps.remove(member_idx);
            (app, folder.apps.is_empty())
        };

        if folder_now_empty {
            // Auto-dissolve empty folder: replace folder slot directly with the removed app!
            self.items.remove(folder_idx);
            self.bodies.remove(folder_id);
            self.items.insert(folder_idx, GridItem::App(removed_app));
            if self
                .open_folder
                .as_ref()
                .is_some_and(|f| f.folder_id == folder_id)
            {
                self.open_folder = None;
                self.events.push(EngineEvent::Sound(SoundCue::FolderClose));
            }
        } else {
            let insert_idx = if insert_at_current_page {
                let metrics = VitaGridMetrics::new(viewport, settings);
                let per_page = metrics.grid.items_per_page().max(1);
                ((self.current_page + 1) * per_page)
                    .min(self.items.len())
                    .min(folder_idx + 1)
            } else {
                (folder_idx + 1).min(self.items.len())
            };
            self.items.insert(insert_idx, GridItem::App(removed_app));
        }

        self.context_menu = None;
        self.events.push(EngineEvent::Sound(SoundCue::BubbleDrop));
        self.emit_layout_changed();
        true
    }

    /// Dissolves a folder, cleanly ungrouping all of its apps back onto the Home Grid in place.
    /// Never deletes or modifies real OS applications.
    pub fn delete_folder(&mut self, folder_id: &str) -> bool {
        let Some(folder_idx) = self
            .items
            .iter()
            .position(|it| it.as_folder().is_some_and(|f| f.id == folder_id))
        else {
            return false;
        };
        let GridItem::Folder(folder) = self.items.remove(folder_idx) else {
            return false;
        };
        let origin_pos = self
            .bodies
            .remove(folder_id)
            .map_or([0.0, 0.0], |b| b.pos);

        for (offset, app) in folder.apps.into_iter().enumerate() {
            let entry = self
                .bodies
                .entry(app.id.clone())
                .or_insert_with(|| Self::make_fresh_body(folder_idx + offset));
            if !entry.initialized {
                entry.pos = origin_pos;
                entry.scale = 0.65;
                entry.initialized = true;
            }
            self.items.insert(folder_idx + offset, GridItem::App(app));
        }

        if self
            .open_folder
            .as_ref()
            .is_some_and(|f| f.folder_id == folder_id)
        {
            self.open_folder = None;
        }
        self.context_menu = None;
        self.events.push(EngineEvent::Sound(SoundCue::FolderClose));
        self.emit_layout_changed();
        true
    }

    /// Opens the PS Vita `...` frosted action popup for any Home Grid or Opened Folder bubble.
    pub fn open_context_menu_for_target(
        &mut self,
        target_id: &str,
        in_folder_id: Option<String>,
        anchor_badge: Point2,
    ) {
        let actions = if in_folder_id.is_some() {
            vec![
                ContextMenuAction::RemoveFromFolder,
                ContextMenuAction::LaunchApp,
            ]
        } else if self
            .items
            .iter()
            .any(|it| it.as_folder().is_some_and(|f| f.id == target_id))
        {
            vec![
                ContextMenuAction::OpenFolder,
                ContextMenuAction::RenameFolder,
                ContextMenuAction::DeleteFolder,
            ]
        } else {
            vec![
                ContextMenuAction::CreateFolder,
                ContextMenuAction::LaunchApp,
            ]
        };

        self.context_menu = Some(ContextMenuState {
            target_id: target_id.to_owned(),
            in_folder_id,
            anchor_badge,
            actions,
            hovered_row: None,
        });
        self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
    }

    fn execute_context_menu_action(
        &mut self,
        menu: ContextMenuState,
        action: ContextMenuAction,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        self.context_menu = None;
        match action {
            ContextMenuAction::CreateFolder => {
                let _ = self.create_folder_from_app(&menu.target_id, true, viewport, settings);
            }
            ContextMenuAction::OpenFolder => {
                let _ = self.open_folder_by_id(&menu.target_id, viewport, settings);
            }
            ContextMenuAction::RenameFolder => {
                if self.open_folder_by_id(&menu.target_id, viewport, settings) {
                    self.begin_folder_title_edit();
                }
            }
            ContextMenuAction::DeleteFolder => {
                let _ = self.delete_folder(&menu.target_id);
            }
            ContextMenuAction::RemoveFromFolder => {
                if let Some(fid) = menu.in_folder_id {
                    let _ = self.remove_app_from_folder(&fid, &menu.target_id, true, viewport, settings);
                }
            }
            ContextMenuAction::LaunchApp => {
                self.edit_mode = false;
                let center = self
                    .bodies
                    .get(&menu.target_id)
                    .filter(|b| b.initialized)
                    .map_or_else(
                        || Point2::new(viewport.width * 0.5, viewport.height * 0.5),
                        |b| Point2::new(b.pos[0], b.pos[1]),
                    );
                let radius = if menu.in_folder_id.is_some() {
                    FolderViewMetrics::new(viewport, settings).bubble_radius
                } else {
                    VitaGridMetrics::new(viewport, settings).bubble_radius
                };
                self.trigger_launch_by_id(&menu.target_id, center, radius, settings);
            }
        }
    }

    /// Creates a new folder from the first ungrouped app on the current page (Edit Mode `+` button).
    fn trigger_quick_new_folder(&mut self, viewport: Size2, settings: &VitaSettings) -> bool {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let per_page = metrics.grid.items_per_page().max(1);
        let start = self.current_page * per_page;
        let end = (start + per_page).min(self.items.len());

        let candidate_id = self
            .items
            .get(start..end)
            .and_then(|slice| slice.iter().find_map(|it| it.as_app().map(|a| a.id.clone())))
            .or_else(|| {
                self.items
                    .iter()
                    .find_map(|it| it.as_app().map(|a| a.id.clone()))
            });

        if let Some(app_id) = candidate_id {
            self.create_folder_from_app(&app_id, true, viewport, settings)
                .is_some()
        } else {
            false
        }
    }

    /// Handles `Escape` / Back priority chain cleanly:
    /// 1. Cancel active inline folder title edit
    /// 2. Close active `...` popup menu
    /// 3. Close opened folder sphere
    /// 4. Exit Edit Mode
    /// 5. Dismiss launcher
    pub fn handle_escape_or_back(&mut self) {
        if self.is_editing_folder_title() {
            self.cancel_folder_title_edit();
            self.events.push(EngineEvent::Sound(SoundCue::CancelWait));
            return;
        }
        if self.context_menu.is_some() {
            self.context_menu = None;
            self.events.push(EngineEvent::Sound(SoundCue::CancelWait));
            return;
        }
        if self.is_folder_open() {
            self.close_open_folder();
            return;
        }
        if self.edit_mode {
            self.set_edit_mode(false);
            return;
        }
        self.begin_dismiss();
    }

    /// Right-clicking a bubble opens Edit Mode + its `...` menu; right-clicking empty space returns `false`
    /// so the router can open Settings as before.
    pub fn handle_secondary_click(
        &mut self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return true;
        }
        self.commit_folder_title_edit();

        if let Some(open) = self.open_folder.as_ref().filter(|f| !f.is_closing) {
            let folder_id = open.folder_id.clone();
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((app_id, center)) = self.hit_test_open_folder_bubble(point, viewport, settings)
            {
                let (badge_center, _) =
                    EditChromeMetrics::ellipsis_badge_for_bubble(center, fm.bubble_radius);
                if !self.edit_mode {
                    self.edit_mode = true;
                }
                self.open_context_menu_for_target(&app_id, Some(folder_id), badge_center);
                return true;
            }
            if fm.title_pill.contains(point) {
                self.begin_folder_title_edit();
                return true;
            }
            return false;
        }

        if let Some((id, center)) = self.hit_test_bubble(point, viewport, settings) {
            let metrics = VitaGridMetrics::new(viewport, settings);
            let (badge_center, _) =
                EditChromeMetrics::ellipsis_badge_for_bubble(center, metrics.bubble_radius);
            if !self.edit_mode {
                self.edit_mode = true;
            }
            self.open_context_menu_for_target(&id, None, badge_center);
            return true;
        }
        false
    }

    /// Interruptible center-out 3D zoom-in presentation from behind camera.
    pub fn begin_presentation(&mut self, viewport: Size2, settings: &VitaSettings) {
        let was_interrupting_dismiss = self.is_dismissing;
        let preserve_bg = was_interrupting_dismiss || self.is_opening;
        let metrics = VitaGridMetrics::new(viewport, settings);
        let pages = metrics.page_count(self.items.len());
        self.current_page = self.current_page.min(pages.saturating_sub(1));
        if !was_interrupting_dismiss {
            self.scroll_offset = self.current_page as f64;
            self.scroll_velocity = 0.0;
        }

        self.is_actively_scrolling = false;
        self.launch_state = None;
        self.launching_app = None;
        self.open_folder = None;
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.merge_target_id = None;
        self.merge_preview_progress = 0.0;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
        self.pressed_app_id = None;
        self.hovered_app_id = None;
        self.hovered_ellipsis_id = None;
        self.is_hidden = false;
        self.is_dismissing = false;
        self.dismissed_via_launch = false;
        self.pending_dismiss_finish_frames = 0;
        self.dismiss_elapsed = 0.0;
        self.is_opening = true;
        self.open_elapsed = 0.0;
        self.open_start_bg_alpha = if preserve_bg {
            f64::from(self.background_alpha).max(0.14)
        } else {
            0.14
        };
        if !preserve_bg {
            self.background_alpha = 0.14;
            self.ui_chrome_alpha = 0.14;
            self.ripples.clear();
        }

        let center = [metrics.center_x, metrics.center_y];
        let page_pitch = metrics.page_pitch();
        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            let page_delta = geom.page as f64 - self.scroll_offset;
            let target = [
                geom.position.x,
                geom.position.y + page_delta * page_pitch,
            ];
            let from_center = [target[0] - center[0], target[1] - center[1]];
            let len = from_center[0].hypot(from_center[1]);
            let radial_dir = if len > 1.0 {
                [from_center[0] / len, from_center[1] / len]
            } else {
                [0.0, 1.0]
            };

            if let Some(body) = self.bodies.get_mut(item.id()) {
                if was_interrupting_dismiss && body.initialized {
                    body.enter_alpha = body.dismiss_alpha.max(0.18);
                    body.dismiss_alpha = 1.0;
                    body.dismiss_shadow_alpha = 1.0;
                    body.dismiss_label_alpha = 1.0;
                } else {
                    body.pos = [
                        center[0] + from_center[0] * 2.05,
                        center[1] + from_center[1] * 2.05,
                    ];
                    body.vel = [0.0, 0.0];
                    body.prev_vel = [0.0, 0.0];
                    body.scale = 2.85;
                    body.scale_vel = -3.4;
                    body.squash = 0.0;
                    body.squash_vel = 0.0;
                    body.hover_glow = 0.0;
                    body.rot_x = -radial_dir[1] * 0.16;
                    body.rot_x_vel = radial_dir[1] * 0.9;
                    body.rot_y = radial_dir[0] * 0.16;
                    body.rot_y_vel = -radial_dir[0] * 0.9;
                    body.rot_z = 0.0;
                    body.rot_z_vel = 0.0;
                    body.enter_alpha = 0.12;
                    body.dismiss_alpha = 1.0;
                    body.dismiss_shadow_alpha = 1.0;
                    body.dismiss_label_alpha = 1.0;
                    body.initialized = true;
                }
            }
        }

        self.events.push(EngineEvent::Sound(SoundCue::OpenBoard));
    }

    /// Snaps immediately into steady-state (used for deterministic offscreen exports & tests).
    pub fn snap_to_steady_state(&mut self, page: usize, viewport: Size2, settings: &VitaSettings) {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let pages = metrics.page_count(self.items.len());
        self.current_page = page.min(pages.saturating_sub(1));
        self.scroll_offset = self.current_page as f64;
        self.scroll_velocity = 0.0;
        self.is_hidden = false;
        self.is_opening = false;
        self.is_dismissing = false;
        self.pending_dismiss_finish_frames = 0;
        self.launch_state = None;
        self.launching_app = None;
        self.open_folder = None;
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.merge_target_id = None;
        self.merge_preview_progress = 0.0;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
        self.pressed_app_id = None;
        self.background_alpha = 1.0;
        self.ui_chrome_alpha = 1.0;
        self.ripples.clear();
        self.gyro_smooth = [0.0, 0.0];
        self.gyro_offset = [0.0, 0.0];

        let page_pitch = metrics.page_pitch();
        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            let page_delta = geom.page as f64 - self.scroll_offset;
            let target = [
                geom.position.x,
                geom.position.y + page_delta * page_pitch,
            ];
            if let Some(body) = self.bodies.get_mut(item.id()) {
                body.pos = target;
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = 1.0;
                body.scale_vel = 0.0;
                body.squash = 0.0;
                body.squash_vel = 0.0;
                body.hover_glow = 0.0;
                body.rot_x = 0.0;
                body.rot_x_vel = 0.0;
                body.rot_y = 0.0;
                body.rot_y_vel = 0.0;
                body.rot_z = 0.0;
                body.rot_z_vel = 0.0;
                body.enter_alpha = 1.0;
                body.dismiss_alpha = 1.0;
                body.dismiss_shadow_alpha = 1.0;
                body.dismiss_label_alpha = 1.0;
                body.initialized = true;
            }
        }
    }

    /// Immediately resets visibility state when the OS hides the entire application
    /// (e.g., macOS `Cmd+H` or Dock -> Hide) so rendering drops cleanly to 0.0% idle.
    pub fn force_hide_immediately(&mut self) {
        if self.launch_state.is_some() {
            self.launch_state = None;
            self.launching_app = None;
            self.events.push(EngineEvent::CancelLaunchWait);
        }
        self.commit_folder_title_edit();
        self.is_hidden = true;
        self.is_dismissing = false;
        self.is_opening = false;
        self.pending_dismiss_finish_frames = 0;
        self.open_folder = None;
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.merge_target_id = None;
        self.merge_preview_progress = 0.0;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
        self.pressed_app_id = None;
        self.hovered_app_id = None;
        self.hovered_ellipsis_id = None;
        self.focused_index = None;
        self.background_alpha = 0.0;
        self.ui_chrome_alpha = 0.0;
        self.flush_pending_rescan_if_idle();
    }

    /// Mirror-choreography exit with zero-jump state snapshot (also cancels cold-launch WaitingSpin).
    pub fn begin_dismiss(&mut self) {
        if self.is_dismissing || self.is_hidden {
            return;
        }
        let mut cancelled_wait = false;
        if let Some(launch) = &self.launch_state {
            if matches!(launch.phase, LaunchAnimationPhase::WaitingSpin { .. }) {
                self.launch_state = None;
                self.launching_app = None;
                cancelled_wait = true;
                self.events.push(EngineEvent::Sound(SoundCue::CancelWait));
                self.events.push(EngineEvent::CancelLaunchWait);
            } else {
                return;
            }
        }

        self.commit_folder_title_edit();
        self.open_folder = None;
        self.edit_mode = false;
        self.context_menu = None;
        self.is_opening = false;
        self.is_dismissing = true;
        self.dismissed_via_launch = false;
        self.pending_dismiss_finish_frames = 0;
        self.dismiss_elapsed = 0.0;
        self.dismiss_start_bg_alpha = f64::from(self.background_alpha).max(0.05);
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.merge_target_id = None;
        self.merge_preview_progress = 0.0;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
        self.pressed_app_id = None;
        self.hovered_app_id = None;
        self.hovered_ellipsis_id = None;
        self.focused_index = None;

        for item in &self.items {
            if let Some(body) = self.bodies.get_mut(item.id()) {
                body.dismiss_start_pos = body.pos;
                body.dismiss_start_scale = body.scale.max(0.35);
                body.dismiss_start_rot_x = body.rot_x;
                body.dismiss_start_rot_y = body.rot_y;
                body.dismiss_alpha = body.enter_alpha.max(0.01);
                body.dismiss_shadow_alpha = 1.0;
                body.dismiss_label_alpha = 1.0;
            }
        }

        if !cancelled_wait {
            self.events.push(EngineEvent::Sound(SoundCue::DismissBoard));
        }
    }

    pub fn spawn_ripple(
        &mut self,
        center: Point2,
        start_radius: f64,
        end_radius: f64,
        duration: f64,
        intensity: f32,
    ) {
        self.ripples.push(ActiveRipple {
            center,
            start_radius,
            end_radius,
            elapsed: 0.0,
            duration,
            intensity,
        });
        if self.ripples.len() > 8 {
            self.ripples.remove(0);
        }
    }

    #[must_use]
    pub fn active_ripples(&self) -> Vec<RipplePulse> {
        self.ripples
            .iter()
            .map(|r| RipplePulse {
                center: r.center,
                start_radius: r.start_radius,
                end_radius: r.end_radius,
                progress: (r.elapsed / r.duration.max(0.001)).clamp(0.0, 1.0) as f32,
                intensity: r.intensity,
            })
            .collect()
    }

    // ---- Scrolling & Paging ----

    pub fn jump_to_page(&mut self, page: usize, viewport: Size2, settings: &VitaSettings) {
        if self.launch_state.is_some() || self.is_dismissing || self.is_folder_open() {
            return;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let max_page = metrics.page_count(self.items.len()).saturating_sub(1);
        let clamped = page.min(max_page);
        if clamped != self.current_page {
            let dir = if clamped > self.current_page { 1.0 } else { -1.0 };
            self.current_page = clamped;
            self.scroll_velocity += dir * 1.95;
            self.inject_scroll_tilt_kick(dir, 1.5 * settings.tilt_angle_strength);
            self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
        }
        self.is_actively_scrolling = false;
    }

    pub fn step_page(&mut self, delta: isize, viewport: Size2, settings: &VitaSettings) {
        if self.is_folder_open() {
            return;
        }
        let target = if delta < 0 {
            self.current_page.saturating_sub(delta.unsigned_abs())
        } else {
            self.current_page.saturating_add(delta as usize)
        };
        self.jump_to_page(target, viewport, settings);
    }

    pub fn handle_scroll(
        &mut self,
        delta_y: f64,
        is_continuous: bool,
        gesture_ended: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        if self.launch_state.is_some() || self.is_dismissing || self.is_folder_open() {
            return;
        }
        self.context_menu = None;
        let metrics = VitaGridMetrics::new(viewport, settings);
        let max_page_idx = metrics.page_count(self.items.len()).saturating_sub(1);
        if self.current_page > max_page_idx {
            self.current_page = max_page_idx;
        }
        let max_page = max_page_idx as f64;

        if is_continuous {
            if gesture_ended {
                self.is_actively_scrolling = false;
                let projected = self.scroll_offset + self.scroll_velocity * 0.17;
                let clamped = projected.round().clamp(0.0, max_page) as usize;
                if clamped != self.current_page {
                    self.current_page = clamped;
                    self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
                }
            } else {
                self.is_actively_scrolling = true;
                let mut page_delta = -delta_y / (viewport.height * 0.68).max(240.0);
                if (self.scroll_offset < 0.0 && page_delta < 0.0)
                    || (self.scroll_offset > max_page && page_delta > 0.0)
                {
                    page_delta *= 0.25;
                }
                self.scroll_offset += page_delta;
                let dt_since = self.elapsed_time - self.last_scroll_time;
                let scroll_dt = if self.last_scroll_time >= 0.0 && dt_since > 1e-6 {
                    dt_since.clamp(1.0 / 240.0, 0.05)
                } else {
                    1.0 / 60.0
                };
                self.last_scroll_time = self.elapsed_time;
                let inst_vel = page_delta / scroll_dt;
                self.scroll_velocity = self.scroll_velocity * 0.50 + inst_vel * 0.50;
            }
        } else if delta_y.abs() > 0.2 {
            let dir: isize = if delta_y > 0.0 { -1 } else { 1 };
            let next = if dir < 0 {
                self.current_page.saturating_sub(1)
            } else {
                (self.current_page + 1).min(max_page as usize)
            };
            if next == self.current_page {
                self.scroll_velocity = dir as f64 * 1.1;
                self.inject_scroll_tilt_kick(dir as f64, 1.5 * settings.tilt_angle_strength);
            } else {
                self.current_page = next;
                self.scroll_velocity = dir as f64 * 2.4;
                self.inject_scroll_tilt_kick(dir as f64, 2.5 * settings.tilt_angle_strength);
                self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
            }
            self.is_actively_scrolling = false;
        }
    }

    pub fn cancel_active_interactions(&mut self) {
        self.is_actively_scrolling = false;
        self.pressed_app_id = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.drag_outside_folder_elapsed = 0.0;
        self.dragging_via_touch = false;
        self.hovered_app_id = None;
        self.merge_target_id = None;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
    }

    fn inject_scroll_tilt_kick(&mut self, direction: f64, magnitude: f64) {
        for item in &self.items {
            if let Some(body) = self.bodies.get_mut(item.id()) {
                body.rot_x_vel += -direction * magnitude * (0.92 + 0.16 * body.inertia_weight);
                body.squash_vel += 1.4;
            }
        }
    }

    // ---- Pointer, Touch, Drag & Keyboard Input ----

    fn hit_test_context_menu_row(&self, point: Point2, viewport: Size2) -> Option<usize> {
        let menu = self.context_menu.as_ref()?;
        let (card, row_h) = EditChromeMetrics::popup_menu_rect(
            menu.anchor_badge,
            menu.actions.len(),
            viewport,
        );
        if !card.contains(point) {
            return None;
        }
        let rel_y = point.y - (card.y + 8.0);
        if rel_y < 0.0 {
            return None;
        }
        let row = (rel_y / row_h).floor() as usize;
        if row < menu.actions.len() {
            Some(row)
        } else {
            None
        }
    }

    fn hit_test_home_ellipsis_badge(
        &self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<(String, Point2)> {
        if !self.edit_mode {
            return None;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let edit_a = f64::from(self.edit_mode_alpha);
        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            if (geom.page as f64 - self.scroll_offset).abs() > 0.65 {
                continue;
            }
            let page_delta = geom.page as f64 - self.scroll_offset;
            let (fallback_pt, fallback_scale) =
                chrome.home_slot_transform(geom.position, page_delta, &metrics, edit_a);
            let (center, scale) = self
                .bodies
                .get(item.id())
                .filter(|b| b.initialized)
                .map_or((fallback_pt, fallback_scale), |b| {
                    (Point2::new(b.pos[0], b.pos[1]), b.scale.max(0.2))
                });
            let (badge_center, badge_r) =
                EditChromeMetrics::ellipsis_badge_for_bubble(center, metrics.bubble_radius * scale);
            let hit_r = badge_r * 1.25;
            if point.dist_sq(badge_center) <= hit_r * hit_r {
                return Some((item.id().to_owned(), badge_center));
            }
        }
        None
    }

    fn hit_test_open_folder_ellipsis_badge(
        &self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<(String, String, Point2)> {
        if !self.edit_mode {
            return None;
        }
        let open = self.open_folder.as_ref().filter(|f| !f.is_closing)?;
        let folder = self.find_folder(&open.folder_id)?;
        let fm = FolderViewMetrics::new(viewport, settings);
        for (slot, app) in folder.apps.iter().take(MAX_FOLDER_ITEMS).enumerate() {
            let center = self
                .bodies
                .get(&app.id)
                .filter(|b| b.initialized)
                .map_or_else(
                    || fm.slot_position(slot).2,
                    |b| Point2::new(b.pos[0], b.pos[1]),
                );
            let (badge_center, badge_r) =
                EditChromeMetrics::ellipsis_badge_for_bubble(center, fm.bubble_radius);
            let hit_r = badge_r * 1.25;
            if point.dist_sq(badge_center) <= hit_r * hit_r {
                return Some((open.folder_id.clone(), app.id.clone(), badge_center));
            }
        }
        None
    }

    #[must_use]
    pub fn hit_test_open_folder_bubble(
        &self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<(String, Point2)> {
        let open = self.open_folder.as_ref().filter(|f| !f.is_closing)?;
        let folder = self.find_folder(&open.folder_id)?;
        let fm = FolderViewMetrics::new(viewport, settings);
        let hit_r = fm.bubble_radius * 1.12;
        let hit_r_sq = hit_r * hit_r;

        for (slot, app) in folder.apps.iter().take(MAX_FOLDER_ITEMS).enumerate() {
            let center = self
                .bodies
                .get(&app.id)
                .filter(|b| b.initialized)
                .map_or_else(
                    || fm.slot_position(slot).2,
                    |b| Point2::new(b.pos[0], b.pos[1]),
                );
            if point.dist_sq(center) <= hit_r_sq {
                return Some((app.id.clone(), center));
            }
        }
        None
    }

    pub fn handle_pointer_moved(&mut self, point: Point2, viewport: Size2, settings: &VitaSettings) {
        self.hover_enabled = true;
        self.focused_index = None;
        if let Some(open) = &mut self.open_folder {
            open.focused_member_idx = None;
        }

        let now = self.elapsed_time;
        if let Some(prev) = self.last_pointer_location {
            let dt = (now - self.last_pointer_time).clamp(1.0 / 120.0, 0.08);
            let vx = (point.x - prev.x) / dt;
            let vy = (point.y - prev.y) / dt;
            self.pointer_velocity[0] = self.pointer_velocity[0] * 0.45 + vx * 0.55;
            self.pointer_velocity[1] = self.pointer_velocity[1] * 0.45 + vy * 0.55;
        }
        self.last_pointer_location = Some(point);
        self.last_pointer_time = now;
        self.pointer_location = Some(point);

        if self.launch_state.is_some() || self.dragging_app_id.is_some() {
            return;
        }

        // Update context menu hover if open
        if self.context_menu.is_some() {
            let hov_row = self.hit_test_context_menu_row(point, viewport);
            if let Some(menu) = &mut self.context_menu {
                menu.hovered_row = hov_row;
            }
            self.hovered_app_id = None;
            self.hovered_ellipsis_id = None;
            return;
        }

        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let back_visible = self.is_folder_open() || self.edit_mode;
        self.back_btn_hovered = back_visible && chrome.hit_test_back_button(point);
        self.theme_btn_hovered =
            self.edit_mode && !self.is_folder_open() && chrome.hit_test_theme_button(point);
        self.new_folder_btn_hovered =
            self.edit_mode && !self.is_folder_open() && chrome.hit_test_new_folder_button(point);

        // Opened folder hover path
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            let title_hov = fm.title_pill.contains(point);
            if let Some(open) = &mut self.open_folder {
                open.title_hovered = title_hov;
            }
            self.hovered_ellipsis_id = self
                .hit_test_open_folder_ellipsis_badge(point, viewport, settings)
                .map(|(_, app_id, _)| app_id);
            let hit = if self.hovered_ellipsis_id.is_some() || self.back_btn_hovered || title_hov {
                None
            } else {
                self.hit_test_open_folder_bubble(point, viewport, settings)
            };
            self.update_bubble_hover_impulse(point, hit, fm.bubble_radius, settings);
            return;
        }

        // Home grid hover path
        self.hovered_ellipsis_id = self
            .hit_test_home_ellipsis_badge(point, viewport, settings)
            .map(|(id, _)| id);
        let hit = if self.hovered_ellipsis_id.is_some()
            || self.back_btn_hovered
            || self.theme_btn_hovered
            || self.new_folder_btn_hovered
        {
            None
        } else {
            self.hit_test_bubble(point, viewport, settings)
        };
        self.update_bubble_hover_impulse(point, hit, metrics.bubble_radius, settings);
    }

    fn update_bubble_hover_impulse(
        &mut self,
        point: Point2,
        hit: Option<(String, Point2)>,
        bubble_radius: f64,
        settings: &VitaSettings,
    ) {
        let new_hover = hit.as_ref().map(|(id, _)| id.clone());
        let hover_wobble = settings.hover_wobble_strength;

        if new_hover != self.hovered_app_id {
            if let Some(old_id) = &self.hovered_app_id
                && hover_wobble > 0.01
                && let Some(old_body) = self.bodies.get_mut(old_id)
            {
                old_body.rot_y_vel +=
                    (self.pointer_velocity[0] * 0.0016).clamp(-2.4, 2.4) * hover_wobble;
                old_body.rot_x_vel +=
                    (-self.pointer_velocity[1] * 0.0016).clamp(-2.4, 2.4) * hover_wobble;
            }

            self.hovered_app_id.clone_from(&new_hover);

            if let Some((id, hit_center)) = hit
                && let Some(body) = self.bodies.get_mut(&id)
            {
                let inv_r = 1.0 / bubble_radius.max(1.0);
                let rel_x = ((point.x - hit_center.x) * inv_r).clamp(-1.0, 1.0);
                let rel_y = ((point.y - hit_center.y) * inv_r).clamp(-1.0, 1.0);

                let swipe_y = (self.pointer_velocity[0] * 0.0024).clamp(-3.6, 3.6);
                let swipe_x = (-self.pointer_velocity[1] * 0.0024).clamp(-3.6, 3.6);
                let edge_y = rel_x * 3.4;
                let edge_x = -rel_y * 3.4;

                let base_rock = if swipe_x.abs() + swipe_y.abs() < 1.4 {
                    1.8
                } else {
                    0.0
                };
                body.rot_y_vel +=
                    (edge_y + swipe_y + if rel_x >= 0.0 { base_rock } else { -base_rock })
                        * hover_wobble;
                body.rot_x_vel += (edge_x
                    + swipe_x
                    + if rel_y >= 0.0 {
                        -base_rock * 0.72
                    } else {
                        base_rock * 0.72
                    })
                    * hover_wobble;
                body.rot_z_vel += ((rel_x * -rel_y) * 0.85).clamp(-0.85, 0.85) * hover_wobble;
                body.scale_vel += 1.15 * settings.hover_magnetic_strength;
                body.squash_vel += 1.25 * settings.jelly_squash_strength;
                self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
            }
        } else if let Some(id) = &new_hover
            && hover_wobble > 0.01
            && let Some(body) = self.bodies.get_mut(id)
        {
            let speed = self.pointer_velocity[0].hypot(self.pointer_velocity[1]);
            if speed > 36.0 {
                body.rot_y_vel +=
                    (self.pointer_velocity[0] * 0.00065).clamp(-1.6, 1.6) * hover_wobble;
                body.rot_x_vel +=
                    (-self.pointer_velocity[1] * 0.00065).clamp(-1.6, 1.6) * hover_wobble;
            }
        }
    }

    /// Handles shared chrome clicks (context menu, inline title commit, back button, edit chrome, `...` badges).
    /// Returns `true` if the press was fully consumed by chrome UI.
    fn try_consume_chrome_press(
        &mut self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        // 1. Active `...` frosted popup menu
        if let Some(menu) = self.context_menu.clone() {
            if let Some(row) = self.hit_test_context_menu_row(point, viewport)
                && let Some(&action) = menu.actions.get(row)
            {
                self.execute_context_menu_action(menu, action, viewport, settings);
            } else {
                self.context_menu = None;
            }
            return true;
        }

        // 2. If currently renaming folder title inline: clicking outside commits the edit
        if self.is_editing_folder_title() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if fm.title_pill.contains(point) {
                if let Some(open) = &mut self.open_folder {
                    open.move_end();
                }
                return true;
            }
            self.commit_folder_title_edit();
        }

        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);

        // 3. Bottom-left PS Vita glossy charcoal Back button
        if (self.is_folder_open() || self.edit_mode) && chrome.hit_test_back_button(point) {
            self.spawn_ripple(chrome.back_btn_center, 10.0, 72.0, 0.42, 0.72);
            if self.is_folder_open() {
                self.close_open_folder();
            } else {
                self.set_edit_mode(false);
            }
            return true;
        }

        // 4. Inside Opened Folder chrome (title pill + Edit Mode `...` badges + outside-sphere close)
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if fm.title_pill.contains(point) {
                self.begin_folder_title_edit();
                self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
                return true;
            }
            if let Some((folder_id, app_id, badge_pos)) =
                self.hit_test_open_folder_ellipsis_badge(point, viewport, settings)
            {
                self.open_context_menu_for_target(&app_id, Some(folder_id), badge_pos);
                return true;
            }
            if !fm.is_inside_sphere(point) {
                self.spawn_ripple(point, 8.0, 96.0, 0.40, 0.56);
                self.close_open_folder();
                return true;
            }
            return false;
        }

        // 5. Home Grid Edit Mode chrome (`...` badges, wallpaper/settings button, `+` new folder button)
        if self.edit_mode {
            if let Some((id, badge_pos)) =
                self.hit_test_home_ellipsis_badge(point, viewport, settings)
            {
                self.open_context_menu_for_target(&id, None, badge_pos);
                return true;
            }
            if chrome.hit_test_theme_button(point) {
                self.spawn_ripple(chrome.theme_btn_rect.center(), 8.0, 68.0, 0.42, 0.70);
                self.events.push(EngineEvent::OpenSettings);
                return true;
            }
            if chrome.hit_test_new_folder_button(point) {
                self.spawn_ripple(chrome.new_folder_btn_center, 8.0, 72.0, 0.42, 0.78);
                let _ = self.trigger_quick_new_folder(viewport, settings);
                return true;
            }
        }

        false
    }

    /// Touch-down press feedback: squishes orb + highlights specular + spawns water ripple without leaving stuck hover.
    pub fn begin_touch_press(
        &mut self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> TouchPressTarget {
        if self.launch_state.is_some() || self.is_dismissing {
            return TouchPressTarget::Ignored;
        }
        self.clear_keyboard_focus();
        self.hover_enabled = false;
        self.hovered_app_id = None;
        self.pointer_location = Some(point);

        if self.try_consume_chrome_press(point, viewport, settings) {
            return TouchPressTarget::ChromeConsumed;
        }

        // Inside opened folder
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_open_folder_bubble(point, viewport, settings) {
                self.press_bubble_body(&id, point, center, fm.bubble_radius, settings, true);
                return TouchPressTarget::Bubble {
                    app_id: id,
                    center,
                };
            }
            return TouchPressTarget::Background;
        }

        let metrics = VitaGridMetrics::new(viewport, settings);
        let total_pages = metrics.page_count(self.items.len());
        if let Some(dot_page) = metrics.hit_test_dot(point, total_pages) {
            let dot_pos = metrics.dot_center(dot_page, total_pages);
            self.spawn_ripple(dot_pos, 4.0, 46.0, 0.45, 0.72);
            self.jump_to_page(dot_page, viewport, settings);
            return TouchPressTarget::PageDot { page: dot_page };
        }

        if let Some((id, center)) = self.hit_test_bubble(point, viewport, settings) {
            self.press_bubble_body(&id, point, center, metrics.bubble_radius, settings, true);
            return TouchPressTarget::Bubble {
                app_id: id,
                center,
            };
        }
        TouchPressTarget::Background
    }

    fn press_bubble_body(
        &mut self,
        id: &str,
        point: Point2,
        center: Point2,
        bubble_radius: f64,
        settings: &VitaSettings,
        is_touch: bool,
    ) {
        self.pressed_app_id = Some(id.to_owned());
        self.dragging_via_touch = is_touch;
        self.drag_grab_offset = Point2::new(center.x - point.x, center.y - point.y);
        self.drag_current_pointer = point;
        if let Some(body) = self.bodies.get_mut(id) {
            let inv_r = 1.0 / bubble_radius.max(1.0);
            let rel_x = ((point.x - center.x) * inv_r).clamp(-1.0, 1.0);
            let rel_y = ((point.y - center.y) * inv_r).clamp(-1.0, 1.0);
            let wobble = if is_touch { 5.2 } else { 6.0 };
            body.rot_y_vel += rel_x * wobble * settings.hover_wobble_strength;
            body.rot_x_vel -= rel_y * wobble * settings.hover_wobble_strength;
            body.squash_vel -= (if is_touch { 4.0 } else { 4.2 }) * settings.jelly_squash_strength;
            body.scale_vel -= if is_touch { 1.6 } else { 1.8 };
            if is_touch {
                body.hover_glow = 0.85;
            }
        }
        if is_touch {
            self.spawn_ripple(
                point,
                bubble_radius * 0.35,
                bubble_radius * 1.65,
                0.42,
                0.65,
            );
        }
    }

    pub fn cancel_touch_press_highlight(&mut self) {
        if let Some(id) = self.pressed_app_id.take()
            && let Some(body) = self.bodies.get_mut(&id)
        {
            body.hover_glow = 0.0;
        }
        self.pointer_location = None;
    }

    /// Long-press (`~300ms`) touch bubble lift into reorder/stack drag mode (`1.14x` scale + upward visual offset).
    pub fn begin_touch_drag_lift(
        &mut self,
        app_id: &str,
        pointer: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return false;
        }
        if !self.bodies.contains_key(app_id) {
            return false;
        }
        self.pressed_app_id = Some(app_id.to_owned());
        self.dragging_app_id = Some(app_id.to_owned());
        self.dragging_from_folder = self
            .open_folder
            .as_ref()
            .filter(|f| !f.is_closing)
            .map(|f| f.folder_id.clone());
        self.drag_outside_folder_elapsed = 0.0;
        self.dragging_via_touch = true;
        self.drag_current_pointer = pointer;
        self.pointer_location = Some(pointer);
        self.edge_flip_cooldown = 0.0;
        self.merge_target_id = None;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;

        let bubble_radius = if self.dragging_from_folder.is_some() {
            FolderViewMetrics::new(viewport, settings).bubble_radius
        } else {
            VitaGridMetrics::new(viewport, settings).bubble_radius
        };
        let ripple_center = if let Some(body) = self.bodies.get_mut(app_id) {
            body.squash_vel += 3.6 * settings.jelly_squash_strength;
            body.scale_vel += 2.4;
            if body.initialized {
                self.drag_grab_offset =
                    Point2::new(body.pos[0] - pointer.x, body.pos[1] - pointer.y);
                Point2::new(body.pos[0], body.pos[1])
            } else {
                self.drag_grab_offset = Point2::default();
                pointer
            }
        } else {
            self.drag_grab_offset = Point2::default();
            pointer
        };
        self.spawn_ripple(
            ripple_center,
            bubble_radius * 0.65,
            bubble_radius * 2.15,
            0.46,
            0.78,
        );
        self.events.push(EngineEvent::Sound(SoundCue::BubblePick));
        true
    }

    pub fn handle_mouse_down(
        &mut self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return false;
        }
        self.clear_keyboard_focus();
        self.hover_enabled = true;
        self.pointer_location = Some(point);

        if self.try_consume_chrome_press(point, viewport, settings) {
            return true;
        }

        // Inside opened folder
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_open_folder_bubble(point, viewport, settings) {
                self.press_bubble_body(&id, point, center, fm.bubble_radius, settings, false);
                return true;
            }
            return false;
        }

        let metrics = VitaGridMetrics::new(viewport, settings);
        let total_pages = metrics.page_count(self.items.len());

        if let Some(dot_page) = metrics.hit_test_dot(point, total_pages) {
            let dot_pos = metrics.dot_center(dot_page, total_pages);
            self.spawn_ripple(dot_pos, 4.0, 46.0, 0.45, 0.72);
            self.jump_to_page(dot_page, viewport, settings);
            return true;
        }

        if let Some((id, center)) = self.hit_test_bubble(point, viewport, settings) {
            self.press_bubble_body(&id, point, center, metrics.bubble_radius, settings, false);
            return true;
        }
        false
    }

    fn dragged_bubble_center(&self, point: Point2) -> Point2 {
        let lift_y = if self.dragging_via_touch {
            TOUCH_LIFT_VISUAL_OFFSET_Y
        } else {
            0.0
        };
        Point2::new(
            point.x + self.drag_grab_offset.x,
            point.y + self.drag_grab_offset.y + lift_y,
        )
    }

    /// Evaluates home-grid merge-core locking vs. reorder slot swapping for the currently dragged item.
    fn evaluate_home_drag_target(
        &mut self,
        drag_id: &str,
        dragged_center: Point2,
        allow_immediate_reorder: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let Some(current_idx) = self.items.iter().position(|it| it.id() == drag_id) else {
            self.merge_target_id = None;
            return;
        };
        let dragged_is_app = self.items[current_idx].as_app().is_some();

        // Check merge core against every OTHER visible item on the current page (apps can merge into apps or non-full folders)
        let mut best_merge: Option<(String, Point2, f64)> = None;
        if dragged_is_app {
            let per_page = metrics.grid.items_per_page().max(1);
            let page_start = self.current_page * per_page;
            let page_end = (page_start + per_page).min(self.items.len());
            for (idx, item) in self
                .items
                .iter()
                .enumerate()
                .take(page_end)
                .skip(page_start)
            {
                if item.id() == drag_id {
                    continue;
                }
                let can_accept = match item {
                    GridItem::App(_) => true,
                    GridItem::Folder(f) => f.apps.len() < MAX_FOLDER_ITEMS,
                };
                if !can_accept {
                    continue;
                }
                let (_, _, slot_pos) = metrics.slot_position(idx - page_start);
                let merge_r = if item.is_folder() {
                    metrics.bubble_radius * 0.94
                } else {
                    metrics.bubble_radius * 0.84
                };
                let dist = dragged_center.dist(slot_pos);
                if dist <= merge_r
                    && best_merge
                        .as_ref()
                        .is_none_or(|(_, _, prev_d)| dist < *prev_d)
                {
                    best_merge = Some((item.id().to_owned(), slot_pos, dist));
                }
            }
        }

        if let Some((target_id, target_pos, _)) = best_merge {
            self.merge_target_id = Some(target_id);
            self.merge_preview_center = target_pos;
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        }

        // Outside any merge core: clear merge target & perform reorder
        self.merge_target_id = None;
        let Some(target_idx) =
            metrics.nearest_index(dragged_center, self.current_page, self.items.len())
        else {
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        };

        if target_idx == current_idx {
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        }

        // Folders can't merge, so reorder immediately; for apps, use brief gap dwell unless clearly past target
        if !dragged_is_app || allow_immediate_reorder {
            let moved = self.items.remove(current_idx);
            self.items.insert(target_idx, moved);
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            self.emit_layout_changed();
        } else if self.pending_reorder_idx != Some(target_idx) {
            self.pending_reorder_idx = Some(target_idx);
            self.pending_reorder_elapsed = 0.0;
        }
    }

    pub fn handle_drag_move(
        &mut self,
        point: Point2,
        start_point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }
        self.pointer_location = Some(point);
        self.drag_current_pointer = point;

        if self.dragging_app_id.is_none()
            && let Some(pressed) = self.pressed_app_id.clone()
            && point.dist(start_point) > 6.5
        {
            self.context_menu = None;
            self.dragging_app_id = Some(pressed.clone());
            self.dragging_from_folder = self
                .open_folder
                .as_ref()
                .filter(|f| !f.is_closing)
                .map(|f| f.folder_id.clone());
            self.drag_outside_folder_elapsed = 0.0;
            self.dragging_via_touch = false;
            self.edge_flip_cooldown = 0.0;
            self.merge_target_id = None;
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            if let Some(body) = self.bodies.get_mut(&pressed) {
                body.squash_vel += 3.6 * settings.jelly_squash_strength;
                body.scale_vel += 2.6;
            }
            self.events.push(EngineEvent::Sound(SoundCue::BubblePick));
        }

        let Some(drag_id) = self.dragging_app_id.clone() else {
            return;
        };
        let dragged_center = self.dragged_bubble_center(point);

        // Case A: Dragging an app INSIDE an Opened Folder (reorder within 3-4-3, or drag outside sphere to pop out!)
        if let Some(folder_id) = self.dragging_from_folder.clone() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if fm.is_inside_sphere(dragged_center) {
                self.drag_outside_folder_elapsed = 0.0;
                let mut reordered = false;
                if let Some(folder) = self.find_folder_mut(&folder_id)
                    && let Some(target_slot) = fm.nearest_slot(dragged_center, folder.apps.len())
                    && let Some(cur_slot) = folder.apps.iter().position(|a| a.id == drag_id)
                    && target_slot != cur_slot
                {
                    let moved = folder.apps.remove(cur_slot);
                    folder.apps.insert(target_slot, moved);
                    reordered = true;
                }
                if reordered {
                    self.emit_layout_changed();
                }
            }
            return;
        }

        // Case B: Dragging on the Home Grid
        let metrics = VitaGridMetrics::new(viewport, settings);
        let total_pages = metrics.page_count(self.items.len());

        // Auto page-flip when held within top/bottom 10% viewport edge
        if self.edge_flip_cooldown <= 0.0 {
            if point.y < viewport.height * 0.10 && self.current_page > 0 {
                self.current_page -= 1;
                self.edge_flip_cooldown = 0.62;
                self.inject_scroll_tilt_kick(-1.0, 5.0 * settings.tilt_angle_strength);
                self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
            } else if point.y > viewport.height * 0.90 && self.current_page + 1 < total_pages {
                self.current_page += 1;
                self.edge_flip_cooldown = 0.62;
                self.inject_scroll_tilt_kick(1.0, 5.0 * settings.tilt_angle_strength);
                self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
            }
        }

        self.evaluate_home_drag_target(&drag_id, dragged_center, false, viewport, settings);
    }

    pub fn handle_release(
        &mut self,
        point: Point2,
        allow_launch_click: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        let was_dragging_id = self.dragging_app_id.take();
        let was_from_folder = self.dragging_from_folder.take();
        let was_merge_target = self.merge_target_id.take();
        let was_pending_reorder = self.pending_reorder_idx.take();
        self.pending_reorder_elapsed = 0.0;
        self.drag_outside_folder_elapsed = 0.0;

        let was_pressed_id = self.pressed_app_id.take();
        let was_touch_drag = self.dragging_via_touch;
        self.dragging_via_touch = false;
        if was_touch_drag || !self.hover_enabled {
            self.pointer_location = None;
        } else {
            self.pointer_location = Some(point);
        }

        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }

        if let Some(dropped_id) = was_dragging_id {
            // 1. If released while dragging a folder member OUTSIDE the giant sphere -> pop out onto Home Grid!
            if let Some(folder_id) = was_from_folder {
                let fm = FolderViewMetrics::new(viewport, settings);
                let dragged_center = self.dragged_bubble_center(point);
                if !fm.is_inside_sphere(dragged_center) {
                    let _ = self.remove_app_from_folder(
                        &folder_id,
                        &dropped_id,
                        true,
                        viewport,
                        settings,
                    );
                    if self.is_folder_open() {
                        self.close_open_folder();
                    }
                    self.flush_pending_rescan_if_idle();
                    return;
                }
            }

            // 2. If released over a locked merge target (another app or non-full folder) -> create/add to folder!
            if let Some(target_id) = was_merge_target
                && self
                    .merge_app_into_target(&dropped_id, &target_id, viewport, settings)
                    .is_some()
            {
                self.flush_pending_rescan_if_idle();
                return;
            }

            // 3. If user released cleanly inside a pending gap reorder slot, finalize that reorder right away
            if let Some(target_idx) = was_pending_reorder
                && let Some(cur_idx) = self.items.iter().position(|it| it.id() == dropped_id)
                && target_idx < self.items.len()
                && target_idx != cur_idx
            {
                let moved = self.items.remove(cur_idx);
                self.items.insert(target_idx, moved);
                self.emit_layout_changed();
            }

            let ripple_pt = if let Some(body) = self.bodies.get_mut(&dropped_id) {
                body.squash_vel -= 4.8 * settings.jelly_squash_strength;
                body.scale_vel -= 1.4;
                body.rot_y_vel +=
                    (body.vel[0] * 0.004).clamp(-5.5, 5.5) * settings.tilt_angle_strength;
                body.rot_x_vel +=
                    (-body.vel[1] * 0.004).clamp(-5.5, 5.5) * settings.tilt_angle_strength;
                Some(Point2::new(body.pos[0], body.pos[1]))
            } else {
                None
            };
            if let Some(rp) = ripple_pt {
                let r = if self.is_folder_open() {
                    FolderViewMetrics::new(viewport, settings).bubble_radius
                } else {
                    VitaGridMetrics::new(viewport, settings).bubble_radius
                };
                self.spawn_ripple(rp, r * 0.8, r * 2.1, 0.48, 0.52);
            }
            self.events.push(EngineEvent::Sound(SoundCue::BubbleDrop));
            self.flush_pending_rescan_if_idle();
            return;
        }

        // Clean tap/click release -> open folder OR launch app!
        if allow_launch_click && let Some(pressed) = was_pressed_id {
            if self.is_folder_open() {
                if !self.edit_mode
                    && let Some((hit_id, hit_center)) =
                        self.hit_test_open_folder_bubble(point, viewport, settings)
                    && hit_id == pressed
                {
                    let fm = FolderViewMetrics::new(viewport, settings);
                    self.trigger_launch_by_id(&hit_id, hit_center, fm.bubble_radius, settings);
                }
                return;
            }

            if let Some((hit_id, hit_center)) = self.hit_test_bubble(point, viewport, settings)
                && hit_id == pressed
                && let Some(item_idx) = self.items.iter().position(|it| it.id() == pressed)
            {
                match &self.items[item_idx] {
                    GridItem::Folder(folder) => {
                        let fid = folder.id.clone();
                        let _ = self.open_folder_by_id(&fid, viewport, settings);
                    }
                    GridItem::App(_) => {
                        if !self.edit_mode {
                            let metrics = VitaGridMetrics::new(viewport, settings);
                            self.trigger_launch_by_id(
                                &hit_id,
                                hit_center,
                                metrics.bubble_radius,
                                settings,
                            );
                        }
                    }
                }
            }
        }
    }

    pub fn move_keyboard_focus(
        &mut self,
        dir: FocusDir,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }

        // Navigate 3-4-3 honeycomb inside opened folder
        if let Some(folder_id) = self
            .open_folder
            .as_ref()
            .filter(|f| !f.is_closing)
            .map(|f| f.folder_id.clone())
        {
            let count = self.find_folder(&folder_id).map_or(0, |f| f.apps.len());
            if count == 0 {
                return;
            }
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some(open) = &mut self.open_folder {
                let next = match open.focused_member_idx {
                    None => 0,
                    Some(cur) => fm.neighbor_in_direction(cur, dir, count),
                };
                open.focused_member_idx = Some(next);
            }
            self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
            return;
        }

        if self.items.is_empty() {
            return;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let per_page = metrics.grid.items_per_page();
        let next = match self.focused_index {
            None => (self.current_page * per_page).min(self.items.len() - 1),
            Some(cur) => metrics.neighbor_in_direction(cur, dir, self.items.len()),
        };
        self.focused_index = Some(next);
        let target_page = metrics.geometry(next).page;
        if target_page != self.current_page {
            self.jump_to_page(target_page, viewport, settings);
        }
        self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
    }

    pub fn cycle_keyboard_focus(
        &mut self,
        reverse: bool,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }

        if let Some(folder_id) = self
            .open_folder
            .as_ref()
            .filter(|f| !f.is_closing)
            .map(|f| f.folder_id.clone())
        {
            let len = self.find_folder(&folder_id).map_or(0, |f| f.apps.len());
            if len == 0 {
                return;
            }
            if let Some(open) = &mut self.open_folder {
                let next = match open.focused_member_idx {
                    None => 0,
                    Some(cur) if reverse => (cur + len - 1) % len,
                    Some(cur) => (cur + 1) % len,
                };
                open.focused_member_idx = Some(next);
            }
            self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
            return;
        }

        if self.items.is_empty() {
            return;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let per_page = metrics.grid.items_per_page();
        let len = self.items.len();
        let next = match self.focused_index {
            None => (self.current_page * per_page).min(len - 1),
            Some(cur) if reverse => (cur + len - 1) % len,
            Some(cur) => (cur + 1) % len,
        };
        self.focused_index = Some(next);
        let target_page = metrics.geometry(next).page;
        if target_page != self.current_page {
            self.jump_to_page(target_page, viewport, settings);
        }
        self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
    }

    pub fn activate_focused_bubble(&mut self, viewport: Size2, settings: &VitaSettings) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return false;
        }

        if let Some((folder_id, member_idx)) = self
            .open_folder
            .as_ref()
            .filter(|f| !f.is_closing)
            .and_then(|f| f.focused_member_idx.map(|i| (f.folder_id.clone(), i)))
        {
            let app_id = self
                .find_folder(&folder_id)
                .and_then(|f| f.apps.get(member_idx))
                .map(|a| a.id.clone());
            if let Some(id) = app_id {
                let fm = FolderViewMetrics::new(viewport, settings);
                let center = self
                    .bodies
                    .get(&id)
                    .filter(|b| b.initialized)
                    .map_or_else(
                        || fm.slot_position(member_idx).2,
                        |b| Point2::new(b.pos[0], b.pos[1]),
                    );
                self.trigger_launch_by_id(&id, center, fm.bubble_radius, settings);
                return true;
            }
            return false;
        }

        let Some(idx) = self.focused_index else {
            return false;
        };
        if idx >= self.items.len() {
            return false;
        }
        match &self.items[idx] {
            GridItem::Folder(folder) => {
                let fid = folder.id.clone();
                self.open_folder_by_id(&fid, viewport, settings)
            }
            GridItem::App(app) => {
                let app_id = app.id.clone();
                let metrics = VitaGridMetrics::new(viewport, settings);
                let geom = metrics.geometry(idx);
                let center = self
                    .bodies
                    .get(&app_id)
                    .filter(|b| b.initialized)
                    .map_or(geom.position, |b| Point2::new(b.pos[0], b.pos[1]));
                self.trigger_launch_by_id(&app_id, center, metrics.bubble_radius, settings);
                true
            }
        }
    }

    pub fn trigger_launch_by_id(
        &mut self,
        app_id: &str,
        start_center: Point2,
        bubble_radius: f64,
        settings: &VitaSettings,
    ) {
        let Some(app) = self.find_app_anywhere(app_id).cloned() else {
            return;
        };
        let app_index = self
            .items
            .iter()
            .position(|it| it.id() == app_id)
            .unwrap_or(0);
        let speed = settings.open_speed.max(0.20);
        let spins = settings.open_spins.max(1);
        let spin_duration = (0.36 + 0.25 * f64::from(spins)) / speed;
        let initial_spin_vel = (f64::from(spins) * PI * 2.0 / spin_duration.max(0.12)) * 1.45;

        self.focused_index = None;
        self.context_menu = None;
        self.commit_folder_title_edit();
        self.launching_app = Some(app.clone());
        self.launch_state = Some(LaunchAnimationState {
            app_index,
            app_id: app.id.clone(),
            start_center,
            phase: LaunchAnimationPhase::Spinning {
                elapsed: 0.0,
                duration: spin_duration,
            },
            is_target_app_ready: true,
            uses_readiness_sync: false,
            spin_angle: 0.0,
            spin_angular_vel: initial_spin_vel,
            bg_fade_elapsed: 0.0,
            bg_fade_started: false,
            played_fly_out_sound: false,
        });

        self.spawn_ripple(
            start_center,
            bubble_radius * 0.72,
            bubble_radius * 4.4,
            0.65 / speed.min(1.5),
            0.92,
        );
        self.events.push(EngineEvent::Sound(SoundCue::BubbleLaunch));
        self.events.push(EngineEvent::LaunchApp(app));
    }

    pub fn trigger_launch(
        &mut self,
        app_index: usize,
        start_center: Point2,
        bubble_radius: f64,
        settings: &VitaSettings,
    ) {
        let Some(app_id) = self
            .items
            .get(app_index)
            .and_then(GridItem::as_app)
            .map(|a| a.id.clone())
        else {
            return;
        };
        self.trigger_launch_by_id(&app_id, start_center, bubble_radius, settings);
    }

    pub fn begin_waiting_for_launched_app(&mut self, app_id: &str) {
        let Some(launch) = self.launch_state.as_mut() else {
            return;
        };
        if launch.app_id != app_id {
            return;
        }
        launch.is_target_app_ready = false;
        launch.uses_readiness_sync = true;
        if let LaunchAnimationPhase::Spinning { elapsed, duration } = launch.phase {
            launch.phase = LaunchAnimationPhase::Spinning {
                elapsed,
                duration: duration.min((duration * 0.72).max(0.34)),
            };
        }
    }

    pub fn mark_launched_app_ready(&mut self, app_id: &str) {
        if let Some(launch) = self.launch_state.as_mut()
            && launch.app_id == app_id
        {
            launch.is_target_app_ready = true;
        }
    }

    pub fn force_launch_preview(
        &mut self,
        app_index: usize,
        phase: LaunchAnimationPhase,
        bg_alpha: f32,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        self.snap_to_steady_state(0, viewport, settings);
        let Some(app) = self.items.get(app_index).and_then(GridItem::as_app).cloned() else {
            return;
        };
        let metrics = VitaGridMetrics::new(viewport, settings);
        let geom = metrics.geometry(app_index);
        self.launching_app = Some(app.clone());
        self.launch_state = Some(LaunchAnimationState {
            app_index,
            app_id: app.id,
            start_center: geom.position,
            phase,
            is_target_app_ready: true,
            uses_readiness_sync: false,
            spin_angle: 0.0,
            spin_angular_vel: 0.0,
            bg_fade_elapsed: 0.0,
            bg_fade_started: bg_alpha < 1.0,
            played_fly_out_sound: true,
        });
        self.background_alpha = bg_alpha;
        self.ui_chrome_alpha = 0.0;
    }

    #[must_use]
    pub fn hit_test_bubble(
        &self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<(String, Point2)> {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let edit_a = f64::from(self.edit_mode_alpha);
        let (_, edit_zoom) = chrome.home_slot_transform(
            Point2::new(metrics.center_x, metrics.center_y),
            0.0,
            &metrics,
            edit_a,
        );
        let hit_radius = metrics.bubble_radius * edit_zoom * 1.14;
        let hit_radius_sq = hit_radius * hit_radius;

        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            if (geom.page as f64 - self.scroll_offset).abs() > 1.2 {
                continue;
            }
            let center = if let Some(body) = self.bodies.get(item.id()).filter(|b| b.initialized) {
                if body.enter_alpha <= 0.05 {
                    continue;
                }
                Point2::new(body.pos[0], body.pos[1])
            } else {
                let page_delta = geom.page as f64 - self.scroll_offset;
                chrome
                    .home_slot_transform(geom.position, page_delta, &metrics, edit_a)
                    .0
            };
            if point.dist_sq(center) <= hit_radius_sq {
                return Some((item.id().to_owned(), center));
            }
        }
        None
    }

    fn flush_pending_rescan_if_idle(&mut self) {
        if !self.is_busy_for_rescan()
            && let Some(reconciled) = self.pending_rescan.take()
        {
            self.set_grid_items(reconciled);
        }
    }

    // ---- Substepped Frame-Rate-Invariant Simulation Step ----

    pub fn step(&mut self, raw_dt: f64, viewport: Size2, settings: &VitaSettings) {
        let clamped_dt = raw_dt.clamp(1.0 / 1000.0, MAX_FRAME_DT);

        // Handle single-frame transparent GPU flush before hiding window
        if self.pending_dismiss_finish_frames > 0 {
            self.pending_dismiss_finish_frames -= 1;
            self.background_alpha = 0.0;
            self.ui_chrome_alpha = 0.0;
            if self.pending_dismiss_finish_frames == 0 {
                let via_launch = self.dismissed_via_launch;
                self.is_hidden = true;
                self.is_dismissing = false;
                self.is_opening = false;
                self.launch_state = None;
                self.launching_app = None;
                self.open_folder = None;
                self.edit_mode = false;
                self.edit_mode_alpha = 0.0;
                self.context_menu = None;
                self.flush_pending_rescan_if_idle();
                self.events
                    .push(EngineEvent::DismissComplete { via_launch });
            }
            return;
        }

        if self.is_hidden {
            self.background_alpha = 0.0;
            self.ui_chrome_alpha = 0.0;
            return;
        }

        let substeps = (clamped_dt / MAX_SUBSTEP_DT).ceil().max(1.0) as usize;
        let dt = clamped_dt / substeps as f64;
        for _ in 0..substeps {
            self.step_substep(dt, viewport, settings);
            if self.pending_dismiss_finish_frames > 0 || self.is_hidden {
                break;
            }
        }
    }

    fn step_substep(&mut self, dt: f64, viewport: Size2, settings: &VitaSettings) {
        self.elapsed_time += dt;
        if self.edge_flip_cooldown > 0.0 {
            self.edge_flip_cooldown -= dt;
        }

        // Smooth Edit Mode chrome fade
        let target_edit = if self.edit_mode && !self.is_dismissing && self.launch_state.is_none() {
            1.0_f32
        } else {
            0.0_f32
        };
        self.edit_mode_alpha += (target_edit - self.edit_mode_alpha) * (dt * 12.0).min(1.0) as f32;
        if (self.edit_mode_alpha - target_edit).abs() < 0.002 {
            self.edit_mode_alpha = target_edit;
        }

        // Smooth merge-into-folder crystal preview halo
        let merge_target_is_app = self
            .merge_target_id
            .as_deref()
            .is_some_and(|tid| self.items.iter().any(|it| it.as_app().is_some_and(|a| a.id == tid)));
        let merge_goal = if merge_target_is_app { 1.0 } else { 0.0 };
        self.merge_preview_progress +=
            (merge_goal - self.merge_preview_progress) * (dt * 15.0).min(1.0);

        // Advance pending gap reorder dwell so dragging through the gap swaps cleanly without chasing merge targets
        if let (Some(drag_id), Some(target_idx)) =
            (self.dragging_app_id.clone(), self.pending_reorder_idx)
            && self.dragging_from_folder.is_none()
            && self.merge_target_id.is_none()
        {
            self.pending_reorder_elapsed += dt;
            if self.pending_reorder_elapsed >= REORDER_GAP_DWELL_SECS {
                if let Some(cur_idx) = self.items.iter().position(|it| it.id() == drag_id)
                    && target_idx < self.items.len()
                    && target_idx != cur_idx
                {
                    let moved = self.items.remove(cur_idx);
                    self.items.insert(target_idx, moved);
                    self.emit_layout_changed();
                }
                self.pending_reorder_idx = None;
                self.pending_reorder_elapsed = 0.0;
            }
        }

        // Advance drag-out-of-folder dwell: holding a folder app outside the giant crystal sphere
        // pops it seamlessly back onto the home grid while keeping it under the pointer!
        if let (Some(drag_id), Some(folder_id)) =
            (self.dragging_app_id.clone(), self.dragging_from_folder.clone())
        {
            let fm = FolderViewMetrics::new(viewport, settings);
            let dragged_center = self.dragged_bubble_center(self.drag_current_pointer);
            if fm.is_inside_sphere(dragged_center) {
                self.drag_outside_folder_elapsed = 0.0;
            } else {
                self.drag_outside_folder_elapsed += dt;
                if self.drag_outside_folder_elapsed >= FOLDER_DRAG_OUT_DWELL_SECS {
                    self.dragging_from_folder = None;
                    self.drag_outside_folder_elapsed = 0.0;
                    let _ = self.remove_app_from_folder(
                        &folder_id,
                        &drag_id,
                        true,
                        viewport,
                        settings,
                    );
                    if self.is_folder_open() {
                        self.close_open_folder();
                    }
                }
            }
        }

        // Advance opened folder crystal sphere spring & inline title caret blink
        if let Some(mut open) = self.open_folder.take() {
            if open.is_editing_title {
                open.caret_blink_elapsed += dt;
            }
            let target = if open.is_closing { 0.0 } else { 1.0 };
            let k: f64 = if open.is_closing { 260.0 } else { 215.0 };
            let c = 2.0 * k.sqrt() * if open.is_closing { 0.86 } else { 0.78 };
            let acc = (target - open.progress) * k - open.progress_vel * c;
            open.progress_vel += acc * dt;
            open.progress = (open.progress + open.progress_vel * dt).clamp(0.0, 1.08);

            let finished_closing = open.is_closing && open.progress <= 0.015;
            if finished_closing {
                if let Some(body) = self.bodies.get_mut(&open.folder_id) {
                    body.squash_vel -= 3.2 * settings.jelly_squash_strength;
                    body.scale_vel -= 0.9;
                }
            } else {
                if !open.is_closing && (open.progress - 1.0).abs() < 0.001 && open.progress_vel.abs() < 0.005 {
                    open.progress = 1.0;
                    open.progress_vel = 0.0;
                }
                self.open_folder = Some(open);
            }
        }

        let vel_decay = 0.001_f64.powf(dt);
        self.pointer_velocity[0] *= vel_decay;
        self.pointer_velocity[1] *= vel_decay;

        // Advance ripples
        let mut i = self.ripples.len();
        while i > 0 {
            i -= 1;
            self.ripples[i].elapsed += dt;
            if self.ripples[i].elapsed >= self.ripples[i].duration {
                self.ripples.remove(i);
            }
        }

        // Virtual gyroscope smoothing from active pointer/touch
        let target_gyro = if let Some(ptr) = self.pointer_location
            && viewport.width > 1.0
            && viewport.height > 1.0
        {
            [
                ((ptr.x / viewport.width) * 2.0 - 1.0).clamp(-1.0, 1.0),
                ((ptr.y / viewport.height) * 2.0 - 1.0).clamp(-1.0, 1.0),
            ]
        } else {
            [0.0, 0.0]
        };
        let gyro_k = (dt * 6.5).min(1.0);
        self.gyro_smooth[0] += (target_gyro[0] - self.gyro_smooth[0]) * gyro_k;
        self.gyro_smooth[1] += (target_gyro[1] - self.gyro_smooth[1]) * gyro_k;
        self.gyro_offset = [self.gyro_smooth[0] as f32, self.gyro_smooth[1] as f32];

        let metrics = VitaGridMetrics::new(viewport, settings);
        let max_page_idx = metrics.page_count(self.items.len()).saturating_sub(1);
        if self.current_page > max_page_idx {
            self.current_page = max_page_idx;
        }
        let max_page = max_page_idx as f64;

        // 1. Page scroll spring
        if !self.is_actively_scrolling && self.launch_state.is_none() && !self.is_dismissing {
            let target_page = (self.current_page as f64).clamp(0.0, max_page);
            let k = settings.page_snap_stiffness;
            let c = 2.0 * k.sqrt() * 0.80;
            let disp = self.scroll_offset - target_page;
            let acc = -k * disp - c * self.scroll_velocity;
            self.scroll_velocity += acc * dt;
            self.scroll_offset += self.scroll_velocity * dt;

            if disp.abs() < 0.0004 && self.scroll_velocity.abs() < 0.0018 {
                self.scroll_offset = target_page;
                self.scroll_velocity = 0.0;
            }
        }

        // 2. Entrance / Mirror Dismiss envelopes
        let dismiss_duration = (settings.background_fade_duration * 0.86).max(0.32);
        if self.is_opening {
            self.open_elapsed += dt * settings.enter_speed;
            let fade_in_dur = (settings.background_fade_duration * 0.45).max(0.14);
            let t = (self.open_elapsed / fade_in_dur).min(1.0);
            let ease_out = 1.0 - (1.0 - t).powf(2.35);
            let blended = self.open_start_bg_alpha + (1.0 - self.open_start_bg_alpha) * ease_out;
            self.background_alpha = blended as f32;
            self.ui_chrome_alpha = self.background_alpha;
            if self.open_elapsed >= 0.95 {
                self.is_opening = false;
                self.background_alpha = 1.0;
                self.ui_chrome_alpha = 1.0;
            }
        } else if self.is_dismissing {
            self.dismiss_elapsed += dt;
            let t = (self.dismiss_elapsed / dismiss_duration).clamp(0.0, 1.0);
            let bg_progress = ((t - 0.04) / 0.96).clamp(0.0, 1.0);
            self.background_alpha =
                (self.dismiss_start_bg_alpha * (1.0 - smootherstep(0.0, 1.0, bg_progress))) as f32;
            self.ui_chrome_alpha =
                (self.dismiss_start_bg_alpha * (1.0 - smootherstep(0.0, 0.55, t))) as f32;
            if t >= 1.0 {
                self.background_alpha = 0.0;
                self.ui_chrome_alpha = 0.0;
                self.pending_dismiss_finish_frames = 1;
                return;
            }
        }

        // 3. 5-Stage Seamless Cold-Launch State Machine
        if let Some(mut launch) = self.launch_state.take() {
            let speed = settings.open_speed.max(0.20);
            let bg_fade_dur = settings.background_fade_duration.max(0.14);
            let two_pi = PI * 2.0;
            let cruise_vel = two_pi * (1.45 * (speed * 0.85).clamp(0.75, 1.35));

            match launch.phase {
                LaunchAnimationPhase::Idle | LaunchAnimationPhase::Finished => {}

                LaunchAnimationPhase::Spinning { elapsed, duration } => {
                    let next = elapsed + dt;
                    let safe_dur = duration.max(0.001);
                    let spins = f64::from(settings.open_spins.max(1));

                    if launch.uses_readiness_sync {
                        launch.spin_angular_vel +=
                            (cruise_vel - launch.spin_angular_vel) * (dt * 4.2).min(1.0);
                        launch.spin_angle += launch.spin_angular_vel * dt;
                    } else {
                        let p = (next / safe_dur).clamp(0.0, 1.0);
                        let prev_p = (elapsed / safe_dur).clamp(0.0, 1.0);
                        let prev_angle = spins * two_pi * (1.0 - (1.0 - prev_p).powf(2.15));
                        let next_angle = spins * two_pi * (1.0 - (1.0 - p).powf(2.15));
                        launch.spin_angle = next_angle;
                        launch.spin_angular_vel = (next_angle - prev_angle) / dt.max(1.0 / 240.0);
                    }

                    if next >= duration {
                        if !launch.uses_readiness_sync {
                            self.enter_post_spin_phase(&mut launch, speed, settings);
                        } else if launch.is_target_app_ready {
                            let min_total = spins * two_pi;
                            let (target_angle, settle_dur) = solve_c1_settle_target(
                                launch.spin_angle,
                                launch.spin_angular_vel,
                                min_total,
                            );
                            launch.phase = LaunchAnimationPhase::SettlingSpin {
                                elapsed: 0.0,
                                duration: settle_dur,
                                start_angle: launch.spin_angle,
                                target_angle,
                            };
                        } else {
                            launch.phase = LaunchAnimationPhase::WaitingSpin {
                                elapsed: 0.0,
                                angle: launch.spin_angle,
                                angular_velocity: launch.spin_angular_vel.max(cruise_vel * 0.75),
                                next_pulse_at: 0.95,
                            };
                        }
                    } else {
                        launch.phase = LaunchAnimationPhase::Spinning {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::WaitingSpin {
                    elapsed,
                    angle,
                    angular_velocity,
                    mut next_pulse_at,
                } => {
                    let next_elapsed = elapsed + dt;
                    let smooth_vel =
                        angular_velocity + (cruise_vel - angular_velocity) * (dt * 3.5).min(1.0);
                    let next_angle = angle + smooth_vel * dt;
                    launch.spin_angle = next_angle;
                    launch.spin_angular_vel = smooth_vel;

                    if next_elapsed >= next_pulse_at {
                        next_pulse_at = next_elapsed + 1.05;
                        self.spawn_ripple(
                            Point2::new(viewport.width * 0.5, viewport.height * 0.5),
                            metrics.bubble_radius * 0.95,
                            metrics.bubble_radius * 3.1,
                            0.85,
                            0.48,
                        );
                    }

                    if launch.is_target_app_ready
                        || next_elapsed >= settings.cold_launch_timeout_secs
                    {
                        let (target_angle, settle_dur) =
                            solve_c1_settle_target(next_angle, smooth_vel, 0.0);
                        launch.phase = LaunchAnimationPhase::SettlingSpin {
                            elapsed: 0.0,
                            duration: settle_dur,
                            start_angle: next_angle,
                            target_angle,
                        };
                    } else {
                        launch.phase = LaunchAnimationPhase::WaitingSpin {
                            elapsed: next_elapsed,
                            angle: next_angle,
                            angular_velocity: smooth_vel,
                            next_pulse_at,
                        };
                    }
                }

                LaunchAnimationPhase::SettlingSpin {
                    elapsed,
                    duration,
                    start_angle,
                    target_angle,
                } => {
                    let next = elapsed + dt;
                    let p = (next / duration.max(0.001)).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - p) * (1.0 - p);
                    launch.spin_angle = start_angle + (target_angle - start_angle) * ease;
                    if next >= duration {
                        launch.spin_angle = target_angle;
                        self.enter_post_spin_phase(&mut launch, speed, settings);
                    } else {
                        launch.phase = LaunchAnimationPhase::SettlingSpin {
                            elapsed: next,
                            duration,
                            start_angle,
                            target_angle,
                        };
                    }
                }

                LaunchAnimationPhase::WindUp { elapsed, duration } => {
                    let next = elapsed + dt;
                    if next >= duration {
                        launch.phase = LaunchAnimationPhase::FlyOut {
                            elapsed: 0.0,
                            duration: 0.40 / speed,
                        };
                        self.events.push(EngineEvent::FocusLaunchedApp);
                        if !launch.played_fly_out_sound {
                            launch.played_fly_out_sound = true;
                            self.events.push(EngineEvent::Sound(SoundCue::FlyOutWhoosh));
                        }
                    } else {
                        launch.phase = LaunchAnimationPhase::WindUp {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::FlyOut { elapsed, duration } => {
                    let next = elapsed + dt;
                    let progress = (next / duration.max(0.001)).min(1.0);
                    if progress >= settings.fly_out_fade_start * 0.52 {
                        launch.bg_fade_started = true;
                    }
                    if next >= duration {
                        launch.bg_fade_started = true;
                        launch.phase = LaunchAnimationPhase::FadingOutBackground {
                            elapsed: 0.0,
                            duration: bg_fade_dur,
                        };
                    } else {
                        launch.phase = LaunchAnimationPhase::FlyOut {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::FadingOutBackground { .. } => {
                    launch.bg_fade_started = true;
                }
            }

            if launch.bg_fade_started {
                launch.bg_fade_elapsed += dt;
                let bg_t = (launch.bg_fade_elapsed / bg_fade_dur).min(1.0);
                self.background_alpha = (1.0 - smootherstep(0.0, 1.0, bg_t)) as f32;
            }
            self.ui_chrome_alpha = (self.ui_chrome_alpha - (dt * 6.5 * speed) as f32).max(0.0);

            let is_bubble_done = matches!(
                launch.phase,
                LaunchAnimationPhase::FadingOutBackground { .. } | LaunchAnimationPhase::Finished
            );

            if is_bubble_done && self.background_alpha <= 0.001 {
                self.background_alpha = 0.0;
                self.ui_chrome_alpha = 0.0;
                self.dismissed_via_launch = true;
                launch.phase = LaunchAnimationPhase::Finished;
                self.launch_state = Some(launch);
                self.pending_dismiss_finish_frames = 1;
                return;
            }
            self.launch_state = Some(launch);
        }

        // 4. Per-bubble Linear + 2-Axis 3D Pendulum Angular Spring Integration
        let enter_k = settings.enter_spring_stiffness;
        let enter_damp = settings.enter_overshoot_damping;
        let follow_k = settings.bubble_follow_stiffness;
        let follow_damp = settings.bubble_follow_damping;
        let inertia_strength = settings.scroll_inertia_strength;
        let tilt_strength = settings.tilt_angle_strength;
        let wobble_damp_ratio = settings.wobble_damping.clamp(0.10, 0.90);
        let hover_wobble = settings.hover_wobble_strength;
        let ambient_amp = settings.ambient_float_amount * 3.8;
        let hover_strength = settings.hover_magnetic_strength;
        let jelly_strength = settings.jelly_squash_strength;
        let ripple_push_strength = settings.neighbor_ripple_push;
        let cascade_strength = settings.row_cascade_lag;
        let gyro_strength = settings.gyro_parallax_strength;

        let ang_k = 148.0_f64;
        let ang_c = 2.0 * ang_k.sqrt() * wobble_damp_ratio;

        let active_source: Option<(String, [f64; 2])> = if let Some(drag_id) = &self.dragging_app_id
        {
            self.bodies.get(drag_id).map(|b| (drag_id.clone(), b.pos))
        } else if self.hover_enabled
            && let Some(hov_id) = &self.hovered_app_id
        {
            self.bodies.get(hov_id).map(|b| (hov_id.clone(), b.pos))
        } else {
            None
        };

        let folder_is_open = self.is_folder_open();
        let num_rows = metrics.grid.num_rows().max(1);
        let center_pt = [metrics.center_x, metrics.center_y];
        let chrome_metrics = EditChromeMetrics::new(viewport, &metrics);
        let edit_a = f64::from(self.edit_mode_alpha);

        for (idx, item) in self.items.iter().enumerate() {
            let item_id = item.id();
            let geom = metrics.geometry(idx);
            let page_delta = geom.page as f64 - self.scroll_offset;
            let page_pitch = metrics.page_pitch()
                + (chrome_metrics.edit_page_pitch() - metrics.page_pitch()) * edit_a;
            let (slot_pt, edit_zoom) =
                chrome_metrics.home_slot_transform(geom.position, page_delta, &metrics, edit_a);

            let gyro_shift = [
                -self.gyro_smooth[0] * 10.0 * gyro_strength,
                -self.gyro_smooth[1] * 7.5 * gyro_strength,
            ];
            let base_target = [slot_pt.x + gyro_shift[0], slot_pt.y + gyro_shift[1]];

            let Some(body) = self.bodies.get_mut(item_id) else {
                continue;
            };

            if !body.initialized {
                body.pos = base_target;
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = 1.0;
                body.scale_vel = 0.0;
                body.squash = 0.0;
                body.squash_vel = 0.0;
                body.hover_glow = 0.0;
                body.enter_alpha = 1.0;
                body.initialized = true;
            }

            if self.is_dismissing {
                let from_center = [
                    body.dismiss_start_pos[0] - center_pt[0],
                    body.dismiss_start_pos[1] - center_pt[1],
                ];
                let max_dist = (viewport.width * 0.48)
                    .hypot(viewport.height * 0.48)
                    .max(1.0);
                let len = from_center[0].hypot(from_center[1]);
                let radial_norm = (len / max_dist).clamp(0.0, 1.0);
                let radial_dir = if len > 1.0 {
                    [from_center[0] / len, from_center[1] / len]
                } else {
                    [0.0, -1.0]
                };

                let stagger = (1.0 - radial_norm) * 0.055;
                let local_dur = (dismiss_duration - stagger).max(0.16);
                let p = ((self.dismiss_elapsed - stagger) / local_dur).clamp(0.0, 1.0);
                let zoom_ease = p.powf(1.95);

                body.pos = [
                    center_pt[0] + from_center[0] * (1.0 + 1.18 * zoom_ease),
                    center_pt[1] + from_center[1] * (1.0 + 1.18 * zoom_ease),
                ];
                body.scale = body.dismiss_start_scale * (1.0 + 1.08 * zoom_ease);
                body.vel = [0.0, 0.0];
                body.scale_vel = 0.0;

                let tilt_ease = smootherstep(0.0, 0.85, p);
                body.rot_x = body.dismiss_start_rot_x
                    + (-radial_dir[1] * 0.22 - body.dismiss_start_rot_x) * tilt_ease;
                body.rot_y = body.dismiss_start_rot_y
                    + (radial_dir[0] * 0.22 - body.dismiss_start_rot_y) * tilt_ease;
                body.rot_z *= (1.0 - dt * 10.0).max(0.0);
                body.rot_x_vel = 0.0;
                body.rot_y_vel = 0.0;
                body.rot_z_vel = 0.0;
                body.squash *= (1.0 - dt * 12.0).max(0.0);
                body.squash_vel = 0.0;
                body.hover_glow *= (1.0 - dt * 14.0).max(0.0);

                body.dismiss_label_alpha = 1.0 - smootherstep(0.0, 0.34, p);
                body.dismiss_shadow_alpha = 1.0 - smootherstep(0.0, 0.44, p);
                body.dismiss_alpha = (1.0 - smootherstep(0.06, 0.88, p)) * body.enter_alpha;
                continue;
            }

            if self.dragging_app_id.as_deref() == Some(item_id) {
                let lift_y = if self.dragging_via_touch {
                    TOUCH_LIFT_VISUAL_OFFSET_Y
                } else {
                    0.0
                };
                let drag_target = [
                    self.drag_current_pointer.x + self.drag_grab_offset.x,
                    self.drag_current_pointer.y + self.drag_grab_offset.y + lift_y,
                ];
                let k = 620.0_f64;
                let c = 2.0 * k.sqrt() * 0.76;
                let acc = [
                    (drag_target[0] - body.pos[0]) * k - body.vel[0] * c,
                    (drag_target[1] - body.pos[1]) * k - body.vel[1] * c,
                ];
                body.vel[0] += acc[0] * dt;
                body.vel[1] += acc[1] * dt;
                body.pos[0] += body.vel[0] * dt;
                body.pos[1] += body.vel[1] * dt;

                let lifted_scale = if self.merge_target_id.is_some() {
                    0.88
                } else if self.dragging_via_touch {
                    1.14
                } else {
                    1.18
                };
                let s_acc = (lifted_scale - body.scale) * 340.0 - body.scale_vel * 23.0;
                body.scale_vel += s_acc * dt;
                body.scale += body.scale_vel * dt;

                let lin_acc = [
                    (body.vel[0] - body.prev_vel[0]) / dt,
                    (body.vel[1] - body.prev_vel[1]) / dt,
                ];
                body.prev_vel = body.vel;

                let drag_target_rot_y = ((body.vel[0] * 0.00052 + lin_acc[0] * 0.000_024)
                    * tilt_strength)
                    .clamp(-0.66, 0.66);
                let drag_target_rot_x = ((-body.vel[1] * 0.00052 - lin_acc[1] * 0.000_024)
                    * tilt_strength)
                    .clamp(-0.66, 0.66);
                let drag_target_rot_z = (body.vel[0] * 0.00010 * tilt_strength).clamp(-0.14, 0.14);

                let drag_ang_k = 175.0_f64;
                let drag_ang_c = 2.0 * drag_ang_k.sqrt() * (wobble_damp_ratio * 1.1).max(0.32);
                body.rot_x_vel +=
                    ((drag_target_rot_x - body.rot_x) * drag_ang_k - body.rot_x_vel * drag_ang_c)
                        * dt;
                body.rot_x = (body.rot_x + body.rot_x_vel * dt).clamp(-0.74, 0.74);
                body.rot_y_vel +=
                    ((drag_target_rot_y - body.rot_y) * drag_ang_k - body.rot_y_vel * drag_ang_c)
                        * dt;
                body.rot_y = (body.rot_y + body.rot_y_vel * dt).clamp(-0.74, 0.74);
                body.rot_z_vel +=
                    ((drag_target_rot_z - body.rot_z) * 160.0 - body.rot_z_vel * 12.0) * dt;
                body.rot_z = (body.rot_z + body.rot_z_vel * dt).clamp(-0.18, 0.18);

                let drag_stretch =
                    ((body.vel[1].abs() - body.vel[0].abs()) * 0.00014 * jelly_strength)
                        .clamp(-0.14, 0.14);
                let q_acc = (drag_stretch - body.squash) * 340.0 - body.squash_vel * 13.5;
                body.squash_vel += q_acc * dt;
                body.squash += body.squash_vel * dt;
                body.hover_glow += (1.0 - body.hover_glow) * (dt * 14.0).min(1.0);
                body.enter_alpha = 1.0;
                continue;
            }

            // 1. Multi-harmonic organic Lissajous buoyancy
            let t_phase = self.elapsed_time + body.phase_offset;
            let float_x =
                ((t_phase * 1.18).sin() * 0.68 + (t_phase * 0.63 + 1.4).sin() * 0.32) * ambient_amp;
            let float_y = ((t_phase * 0.96 + 0.5).cos() * 0.70 + (t_phase * 1.52).sin() * 0.30)
                * ambient_amp
                * 1.18;
            let breath_scale = 1.0 + (t_phase * 1.35).sin() * 0.015 * settings.ambient_float_amount;
            let idle_rock_x = (t_phase * 0.92 + 0.4).sin() * 0.036 * settings.ambient_float_amount;
            let idle_rock_y = (t_phase * 0.78 + 1.1).cos() * 0.036 * settings.ambient_float_amount;
            let idle_roll_z = (t_phase * 0.85).sin() * 0.015 * settings.ambient_float_amount;

            // 2. Hover magnetic lift / Merge-target swell / Touch press highlight
            let mut hover_offset = [0.0, 0.0];
            let mut target_scale = breath_scale * edit_zoom;
            let mut target_rot_x = idle_rock_x - self.gyro_smooth[1] * 0.08 * gyro_strength;
            let mut target_rot_y = idle_rock_y + self.gyro_smooth[0] * 0.10 * gyro_strength;
            let mut target_hover_glow = 0.0;

            let is_merge_target = self.merge_target_id.as_deref() == Some(item_id);
            let is_pressed_this = self.pressed_app_id.as_deref() == Some(item_id);
            if is_merge_target {
                target_scale = 1.16 * edit_zoom;
                target_hover_glow = 1.0;
            } else if is_pressed_this && self.launch_state.is_none() && !self.is_opening && !folder_is_open {
                target_scale = (if self.hover_enabled { 1.10 } else { 0.94 }) * edit_zoom;
                target_hover_glow = 0.95;
            } else if self.hover_enabled
                && !folder_is_open
                && self.context_menu.is_none()
                && let Some(ptr) = self.pointer_location
                && page_delta.abs() < 0.65
                && self.launch_state.is_none()
                && !self.is_opening
            {
                let dx = ptr.x - base_target[0];
                let dy = ptr.y - base_target[1];
                let dist = dx.hypot(dy);
                let influence_r = metrics.bubble_radius * 2.45;
                if dist < influence_r && dist > 0.001 {
                    let w = (1.0 - dist / influence_r).powf(1.85) * hover_strength;
                    hover_offset = [dx * 0.075 * w, dy * 0.075 * w];
                    let is_direct = self.hovered_app_id.as_deref() == Some(item_id)
                        || dist < metrics.bubble_radius * 1.14;
                    if is_direct {
                        target_scale = breath_scale * edit_zoom * (1.0 + 0.085 * hover_strength);
                        target_hover_glow = 1.0;
                        let inv_r = 1.0 / metrics.bubble_radius.max(1.0);
                        let rel_x = (dx * inv_r).clamp(-1.0, 1.0);
                        let rel_y = (dy * inv_r).clamp(-1.0, 1.0);
                        let alive_x =
                            (self.elapsed_time * 3.4 + body.phase_offset).sin() * 0.026 * hover_wobble;
                        let alive_y =
                            (self.elapsed_time * 2.9 + body.phase_offset).cos() * 0.026 * hover_wobble;
                        target_rot_y += rel_x * 0.28 * hover_wobble + alive_y;
                        target_rot_x += -rel_y * 0.28 * hover_wobble + alive_x;
                    } else {
                        target_hover_glow = w * 0.24;
                        let inv_r = 1.0 / metrics.bubble_radius.max(1.0);
                        target_rot_y += (dx * inv_r * 0.12 * w * hover_wobble).clamp(-0.18, 0.18);
                        target_rot_x += (-dy * inv_r * 0.12 * w * hover_wobble).clamp(-0.18, 0.18);
                    }
                }
            }

            // 3. Buoyant neighbor water-repulsion ripple (suppressed on merge target so drop stays steady)
            let mut neighbor_push = [0.0, 0.0];
            if !is_merge_target
                && !folder_is_open
                && let Some((src_id, src_pos)) = &active_source
                && src_id != item_id
                && ripple_push_strength > 0.01
                && page_delta.abs() < 0.7
            {
                let away = [base_target[0] - src_pos[0], base_target[1] - src_pos[1]];
                let dist = away[0].hypot(away[1]);
                let push_radius =
                    metrics.col_pitch * if self.dragging_app_id.is_some() { 1.85 } else { 1.45 };
                if dist > 1.0 && dist < push_radius {
                    let falloff = (1.0 - dist / push_radius).powi(2);
                    let mag = (if self.dragging_app_id.is_some() {
                        22.0
                    } else {
                        10.0
                    }) * falloff
                        * ripple_push_strength;
                    let dir = [away[0] / dist, away[1] / dist];
                    neighbor_push = [dir[0] * mag, dir[1] * mag];
                    target_rot_y += dir[0] * 0.22 * falloff * ripple_push_strength;
                    target_rot_x -= dir[1] * 0.22 * falloff * ripple_push_strength;
                }
            }

            // 4. Row-staggered cascade lag
            let row_norm = geom.row as f64 / (num_rows.saturating_sub(1).max(1)) as f64;
            let directional_row = if self.scroll_velocity >= 0.0 {
                row_norm
            } else {
                1.0 - row_norm
            };
            let tight_weight = 0.94 + (body.inertia_weight - 0.72) * 0.22;
            let cascade_factor = 0.80 + directional_row * 0.36 * cascade_strength;
            let lag_y = -self.scroll_velocity
                * page_pitch
                * 0.024
                * inertia_strength
                * tight_weight
                * cascade_factor;

            let (target, desired_scale) = if self.is_opening {
                let dist_from_center =
                    (geom.position.x - center_pt[0]).hypot(geom.position.y - center_pt[1]);
                let max_dist = (viewport.width * 0.45)
                    .hypot(viewport.height * 0.45)
                    .max(1.0);
                // Center-out radial delay
                let stagger_delay =
                    (dist_from_center / max_dist) * 0.15 / settings.enter_speed.max(0.25);

                if self.open_elapsed >= stagger_delay {
                    body.enter_alpha = (body.enter_alpha + dt * 15.0 * settings.enter_speed).min(1.0);
                    (
                        [base_target[0] + float_x, base_target[1] + float_y],
                        target_scale,
                    )
                } else {
                    body.enter_alpha = 0.0;
                    (body.pos, 2.85)
                }
            } else {
                body.enter_alpha = 1.0;
                (
                    [
                        base_target[0] + float_x + hover_offset[0] + neighbor_push[0],
                        base_target[1] + float_y + lag_y + hover_offset[1] + neighbor_push[1],
                    ],
                    target_scale,
                )
            };

            let k = if self.is_opening {
                enter_k
            } else {
                follow_k * (1.04 - 0.08 * (body.inertia_weight - 0.72))
            };
            let d_ratio = if self.is_opening {
                enter_damp
            } else {
                follow_damp
            };
            let c = 2.0 * k.max(10.0).sqrt() * d_ratio;

            let acc = [
                (target[0] - body.pos[0]) * k - body.vel[0] * c,
                (target[1] - body.pos[1]) * k - body.vel[1] * c,
            ];
            body.vel[0] += acc[0] * dt;
            body.vel[1] += acc[1] * dt;
            body.pos[0] += body.vel[0] * dt;
            body.pos[1] += body.vel[1] * dt;

            // 5. 2-Axis 3D Pendulum Angular Springs
            let lin_acc = [
                (body.vel[0] - body.prev_vel[0]) / dt,
                (body.vel[1] - body.prev_vel[1]) / dt,
            ];
            body.prev_vel = body.vel;

            let open_atten = if self.is_opening { 0.20 } else { 1.0 };
            let motion_tilt_x = ((body.vel[1] * 0.000_085 + lin_acc[1] * 0.000_001_8)
                * tilt_strength
                * open_atten)
                .clamp(-0.45, 0.45);
            let motion_tilt_y = ((body.vel[0] * 0.000_110 + lin_acc[0] * 0.000_002_2)
                * tilt_strength
                * open_atten)
                .clamp(-0.45, 0.45);
            let scroll_direct_x = (-self.scroll_velocity * 0.11 * tilt_strength).clamp(-0.34, 0.34);

            let max_angle = (0.46 * tilt_strength.max(0.6)).clamp(0.32, 0.85);
            let desired_rot_x =
                (target_rot_x + motion_tilt_x + scroll_direct_x).clamp(-max_angle, max_angle);
            let desired_rot_y = (target_rot_y + motion_tilt_y).clamp(-max_angle, max_angle);
            let desired_rot_z =
                (idle_roll_z + body.vel[0] * 0.00004 * tilt_strength * open_atten).clamp(-0.10, 0.10);

            let pitch_acc = (desired_rot_x - body.rot_x) * ang_k - body.rot_x_vel * ang_c;
            body.rot_x_vel += pitch_acc * dt;
            body.rot_x = (body.rot_x + body.rot_x_vel * dt).clamp(-max_angle * 1.18, max_angle * 1.18);

            let yaw_acc = (desired_rot_y - body.rot_y) * ang_k - body.rot_y_vel * ang_c;
            body.rot_y_vel += yaw_acc * dt;
            body.rot_y = (body.rot_y + body.rot_y_vel * dt).clamp(-max_angle * 1.18, max_angle * 1.18);

            let roll_acc =
                (desired_rot_z - body.rot_z) * 140.0 - body.rot_z_vel * (2.0 * 140.0_f64.sqrt() * 0.42);
            body.rot_z_vel += roll_acc * dt;
            body.rot_z = (body.rot_z + body.rot_z_vel * dt).clamp(-0.18, 0.18);

            // 6. Elastic jelly squash & stretch spring
            let vel_stretch = ((body.vel[1].abs() * 0.000_095 - body.vel[0].abs() * 0.000_075)
                .clamp(-0.15, 0.18))
                * jelly_strength;
            let landing_squish = (-lin_acc[1].abs() * 0.000_004).clamp(-0.06, 0.0) * jelly_strength;
            let target_squash = vel_stretch + landing_squish;

            let qk = 330.0_f64;
            let qc = 2.0 * qk.sqrt() * 0.36;
            let q_acc = (target_squash - body.squash) * qk - body.squash_vel * qc;
            body.squash_vel += q_acc * dt;
            body.squash = (body.squash + body.squash_vel * dt).clamp(-0.22, 0.24);

            // 7. Scale spring
            let sk = if self.is_opening { enter_k } else { 280.0 };
            let sc = 2.0 * sk.max(10.0).sqrt() * if self.is_opening { enter_damp } else { 0.62 };
            let s_acc = (desired_scale - body.scale) * sk - body.scale_vel * sc;
            body.scale_vel += s_acc * dt;
            body.scale = (body.scale + body.scale_vel * dt).max(0.05);

            body.hover_glow += (target_hover_glow - body.hover_glow) * (dt * 13.0).min(1.0);
        }

        // 5. Opened Folder 3-4-3 Member Bubble 3D Physics Integration
        if let Some(open) = self.open_folder.clone()
            && !self.is_dismissing
        {
            let fm = FolderViewMetrics::new(viewport, settings);
            let open_p = open.progress.clamp(0.0, 1.0);
            let origin_center = self
                .bodies
                .get(&open.folder_id)
                .filter(|b| b.initialized)
                .map_or(open.origin_center, |b| Point2::new(b.pos[0], b.pos[1]));

            let member_ids: Vec<String> = self
                .find_folder(&open.folder_id)
                .map_or_default(|f| {
                    f.apps
                        .iter()
                        .take(MAX_FOLDER_ITEMS)
                        .map(|a| a.id.clone())
                        .collect()
                });

            let folder_active_src: Option<(String, [f64; 2])> =
                if let Some(drag_id) = &self.dragging_app_id
                    && self.dragging_from_folder.as_deref() == Some(open.folder_id.as_str())
                {
                    self.bodies.get(drag_id).map(|b| (drag_id.clone(), b.pos))
                } else if self.hover_enabled
                    && !open.is_closing
                    && let Some(hov_id) = &self.hovered_app_id
                {
                    self.bodies.get(hov_id).map(|b| (hov_id.clone(), b.pos))
                } else {
                    None
                };

            for (slot, app_id) in member_ids.iter().enumerate() {
                let (_, _, full_pos) = fm.slot_position(slot);
                let mini_off = FolderViewMetrics::mini_slot_screen_offset(slot);
                let mini_pos = [
                    origin_center.x + mini_off.x * open.origin_radius * 0.88,
                    origin_center.y + mini_off.y * open.origin_radius * 0.88,
                ];
                let gyro_shift = [
                    -self.gyro_smooth[0] * 7.5 * gyro_strength * open_p,
                    -self.gyro_smooth[1] * 6.0 * gyro_strength * open_p,
                ];
                let base_target = [
                    mini_pos[0] + (full_pos.x - mini_pos[0]) * open_p + gyro_shift[0],
                    mini_pos[1] + (full_pos.y - mini_pos[1]) * open_p + gyro_shift[1],
                ];

                let Some(body) = self.bodies.get_mut(app_id) else {
                    continue;
                };
                if !body.initialized {
                    body.pos = base_target;
                    body.vel = [0.0, 0.0];
                    body.prev_vel = [0.0, 0.0];
                    body.scale = 0.24 + 0.76 * open_p;
                    body.scale_vel = 0.0;
                    body.enter_alpha = 1.0;
                    body.initialized = true;
                }

                if self.dragging_app_id.as_deref() == Some(app_id.as_str())
                    && self.dragging_from_folder.as_deref() == Some(open.folder_id.as_str())
                {
                    let lift_y = if self.dragging_via_touch {
                        TOUCH_LIFT_VISUAL_OFFSET_Y
                    } else {
                        0.0
                    };
                    let drag_target = [
                        self.drag_current_pointer.x + self.drag_grab_offset.x,
                        self.drag_current_pointer.y + self.drag_grab_offset.y + lift_y,
                    ];
                    let k = 620.0_f64;
                    let c = 2.0 * k.sqrt() * 0.76;
                    let acc = [
                        (drag_target[0] - body.pos[0]) * k - body.vel[0] * c,
                        (drag_target[1] - body.pos[1]) * k - body.vel[1] * c,
                    ];
                    body.vel[0] += acc[0] * dt;
                    body.vel[1] += acc[1] * dt;
                    body.pos[0] += body.vel[0] * dt;
                    body.pos[1] += body.vel[1] * dt;

                    let lifted_scale = if self.dragging_via_touch { 1.12 } else { 1.16 };
                    let s_acc = (lifted_scale - body.scale) * 340.0 - body.scale_vel * 23.0;
                    body.scale_vel += s_acc * dt;
                    body.scale += body.scale_vel * dt;

                    let lin_acc = [
                        (body.vel[0] - body.prev_vel[0]) / dt,
                        (body.vel[1] - body.prev_vel[1]) / dt,
                    ];
                    body.prev_vel = body.vel;

                    let drag_target_rot_y = ((body.vel[0] * 0.00052 + lin_acc[0] * 0.000_024)
                        * tilt_strength)
                        .clamp(-0.66, 0.66);
                    let drag_target_rot_x = ((-body.vel[1] * 0.00052 - lin_acc[1] * 0.000_024)
                        * tilt_strength)
                        .clamp(-0.66, 0.66);
                    let drag_ang_k = 175.0_f64;
                    let drag_ang_c = 2.0 * drag_ang_k.sqrt() * (wobble_damp_ratio * 1.1).max(0.32);
                    body.rot_x_vel += ((drag_target_rot_x - body.rot_x) * drag_ang_k
                        - body.rot_x_vel * drag_ang_c)
                        * dt;
                    body.rot_x = (body.rot_x + body.rot_x_vel * dt).clamp(-0.74, 0.74);
                    body.rot_y_vel += ((drag_target_rot_y - body.rot_y) * drag_ang_k
                        - body.rot_y_vel * drag_ang_c)
                        * dt;
                    body.rot_y = (body.rot_y + body.rot_y_vel * dt).clamp(-0.74, 0.74);
                    body.hover_glow += (1.0 - body.hover_glow) * (dt * 14.0).min(1.0);
                    continue;
                }

                let t_phase = self.elapsed_time + body.phase_offset;
                let float_x = ((t_phase * 1.18).sin() * 0.68 + (t_phase * 0.63 + 1.4).sin() * 0.32)
                    * ambient_amp
                    * open_p;
                let float_y = ((t_phase * 0.96 + 0.5).cos() * 0.70 + (t_phase * 1.52).sin() * 0.30)
                    * ambient_amp
                    * 1.15
                    * open_p;
                let breath_scale =
                    1.0 + (t_phase * 1.35).sin() * 0.014 * settings.ambient_float_amount * open_p;

                let mut hover_offset = [0.0, 0.0];
                let mut target_scale = (0.24 + 0.76 * open_p) * breath_scale;
                let mut target_rot_x =
                    (t_phase * 0.92 + 0.4).sin() * 0.032 * settings.ambient_float_amount * open_p
                        - self.gyro_smooth[1] * 0.08 * gyro_strength * open_p;
                let mut target_rot_y =
                    (t_phase * 0.78 + 1.1).cos() * 0.032 * settings.ambient_float_amount * open_p
                        + self.gyro_smooth[0] * 0.10 * gyro_strength * open_p;
                let mut target_hover_glow = 0.0;

                if !open.is_closing && open_p > 0.55 && self.launch_state.is_none() {
                    if self.pressed_app_id.as_deref() == Some(app_id.as_str()) {
                        target_scale *= if self.hover_enabled { 1.09 } else { 0.94 };
                        target_hover_glow = 0.95;
                    } else if self.hover_enabled
                        && self.context_menu.is_none()
                        && let Some(ptr) = self.pointer_location
                    {
                        let dx = ptr.x - base_target[0];
                        let dy = ptr.y - base_target[1];
                        let dist = dx.hypot(dy);
                        let influence_r = fm.bubble_radius * 2.25;
                        if dist < influence_r && dist > 0.001 {
                            let w = (1.0 - dist / influence_r).powf(1.85) * hover_strength;
                            hover_offset = [dx * 0.065 * w, dy * 0.065 * w];
                            if self.hovered_app_id.as_deref() == Some(app_id.as_str())
                                || dist < fm.bubble_radius * 1.12
                            {
                                target_scale *= 1.0 + 0.08 * hover_strength;
                                target_hover_glow = 1.0;
                                let inv_r = 1.0 / fm.bubble_radius.max(1.0);
                                target_rot_y += (dx * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                                target_rot_x += -(dy * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                            } else {
                                target_hover_glow = w * 0.22;
                            }
                        }
                    }
                }

                let mut neighbor_push = [0.0, 0.0];
                if !open.is_closing
                    && open_p > 0.55
                    && let Some((src_id, src_pos)) = &folder_active_src
                    && src_id != app_id
                    && ripple_push_strength > 0.01
                {
                    let away = [base_target[0] - src_pos[0], base_target[1] - src_pos[1]];
                    let dist = away[0].hypot(away[1]);
                    let push_radius = fm.col_pitch * 1.55;
                    if dist > 1.0 && dist < push_radius {
                        let falloff = (1.0 - dist / push_radius).powi(2);
                        let mag = 14.0 * falloff * ripple_push_strength;
                        neighbor_push = [(away[0] / dist) * mag, (away[1] / dist) * mag];
                    }
                }

                let target = [
                    base_target[0] + float_x + hover_offset[0] + neighbor_push[0],
                    base_target[1] + float_y + hover_offset[1] + neighbor_push[1],
                ];
                let k: f64 = if open.is_closing { 360.0 } else { 260.0 };
                let c = 2.0 * k.sqrt() * 0.78;
                let acc = [
                    (target[0] - body.pos[0]) * k - body.vel[0] * c,
                    (target[1] - body.pos[1]) * k - body.vel[1] * c,
                ];
                body.vel[0] += acc[0] * dt;
                body.vel[1] += acc[1] * dt;
                body.pos[0] += body.vel[0] * dt;
                body.pos[1] += body.vel[1] * dt;
                body.prev_vel = body.vel;

                let pitch_acc = (target_rot_x - body.rot_x) * ang_k - body.rot_x_vel * ang_c;
                body.rot_x_vel += pitch_acc * dt;
                body.rot_x = (body.rot_x + body.rot_x_vel * dt).clamp(-0.65, 0.65);
                let yaw_acc = (target_rot_y - body.rot_y) * ang_k - body.rot_y_vel * ang_c;
                body.rot_y_vel += yaw_acc * dt;
                body.rot_y = (body.rot_y + body.rot_y_vel * dt).clamp(-0.65, 0.65);
                body.rot_z *= (1.0 - dt * 10.0).max(0.0);

                let q_acc = -body.squash * 330.0 - body.squash_vel * (2.0 * 330.0_f64.sqrt() * 0.36);
                body.squash_vel += q_acc * dt;
                body.squash = (body.squash + body.squash_vel * dt).clamp(-0.22, 0.24);

                let sk = 290.0_f64;
                let sc = 2.0 * sk.sqrt() * 0.72;
                let s_acc = (target_scale - body.scale) * sk - body.scale_vel * sc;
                body.scale_vel += s_acc * dt;
                body.scale = (body.scale + body.scale_vel * dt).max(0.05);
                body.hover_glow += (target_hover_glow - body.hover_glow) * (dt * 13.0).min(1.0);
            }
        }
    }

    fn enter_post_spin_phase(
        &mut self,
        launch: &mut LaunchAnimationState,
        speed: f64,
        settings: &VitaSettings,
    ) {
        if settings.wind_up_before_fly_out > 0.01 {
            launch.phase = LaunchAnimationPhase::WindUp {
                elapsed: 0.0,
                duration: 0.25 / speed,
            };
        } else {
            launch.phase = LaunchAnimationPhase::FlyOut {
                elapsed: 0.0,
                duration: 0.40 / speed,
            };
            self.events.push(EngineEvent::FocusLaunchedApp);
            if !launch.played_fly_out_sound {
                launch.played_fly_out_sound = true;
                self.events.push(EngineEvent::Sound(SoundCue::FlyOutWhoosh));
            }
        }
    }

    // ---- Build Complete Folder + Edit Mode Frame Snapshot (back-to-front sorted) ----

    #[must_use]
    pub fn build_frame_render_state(
        &self,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> FrameRenderSnapshot {
        if self.is_hidden || self.pending_dismiss_finish_frames > 0 {
            return FrameRenderSnapshot {
                home_app_bubbles: Vec::new(),
                home_app_names: Vec::new(),
                home_folder_bubbles: Vec::new(),
                open_folder: None,
                merge_preview: None,
                edit_mode_alpha: 0.0,
                back_button_alpha: 0.0,
                back_btn_hovered: false,
                theme_btn_hovered: false,
                new_folder_btn_hovered: false,
                hovered_ellipsis_id: None,
                context_menu: None,
            };
        }

        let metrics = VitaGridMetrics::new(viewport, settings);
        let fm = FolderViewMetrics::new(viewport, settings);
        let screen_center = Point2::new(viewport.width * 0.5, viewport.height * 0.5);

        let mut home_app_bubbles = Vec::with_capacity(self.items.len());
        let mut home_app_names = Vec::with_capacity(self.items.len());
        let mut home_folder_bubbles = Vec::new();

        let mut other_fade = 1.0_f32;
        let mut other_slide_left_x = 0.0_f64;
        let mut other_tilt_kick_y = 0.0_f32;
        if let Some(launch) = &self.launch_state {
            match launch.phase {
                LaunchAnimationPhase::Spinning { elapsed, .. } => {
                    let speed = settings.open_speed.max(0.20);
                    let t = (elapsed / (0.26 / speed)).clamp(0.0, 1.0);
                    let ease_in = t * t;
                    other_fade = (1.0 - smoothstep(0.15, 1.0, t)) as f32;
                    other_slide_left_x = -viewport.width * 0.62 * ease_in;
                    other_tilt_kick_y = (-0.48 * ease_in) as f32;
                }
                _ => {
                    other_fade = 0.0;
                }
            }
        }

        let open_p = self
            .open_folder
            .as_ref()
            .map_or(0.0_f32, |o| o.progress.clamp(0.0, 1.0) as f32);
        let home_folder_fade = (1.0 - open_p * 1.35).clamp(0.0, 1.0);
        let home_label_folder_fade = (1.0 - open_p * 2.4).clamp(0.0, 1.0);

        let mut launching_rendered = false;

        for (idx, item) in self.items.iter().enumerate() {
            let geom = metrics.geometry(idx);
            let item_id = item.id();

            let is_launching_this = self
                .launch_state
                .as_ref()
                .is_some_and(|l| l.app_id == item_id);

            if is_launching_this && let Some(launch) = &self.launch_state {
                if let Some(state) = build_launching_bubble_state(
                    item_id,
                    idx,
                    geom.page,
                    launch,
                    screen_center,
                    &metrics,
                    settings,
                ) {
                    home_app_bubbles.push(state);
                    launching_rendered = true;
                }
                continue;
            }

            let page_delta = geom.page as f64 - self.scroll_offset;
            if page_delta.abs() > 1.40 || other_fade <= 0.002 || home_folder_fade <= 0.002 {
                continue;
            }

            // Hide the closed folder orb while it has expanded into the giant sphere
            let is_this_open_folder = self
                .open_folder
                .as_ref()
                .is_some_and(|o| o.folder_id == item_id);
            let closed_orb_fade = if is_this_open_folder {
                (1.0 - open_p * 3.5).clamp(0.0, 1.0)
            } else {
                home_folder_fade
            };
            if closed_orb_fade <= 0.002 {
                continue;
            }

            let body = self.bodies.get(item_id);
            let enter_a = body.map_or(1.0, |b| b.enter_alpha as f32);
            if enter_a <= 0.005 {
                continue;
            }

            let raw_pos = match body {
                Some(b) if b.initialized => Point2::new(b.pos[0], b.pos[1]),
                _ => Point2::new(
                    geom.position.x,
                    geom.position.y + page_delta * metrics.page_pitch(),
                ),
            };
            let pos = Point2::new(raw_pos.x + other_slide_left_x, raw_pos.y);

            let cull_margin = metrics.bubble_radius * 3.0;
            if pos.y < -cull_margin
                || pos.y > viewport.height + cull_margin
                || pos.x < -cull_margin
                || pos.x > viewport.width + cull_margin
            {
                continue;
            }

            let is_drag = self.dragging_app_id.as_deref() == Some(item_id);
            let raw_scale = body.map_or(1.0_f32, |b| b.scale.max(0.01) as f32);
            let q = body.map_or(0.0, |b| b.squash);
            let sy = (1.0 + q).max(0.74).sqrt() as f32;
            let sx = 1.0 / sy;

            let alpha = if self.is_dismissing {
                body.map_or(0.0, |b| b.dismiss_alpha as f32)
            } else {
                other_fade * enter_a * closed_orb_fade
            };
            if alpha <= 0.002 {
                continue;
            }

            let label_launch_fade = if self.launch_state.is_some() {
                (other_fade * 2.0 - 1.0).max(0.0)
            } else {
                1.0
            };
            let label_dismiss_fade = if self.is_dismissing {
                body.map_or(0.0, |b| b.dismiss_label_alpha as f32)
            } else {
                1.0
            };
            let label_alpha = if settings.show_labels { 1.0 } else { 0.0 }
                * if self.is_dismissing {
                    label_dismiss_fade
                } else {
                    alpha * label_launch_fade * home_label_folder_fade
                }
                * if is_drag { 0.94 } else { 1.0 };

            let shadow_mult = if self.is_dismissing {
                body.map_or(0.0, |b| b.dismiss_shadow_alpha as f32)
            } else if is_drag {
                settings.drag_shadow_boost as f32
            } else {
                1.0 + body.map_or(0.0, |b| b.hover_glow as f32) * 0.28
            };

            let is_focused =
                self.focused_index == Some(idx) && !self.is_dismissing && !self.is_folder_open();
            let focus_glow = if is_focused { 0.72_f32 } else { 0.0 };

            match item {
                GridItem::App(app) => {
                    home_app_names.push((app.id.clone(), app.name.clone()));
                    home_app_bubbles.push(BubbleRenderState {
                        app_id: app.id.clone(),
                        global_index: idx,
                        page: geom.page,
                        screen_center: pos,
                        radius: metrics.bubble_radius,
                        scale: raw_scale,
                        squash_x: sx,
                        squash_y: sy,
                        hover_glow: body.map_or(0.0, |b| b.hover_glow as f32).max(focus_glow),
                        alpha,
                        label_alpha,
                        rot_x: body.map_or(0.0, |b| b.rot_x as f32),
                        rot_y: body.map_or(0.0, |b| b.rot_y as f32) + other_tilt_kick_y,
                        rot_z: body.map_or(0.0, |b| b.rot_z as f32),
                        shadow_boost: shadow_mult,
                        zoom_blur_amount: 0.0,
                        is_dragging: is_drag,
                        is_launching: false,
                        is_focused,
                    });
                }
                GridItem::Folder(folder) => {
                    let is_merge = self.merge_target_id.as_deref() == Some(folder.id.as_str());
                    home_folder_bubbles.push(FolderBubbleRenderState {
                        folder_id: folder.id.clone(),
                        name: folder.name.clone(),
                        global_index: idx,
                        page: geom.page,
                        screen_center: pos,
                        radius: metrics.bubble_radius,
                        scale: raw_scale,
                        squash_x: sx,
                        squash_y: sy,
                        hover_glow: body.map_or(0.0, |b| b.hover_glow as f32).max(focus_glow),
                        alpha,
                        label_alpha,
                        rot_x: body.map_or(0.0, |b| b.rot_x as f32),
                        rot_y: body.map_or(0.0, |b| b.rot_y as f32) + other_tilt_kick_y,
                        rot_z: body.map_or(0.0, |b| b.rot_z as f32),
                        shadow_boost: shadow_mult,
                        is_dragging: is_drag,
                        is_focused,
                        merge_highlight: if is_merge { 1.0 } else { 0.0 },
                        mini_app_ids: folder
                            .apps
                            .iter()
                            .take(MAX_FOLDER_ITEMS)
                            .map(|a| a.id.clone())
                            .collect(),
                    });
                }
            }
        }

        // Build Opened Folder Giant Crystal Sphere & 3-4-3 Member Bubbles
        let mut open_folder_render = None;
        if let Some(open) = &self.open_folder
            && let Some(folder) = self.find_folder(&open.folder_id)
        {
            let p = open.progress.clamp(0.0, 1.0);
            let sphere_fade = p as f32 * other_fade;
            let origin = self
                .bodies
                .get(&open.folder_id)
                .filter(|b| b.initialized)
                .map_or(open.origin_center, |b| Point2::new(b.pos[0], b.pos[1]));
            let sphere_center = Point2::new(
                origin.x + (fm.sphere_center.x - origin.x) * p,
                origin.y + (fm.sphere_center.y - origin.y) * p,
            );
            let sphere_radius = open.origin_radius + (fm.sphere_radius - open.origin_radius) * p;

            let mut members = Vec::with_capacity(folder.apps.len());
            let mut member_names = Vec::with_capacity(folder.apps.len());

            for (slot, app) in folder.apps.iter().take(MAX_FOLDER_ITEMS).enumerate() {
                let is_launching_this = self
                    .launch_state
                    .as_ref()
                    .is_some_and(|l| l.app_id == app.id);

                if is_launching_this && let Some(launch) = &self.launch_state {
                    let mut folder_metrics = metrics;
                    folder_metrics.bubble_radius = fm.bubble_radius;
                    folder_metrics.bubble_diameter = fm.bubble_diameter;
                    if let Some(state) = build_launching_bubble_state(
                        &app.id,
                        slot,
                        0,
                        launch,
                        screen_center,
                        &folder_metrics,
                        settings,
                    ) {
                        members.push(state);
                        launching_rendered = true;
                    }
                    continue;
                }

                if sphere_fade <= 0.005 {
                    continue;
                }

                let body = self.bodies.get(&app.id);
                let pos = match body {
                    Some(b) if b.initialized => Point2::new(b.pos[0], b.pos[1]),
                    _ => fm.slot_position(slot).2,
                };
                let is_drag = self.dragging_app_id.as_deref() == Some(app.id.as_str());
                let raw_scale = body.map_or(1.0_f32, |b| b.scale.max(0.01) as f32);
                let q = body.map_or(0.0, |b| b.squash);
                let sy = (1.0 + q).max(0.74).sqrt() as f32;
                let sx = 1.0 / sy;
                let member_alpha = (p as f32 * 1.4).clamp(0.0, 1.0) * other_fade;
                let label_a = if settings.show_labels {
                    ((p as f32 - 0.35) / 0.65).clamp(0.0, 1.0) * other_fade
                } else {
                    0.0
                };
                let is_focused = open.focused_member_idx == Some(slot) && !open.is_closing;
                let focus_glow = if is_focused { 0.72_f32 } else { 0.0 };
                let shadow_boost = if is_drag {
                    settings.drag_shadow_boost as f32
                } else {
                    1.0 + body.map_or(0.0, |b| b.hover_glow as f32) * 0.25
                };

                member_names.push((app.id.clone(), app.name.clone()));
                members.push(BubbleRenderState {
                    app_id: app.id.clone(),
                    global_index: slot,
                    page: 0,
                    screen_center: pos,
                    radius: fm.bubble_radius,
                    scale: raw_scale,
                    squash_x: sx,
                    squash_y: sy,
                    hover_glow: body.map_or(0.0, |b| b.hover_glow as f32).max(focus_glow),
                    alpha: member_alpha,
                    label_alpha: label_a,
                    rot_x: body.map_or(0.0, |b| b.rot_x as f32),
                    rot_y: body.map_or(0.0, |b| b.rot_y as f32) + other_tilt_kick_y,
                    rot_z: body.map_or(0.0, |b| b.rot_z as f32),
                    shadow_boost,
                    zoom_blur_amount: 0.0,
                    is_dragging: is_drag,
                    is_launching: false,
                    is_focused,
                });
            }

            members.sort_by_key(|s| {
                let tier = if s.is_launching {
                    2_u8
                } else {
                    u8::from(s.is_dragging)
                };
                (tier, s.global_index)
            });

            let title_display = if open.is_editing_title {
                open.title_draft.clone()
            } else {
                folder.name.clone()
            };

            open_folder_render = Some(OpenFolderRenderState {
                folder_id: open.folder_id.clone(),
                title_display,
                sphere_center,
                sphere_radius,
                progress: sphere_fade,
                title_pill: fm.title_pill,
                title_font_size: fm.title_font_size,
                title_hovered: open.title_hovered,
                is_editing_title: open.is_editing_title,
                caret_char_idx: open.caret_char_idx,
                caret_visible: open.caret_visible(),
                members,
                member_names,
            });
        }

        // Fallback if launching app wasn't matched (e.g. launched via context menu just as folder closed)
        if !launching_rendered
            && let Some(launch) = &self.launch_state
            && let Some(state) = build_launching_bubble_state(
                &launch.app_id,
                launch.app_index,
                0,
                launch,
                screen_center,
                &metrics,
                settings,
            )
        {
            home_app_bubbles.push(state);
        }

        home_app_bubbles.sort_by_key(|s| {
            let tier = if s.is_launching {
                2_u8
            } else {
                u8::from(s.is_dragging)
            };
            (tier, s.global_index)
        });
        home_folder_bubbles.sort_by_key(|s| (u8::from(s.is_dragging), s.global_index));

        let merge_preview = if self.merge_preview_progress > 0.01 {
            Some((
                self.merge_preview_center,
                metrics.bubble_radius * (1.28 + 0.14 * self.merge_preview_progress),
                self.merge_preview_progress as f32,
            ))
        } else {
            None
        };

        let back_button_alpha = if self.is_dismissing || self.launch_state.is_some() {
            0.0
        } else {
            self.edit_mode_alpha.max(open_p) * self.ui_chrome_alpha
        };

        FrameRenderSnapshot {
            home_app_bubbles,
            home_app_names,
            home_folder_bubbles,
            open_folder: open_folder_render,
            merge_preview,
            edit_mode_alpha: self.edit_mode_alpha * self.ui_chrome_alpha * other_fade,
            back_button_alpha,
            back_btn_hovered: self.back_btn_hovered,
            theme_btn_hovered: self.theme_btn_hovered,
            new_folder_btn_hovered: self.new_folder_btn_hovered,
            hovered_ellipsis_id: self.hovered_ellipsis_id.clone(),
            context_menu: self.context_menu.clone(),
        }
    }

    /// Legacy flat render-state helper retained for existing unit tests & headless frame-invariance checks.
    #[must_use]
    pub fn build_render_states(
        &self,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Vec<BubbleRenderState> {
        self.build_frame_render_state(viewport, settings)
            .home_app_bubbles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_apps(count: usize) -> Vec<AppEntry> {
        (0..count)
            .map(|i| AppEntry {
                id: format!("app.{i}"),
                name: format!("App {i}"),
                exec_path: format!("/mock/app_{i}"),
                icon_hint: None,
                exec_args: Vec::new(),
                is_terminal: false,
                aumid: None,
                mtime_ns: 1,
            })
            .collect()
    }

    #[test]
    fn substepping_is_framerate_invariant_between_60hz_and_240hz() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);

        let mut e60 = VitaPhysicsEngine::new();
        e60.set_apps(sample_apps(30));
        e60.snap_to_steady_state(0, vp, &settings);
        e60.step_page(1, vp, &settings);

        let mut e240 = VitaPhysicsEngine::new();
        e240.set_apps(sample_apps(30));
        e240.snap_to_steady_state(0, vp, &settings);
        e240.step_page(1, vp, &settings);

        for _ in 0..30 {
            e60.step(1.0 / 60.0, vp, &settings);
        }
        for _ in 0..120 {
            e240.step(1.0 / 240.0, vp, &settings);
        }

        assert!((e60.scroll_offset - e240.scroll_offset).abs() < 1e-4);
        let s60 = e60.build_render_states(vp, &settings);
        let s240 = e240.build_render_states(vp, &settings);
        assert_eq!(s60.len(), s240.len());
        assert!((s60[0].rot_x - s240[0].rot_x).abs() < 1e-3);
    }

    #[test]
    fn cold_launch_wait_spin_and_c1_settle_completes_cleanly() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(22));
        engine.snap_to_steady_state(0, vp, &settings);

        let center = VitaGridMetrics::new(vp, &settings).geometry(5).position;
        engine.trigger_launch(5, center, 60.0, &settings);
        engine.begin_waiting_for_launched_app("app.5");

        for _ in 0..90 {
            engine.step(1.0 / 120.0, vp, &settings);
        }
        assert!(matches!(
            engine.launch_state.as_ref().map(|l| &l.phase),
            Some(LaunchAnimationPhase::WaitingSpin { .. })
        ));

        engine.mark_launched_app_ready("app.5");
        let mut saw_dismiss = false;
        for _ in 0..360 {
            engine.step(1.0 / 120.0, vp, &settings);
            for ev in engine.drain_events() {
                if matches!(ev, EngineEvent::DismissComplete { via_launch: true }) {
                    saw_dismiss = true;
                }
            }
            if saw_dismiss {
                break;
            }
        }
        assert!(saw_dismiss);
        assert!(engine.is_hidden);
    }

    #[test]
    fn deferred_rescan_commits_after_drag_release() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(10));
        engine.snap_to_steady_state(0, vp, &settings);

        let center = VitaGridMetrics::new(vp, &settings).geometry(0).position;
        assert!(engine.begin_touch_drag_lift("app.0", center, vp, &settings));
        assert!(engine.is_busy_for_rescan());

        engine.queue_or_apply_apps(sample_apps(15));
        assert_eq!(engine.items.len(), 10);

        engine.handle_release(center, false, vp, &settings);
        assert_eq!(engine.items.len(), 15);
    }

    #[test]
    fn drag_app_onto_app_creates_folder_and_caps_at_ten() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(12));
        engine.snap_to_steady_state(0, vp, &settings);

        let metrics = VitaGridMetrics::new(vp, &settings);
        let b0 = metrics.geometry(0).position;
        let b1 = metrics.geometry(1).position;

        assert!(engine.handle_mouse_down(b0, vp, &settings));
        engine.handle_drag_move(b1, b0, vp, &settings);
        assert_eq!(engine.merge_target_id.as_deref(), Some("app.1"));

        engine.handle_release(b1, false, vp, &settings);
        assert_eq!(engine.items.len(), 11);
        let folder = engine.items[0].as_folder().expect("folder created at slot 0");
        assert_eq!(folder.apps.len(), 2);
        assert_eq!(folder.apps[0].id, "app.1");
        assert_eq!(folder.apps[1].id, "app.0");
        let fid = folder.id.clone();

        // Fill folder to exact PS Vita 10-app cap; 11th merge must be rejected
        for i in 2..10 {
            let res = engine.merge_app_into_target(&format!("app.{i}"), &fid, vp, &settings);
            assert!(res.is_some());
        }
        assert_eq!(engine.find_folder(&fid).expect("folder").apps.len(), 10);
        assert!(engine.merge_app_into_target("app.10", &fid, vp, &settings).is_none());
    }

    #[test]
    fn folder_open_inline_rename_and_auto_dissolve_work_cleanly() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1280.0, 720.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(6));
        engine.snap_to_steady_state(0, vp, &settings);

        let fid = engine
            .create_folder_from_app("app.0", true, vp, &settings)
            .expect("folder created");
        assert!(engine.is_folder_open());
        assert!(engine.is_editing_folder_title());

        // Rename inline to "Favorites"
        assert!(engine.handle_title_edit_key(TitleEditKey::ClearAll));
        for ch in "Favorites".chars() {
            assert!(engine.handle_title_edit_key(TitleEditKey::Char(ch)));
        }
        assert!(engine.handle_title_edit_key(TitleEditKey::Confirm));
        assert!(!engine.is_editing_folder_title());
        assert_eq!(engine.find_folder(&fid).expect("folder").name, "Favorites");

        // Removing the sole member app auto-dissolves the folder cleanly
        assert!(engine.remove_app_from_folder(&fid, "app.0", true, vp, &settings));
        assert!(engine.find_folder(&fid).is_none());
        assert!(!engine.is_folder_open());
        assert_eq!(engine.items.len(), 6);
    }
}
