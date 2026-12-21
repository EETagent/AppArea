use std::cmp::Ordering;

use crate::config::settings::{MAX_CUSTOM_GRID_ROWS, VitaSettings};
use crate::config::{AppEntry, GridItem};
use crate::engine::layout::{FocusDir, Point2, Rect2, Size2, VitaGridMetrics};
use crate::engine::physics::BubbleRenderState;

pub const MAX_SEARCH_QUERY_CHARS: usize = 48;

/// Keystrokes routed into Quick Fuzzy Search (end-anchored since arrows navigate bubbles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKey {
    Char(char),
    Backspace,
    ClearAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub app: AppEntry,
    pub folder_id: Option<String>,
    pub folder_name: Option<String>,
    pub score: i32,
}

#[derive(Debug, Clone)]
pub struct SearchRenderState<'a> {
    pub query: &'a str,
    pub progress: f32,
    pub pill: Rect2,
    pub icon_center: Point2,
    pub icon_radius: f64,
    pub clear_center: Point2,
    pub clear_radius: f64,
    pub text_left_x: f64,
    pub text_right_x: f64,
    pub font_size: f64,
    pub caret_visible: bool,
    pub pill_hovered: bool,
    pub clear_hovered: bool,
    pub overflow_count: usize,
    pub bubbles: Vec<BubbleRenderState<'a>>,
    pub folder_names: Vec<Option<&'a str>>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub active: bool,
    pub query: String,
    pub progress: f64,
    pub caret_blink_elapsed: f64,
    /// Top-ranked visible single-page matches (`len <= items_per_page`).
    pub matches: Vec<SearchMatch>,
    /// Total matched apps before single-page truncation (used for `+N` overflow badge).
    pub total_matches: usize,
    pub focused_idx: Option<usize>,
    pub pill_hovered: bool,
    pub clear_hovered: bool,
}

