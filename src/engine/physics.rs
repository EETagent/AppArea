mod frame;
mod step;

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use crate::config::settings::VitaSettings;
use crate::config::{AppEntry, FolderEntry, GridItem, LayoutState, MAX_FOLDER_ITEMS};
use crate::engine::animation::{LaunchAnimationPhase, LaunchAnimationState};
use crate::engine::folder::{ContextMenuAction, ContextMenuState, OpenFolderState, TitleEditKey};
use crate::engine::layout::{
    EditChromeMetrics, FocusDir, FolderViewMetrics, Point2, Size2, VitaGridMetrics,
};
use crate::engine::search::{SearchKey, SearchState, SearchViewMetrics};

const TOUCH_LIFT_VISUAL_OFFSET_Y: f64 = -12.0; // +12pt upward so finger does not obscure drop slot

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
    HideApp { id: String, name: String },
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

#[derive(Debug, Clone, Copy, Default)]
pub struct BubbleRenderState<'a> {
    pub app_id: &'a str,
    pub name: &'a str,
    pub global_index: usize,
    pub page: usize,
    pub screen_center: Point2,
    /// Bottom center for the label, before adding the grid's label gap.
    pub label_anchor: Point2,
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
    label_rest: Option<Point2>,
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
    pub search: SearchState,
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
    pending_app_merge_id: Option<String>,
    pending_app_merge_elapsed: f64,
    dragging_from_folder: Option<String>,
    drag_outside_folder_elapsed: f64,
    pending_reorder_idx: Option<usize>,
    pending_reorder_elapsed: f64,
    last_drag_center: Option<Point2>,
    last_drag_time: f64,
    drag_vel: [f64; 2],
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
            search: SearchState::default(),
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
            pending_app_merge_id: None,
            pending_app_merge_elapsed: 0.0,
            dragging_from_folder: None,
            drag_outside_folder_elapsed: 0.0,
            pending_reorder_idx: None,
            pending_reorder_elapsed: 0.0,
            last_drag_center: None,
            last_drag_time: 0.0,
            drag_vel: [0.0, 0.0],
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
    pub fn is_searching(&self) -> bool {
        self.search.active
    }

    #[must_use]
    pub fn can_start_search(&self, settings: &VitaSettings) -> bool {
        settings.fuzzy_search_enabled
            && !self.is_hidden
            && !self.is_dismissing
            && self.launch_state.is_none()
            && !self.is_folder_open()
            && !self.edit_mode
            && self.context_menu.is_none()
    }

    #[must_use]
    pub fn is_busy_for_rescan(&self) -> bool {
        self.dragging_app_id.is_some()
            || self.launch_state.is_some()
            || self.is_editing_folder_title()
            || self.search.is_visible()
    }

    /// Apply the current blocklist even when a scan started before an app was hidden.
    pub fn apply_library(&mut self, mut items: Vec<GridItem>, settings: &VitaSettings) {
        let visible = |app: &AppEntry| !settings.hidden_apps.contains_key(&app.id);
        items.retain_mut(|item| match item {
            GridItem::App(app) => visible(app),
            GridItem::Folder(folder) => {
                folder.apps.retain(visible);
                !folder.apps.is_empty()
            }
        });
        self.pending_rescan = None;
        self.queue_or_apply_grid_items(items);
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
            label_rest: None,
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
        self.items
            .iter()
            .flat_map(GridItem::apps)
            .chain(&self.launching_app)
            .find(|app| app.id == app_id)
    }

    #[must_use]
    pub fn all_apps_flat(&self) -> Vec<AppEntry> {
        self.items
            .iter()
            .flat_map(GridItem::apps)
            .cloned()
            .collect()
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
        if self.launch_state.is_some() || self.is_dismissing || self.is_searching() {
            return;
        }
        self.set_edit_mode(!self.edit_mode);
    }

    // ---- Quick Fuzzy Search (Documented Non-1:1 Extension) ----

    pub fn handle_search_key(
        &mut self,
        key: SearchKey,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        if self.launch_state.is_some() || self.is_dismissing {
            return false;
        }
        let was_active = self.search.active;
        if !was_active && !self.can_start_search(settings) {
            return false;
        }
        match key {
            SearchKey::Char(ch) => {
                if !self.search.push_char(ch) {
                    return false;
                }
            }
            SearchKey::Backspace => {
                if !was_active {
                    return false;
                }
                if !self.search.backspace() {
                    self.hovered_app_id = None;
                    self.pressed_app_id = None;
                    self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
                    return true;
                }
            }
            SearchKey::ClearAll => {
                if !was_active {
                    return false;
                }
                self.exit_search();
                return true;
            }
        }
        self.refresh_search_matches(viewport, settings, !was_active);
        self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
        true
    }

    pub fn exit_search(&mut self) {
        if self.search.active {
            self.search.exit();
            self.hovered_app_id = None;
            self.pressed_app_id = None;
            self.events.push(EngineEvent::Sound(SoundCue::CancelWait));
        }
    }

    pub fn sync_search_settings(&mut self, viewport: Size2, settings: &VitaSettings) {
        if !settings.fuzzy_search_enabled {
            self.search.clear_immediate();
        } else if self.search.active {
            self.refresh_search_matches(viewport, settings, false);
        }
    }

    /// Snaps fuzzy search fully open immediately (for deterministic offscreen exports & tests).
    pub fn snap_search_open(&mut self, query: &str, viewport: Size2, settings: &VitaSettings) {
        self.search.clear_immediate();
        self.search.active = true;
        self.search.progress = 1.0;
        query.clone_into(&mut self.search.query);
        self.search.recompute(&self.items, settings);
        let metrics = VitaGridMetrics::new(viewport, settings);
        let sm = SearchViewMetrics::new(viewport, &metrics);
        let visible = self.search.visible_matches();
        let vis_len = visible.len();
        for (slot, m) in visible.iter().enumerate() {
            let (_, _, pos) = sm.slot_position(slot, vis_len, &metrics);
            let body = self
                .bodies
                .entry(m.app.id.clone())
                .or_insert_with(|| Self::make_fresh_body(slot + 200));
            body.place([pos.x, pos.y], 1.0, 0.0);
            body.squash = 0.0;
            body.squash_vel = 0.0;
            body.hover_glow = 0.0;
            body.rot_x = 0.0;
            body.rot_y = 0.0;
            body.rot_z = 0.0;
            body.dismiss_alpha = 1.0;
        }
    }

    fn refresh_search_matches(
        &mut self,
        viewport: Size2,
        settings: &VitaSettings,
        just_entered: bool,
    ) {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let prev_visible: HashSet<String> = if just_entered {
            self.hovered_app_id = None;
            self.pressed_app_id = None;
            self.focused_index = None;
            self.context_menu = None;
            self.is_actively_scrolling = false;
            self.scroll_velocity = 0.0;
            HashSet::new()
        } else {
            self.search.matches.drain(..).map(|m| m.app.id).collect()
        };

        self.search.recompute(&self.items, settings);
        let sm = SearchViewMetrics::new(viewport, &metrics);
        let visible = self.search.visible_matches();
        let vis_len = visible.len();

        for (slot, m) in visible.iter().enumerate() {
            if prev_visible.contains(&m.app.id) {
                continue;
            }
            let (_, _, target_pos) = sm.slot_position(slot, vis_len, &metrics);
            let folder_origin = m.folder_id.as_deref().and_then(|fid| {
                self.bodies
                    .get(fid)
                    .filter(|b| b.initialized)
                    .map(|b| Point2::new(b.pos[0], b.pos[1]))
            });
            let body = self
                .bodies
                .entry(m.app.id.clone())
                .or_insert_with(|| Self::make_fresh_body(slot + 200));
            let offscreen = !body.initialized
                || body.pos[1] < -metrics.bubble_radius * 2.0
                || body.pos[1] > viewport.height + metrics.bubble_radius * 2.0;
            if let Some(origin) = folder_origin {
                body.place([origin.x, origin.y], 0.32, 2.6);
            } else if offscreen || m.folder_id.is_some() {
                body.place([target_pos.x, target_pos.y + 22.0], 0.56, 2.4);
            }
        }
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
                body.label_rest = None;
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
        let origin_pos = self.bodies.remove(folder_id).map_or([0.0, 0.0], |b| b.pos);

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

    fn accepting_folders_excluding(
        &self,
        exclude_folder_id: Option<&str>,
    ) -> Vec<(String, String)> {
        self.items
            .iter()
            .filter_map(GridItem::as_folder)
            .filter(|f| {
                f.apps.len() < MAX_FOLDER_ITEMS && exclude_folder_id.is_none_or(|ex| f.id != ex)
            })
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect()
    }

    /// Moves an app from the Home Grid or another folder directly into `target_folder_id`.
    pub fn move_app_to_folder(
        &mut self,
        app_id: &str,
        from_folder_id: Option<&str>,
        target_folder_id: &str,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> bool {
        let Some(src_fid) = from_folder_id else {
            return self
                .merge_app_into_target(app_id, target_folder_id, viewport, settings)
                .is_some();
        };
        if src_fid == target_folder_id
            || self
                .find_folder(target_folder_id)
                .is_none_or(|f| f.apps.len() >= MAX_FOLDER_ITEMS)
        {
            return false;
        }
        let Some(src_idx) = self
            .items
            .iter()
            .position(|it| it.as_folder().is_some_and(|f| f.id == src_fid))
        else {
            return false;
        };
        let (app, src_empty) = {
            let Some(src) = self.items[src_idx].as_folder_mut() else {
                return false;
            };
            let Some(pos) = src.apps.iter().position(|a| a.id == app_id) else {
                return false;
            };
            (src.apps.remove(pos), src.apps.is_empty())
        };
        if src_empty {
            self.items.remove(src_idx);
            self.bodies.remove(src_fid);
            if self
                .open_folder
                .as_ref()
                .is_some_and(|f| f.folder_id == src_fid)
            {
                self.open_folder = None;
            }
        }
        let Some(dst) = self.find_folder_mut(target_folder_id) else {
            return false;
        };
        dst.apps.push(app);

        let metrics = VitaGridMetrics::new(viewport, settings);
        if let Some(body) = self.bodies.get_mut(target_folder_id) {
            body.squash_vel -= 4.6 * settings.jelly_squash_strength;
            body.scale_vel += 2.6;
            let center = Point2::new(body.pos[0], body.pos[1]);
            self.spawn_ripple(
                center,
                metrics.bubble_radius * 0.65,
                metrics.bubble_radius * 2.65,
                0.50,
                0.88,
            );
        }
        self.events.push(EngineEvent::Sound(SoundCue::FolderCreate));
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
        let actions = if self.find_folder(target_id).is_some() {
            vec![
                ContextMenuAction::OpenFolder,
                ContextMenuAction::RenameFolder,
                ContextMenuAction::DeleteFolder,
            ]
        } else {
            let mut list = Vec::with_capacity(4);
            if in_folder_id.is_some() {
                list.push(ContextMenuAction::RemoveFromFolder);
            }
            if !self
                .accepting_folders_excluding(in_folder_id.as_deref())
                .is_empty()
            {
                list.push(ContextMenuAction::MoveToFolderMenu);
            }
            if in_folder_id.is_none() {
                list.push(ContextMenuAction::CreateFolder);
            }
            list.extend([ContextMenuAction::LaunchApp, ContextMenuAction::HideApp]);
            list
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
            ContextMenuAction::MoveToFolderMenu => {
                let mut actions: Vec<ContextMenuAction> = self
                    .accepting_folders_excluding(menu.in_folder_id.as_deref())
                    .into_iter()
                    .map(|(folder_id, folder_name)| ContextMenuAction::MoveToFolder {
                        folder_id,
                        folder_name,
                    })
                    .collect();
                actions.push(ContextMenuAction::BackToRootMenu);
                self.context_menu = Some(ContextMenuState {
                    actions,
                    hovered_row: None,
                    ..menu
                });
                self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
            }
            ContextMenuAction::MoveToFolder { folder_id, .. } => {
                let _ = self.move_app_to_folder(
                    &menu.target_id,
                    menu.in_folder_id.as_deref(),
                    &folder_id,
                    viewport,
                    settings,
                );
            }
            ContextMenuAction::BackToRootMenu => {
                self.open_context_menu_for_target(
                    &menu.target_id,
                    menu.in_folder_id,
                    menu.anchor_badge,
                );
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
                    let _ = self.remove_app_from_folder(
                        &fid,
                        &menu.target_id,
                        true,
                        viewport,
                        settings,
                    );
                }
            }
            ContextMenuAction::HideApp => {
                if let Some(app) = self.find_app_anywhere(&menu.target_id) {
                    self.events.push(EngineEvent::HideApp {
                        id: menu.target_id,
                        name: app.name.clone(),
                    });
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
            .and_then(|slice| {
                slice
                    .iter()
                    .find_map(|it| it.as_app().map(|a| a.id.clone()))
            })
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
        if self.is_searching() {
            self.exit_search();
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
        if self.is_searching() {
            return false;
        }
        self.commit_folder_title_edit();

        if let Some(open) = self.open_folder.as_ref().filter(|f| !f.is_closing) {
            let folder_id = open.folder_id.clone();
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((app_id, center)) =
                self.hit_test_open_folder_bubble(point, viewport, settings)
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
        self.search.clear_immediate();
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.reset_drag_intent();
        self.merge_preview_progress = 0.0;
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
            let target = [geom.position.x, geom.position.y + page_delta * page_pitch];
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
        self.search.clear_immediate();
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.reset_drag_intent();
        self.merge_preview_progress = 0.0;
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
            let target = [geom.position.x, geom.position.y + page_delta * page_pitch];
            if let Some(body) = self.bodies.get_mut(item.id()) {
                body.place(target, 1.0, 0.0);
                body.squash = 0.0;
                body.squash_vel = 0.0;
                body.hover_glow = 0.0;
                body.rot_x = 0.0;
                body.rot_x_vel = 0.0;
                body.rot_y = 0.0;
                body.rot_y_vel = 0.0;
                body.rot_z = 0.0;
                body.rot_z_vel = 0.0;
                body.dismiss_alpha = 1.0;
                body.dismiss_shadow_alpha = 1.0;
                body.dismiss_label_alpha = 1.0;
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
        self.search.clear_immediate();
        self.edit_mode = false;
        self.edit_mode_alpha = 0.0;
        self.context_menu = None;
        self.dragging_app_id = None;
        self.dragging_from_folder = None;
        self.dragging_via_touch = false;
        self.reset_drag_intent();
        self.merge_preview_progress = 0.0;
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
        self.search.clear_immediate();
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
        self.reset_drag_intent();
        self.merge_preview_progress = 0.0;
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

    pub fn active_ripples(&self) -> impl ExactSizeIterator<Item = RipplePulse> + '_ {
        self.ripples.iter().map(|r| RipplePulse {
            center: r.center,
            start_radius: r.start_radius,
            end_radius: r.end_radius,
            progress: (r.elapsed / r.duration.max(0.001)).clamp(0.0, 1.0) as f32,
            intensity: r.intensity,
        })
    }

    // ---- Scrolling & Paging ----

    pub fn jump_to_page(&mut self, page: usize, viewport: Size2, settings: &VitaSettings) {
        if self.launch_state.is_some()
            || self.is_dismissing
            || self.is_folder_open()
            || self.search.is_visible()
        {
            return;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let max_page = metrics.page_count(self.items.len()).saturating_sub(1);
        let clamped = page.min(max_page);
        if clamped != self.current_page {
            let dir = if clamped > self.current_page {
                1.0
            } else {
                -1.0
            };
            self.current_page = clamped;
            self.scroll_velocity += dir * 1.95;
            self.inject_scroll_tilt_kick(dir, 1.5 * settings.tilt_angle_strength);
            self.events.push(EngineEvent::Sound(SoundCue::PageTurn));
        }
        self.is_actively_scrolling = false;
    }

    pub fn step_page(&mut self, delta: isize, viewport: Size2, settings: &VitaSettings) {
        if self.is_folder_open() || self.search.is_visible() {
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
        if self.launch_state.is_some()
            || self.is_dismissing
            || self.is_folder_open()
            || self.search.is_visible()
        {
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
        self.reset_drag_intent();
    }

    fn reset_drag_intent(&mut self) {
        self.merge_target_id = None;
        self.pending_app_merge_id = None;
        self.pending_app_merge_elapsed = 0.0;
        self.pending_reorder_idx = None;
        self.pending_reorder_elapsed = 0.0;
        self.last_drag_center = None;
        self.drag_vel = [0.0, 0.0];
    }

    pub(super) fn is_accepting_folder(item: &GridItem) -> bool {
        item.as_folder()
            .is_some_and(|f| f.apps.len() < MAX_FOLDER_ITEMS)
    }

    pub(super) fn current_page_slot_transform(
        &self,
        slot_in_page: usize,
        metrics: &VitaGridMetrics,
        chrome: &EditChromeMetrics,
    ) -> (Point2, f64) {
        let (_, _, raw_pos) = metrics.slot_position(slot_in_page);
        chrome.home_slot_transform(raw_pos, 0.0, metrics, f64::from(self.edit_mode_alpha))
    }

    pub(super) fn is_approaching_accepting_folder(
        &self,
        target_idx: usize,
        dragged_center: Point2,
        metrics: &VitaGridMetrics,
        chrome: &EditChromeMetrics,
    ) -> bool {
        let Some(item) = self.items.get(target_idx) else {
            return false;
        };
        if !Self::is_accepting_folder(item) {
            return false;
        }
        let per_page = metrics.grid.items_per_page().max(1);
        let (slot_pos, zoom) =
            self.current_page_slot_transform(target_idx % per_page, metrics, chrome);
        let dx = slot_pos.x - dragged_center.x;
        let dy = slot_pos.y - dragged_center.y;
        let dist = dx.hypot(dy);
        if dist < 1.0 || dist > metrics.bubble_radius * zoom * 3.2 {
            return false;
        }
        let speed = self.drag_vel[0].hypot(self.drag_vel[1]);
        speed > 25.0 && (self.drag_vel[0] * dx + self.drag_vel[1] * dy) / (speed * dist) > 0.55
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
        let (card, row_h) =
            EditChromeMetrics::popup_menu_rect(menu.anchor_badge, menu.actions.len(), viewport);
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

    // Rendering and hit testing cull at most 1.4 pages from the scroll position.
    fn nearby_items(&self, metrics: &VitaGridMetrics) -> std::ops::Range<usize> {
        let n = metrics.grid.items_per_page();
        let page = (self.scroll_offset.round() as usize).min(self.items.len() / n);
        page.saturating_sub(1) * n..((page + 2) * n).min(self.items.len())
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
        for idx in self.nearby_items(&metrics) {
            let item = &self.items[idx];
            let page_delta = (idx / metrics.grid.items_per_page()) as f64 - self.scroll_offset;
            if page_delta.abs() > 0.65 {
                continue;
            }
            let (center, scale) =
                if let Some(b) = self.bodies.get(item.id()).filter(|b| b.initialized) {
                    (Point2::new(b.pos[0], b.pos[1]), b.scale.max(0.2))
                } else {
                    chrome.home_slot_transform(
                        metrics.geometry(idx).position,
                        page_delta,
                        &metrics,
                        edit_a,
                    )
                };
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

    pub fn handle_pointer_moved(
        &mut self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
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
        let back_visible = self.is_folder_open() || self.edit_mode || self.is_searching();
        self.back_btn_hovered = back_visible && chrome.hit_test_back_button(point);
        self.theme_btn_hovered =
            self.edit_mode && !self.is_folder_open() && chrome.hit_test_theme_button(point);
        self.new_folder_btn_hovered =
            self.edit_mode && !self.is_folder_open() && chrome.hit_test_new_folder_button(point);

        if self.is_searching() {
            let sm = SearchViewMetrics::new(viewport, &metrics);
            self.search.pill_hovered = sm.pill.contains(point);
            self.search.clear_hovered = sm.hit_test_clear(point);
            self.hovered_ellipsis_id = None;
            let hit =
                if self.search.clear_hovered || self.search.pill_hovered || self.back_btn_hovered {
                    None
                } else {
                    self.hit_test_search_bubble(point, viewport, settings)
                };
            self.update_bubble_hover_impulse(point, hit, metrics.bubble_radius, settings);
            return;
        }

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
                && let Some(action) = menu.actions.get(row).cloned()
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
        if (self.is_folder_open() || self.edit_mode || self.is_searching())
            && chrome.hit_test_back_button(point)
        {
            self.spawn_ripple(chrome.back_btn_center, 10.0, 72.0, 0.42, 0.72);
            if self.is_searching() {
                self.exit_search();
            } else if self.is_folder_open() {
                self.close_open_folder();
            } else {
                self.set_edit_mode(false);
            }
            return true;
        }

        // 3b. Active Quick Fuzzy Search pill chrome
        if self.is_searching() {
            let sm = SearchViewMetrics::new(viewport, &metrics);
            if sm.hit_test_clear(point) {
                self.spawn_ripple(sm.clear_center, 6.0, 44.0, 0.36, 0.72);
                self.exit_search();
                return true;
            }
            if sm.pill.contains(point) {
                return true;
            }
            return false;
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

        // Active Quick Fuzzy Search single page
        if self.is_searching() {
            let metrics = VitaGridMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_search_bubble(point, viewport, settings) {
                self.press_bubble_body(&id, point, center, metrics.bubble_radius, settings, true);
                return TouchPressTarget::Bubble { app_id: id, center };
            }
            return TouchPressTarget::Background;
        }

        // Inside opened folder
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_open_folder_bubble(point, viewport, settings)
            {
                self.press_bubble_body(&id, point, center, fm.bubble_radius, settings, true);
                return TouchPressTarget::Bubble { app_id: id, center };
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
            return TouchPressTarget::Bubble { app_id: id, center };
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
        if self.launch_state.is_some() || self.is_dismissing || self.is_searching() {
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
        self.reset_drag_intent();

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
        self.last_drag_center = Some(self.dragged_bubble_center(pointer));
        self.last_drag_time = self.elapsed_time;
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

        // Active Quick Fuzzy Search single page
        if self.is_searching() {
            let metrics = VitaGridMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_search_bubble(point, viewport, settings) {
                self.press_bubble_body(&id, point, center, metrics.bubble_radius, settings, false);
                return true;
            }
            return false;
        }

        // Inside opened folder
        if self.is_folder_open() {
            let fm = FolderViewMetrics::new(viewport, settings);
            if let Some((id, center)) = self.hit_test_open_folder_bubble(point, viewport, settings)
            {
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

    /// Evaluates asymmetric home-grid folder capture, deliberate app-on-app folder creation,
    /// and Edit-Mode-aware gap reordering for the currently dragged item.
    fn evaluate_home_drag_target(
        &mut self,
        drag_id: &str,
        dragged_center: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) {
        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let Some(current_idx) = self.items.iter().position(|it| it.id() == drag_id) else {
            self.reset_drag_intent();
            return;
        };
        let dragged_is_app = self.items[current_idx].as_app().is_some();
        let per_page = metrics.grid.items_per_page().max(1);
        let page_start = self.current_page * per_page;
        let page_end = (page_start + per_page).min(self.items.len());

        let mut best_folder: Option<(String, Point2, f64)> = None;
        let mut best_app: Option<(String, usize, Point2, f64)> = None;
        let mut nearest: Option<(usize, f64)> = None;

        for (idx, item) in self
            .items
            .iter()
            .enumerate()
            .take(page_end)
            .skip(page_start)
        {
            let (slot_pos, edit_zoom) =
                self.current_page_slot_transform(idx - page_start, &metrics, &chrome);
            let r = metrics.bubble_radius * edit_zoom;
            let dist = dragged_center.dist(slot_pos);

            if nearest.is_none_or(|(_, prev_d)| dist < prev_d) {
                nearest = Some((idx, dist));
            }
            if !dragged_is_app || item.id() == drag_id {
                continue;
            }

            let is_locked = self.merge_target_id.as_deref() == Some(item.id());
            if Self::is_accepting_folder(item) {
                let cap_r = r * if is_locked { 1.46 } else { 1.26 };
                if dist <= cap_r && best_folder.as_ref().is_none_or(|(_, _, d)| dist < *d) {
                    best_folder = Some((item.id().to_owned(), slot_pos, dist));
                }
            } else if item.as_app().is_some() {
                let cap_r = r * if is_locked { 0.86 } else { 0.68 };
                if dist <= cap_r && best_app.as_ref().is_none_or(|(_, _, _, d)| dist < *d) {
                    best_app = Some((item.id().to_owned(), idx, slot_pos, dist));
                }
            }
        }

        // 1. Existing non-full folders catch immediately with forgiving hysteresis
        if let Some((target_id, target_pos, _)) = best_folder {
            if self.merge_target_id.as_deref() != Some(target_id.as_str()) {
                self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
            }
            self.merge_target_id = Some(target_id);
            self.merge_preview_center = target_pos;
            self.pending_app_merge_id = None;
            self.pending_app_merge_elapsed = 0.0;
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        }

        // 2. Plain apps require brief centered dwell before locking into new-folder creation
        if let Some((target_id, target_idx, target_pos, _)) = best_app {
            self.merge_preview_center = target_pos;
            if self.merge_target_id.as_deref() == Some(target_id.as_str()) {
                self.pending_app_merge_id = None;
                self.pending_app_merge_elapsed = 0.0;
                self.pending_reorder_idx = None;
                self.pending_reorder_elapsed = 0.0;
                return;
            }
            self.merge_target_id = None;
            if self.pending_app_merge_id.as_deref() != Some(target_id.as_str()) {
                self.pending_app_merge_id = Some(target_id);
                self.pending_app_merge_elapsed = 0.0;
            }
            // Release before dwell completes cleanly swaps into this slot (visual honesty)
            self.pending_reorder_idx = (target_idx != current_idx).then_some(target_idx);
            self.pending_reorder_elapsed = 0.0;
            return;
        }

        // 3. Gap / corridor outside merge zones: clear merge lock & evaluate reorder
        self.merge_target_id = None;
        self.pending_app_merge_id = None;
        self.pending_app_merge_elapsed = 0.0;

        let Some((target_idx, _)) = nearest else {
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        };
        if target_idx == current_idx {
            self.pending_reorder_idx = None;
            self.pending_reorder_elapsed = 0.0;
            return;
        }

        if !dragged_is_app {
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
        if self.launch_state.is_some() || self.is_dismissing || self.is_searching() {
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
            self.reset_drag_intent();
            self.last_drag_center = Some(self.dragged_bubble_center(start_point));
            self.last_drag_time = self.elapsed_time;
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
        if let Some(prev) = self.last_drag_center {
            let dt = (self.elapsed_time - self.last_drag_time).clamp(1.0 / 120.0, 0.05);
            let vx = ((dragged_center.x - prev.x) / dt).clamp(-1200.0, 1200.0);
            let vy = ((dragged_center.y - prev.y) / dt).clamp(-1200.0, 1200.0);
            self.drag_vel[0] = self.drag_vel[0] * 0.45 + vx * 0.55;
            self.drag_vel[1] = self.drag_vel[1] * 0.45 + vy * 0.55;
        }
        self.last_drag_center = Some(dragged_center);
        self.last_drag_time = self.elapsed_time;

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

        self.evaluate_home_drag_target(&drag_id, dragged_center, viewport, settings);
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
        let dragged_center = self.dragged_bubble_center(point);
        let skip_folder_reorder = was_pending_reorder.is_some_and(|idx| {
            let m = VitaGridMetrics::new(viewport, settings);
            let c = EditChromeMetrics::new(viewport, &m);
            self.is_approaching_accepting_folder(idx, dragged_center, &m, &c)
        });
        self.reset_drag_intent();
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
            if !skip_folder_reorder
                && let Some(target_idx) = was_pending_reorder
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
            if self.is_searching() {
                if let Some((hit_id, hit_center)) =
                    self.hit_test_search_bubble(point, viewport, settings)
                    && hit_id == pressed
                {
                    let metrics = VitaGridMetrics::new(viewport, settings);
                    self.trigger_launch_by_id(&hit_id, hit_center, metrics.bubble_radius, settings);
                }
                return;
            }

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

    pub fn move_keyboard_focus(&mut self, dir: FocusDir, viewport: Size2, settings: &VitaSettings) {
        if self.launch_state.is_some() || self.is_dismissing {
            return;
        }

        if self.is_searching() {
            let metrics = VitaGridMetrics::new(viewport, settings);
            let vis_len = self.search.visible_matches().len();
            if vis_len == 0 {
                return;
            }
            let sm = SearchViewMetrics::new(viewport, &metrics);
            let next = match self.search.focused_idx {
                None => 0,
                Some(cur) => sm.neighbor_in_direction(cur, dir, vis_len, &metrics),
            };
            self.search.focused_idx = Some(next);
            self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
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

        if self.is_searching() {
            let len = self.search.visible_matches().len();
            if len == 0 {
                return;
            }
            let next = match self.search.focused_idx {
                None => 0,
                Some(cur) if reverse => (cur + len - 1) % len,
                Some(cur) => (cur + 1) % len,
            };
            self.search.focused_idx = Some(next);
            self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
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

        if self.is_searching() {
            let metrics = VitaGridMetrics::new(viewport, settings);
            let visible = self.search.visible_matches();
            let idx = self.search.focused_idx.unwrap_or(0);
            let Some(m) = visible.get(idx) else {
                return false;
            };
            let app_id = m.app.id.clone();
            let sm = SearchViewMetrics::new(viewport, &metrics);
            let center = self
                .bodies
                .get(&app_id)
                .filter(|b| b.initialized)
                .map_or_else(
                    || sm.slot_position(idx, visible.len(), &metrics).2,
                    |b| Point2::new(b.pos[0], b.pos[1]),
                );
            self.trigger_launch_by_id(&app_id, center, metrics.bubble_radius, settings);
            return true;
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
                let center = self.bodies.get(&id).filter(|b| b.initialized).map_or_else(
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
        let Some(app) = self
            .items
            .get(app_index)
            .and_then(GridItem::as_app)
            .cloned()
        else {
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
    pub fn hit_test_search_bubble(
        &self,
        point: Point2,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Option<(String, Point2)> {
        if !self.is_searching() {
            return None;
        }
        let metrics = VitaGridMetrics::new(viewport, settings);
        let sm = SearchViewMetrics::new(viewport, &metrics);
        let visible = self.search.visible_matches();
        let hit_r = metrics.bubble_radius * 1.14;
        let hit_r_sq = hit_r * hit_r;
        for (slot, m) in visible.iter().enumerate() {
            let center = self
                .bodies
                .get(&m.app.id)
                .filter(|b| b.initialized)
                .map_or_else(
                    || sm.slot_position(slot, visible.len(), &metrics).2,
                    |b| Point2::new(b.pos[0], b.pos[1]),
                );
            if point.dist_sq(center) <= hit_r_sq {
                return Some((m.app.id.clone(), center));
            }
        }
        None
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

        for idx in self.nearby_items(&metrics) {
            let item = &self.items[idx];
            let page_delta = (idx / metrics.grid.items_per_page()) as f64 - self.scroll_offset;
            if page_delta.abs() > 1.2 {
                continue;
            }
            let center = if let Some(body) = self.bodies.get(item.id()).filter(|b| b.initialized) {
                if body.enter_alpha <= 0.05 {
                    continue;
                }
                Point2::new(body.pos[0], body.pos[1])
            } else {
                chrome
                    .home_slot_transform(
                        metrics.geometry(idx).position,
                        page_delta,
                        &metrics,
                        edit_a,
                    )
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
                search_terms: Vec::new(),
                aumid: None,
                mtime_ns: 1,
            })
            .collect()
    }

    #[test]
    fn labels_stay_still_through_idle_float_but_follow_page_motion_and_drag() {
        let settings = VitaSettings::default();
        let vp = Size2::new(2560.0, 1440.0);
        let grid = VitaGridMetrics::new(vp, &settings);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(30));
        engine.snap_to_steady_state(0, vp, &settings);
        let center = grid.geometry(0).position;
        let rest = Point2::new(center.x, center.y + grid.bubble_radius);
        let mut drift: f64 = 0.0;
        for _ in 0..600 {
            engine.step(1.0 / 60.0, vp, &settings);
            let frame = engine.build_frame_render_state(vp, &settings);
            let bubble = &frame.home_app_bubbles[0];
            drift = drift.max(bubble.screen_center.dist(center));
            assert!(bubble.label_anchor.dist(rest) < 1e-6);
        }
        assert!(drift > 1.0);

        engine.step_page(1, vp, &settings);
        for _ in 0..5 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        let assert_follows = |engine: &VitaPhysicsEngine| {
            let frame = engine.build_frame_render_state(vp, &settings);
            let bubble = frame.home_app_bubbles.iter().find(|b| b.global_index == 0).unwrap();
            let bottom = bubble.screen_center.y + bubble.radius * f64::from(bubble.scale * bubble.squash_y);
            assert!(bubble.screen_center.dist(center) > 10.0);
            assert!(bubble.label_anchor.dist(Point2::new(bubble.screen_center.x, bottom)) < 1e-6);
        };
        assert_follows(&engine);
        engine.snap_to_steady_state(0, vp, &settings);
        assert!(engine.begin_touch_drag_lift("app.0", center, vp, &settings));
        engine.handle_drag_move(Point2::new(center.x + 120.0, center.y), center, vp, &settings);
        for _ in 0..5 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        assert_follows(&engine);
    }

    #[test]
    fn page_culling_keeps_fractional_scroll_neighbors_and_distant_launches() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1280.0, 720.0);
        let metrics = VitaGridMetrics::new(vp, &settings);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(137));
        for offset in [-0.3, 0.0, 1.49, 1.5, 2.6, 4.4, 5.7, 6.2] {
            engine.scroll_offset = offset;
            let range = engine.nearby_items(&metrics);
            for i in 0..engine.items.len() {
                if (metrics.geometry(i).page as f64 - offset).abs() <= 1.4 {
                    assert!(range.contains(&i));
                }
            }
        }
        let phase = LaunchAnimationPhase::FlyOut {
            elapsed: 0.1,
            duration: 0.28,
        };
        engine.force_launch_preview(136, phase, 1.0, vp, &settings);
        let frame = engine.build_render_states(vp, &settings);
        assert!(
            frame
                .iter()
                .any(|b| b.is_launching && b.global_index == 136 && b.page == 6)
        );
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

        let frame = engine.build_frame_render_state(vp, &settings);
        let lifted = frame.home_app_bubbles.last().expect("lifted bubble");
        assert!(lifted.is_dragging);
        assert_eq!((lifted.app_id, lifted.name), ("app.0", "App 0"));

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

        // Deliberate brief hold over another plain app locks new-folder creation
        assert!(engine.handle_mouse_down(b0, vp, &settings));
        engine.handle_drag_move(b1, b0, vp, &settings);
        assert!(engine.merge_target_id.is_none());
        for _ in 0..45 {
            engine.step(1.0 / 120.0, vp, &settings);
        }
        assert_eq!(engine.merge_target_id.as_deref(), Some("app.1"));

        engine.handle_release(b1, false, vp, &settings);
        assert_eq!(engine.items.len(), 11);
        let folder = engine.items[0]
            .as_folder()
            .expect("folder created at slot 0");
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
        assert!(
            engine
                .merge_app_into_target("app.10", &fid, vp, &settings)
                .is_none()
        );
    }

    #[test]
    fn approaching_folder_never_swaps_and_catches_app_in_normal_and_edit_mode() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(10));
        engine.snap_to_steady_state(0, vp, &settings);

        let fid = engine
            .create_folder_from_app("app.1", false, vp, &settings)
            .expect("folder at slot 1");
        let metrics = VitaGridMetrics::new(vp, &settings);
        let b0 = metrics.geometry(0).position;
        let b1 = metrics.geometry(1).position;

        // Slowly drag app.0 across the midpoint toward folder at slot 1 over 0.45s:
        // folder must stay at slot 1 and catch app.0 inside its forgiving radius!
        assert!(engine.handle_mouse_down(b0, vp, &settings));
        for step_i in 1..=54 {
            let t = f64::from(step_i) / 54.0;
            let pos = Point2::new(b0.x + (b1.x - b0.x) * t, b0.y);
            engine.handle_drag_move(pos, b0, vp, &settings);
            engine.step(1.0 / 120.0, vp, &settings);
            assert_eq!(engine.items[1].id(), fid, "folder must not swap away");
        }
        assert_eq!(engine.merge_target_id.as_deref(), Some(fid.as_str()));
        engine.handle_release(b1, false, vp, &settings);
        assert_eq!(engine.find_folder(&fid).expect("folder").apps.len(), 2);

        // In Edit Mode, zoomed page-card coordinates must align so dropping into the folder works identically
        engine.snap_edit_mode_steady(true, vp, &settings);
        let chrome = EditChromeMetrics::new(vp, &metrics);
        let (slot0_edit, _) = engine.current_page_slot_transform(0, &metrics, &chrome);
        let (slot1_edit, _) = engine.current_page_slot_transform(1, &metrics, &chrome);
        // Folder is now at slot 0 after app.0 merged into it; drag app at slot 1 into it
        assert_eq!(engine.items[0].id(), fid);
        assert!(engine.handle_mouse_down(slot1_edit, vp, &settings));
        engine.handle_drag_move(slot0_edit, slot1_edit, vp, &settings);
        assert_eq!(engine.merge_target_id.as_deref(), Some(fid.as_str()));
        engine.handle_release(slot0_edit, false, vp, &settings);
        assert_eq!(engine.find_folder(&fid).expect("folder").apps.len(), 3);
    }

    #[test]
    fn quick_drag_onto_plain_app_reorders_and_gap_past_folder_reorders() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(8));
        engine.snap_to_steady_state(0, vp, &settings);

        let metrics = VitaGridMetrics::new(vp, &settings);
        let b0 = metrics.geometry(0).position;
        let b1 = metrics.geometry(1).position;
        let b2 = metrics.geometry(2).position;

        // Quick drag & release onto another plain app (< 0.24s) reorders cleanly instead of creating a folder
        assert!(engine.handle_mouse_down(b0, vp, &settings));
        engine.handle_drag_move(b1, b0, vp, &settings);
        engine.step(1.0 / 60.0, vp, &settings);
        assert!(engine.merge_target_id.is_none());
        engine.handle_release(b1, false, vp, &settings);
        assert_eq!(engine.items.len(), 8);
        assert_eq!(engine.items[1].id(), "app.0");

        // Parking in the gap beside/past a folder (outside capture radius) reorders past it cleanly
        let fid = engine
            .create_folder_from_app("app.0", false, vp, &settings)
            .expect("folder at slot 1");
        engine.snap_to_steady_state(0, vp, &settings);
        let start = metrics.geometry(0).position;
        let gap_after_folder = Point2::new(f64::midpoint(b1.x, b2.x), b1.y);
        assert!(engine.handle_mouse_down(start, vp, &settings));
        engine.handle_drag_move(gap_after_folder, start, vp, &settings);
        for _ in 0..60 {
            engine.step(1.0 / 120.0, vp, &settings);
        }
        engine.handle_release(gap_after_folder, false, vp, &settings);
        assert_eq!(engine.find_folder(&fid).expect("folder").apps.len(), 1);
        assert_eq!(engine.items[0].id(), fid);
        assert_eq!(engine.items[1].id(), "app.1");
    }

    #[test]
    fn hidden_apps_stay_out_of_home_and_folders_until_restored() {
        let mut settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(3));
        let folder = engine
            .create_folder_from_app("app.0", false, vp, &settings)
            .unwrap();
        let scanned = engine.items.clone();
        for (id, parent) in [("app.0", Some(folder.clone())), ("app.1", None)] {
            engine.open_context_menu_for_target(id, parent, Point2::new(200.0, 200.0));
            let menu = engine.context_menu.take().unwrap();
            assert!(menu.actions.contains(&ContextMenuAction::HideApp));
            engine.execute_context_menu_action(menu, ContextMenuAction::HideApp, vp, &settings);
            for event in engine.drain_events() {
                if let EngineEvent::HideApp { id, name } = event {
                    settings.hidden_apps.insert(id, name);
                }
            }
        }
        let saved = serde_json::to_string(&settings).unwrap();
        settings = serde_json::from_str(&saved).unwrap();
        engine.apply_library(scanned.clone(), &settings);
        assert_eq!(engine.items.len(), 1);
        assert_eq!(engine.items[0].id(), "app.2");
        settings.hidden_apps.remove("app.0");
        engine.apply_library(scanned, &settings);
        assert_eq!(engine.find_folder(&folder).unwrap().apps[0].id, "app.0");
        assert!(engine.find_app_anywhere("app.1").is_none());
    }

    #[test]
    fn context_menu_move_to_folder_moves_home_and_folder_apps() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(sample_apps(6));
        engine.snap_to_steady_state(0, vp, &settings);

        let f1 = engine
            .create_folder_from_app("app.0", false, vp, &settings)
            .expect("folder 1");
        let f2 = engine
            .create_folder_from_app("app.1", false, vp, &settings)
            .expect("folder 2");

        // Open menu for home app -> MoveToFolderMenu -> pick f1
        engine.open_context_menu_for_target("app.2", None, Point2::new(200.0, 200.0));
        let menu = engine.context_menu.clone().expect("root menu");
        assert!(menu.actions.contains(&ContextMenuAction::MoveToFolderMenu));
        engine.execute_context_menu_action(
            menu,
            ContextMenuAction::MoveToFolderMenu,
            vp,
            &settings,
        );
        let sub = engine.context_menu.clone().expect("folder picker menu");
        let pick_f1 = sub
            .actions
            .iter()
            .find(|a| matches!(a, ContextMenuAction::MoveToFolder { folder_id, .. } if folder_id == &f1))
            .cloned()
            .expect("f1 entry");
        engine.execute_context_menu_action(sub, pick_f1, vp, &settings);
        assert_eq!(engine.find_folder(&f1).expect("f1").apps.len(), 2);

        // Move app.2 directly from f1 -> f2 via menu
        engine.open_context_menu_for_target("app.2", Some(f1.clone()), Point2::new(200.0, 200.0));
        let in_f1_menu = engine.context_menu.clone().expect("in-folder menu");
        engine.execute_context_menu_action(
            in_f1_menu,
            ContextMenuAction::MoveToFolderMenu,
            vp,
            &settings,
        );
        let sub2 = engine.context_menu.clone().expect("folder picker 2");
        assert!(!sub2.actions.iter().any(
            |a| matches!(a, ContextMenuAction::MoveToFolder { folder_id, .. } if folder_id == &f1)
        ));
        let pick_f2 = sub2
            .actions
            .iter()
            .find(|a| matches!(a, ContextMenuAction::MoveToFolder { folder_id, .. } if folder_id == &f2))
            .cloned()
            .expect("f2 entry");
        engine.execute_context_menu_action(sub2, pick_f2, vp, &settings);
        assert_eq!(engine.find_folder(&f1).expect("f1").apps.len(), 1);
        assert_eq!(engine.find_folder(&f2).expect("f2").apps.len(), 2);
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

    #[test]
    fn fuzzy_search_triggers_only_on_home_grid_and_launches_folder_apps() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1280.0, 720.0);
        let mut engine = VitaPhysicsEngine::new();
        let mut apps = sample_apps(30);
        apps[0].name = "Safari".to_owned();
        apps[1].name = "Affinity Photo".to_owned();
        apps[2].name = "Affinity Designer".to_owned();
        engine.set_grid_items(vec![
            GridItem::App(apps[0].clone()),
            GridItem::Folder(FolderEntry {
                id: "folder.1".to_owned(),
                name: "Design Suite".to_owned(),
                apps: vec![apps[1].clone(), apps[2].clone()],
            }),
        ]);
        engine.snap_to_steady_state(0, vp, &settings);

        // Ignored inside Edit Mode and inside an open folder
        engine.set_edit_mode(true);
        assert!(!engine.handle_search_key(SearchKey::Char('a'), vp, &settings));
        engine.set_edit_mode(false);
        assert!(engine.open_folder_by_id("folder.1", vp, &settings));
        assert!(!engine.handle_search_key(SearchKey::Char('a'), vp, &settings));
        engine.open_folder = None;

        // Normal home grid: typing enters search, flattens folder apps, and auto-focuses match #1
        for ch in "afp".chars() {
            assert!(engine.handle_search_key(SearchKey::Char(ch), vp, &settings));
        }
        assert!(engine.is_searching());
        assert_eq!(engine.search.matches.len(), 1);
        assert_eq!(engine.search.matches[0].app.id, apps[1].id);
        assert_eq!(engine.search.focused_idx, Some(0));

        // Backspace to empty exits cleanly without dismissing AppArea and flushes deferred rescans
        let mut rescanned = apps.clone();
        rescanned.push(AppEntry {
            id: "app.new".to_owned(),
            name: "Zed".to_owned(),
            exec_path: "/mock/zed".to_owned(),
            icon_hint: None,
            exec_args: Vec::new(),
            is_terminal: false,
            search_terms: Vec::new(),
            aumid: None,
            mtime_ns: 2,
        });
        engine.queue_or_apply_apps(rescanned);
        assert_eq!(engine.items.len(), 2); // deferred while searching
        for _ in 0..3 {
            assert!(engine.handle_search_key(SearchKey::Backspace, vp, &settings));
        }
        assert!(!engine.is_searching());
        assert!(!engine.is_dismissing);
        for _ in 0..40 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        assert_eq!(engine.search.matches.len(), 0);
        assert_eq!(engine.items.len(), 31); // deferred rescan committed cleanly after fade-out

        // Typing again + Enter launches the auto-focused folder app directly
        engine.set_grid_items(vec![
            GridItem::App(apps[0].clone()),
            GridItem::Folder(FolderEntry {
                id: "folder.1".to_owned(),
                name: "Design Suite".to_owned(),
                apps: vec![apps[1].clone(), apps[2].clone()],
            }),
        ]);
        for ch in "des".chars() {
            assert!(engine.handle_search_key(SearchKey::Char(ch), vp, &settings));
        }
        assert!(engine.activate_focused_bubble(vp, &settings));
        assert_eq!(
            engine.launch_state.as_ref().map(|l| l.app_id.as_str()),
            Some(apps[2].id.as_str())
        );
    }
}
