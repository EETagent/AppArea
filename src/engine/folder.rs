use crate::engine::layout::{Point2, Rect2};
use crate::engine::physics::BubbleRenderState;

pub const MAX_FOLDER_NAME_CHARS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuAction {
    CreateFolder,
    OpenFolder,
    RenameFolder,
    DeleteFolder,
    RemoveFromFolder,
    LaunchApp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuState {
    pub target_id: String,
    pub in_folder_id: Option<String>,
    pub anchor_badge: Point2,
    pub actions: Vec<ContextMenuAction>,
    pub hovered_row: Option<usize>,
}

/// Keystrokes routed directly into the opened folder's glossy title pill while renaming inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleEditKey {
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    ClearAll,
    Confirm,
    Cancel,
}

#[derive(Debug, Clone)]
pub struct OpenFolderState {
    pub folder_id: String,
    pub origin_center: Point2,
    pub origin_radius: f64,
    pub progress: f64,
    pub progress_vel: f64,
    pub is_closing: bool,
    pub is_editing_title: bool,
    pub title_draft: String,
    pub title_before_edit: String,
    pub caret_char_idx: usize,
    pub caret_blink_elapsed: f64,
    pub title_hovered: bool,
    pub focused_member_idx: Option<usize>,
}

impl OpenFolderState {
    #[must_use]
    pub fn opening(folder_id: String, origin_center: Point2, origin_radius: f64) -> Self {
        Self {
            folder_id,
            origin_center,
            origin_radius,
            progress: 0.0,
            progress_vel: 3.6,
            is_closing: false,
            is_editing_title: false,
            title_draft: String::new(),
            title_before_edit: String::new(),
            caret_char_idx: 0,
            caret_blink_elapsed: 0.0,
            title_hovered: false,
            focused_member_idx: None,
        }
    }

    #[must_use]
    pub fn snapped_open(folder_id: String, origin_center: Point2, origin_radius: f64) -> Self {
        Self {
            folder_id,
            origin_center,
            origin_radius,
            progress: 1.0,
            progress_vel: 0.0,
            is_closing: false,
            is_editing_title: false,
            title_draft: String::new(),
            title_before_edit: String::new(),
            caret_char_idx: 0,
            caret_blink_elapsed: 0.0,
            title_hovered: false,
            focused_member_idx: None,
        }
    }

    pub fn begin_title_edit(&mut self, current_name: &str) {
        self.is_editing_title = true;
        current_name.clone_into(&mut self.title_draft);
        current_name.clone_into(&mut self.title_before_edit);
        self.caret_char_idx = current_name.chars().count();
        self.caret_blink_elapsed = 0.0;
    }

    pub fn insert_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        let len = self.title_draft.chars().count();
        if len >= MAX_FOLDER_NAME_CHARS {
            return;
        }
        let byte_idx = char_to_byte_index(&self.title_draft, self.caret_char_idx);
        self.title_draft.insert(byte_idx, ch);
        self.caret_char_idx = (self.caret_char_idx + 1).min(len + 1);
        self.caret_blink_elapsed = 0.0;
    }

    pub fn backspace(&mut self) {
        if self.caret_char_idx == 0 {
            return;
        }
        let target = self.caret_char_idx - 1;
        let start = char_to_byte_index(&self.title_draft, target);
        let end = char_to_byte_index(&self.title_draft, self.caret_char_idx);
        self.title_draft.replace_range(start..end, "");
        self.caret_char_idx = target;
        self.caret_blink_elapsed = 0.0;
    }

    pub fn delete_forward(&mut self) {
        let len = self.title_draft.chars().count();
        if self.caret_char_idx >= len {
            return;
        }
        let start = char_to_byte_index(&self.title_draft, self.caret_char_idx);
        let end = char_to_byte_index(&self.title_draft, self.caret_char_idx + 1);
        self.title_draft.replace_range(start..end, "");
        self.caret_blink_elapsed = 0.0;
    }

    pub fn move_left(&mut self) {
        self.caret_char_idx = self.caret_char_idx.saturating_sub(1);
        self.caret_blink_elapsed = 0.0;
    }

    pub fn move_right(&mut self) {
        let len = self.title_draft.chars().count();
        self.caret_char_idx = (self.caret_char_idx + 1).min(len);
        self.caret_blink_elapsed = 0.0;
    }

    pub fn move_home(&mut self) {
        self.caret_char_idx = 0;
        self.caret_blink_elapsed = 0.0;
    }

    pub fn move_end(&mut self) {
        self.caret_char_idx = self.title_draft.chars().count();
        self.caret_blink_elapsed = 0.0;
    }

    pub fn clear_all(&mut self) {
        self.title_draft.clear();
        self.caret_char_idx = 0;
        self.caret_blink_elapsed = 0.0;
    }

    #[must_use]
    pub fn caret_visible(&self) -> bool {
        self.is_editing_title && ((self.caret_blink_elapsed * 2.0) as u64).is_multiple_of(2)
    }
}

fn char_to_byte_index(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(byte_idx, _)| byte_idx)
}

#[derive(Debug, Clone)]
pub struct FolderBubbleRenderState {
    pub folder_id: String,
    pub name: String,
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
    pub is_dragging: bool,
    pub is_focused: bool,
    pub merge_highlight: f32,
    pub mini_app_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct OpenFolderRenderState {
    pub folder_id: String,
    pub title_display: String,
    pub sphere_center: Point2,
    pub sphere_radius: f64,
    pub progress: f32,
    pub title_pill: Rect2,
    pub title_font_size: f64,
    pub title_hovered: bool,
    pub is_editing_title: bool,
    pub caret_char_idx: usize,
    pub caret_visible: bool,
    pub members: Vec<BubbleRenderState>,
    pub member_names: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct FrameRenderSnapshot {
    pub home_app_bubbles: Vec<BubbleRenderState>,
    pub home_app_names: Vec<(String, String)>,
    pub home_folder_bubbles: Vec<FolderBubbleRenderState>,
    pub open_folder: Option<OpenFolderRenderState>,
    pub merge_preview: Option<(Point2, f64, f32)>,
    pub edit_mode_alpha: f32,
    pub back_button_alpha: f32,
    pub back_btn_hovered: bool,
    pub theme_btn_hovered: bool,
    pub new_folder_btn_hovered: bool,
    pub hovered_ellipsis_id: Option<String>,
    pub context_menu: Option<ContextMenuState>,
}