impl SearchState {
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.active || self.progress > 0.002
    }

    pub fn clear_immediate(&mut self) {
        self.active = false;
        self.query.clear();
        self.progress = 0.0;
        self.caret_blink_elapsed = 0.0;
        self.matches.clear();
        self.total_matches = 0;
        self.focused_idx = None;
        self.pill_hovered = false;
        self.clear_hovered = false;
    }

    pub fn exit(&mut self) {
        self.active = false;
        self.focused_idx = None;
        self.pill_hovered = false;
        self.clear_hovered = false;
    }

    pub fn push_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        if !self.active {
            if ch.is_whitespace() {
                return false;
            }
            self.query.clear();
            self.active = true;
        } else if self.query.chars().count() >= MAX_SEARCH_QUERY_CHARS {
            return false;
        }
        self.query.push(ch);
        self.caret_blink_elapsed = 0.0;
        true
    }

    /// Pops the last character. Returns `true` if search remains active, `false` if emptied.
    pub fn backspace(&mut self) -> bool {
        self.query.pop();
        self.caret_blink_elapsed = 0.0;
        if self.query.is_empty() {
            self.exit();
            false
        } else {
            true
        }
    }

    #[must_use]
    pub fn caret_visible(&self) -> bool {
        self.active && ((self.caret_blink_elapsed * 2.0) as u64).is_multiple_of(2)
    }

    #[must_use]
    pub fn visible_matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    #[must_use]
    pub fn overflow_count(&self) -> usize {
        self.total_matches.saturating_sub(self.matches.len())
    }

    pub fn recompute(&mut self, items: &[GridItem], settings: &VitaSettings) {
        self.matches.clear();
        self.total_matches = 0;
        let tokens = tokenize_query(&self.query);
        if tokens.is_empty() {
            self.focused_idx = None;
            return;
        }

        let mut scratch = FuzzyScratch::default();
        let mut scored: Vec<(i32, usize, Option<usize>)> = Vec::new();

        for (item_idx, item) in items.iter().enumerate() {
            match item {
                GridItem::App(app) => {
                    if let Some(score) = scratch.score_app(&tokens, app, settings) {
                        scored.push((score + 10_000, item_idx, None));
                    }
                }
                GridItem::Folder(folder) if settings.search_include_folders => {
                    let folder_score = settings
                        .search_match_folder_names
                        .then(|| scratch.score_tokens(&tokens, &folder.name))
                        .flatten();
                    for (member_idx, app) in folder.apps.iter().enumerate() {
                        let app_score = scratch.score_app(&tokens, app, settings);
                        let combined = match (app_score, folder_score) {
                            (Some(a), Some(f)) => Some(a + 10_000 + (f / 8).max(0)),
                            (Some(a), None) => Some(a + 10_000),
                            (None, Some(f)) => Some(f),
                            (None, None) => None,
                        };
                        if let Some(score) = combined {
                            scored.push((score, item_idx, Some(member_idx)));
                        }
                    }
                }
                GridItem::Folder(_) => {}
            }
        }

        self.total_matches = scored.len();
        if scored.is_empty() {
            self.focused_idx = None;
            return;
        }

        // Sort lightweight index tuples with zero heap allocations, then clone only 1 page of apps.
        scored.sort_unstable_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| {
                let Some(app_a) = resolve_app(items, a.1, a.2) else {
                    return Ordering::Equal;
                };
                let Some(app_b) = resolve_app(items, b.1, b.2) else {
                    return Ordering::Equal;
                };
                cmp_folded(&app_a.name, &app_b.name).then_with(|| app_a.id.cmp(&app_b.id))
            })
        });

        let per_page = settings.grid_spec().items_per_page().max(1);
        for &(score, item_idx, member_idx) in scored.iter().take(per_page) {
            match (&items[item_idx], member_idx) {
                (GridItem::App(app), None) => self.matches.push(SearchMatch {
                    app: app.clone(),
                    folder_id: None,
                    folder_name: None,
                    score,
                }),
                (GridItem::Folder(folder), Some(m_idx)) => {
                    if let Some(app) = folder.apps.get(m_idx) {
                        self.matches.push(SearchMatch {
                            app: app.clone(),
                            folder_id: Some(folder.id.clone()),
                            folder_name: Some(folder.name.clone()),
                            score,
                        });
                    }
                }
                _ => {}
            }
        }
        self.focused_idx = (!self.matches.is_empty()).then_some(0);
    }
}

fn resolve_app(
    items: &[GridItem],
    item_idx: usize,
    member_idx: Option<usize>,
) -> Option<&AppEntry> {
    match (items.get(item_idx)?, member_idx) {
        (GridItem::App(app), None) => Some(app),
        (GridItem::Folder(folder), Some(m_idx)) => folder.apps.get(m_idx),
        _ => None,
    }
}

fn cmp_folded(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(fold_char)
        .cmp(b.chars().map(fold_char))
        .then_with(|| a.cmp(b))
}

/// Pure logical-point metrics for the top-center PS Vita crystal search pill and centered
/// single-page filtered honeycomb.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchViewMetrics {
    pub viewport_size: Size2,
    pub pill: Rect2,
    pub icon_center: Point2,
    pub icon_radius: f64,
    pub clear_center: Point2,
    pub clear_radius: f64,
    pub text_left_x: f64,
    pub text_right_x: f64,
    pub font_size: f64,
    pub usable_top: f64,
    pub usable_bottom: f64,
}

