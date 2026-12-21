use crate::config::settings::{GridPattern, GridSpec, VitaSettings};

/// Pure logical-point 2D position (top-left origin, independent of physical DPI scale).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[must_use]
    pub fn dist(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    #[must_use]
    pub fn dist_sq(self, other: Self) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        dx * dx + dy * dy
    }
}

/// Pure logical-point viewport dimensions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size2 {
    pub width: f64,
    pub height: f64,
}

impl Size2 {
    #[must_use]
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Pure logical-point axis-aligned rectangle (top-left origin).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect2 {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect2 {
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub fn from_center(center: Point2, width: f64, height: f64) -> Self {
        Self {
            x: center.x - width * 0.5,
            y: center.y - height * 0.5,
            width,
            height,
        }
    }

    #[must_use]
    pub fn center(self) -> Point2 {
        Point2::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    #[must_use]
    pub fn contains(self, p: Point2) -> bool {
        p.x >= self.x && p.x <= self.x + self.width && p.y >= self.y && p.y <= self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BubbleSlotGeometry {
    pub index: usize,
    pub page: usize,
    pub slot_in_page: usize,
    pub row: usize,
    pub column: usize,
    pub position: Point2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VitaGridMetrics {
    pub viewport_size: Size2,
    pub pattern: GridPattern,
    pub grid: GridSpec,
    pub bubble_diameter: f64,
    pub bubble_radius: f64,
    pub col_pitch: f64,
    pub row_pitch: f64,
    pub center_x: f64,
    pub center_y: f64,
    pub page_height: f64,
    pub label_font_size: f64,
    pub label_gap: f64,
    pub dot_origin_x: f64,
    pub dot_spacing: f64,
    pub dot_radius: f64,
}

impl VitaGridMetrics {
    #[must_use]
    pub fn new(viewport_size: Size2, settings: &VitaSettings) -> Self {
        let grid = settings.grid_spec();
        let pattern = grid.pattern;
        let w = viewport_size.width.max(320.0);
        let h = viewport_size.height.max(240.0);
        let row_counts = grid.row_counts();
        let num_rows = row_counts.len();
        let max_cols = grid.max_columns();

        let pattern_scale = match pattern {
            GridPattern::Vita22 => 1.00,
            GridPattern::VitaClassic10 => 1.32,
            GridPattern::Dense27 => 0.90,
            GridPattern::Custom => {
                let row_scale = (5.0 / num_rows.max(1) as f64).powf(0.55);
                let col_scale = (5.0 / max_cols.max(1) as f64).powf(0.55);
                row_scale.min(col_scale).clamp(0.58, 1.45)
            }
        };

        let ideal_row_pitch = if num_rows > 1 {
            (h * 0.702) / (num_rows - 1) as f64
        } else {
            0.0
        };
        let row_pitch = ideal_row_pitch * settings.vertical_spread;

        let max_usable_width = w * 0.80;
        let max_col_pitch = if max_cols > 1 {
            max_usable_width / (max_cols - 1) as f64
        } else {
            w * 0.40
        };

        let mut base_diam = (h * 0.109).min(w * 0.089) * pattern_scale * settings.bubble_size_scale;
        if pattern == GridPattern::Custom {
            let safe_v = if num_rows > 1 {
                row_pitch * 0.66
            } else {
                h * 0.28
            };
            let safe_h = max_col_pitch * settings.horizontal_spread * 0.74;
            base_diam = base_diam.min(safe_v).min(safe_h);
        }
        let bubble_diameter = base_diam.max(36.0);
        let bubble_radius = bubble_diameter * 0.5;

        let ideal_col_pitch = bubble_diameter * 2.78;
        let clamped_col_pitch = if max_cols > 1 {
            ideal_col_pitch.min(max_col_pitch)
        } else {
            0.0
        };
        let col_pitch = clamped_col_pitch * settings.horizontal_spread;

        let center_x = w * 0.5;
        let center_y = h * (0.482 + settings.vertical_offset);
        let page_height = h;

        let height_scale = (h / 1080.0).clamp(0.72, 1.35);
        let label_font_size = settings.label_font_size * height_scale;
        let label_gap = settings.label_gap * height_scale;

        let dot_origin_x = (w * 0.0155).max(24.0);
        let dot_spacing = (h * 0.025).max(20.0);
        let dot_radius = (h * 0.0046).max(4.2);

        Self {
            viewport_size: Size2::new(w, h),
            pattern,
            grid,
            bubble_diameter,
            bubble_radius,
            col_pitch,
            row_pitch,
            center_x,
            center_y,
            page_height,
            label_font_size,
            label_gap,
            dot_origin_x,
            dot_spacing,
            dot_radius,
        }
    }

    #[must_use]
    pub fn page_pitch(&self) -> f64 {
        self.page_height * 1.02
    }

    #[must_use]
    pub fn page_count(&self, item_count: usize) -> usize {
        if item_count == 0 {
            return 1;
        }
        let per_page = self.grid.items_per_page().max(1);
        item_count.div_ceil(per_page)
    }

    #[must_use]
    pub fn slot_position(&self, slot_in_page: usize) -> (usize, usize, Point2) {
        let row_counts = self.grid.row_counts();
        let mut remaining = slot_in_page;
        let mut target_row = 0;
        let mut target_col = 0;

        for (r, &count) in row_counts.iter().enumerate() {
            if remaining < count {
                target_row = r;
                target_col = remaining;
                break;
            }
            remaining -= count;
            target_row = r;
            target_col = count.saturating_sub(1);
        }

        let count_in_row = row_counts[target_row];
        let num_rows = row_counts.len();
        let x_offset = (target_col as f64 - (count_in_row - 1) as f64 * 0.5) * self.col_pitch;
        let y_offset = (target_row as f64 - (num_rows - 1) as f64 * 0.5) * self.row_pitch;
        (
            target_row,
            target_col,
            Point2::new(self.center_x + x_offset, self.center_y + y_offset),
        )
    }

    #[must_use]
    pub fn geometry(&self, global_index: usize) -> BubbleSlotGeometry {
        let per_page = self.grid.items_per_page().max(1);
        let page = global_index / per_page;
        let slot = global_index % per_page;
        let (row, column, position) = self.slot_position(slot);
        BubbleSlotGeometry {
            index: global_index,
            page,
            slot_in_page: slot,
            row,
            column,
            position,
        }
    }

    #[must_use]
    pub fn dot_center(&self, page_index: usize, total_pages: usize) -> Point2 {
        let y = self.center_y
            + (page_index as f64 - (total_pages.saturating_sub(1)) as f64 * 0.5) * self.dot_spacing;
        Point2::new(self.dot_origin_x, y)
    }

    #[must_use]
    pub fn nearest_index(
        &self,
        screen_point: Point2,
        page: usize,
        total_items: usize,
    ) -> Option<usize> {
        if total_items == 0 {
            return None;
        }
        let per_page = self.grid.items_per_page().max(1);
        let page_start = page * per_page;
        if page_start >= total_items {
            return Some(total_items - 1);
        }
        let page_end = (page_start + per_page).min(total_items);

        let mut best_index = page_start;
        let mut best_dist_sq = f64::MAX;

        for idx in page_start..page_end {
            let slot = idx - page_start;
            let (_, _, pos) = self.slot_position(slot);
            let dist_sq = screen_point.dist_sq(pos);
            if dist_sq < best_dist_sq {
                best_dist_sq = dist_sq;
                best_index = idx;
            }
        }
        Some(best_index)
    }

    #[must_use]
    pub fn hit_test_dot(&self, point: Point2, total_pages: usize) -> Option<usize> {
        if total_pages <= 1 {
            return None;
        }
        let hit_radius = (self.dot_spacing * 0.48).max(14.0);
        let hit_radius_sq = hit_radius * hit_radius;
        for p in 0..total_pages {
            let center = self.dot_center(p, total_pages);
            if point.dist_sq(center) <= hit_radius_sq {
                return Some(p);
            }
        }
        None
    }

    /// Spatial honeycomb neighbor selection for arrow-key keyboard navigation.
    #[must_use]
    pub fn neighbor_in_direction(
        &self,
        current_index: usize,
        dir: FocusDir,
        total_items: usize,
    ) -> usize {
        if total_items == 0 {
            return 0;
        }
        let current = current_index.min(total_items - 1);
        let cur_geom = self.geometry(current);
        let per_page = self.grid.items_per_page();

        match dir {
            FocusDir::Left => current.saturating_sub(1),
            FocusDir::Right => (current + 1).min(total_items - 1),
            FocusDir::Up | FocusDir::Down => {
                let row_counts = self.grid.row_counts();
                let num_rows = row_counts.len();
                let cur_x = cur_geom.position.x;

                let (target_page, target_row) = match dir {
                    FocusDir::Up => {
                        if cur_geom.row > 0 {
                            (cur_geom.page, cur_geom.row - 1)
                        } else if cur_geom.page > 0 {
                            (cur_geom.page - 1, num_rows - 1)
                        } else {
                            return current;
                        }
                    }
                    FocusDir::Down => {
                        if cur_geom.row + 1 < num_rows {
                            (cur_geom.page, cur_geom.row + 1)
                        } else if (cur_geom.page + 1) * per_page < total_items {
                            (cur_geom.page + 1, 0)
                        } else {
                            return current;
                        }
                    }
                    _ => return current,
                };

                let row_start_slot: usize = row_counts.iter().take(target_row).sum();
                let row_len = row_counts[target_row];
                let page_base = target_page * per_page;

                let mut best = current;
                let mut best_dx = f64::MAX;
                for col in 0..row_len {
                    let idx = page_base + row_start_slot + col;
                    if idx >= total_items {
                        break;
                    }
                    let (_, _, pos) = self.slot_position(row_start_slot + col);
                    let dx = (pos.x - cur_x).abs();
                    if dx < best_dx {
                        best_dx = dx;
                        best = idx;
                    }
                }
                best
            }
        }
    }
}

/// Exact PS Vita 3-4-3 normalized mini-bubble offsets inside a closed folder sphere (`+Y` up in shader,
/// converted to screen `+Y` down via `mini_slot_screen_offset`).
pub const FOLDER_ROW_COUNTS: [usize; 3] = [3, 4, 3];

/// Exact PS Vita opened-folder giant translucent crystal sphere + 3-4-3 honeycomb geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FolderViewMetrics {
    pub viewport_size: Size2,
    pub sphere_center: Point2,
    pub sphere_radius: f64,
    pub title_pill: Rect2,
    pub title_font_size: f64,
    pub bubble_diameter: f64,
    pub bubble_radius: f64,
    pub col_pitch: f64,
    pub row_pitch: f64,
    pub grid_center_y: f64,
    pub label_font_size: f64,
    pub label_gap: f64,
}

impl FolderViewMetrics {
    #[must_use]
    pub fn new(viewport_size: Size2, settings: &VitaSettings) -> Self {
        let w = viewport_size.width.max(320.0);
        let h = viewport_size.height.max(240.0);
        let sphere_center = Point2::new(w * 0.5, h * 0.50);
        // Matches PS Vita 16:9 LiveArea opened folder sphere (Screenshot 2: generous circle gently clipping top/bottom)
        let sphere_radius = (h * 0.595).min(w * 0.475).max(130.0);

        let pill_w = (sphere_radius * 1.12).min(w * 0.64).max(180.0);
        let pill_h = (sphere_radius * 0.114).clamp(34.0, 52.0);
        let pill_cy = sphere_center.y - sphere_radius * 0.665;
        let title_pill = Rect2::from_center(Point2::new(sphere_center.x, pill_cy), pill_w, pill_h);
        let title_font_size = (pill_h * 0.54).clamp(16.0, 27.0);

        let bubble_diameter =
            (sphere_radius * 0.280 * settings.bubble_size_scale.clamp(0.85, 1.15))
                .clamp(42.0, 142.0);
        let bubble_radius = bubble_diameter * 0.5;
        let col_pitch = sphere_radius * 0.445;
        let row_pitch = sphere_radius * 0.398;
        let grid_center_y = sphere_center.y + sphere_radius * 0.095;

        let label_font_size = (sphere_radius * 0.043).clamp(12.5, 20.0);
        let label_gap = (sphere_radius * 0.022).clamp(6.0, 13.0);

        Self {
            viewport_size: Size2::new(w, h),
            sphere_center,
            sphere_radius,
            title_pill,
            title_font_size,
            bubble_diameter,
            bubble_radius,
            col_pitch,
            row_pitch,
            grid_center_y,
            label_font_size,
            label_gap,
        }
    }

    /// Exact 3-4-3 honeycomb slot coordinates inside the opened crystal folder sphere (`0..10`).
    #[must_use]
    pub fn slot_position(&self, slot: usize) -> (usize, usize, Point2) {
        let clamped = slot.min(9);
        let (row, col) = if clamped < 3 {
            (0, clamped)
        } else if clamped < 7 {
            (1, clamped - 3)
        } else {
            (2, clamped - 7)
        };
        let count_in_row = FOLDER_ROW_COUNTS[row];
        let x_offset = (col as f64 - (count_in_row - 1) as f64 * 0.5) * self.col_pitch;
        let y_offset = (row as f64 - 1.0) * self.row_pitch;
        (
            row,
            col,
            Point2::new(
                self.sphere_center.x + x_offset,
                self.grid_center_y + y_offset,
            ),
        )
    }

    /// Normalized screen-space (`+Y` down) center of miniature icon `slot` (`0..10`) inside a unit closed folder orb.
    #[must_use]
    pub fn mini_slot_screen_offset(slot: usize) -> Point2 {
        let clamped = slot.min(9);
        let (x, y_up) = match clamped {
            0 => (-0.43, 0.43),
            1 => (0.0, 0.43),
            2 => (0.43, 0.43),
            3 => (-0.645, 0.0),
            4 => (-0.215, 0.0),
            5 => (0.215, 0.0),
            6 => (0.645, 0.0),
            7 => (-0.43, -0.43),
            8 => (0.0, -0.43),
            _ => (0.43, -0.43),
        };
        Point2::new(x, -y_up)
    }

    #[must_use]
    pub fn is_inside_sphere(&self, point: Point2) -> bool {
        point.dist(self.sphere_center) <= self.sphere_radius
    }

    #[must_use]
    pub fn nearest_slot(&self, point: Point2, count: usize) -> Option<usize> {
        let capped = count.min(10);
        if capped == 0 {
            return None;
        }
        let mut best = 0;
        let mut best_dist_sq = f64::MAX;
        for slot in 0..capped {
            let (_, _, pos) = self.slot_position(slot);
            let d2 = point.dist_sq(pos);
            if d2 < best_dist_sq {
                best_dist_sq = d2;
                best = slot;
            }
        }
        Some(best)
    }

    /// Spatial 3-4-3 honeycomb keyboard focus navigation inside an opened folder.
    #[must_use]
    pub fn neighbor_in_direction(&self, current: usize, dir: FocusDir, count: usize) -> usize {
        let capped = count.min(10);
        if capped == 0 {
            return 0;
        }
        let cur = current.min(capped - 1);
        match dir {
            FocusDir::Left => cur.saturating_sub(1),
            FocusDir::Right => (cur + 1).min(capped - 1),
            FocusDir::Up | FocusDir::Down => {
                let (cur_row, _, cur_pos) = self.slot_position(cur);
                let target_row = match dir {
                    FocusDir::Up if cur_row > 0 => cur_row - 1,
                    FocusDir::Down if cur_row + 1 < FOLDER_ROW_COUNTS.len() => cur_row + 1,
                    _ => return cur,
                };
                let row_start: usize = FOLDER_ROW_COUNTS.iter().take(target_row).sum();
                let row_len = FOLDER_ROW_COUNTS[target_row];
                let mut best = cur;
                let mut best_dx = f64::MAX;
                for c in 0..row_len {
                    let idx = row_start + c;
                    if idx >= capped {
                        break;
                    }
                    let (_, _, pos) = self.slot_position(idx);
                    let dx = (pos.x - cur_pos.x).abs();
                    if dx < best_dx {
                        best_dx = dx;
                        best = idx;
                    }
                }
                best
            }
        }
    }
}

/// Pure logical-point layout for PS Vita Edit Mode chrome (bottom-left glossy Back button,
/// home page translucent glass frame, bottom-right wallpaper & '+' controls, and '...' bubble badges).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditChromeMetrics {
    pub back_btn_center: Point2,
    pub back_btn_radius: f64,
    pub page_frame: Rect2,
    pub page_frame_radius: f64,
    pub theme_btn_rect: Rect2,
    pub new_folder_btn_center: Point2,
    pub new_folder_btn_radius: f64,
}

impl EditChromeMetrics {
    #[must_use]
    pub fn new(viewport_size: Size2, grid: &VitaGridMetrics) -> Self {
        let w = viewport_size.width.max(320.0);
        let h = viewport_size.height.max(240.0);

        // Signature PS Vita bottom-left dark glossy corner orb with crisp white U-turn arrow
        let back_btn_radius = (h * 0.108).clamp(44.0, 82.0);
        let back_btn_center = Point2::new(back_btn_radius * 0.28, h - back_btn_radius * 0.28);

        // Translucent rounded-rectangle home page Edit Mode frame (matching PS Vita Screenshot 3)
        let margin_x = (w * 0.085).max(grid.dot_origin_x + 36.0);
        let margin_top = (h * 0.082).max(38.0);
        let margin_bot = (h * 0.115).max(52.0);
        let page_frame = Rect2::new(
            margin_x,
            margin_top,
            (w - margin_x * 2.0).max(160.0),
            (h - margin_top - margin_bot).max(120.0),
        );
        let page_frame_radius = (h * 0.015).clamp(8.0, 16.0);

        // Wallpaper / Theme settings mini-icon inside bottom-right of the page frame
        let theme_w = (h * 0.068).clamp(38.0, 56.0);
        let theme_h = (theme_w * 0.68).clamp(26.0, 38.0);
        let theme_pad = (h * 0.024).clamp(14.0, 24.0);
        let theme_btn_rect = Rect2::new(
            page_frame.x + page_frame.width - theme_w - theme_pad,
            page_frame.y + page_frame.height - theme_h - theme_pad * 0.85,
            theme_w,
            theme_h,
        );

        // White glossy circular '+' quick new-folder tab outside bottom-right of the page frame
        let new_folder_btn_radius = (h * 0.035).clamp(18.0, 28.0);
        let new_folder_btn_center = Point2::new(
            (page_frame.x + page_frame.width + new_folder_btn_radius * 1.48)
                .min(w - new_folder_btn_radius - 10.0),
            page_frame.y + page_frame.height - new_folder_btn_radius * 0.05,
        );

        Self {
            back_btn_center,
            back_btn_radius,
            page_frame,
            page_frame_radius,
            theme_btn_rect,
            new_folder_btn_center,
            new_folder_btn_radius,
        }
    }

    #[must_use]
    pub fn hit_test_back_button(&self, point: Point2) -> bool {
        point.dist(self.back_btn_center) <= self.back_btn_radius * 1.06
    }

    #[must_use]
    pub fn hit_test_theme_button(&self, point: Point2) -> bool {
        let pad = 8.0;
        let expanded = Rect2::new(
            self.theme_btn_rect.x - pad,
            self.theme_btn_rect.y - pad,
            self.theme_btn_rect.width + pad * 2.0,
            self.theme_btn_rect.height + pad * 2.0,
        );
        expanded.contains(point)
    }

    #[must_use]
    pub fn hit_test_new_folder_button(&self, point: Point2) -> bool {
        point.dist(self.new_folder_btn_center) <= self.new_folder_btn_radius * 1.25
    }

    #[must_use]
    pub fn edit_page_pitch(&self) -> f64 {
        self.page_frame.height + 16.0
    }

    /// Computes the authentic PS Vita Edit Mode page-card inset zoom (`position`, `scale`) for a
    /// home-grid slot so every bubble and label fits cleanly INSIDE `page_frame` (Screenshot 3!).
    #[must_use]
    pub fn home_slot_transform(
        &self,
        slot_pos: Point2,
        page_delta: f64,
        grid: &VitaGridMetrics,
        edit_alpha: f64,
    ) -> (Point2, f64) {
        let a = edit_alpha.clamp(0.0, 1.0);
        let normal_y = slot_pos.y + page_delta * grid.page_pitch();
        if a <= 0.0005 {
            return (Point2::new(slot_pos.x, normal_y), 1.0);
        }

        let num_rows = grid.grid.num_rows().max(1);
        let half_rows_span = (num_rows.saturating_sub(1) as f64) * 0.5 * grid.row_pitch;
        let top_edge = (grid.center_y - half_rows_span) - grid.bubble_radius;
        let bot_edge = (grid.center_y + half_rows_span)
            + grid.bubble_radius
            + grid.label_gap
            + grid.label_font_size * 1.50;
        let content_h = (bot_edge - top_edge).max(1.0);
        let content_cy = f64::midpoint(top_edge, bot_edge);

        let pad_y = (self.page_frame.height * 0.038).clamp(14.0, 26.0);
        let avail_h = (self.page_frame.height - pad_y * 2.0).max(80.0);
        let target_scale = (avail_h / content_h).clamp(0.70, 0.89);

        let zoom = 1.0 + (target_scale - 1.0) * a;
        let frame_cx = self.page_frame.x + self.page_frame.width * 0.5;
        let frame_cy = self.page_frame.y + self.page_frame.height * 0.5;

        let edit_x = frame_cx + (slot_pos.x - grid.center_x) * zoom;
        let edit_y0 = frame_cy + (slot_pos.y - content_cy) * zoom;
        let pitch = grid.page_pitch() + (self.edit_page_pitch() - grid.page_pitch()) * a;

        let out_x = slot_pos.x + (edit_x - slot_pos.x) * a;
        let out_y = slot_pos.y + (edit_y0 - slot_pos.y) * a + page_delta * pitch;
        (Point2::new(out_x, out_y), zoom)
    }

    /// Returns `(badge_center, badge_radius)` for a bubble's PS Vita white circular `...` options button.
    #[must_use]
    pub fn ellipsis_badge_for_bubble(bubble_center: Point2, bubble_radius: f64) -> (Point2, f64) {
        let badge_r = (bubble_radius * 0.36).clamp(13.0, 26.0);
        let badge_center = Point2::new(
            bubble_center.x + bubble_radius * 0.89,
            bubble_center.y + bubble_radius * 0.11,
        );
        (badge_center, badge_r)
    }

    /// Computes a viewport-clamped PS Vita frosted `...` popover card rectangle & row height.
    #[must_use]
    pub fn popup_menu_rect(
        anchor_badge: Point2,
        item_count: usize,
        viewport: Size2,
    ) -> (Rect2, f64) {
        let rows = item_count.max(1);
        let max_row_h = ((viewport.height - 52.0).max(40.0)) / rows as f64;
        let row_h = (viewport.height * 0.052).clamp(34.0, 44.0).min(max_row_h);
        let pad_y = 8.0;
        let card_w = (viewport.width * 0.145).clamp(176.0, 232.0);
        let card_h = rows as f64 * row_h + pad_y * 2.0;

        let mut x = anchor_badge.x + 18.0;
        if x + card_w > viewport.width - 18.0 {
            x = (anchor_badge.x - card_w - 18.0).max(18.0);
        }
        let mut y = anchor_badge.y - card_h * 0.35;
        y = y.clamp(18.0, (viewport.height - card_h - 18.0).max(18.0));

        (Rect2::new(x, y, card_w, card_h), row_h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honeycomb_4_5_4_5_4_geometry_and_staggering() {
        let settings = VitaSettings::default();
        let metrics = VitaGridMetrics::new(Size2::new(1920.0, 1080.0), &settings);
        assert_eq!(metrics.page_count(22), 1);
        assert_eq!(metrics.page_count(23), 2);
        assert_eq!(metrics.page_count(0), 1);

        // Row 0 has 4 slots, Row 1 has 5 slots: Row 0 slot 0 is staggered right by half a pitch vs Row 1 slot 0.
        let (_, _, r0c0) = metrics.slot_position(0);
        let (_, _, r1c0) = metrics.slot_position(4);
        assert!(((r0c0.x - r1c0.x) - metrics.col_pitch * 0.5).abs() < 1e-6);
        assert!(((r1c0.y - r0c0.y) - metrics.row_pitch).abs() < 1e-6);
    }

    #[test]
    fn classic_10_and_dense_27_counts() {
        let mut s = VitaSettings::default();
        s.grid_pattern = GridPattern::VitaClassic10;
        let m10 = VitaGridMetrics::new(Size2::new(1440.0, 900.0), &s);
        assert_eq!(m10.page_count(25), 3);

        s.grid_pattern = GridPattern::Dense27;
        let m27 = VitaGridMetrics::new(Size2::new(1440.0, 900.0), &s);
        assert_eq!(m27.page_count(27), 1);
        assert_eq!(m27.page_count(28), 2);
    }

    #[test]
    fn keyboard_vertical_navigation_crosses_pages() {
        let settings = VitaSettings::default();
        let metrics = VitaGridMetrics::new(Size2::new(1440.0, 900.0), &settings);
        let next = metrics.neighbor_in_direction(20, FocusDir::Down, 44);
        assert!((22..26).contains(&next));
        let back = metrics.neighbor_in_direction(next, FocusDir::Up, 44);
        assert!((18..22).contains(&back));
    }

    #[test]
    fn custom_rows_and_cols_honeycomb_never_overlaps() {
        for (rows, cols) in [(2, 2), (4, 4), (6, 6), (7, 8)] {
            let mut s = VitaSettings::default();
            s.set_custom_grid_dimensions(rows, cols);
            let m = VitaGridMetrics::new(Size2::new(1440.0, 900.0), &s);
            let per_page = m.grid.items_per_page();
            assert_eq!(m.grid.num_rows(), usize::from(rows));
            assert_eq!(m.page_count(per_page), 1);
            assert_eq!(m.page_count(per_page + 1), 2);
            // Adjacent bubbles on the same row and across rows must not collide
            assert!(m.col_pitch > m.bubble_diameter * 1.05);
            assert!(m.row_pitch > m.bubble_diameter * 1.05);
            // Row 0 slot 0 is staggered right by half a column pitch vs Row 1 slot 0
            let (_, _, r0c0) = m.slot_position(0);
            let (_, _, r1c0) = m.slot_position(usize::from(cols));
            assert!(((r0c0.x - r1c0.x) - m.col_pitch * 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn folder_3_4_3_geometry_and_spatial_navigation() {
        let settings = VitaSettings::default();
        let fm = FolderViewMetrics::new(Size2::new(1280.0, 720.0), &settings);
        let (r0, c0, p0) = fm.slot_position(0);
        let (r1, c1, p3) = fm.slot_position(3);
        let (r2, c2, p7) = fm.slot_position(7);
        assert_eq!((r0, c0), (0, 0));
        assert_eq!((r1, c1), (1, 0));
        assert_eq!((r2, c2), (2, 0));
        assert!(((p0.x - p3.x) - fm.col_pitch * 0.5).abs() < 1e-6);
        assert!(((p7.y - p3.y) - fm.row_pitch).abs() < 1e-6);
        for s in 0..10 {
            let (_, _, pos) = fm.slot_position(s);
            assert!(fm.is_inside_sphere(pos));
        }
        assert!((3..=4).contains(&fm.neighbor_in_direction(0, FocusDir::Down, 10)));
        assert!((7..=8).contains(&fm.neighbor_in_direction(4, FocusDir::Down, 10)));
        assert!((0..=1).contains(&fm.neighbor_in_direction(3, FocusDir::Up, 10)));
    }
}