impl SearchViewMetrics {
    #[must_use]
    pub fn new(viewport_size: Size2, grid: &VitaGridMetrics) -> Self {
        let w = viewport_size.width.max(320.0);
        let h = viewport_size.height.max(240.0);
        let pill_w = (w * 0.34).clamp(280.0, 500.0).min(w - 48.0);
        let pill_h = (h * 0.056).clamp(38.0, 50.0);
        let pill_y = (h * 0.042).clamp(20.0, 44.0);
        let pill = Rect2::new((w - pill_w) * 0.5, pill_y, pill_w, pill_h);

        let icon_center = Point2::new(pill.x + pill_h * 0.54, pill.y + pill_h * 0.5);
        let icon_radius = pill_h * 0.24;
        let clear_center = Point2::new(pill.x + pill_w - pill_h * 0.52, pill.y + pill_h * 0.5);
        let clear_radius = pill_h * 0.28;
        let font_size = (pill_h * 0.48).clamp(16.0, 23.0);
        let text_left_x = pill.x + pill_h * 0.98;
        let text_right_x = clear_center.x - clear_radius - 10.0;

        let usable_top = pill.y + pill.height + grid.bubble_radius + 26.0;
        let usable_bottom =
            (h - grid.bubble_radius - grid.label_gap - grid.label_font_size * 2.55 - 22.0)
                .max(usable_top + 1.0);

        Self {
            viewport_size: Size2::new(w, h),
            pill,
            icon_center,
            icon_radius,
            clear_center,
            clear_radius,
            text_left_x,
            text_right_x,
            font_size,
            usable_top,
            usable_bottom,
        }
    }

    #[must_use]
    pub fn hit_test_clear(&self, point: Point2) -> bool {
        point.dist(self.clear_center) <= self.clear_radius * 1.45
    }

    fn active_rows(
        visible_count: usize,
        grid: &VitaGridMetrics,
    ) -> ([usize; MAX_CUSTOM_GRID_ROWS as usize], usize) {
        let mut counts = [0usize; MAX_CUSTOM_GRID_ROWS as usize];
        let mut rem = visible_count;
        let mut num_rows = 0usize;
        for &cap in grid.grid.row_counts() {
            if rem == 0 {
                break;
            }
            let take = rem.min(cap);
            counts[num_rows] = take;
            num_rows += 1;
            rem -= take;
        }
        (counts, num_rows)
    }

    /// Horizontally and vertically centered honeycomb position for `slot` (`0..visible_count`).
    #[must_use]
    pub fn slot_position(
        &self,
        slot: usize,
        visible_count: usize,
        grid: &VitaGridMetrics,
    ) -> (usize, usize, Point2) {
        let (counts, active_rows) = Self::active_rows(visible_count.max(1), grid);
        let mut rem = slot.min(visible_count.saturating_sub(1));
        let mut target_row = 0usize;
        let mut target_col = 0usize;
        for (r, &count) in counts.iter().enumerate().take(active_rows) {
            if rem < count {
                target_row = r;
                target_col = rem;
                break;
            }
            rem -= count;
        }

        let row_len = counts[target_row].max(1);
        let span_y = (self.usable_bottom - self.usable_top).max(1.0);
        let row_pitch = if active_rows > 1 {
            grid.row_pitch.min(span_y / (active_rows - 1) as f64)
        } else {
            0.0
        };
        let center_y = f64::midpoint(self.usable_top, self.usable_bottom);
        let x = grid.center_x + (target_col as f64 - (row_len - 1) as f64 * 0.5) * grid.col_pitch;
        let y = center_y + (target_row as f64 - (active_rows - 1) as f64 * 0.5) * row_pitch;
        (target_row, target_col, Point2::new(x, y))
    }

    /// Spatial honeycomb arrow navigation over the centered single-page results.
    #[must_use]
    pub fn neighbor_in_direction(
        &self,
        current: usize,
        dir: FocusDir,
        visible_count: usize,
        grid: &VitaGridMetrics,
    ) -> usize {
        if visible_count == 0 {
            return 0;
        }
        let cur = current.min(visible_count - 1);
        match dir {
            FocusDir::Left => cur.saturating_sub(1),
            FocusDir::Right => (cur + 1).min(visible_count - 1),
            FocusDir::Up | FocusDir::Down => {
                let (counts, active_rows) = Self::active_rows(visible_count, grid);
                let (cur_row, _, cur_pos) = self.slot_position(cur, visible_count, grid);
                let target_row = match dir {
                    FocusDir::Up if cur_row > 0 => cur_row - 1,
                    FocusDir::Down if cur_row + 1 < active_rows => cur_row + 1,
                    _ => return cur,
                };
                let row_start: usize = counts.iter().take(target_row).sum();
                let mut best = cur;
                let mut best_dx = f64::MAX;
                for c in 0..counts[target_row] {
                    let idx = row_start + c;
                    let (_, _, pos) = self.slot_position(idx, visible_count, grid);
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

/// Scores `query` against `candidate` (space-separated tokens, all must match).
#[must_use]
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let tokens = tokenize_query(query);
    if tokens.is_empty() {
        return None;
    }
    FuzzyScratch::default().score_tokens(&tokens, candidate)
}

fn tokenize_query(query: &str) -> Vec<Vec<char>> {
    query
        .split_whitespace()
        .map(|tok| tok.chars().map(fold_char).collect())
        .filter(|tok: &Vec<char>| !tok.is_empty())
        .collect()
}

/// Reusable zero-per-candidate-allocation scratch buffers for DP fuzzy scoring.
#[derive(Default)]
struct FuzzyScratch {
    orig: Vec<char>,
    folded: Vec<char>,
    prev: Vec<i32>,
    prev_run: Vec<i32>,
    curr: Vec<i32>,
    curr_run: Vec<i32>,
}

impl FuzzyScratch {
    fn score_app(
        &mut self,
        tokens: &[Vec<char>],
        app: &AppEntry,
        settings: &VitaSettings,
    ) -> Option<i32> {
        let aliases = settings.search_aliases.get(&app.id).into_iter().flatten();
        let metadata = if settings.search_match_metadata {
            app.search_terms.as_slice()
        } else {
            &[]
        };
        std::iter::once(&app.name)
            .chain(aliases)
            .chain(metadata)
            .filter_map(|name| self.score_tokens(tokens, name))
            .max()
    }

    fn score_tokens(&mut self, tokens: &[Vec<char>], candidate: &str) -> Option<i32> {
        self.orig.clear();
        self.folded.clear();
        for ch in candidate.chars() {
            self.orig.push(ch);
            self.folded.push(fold_char(ch));
        }
        if self.orig.is_empty() {
            return None;
        }
        let mut total = 0i32;
        for tok in tokens {
            total += self.score_single_token(tok)?;
        }
        Some(total)
    }

    fn score_single_token(&mut self, token: &[char]) -> Option<i32> {
        const NEG_INF: i32 = i32::MIN / 4;
        let m = token.len();
        let n = self.folded.len();
        if m == 0 || m > n {
            return None;
        }

        // Linear subsequence fast-reject avoids touching DP buffers on non-matches.
        let mut ti = 0usize;
        for &c in &self.folded {
            if c == token[ti] {
                ti += 1;
                if ti == m {
                    break;
                }
            }
        }
        if ti < m {
            return None;
        }

        self.prev.clear();
        self.prev.resize(n, NEG_INF);
        self.prev_run.clear();
        self.prev_run.resize(n, 0);
        self.curr.clear();
        self.curr.resize(n, NEG_INF);
        self.curr_run.clear();
        self.curr_run.resize(n, 0);

        for j in 0..n {
            if self.folded[j] == token[0] {
                self.prev[j] = char_bonus(&self.orig, j) - j as i32;
            }
        }

        for &t_ch in &token[1..] {
            self.curr.fill(NEG_INF);
            self.curr_run.fill(0);
            let mut best_gap = NEG_INF;

            for j in 1..n {
                if j >= 2 {
                    let decayed = if best_gap > NEG_INF {
                        best_gap - 1
                    } else {
                        NEG_INF
                    };
                    let enter = if self.prev[j - 2] > NEG_INF {
                        self.prev[j - 2] - 1
                    } else {
                        NEG_INF
                    };
                    best_gap = decayed.max(enter);
                }
                if self.folded[j] != t_ch {
                    continue;
                }
                let bonus = char_bonus(&self.orig, j);
                let adj = if self.prev[j - 1] > NEG_INF {
                    let run = self.prev_run[j - 1] + 1;
                    (self.prev[j - 1] + bonus + run.min(4) * 12, run)
                } else {
                    (NEG_INF, 0)
                };
                let gap = if best_gap > NEG_INF {
                    best_gap + bonus
                } else {
                    NEG_INF
                };
                if adj.0 >= gap && adj.0 > NEG_INF {
                    self.curr[j] = adj.0;
                    self.curr_run[j] = adj.1;
                } else if gap > NEG_INF {
                    self.curr[j] = gap;
                    self.curr_run[j] = 0;
                }
            }
            std::mem::swap(&mut self.prev, &mut self.curr);
            std::mem::swap(&mut self.prev_run, &mut self.curr_run);
        }

        let mut best = self.prev.iter().copied().max().unwrap_or(NEG_INF);
        if best <= NEG_INF {
            return None;
        }
        if self.folded.as_slice() == token {
            best += 50;
        } else if self.folded.starts_with(token) {
            best += 25;
        }
        Some(best - (n as i32) / 2)
    }
}

fn char_bonus(orig: &[char], idx: usize) -> i32 {
    if idx == 0 {
        34
    } else if is_word_boundary(orig, idx) {
        28
    } else {
        10
    }
}

fn is_word_boundary(orig: &[char], idx: usize) -> bool {
    let prev = orig[idx - 1];
    let cur = orig[idx];
    prev.is_whitespace()
        || matches!(prev, '-' | '_' | '.' | '/' | ':' | '(' | '[')
        || (cur.is_uppercase() && prev.is_lowercase())
}

fn fold_char(ch: char) -> char {
    let lower = ch.to_lowercase().next().unwrap_or(ch);
    match lower {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
        'č' | 'ć' | 'ç' => 'c',
        'ď' | 'đ' => 'd',
        'é' | 'ě' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
        'ĺ' | 'ľ' | 'ł' => 'l',
        'ň' | 'ń' | 'ñ' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
        'ř' | 'ŕ' => 'r',
        'š' | 'ś' | 'ş' => 's',
        'ť' | 'ţ' => 't',
        'ú' | 'ů' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
        'ý' | 'ÿ' => 'y',
        'ž' | 'ź' | 'ż' => 'z',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FolderEntry;

    fn mk_app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            exec_path: format!("/apps/{id}"),
            icon_hint: None,
            exec_args: Vec::new(),
            is_terminal: false,
            search_terms: Vec::new(),
            aumid: None,
            mtime_ns: 1,
        }
    }

    #[test]
    fn fuzzy_ranks_prefix_word_boundary_and_diacritics() {
        let s_exact = fuzzy_score("nastaveni", "Nastavení").expect("diacritic fold match");
        let s_prefix = fuzzy_score("des", "Desktop").expect("prefix match");
        let s_word = fuzzy_score("des", "Affinity Designer").expect("word boundary match");
        assert!(s_exact > 50);
        assert!(s_prefix > s_word);

        let s_camel = fuzzy_score("vsc", "Visual Studio Code").expect("acronym match");
        let s_multi = fuzzy_score("aff pho", "Affinity Photo").expect("multi-token match");
        assert!(s_camel > 0 && s_multi > 0);
        assert!(fuzzy_score("aff pho", "Affinity Designer").is_none());
    }

    #[test]
    fn metadata_and_aliases_match_independently_and_only_once() {
        let mut app = mk_app("calc", "Kalkulačka");
        app.search_terms.push("Calculator".into());
        let items = [GridItem::Folder(FolderEntry {
            id: "tools".into(),
            name: "Tools".into(),
            apps: vec![app],
        })];
        let mut settings = VitaSettings::default();
        let mut search = SearchState {
            query: "calculator".into(),
            ..SearchState::default()
        };
        search.recompute(&items, &settings);
        assert_eq!(search.total_matches, 0);

        settings.search_match_metadata = true;
        search.recompute(&items, &settings);
        assert_eq!(search.matches[0].app.name, "Kalkulačka");

        settings.search_aliases.insert(
            "calc".into(),
            vec!["Calculator".into(), "Quick Math".into()],
        );
        search.recompute(&items, &settings);
        assert_eq!(search.total_matches, 1);

        settings.search_match_metadata = false;
        search.query = "qui math".into();
        search.recompute(&items, &settings);
        assert_eq!(search.matches[0].app.id, "calc");
        settings.search_include_folders = false;
        search.recompute(&items, &settings);
        assert_eq!(search.total_matches, 0);
    }

    #[test]
    fn search_flattens_folders_caps_to_one_page_and_respects_toggles() {
        let items = vec![
            GridItem::App(mk_app("a1", "Affinity Designer")),
            GridItem::Folder(FolderEntry {
                id: "f1".to_owned(),
                name: "Creative Games".to_owned(),
                apps: vec![
                    mk_app("a2", "Affinity Photo"),
                    mk_app("a3", "Hollow Knight"),
                ],
            }),
        ];
        let mut settings = VitaSettings::default();
        let mut st = SearchState::default();

        // Direct app matches include folder apps with folder_name populated
        st.query = "aff".to_owned();
        st.recompute(&items, &settings);
        assert_eq!(st.matches.len(), 2);
        assert_eq!(st.overflow_count(), 0);
        assert_eq!(st.focused_idx, Some(0));
        let photo = st.matches.iter().find(|m| m.app.id == "a2").expect("photo");
        assert_eq!(photo.folder_name.as_deref(), Some("Creative Games"));

        // Parent folder name matches surface member apps
        st.query = "games".to_owned();
        st.recompute(&items, &settings);
        assert_eq!(st.matches.len(), 2);

        // Disabling folder-name matching stops matching by folder name
        settings.search_match_folder_names = false;
        st.recompute(&items, &settings);
        assert_eq!(st.matches.len(), 0);

        // Disabling folder inclusion excludes folder apps entirely
        settings.search_include_folders = false;
        st.query = "aff".to_owned();
        st.recompute(&items, &settings);
        assert_eq!(st.matches.len(), 1);
        assert_eq!(st.matches[0].app.id, "a1");

        // Overflow tracks total matches beyond 1 page while materializing only 1 page
        let many: Vec<GridItem> = (0..30)
            .map(|i| GridItem::App(mk_app(&format!("app.{i}"), &format!("Alpha {i}"))))
            .collect();
        st.query = "alpha".to_owned();
        st.recompute(&many, &VitaSettings::default());
        assert_eq!(st.matches.len(), 22);
        assert_eq!(st.total_matches, 30);
        assert_eq!(st.overflow_count(), 8);
    }

    #[test]
    fn centered_honeycomb_layout_and_navigation() {
        let settings = VitaSettings::default();
        let vp = Size2::new(1440.0, 900.0);
        let grid = VitaGridMetrics::new(vp, &settings);
        let sm = SearchViewMetrics::new(vp, &grid);

        // Single result sits centered horizontally and below the search pill
        let (_, _, p0) = sm.slot_position(0, 1, &grid);
        assert!((p0.x - grid.center_x).abs() < 1e-6);
        assert!(p0.y > sm.pill.y + sm.pill.height + grid.bubble_radius);

        // 6 results on 4-5-4-5-4 => row 0 has 4, row 1 has 2 centered symmetrically
        let (r0, _, p_r0_first) = sm.slot_position(0, 6, &grid);
        let (_, _, p_r0_last) = sm.slot_position(3, 6, &grid);
        let (r1, _, p_r1_first) = sm.slot_position(4, 6, &grid);
        let (_, _, p_r1_last) = sm.slot_position(5, 6, &grid);
        assert_eq!((r0, r1), (0, 1));
        assert!((f64::midpoint(p_r0_first.x, p_r0_last.x) - grid.center_x).abs() < 1e-6);
        assert!((f64::midpoint(p_r1_first.x, p_r1_last.x) - grid.center_x).abs() < 1e-6);
        assert!(p_r1_first.y > p_r0_first.y);

        // Spatial navigation down from row 0 hits row 1, and back up returns to row 0
        let down = sm.neighbor_in_direction(1, FocusDir::Down, 6, &grid);
        assert!((4..6).contains(&down));
        let up = sm.neighbor_in_direction(down, FocusDir::Up, 6, &grid);
        assert!(up < 4);
    }
}
