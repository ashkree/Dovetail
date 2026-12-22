//! Regions of the layout, and which buffer each shows (Decision 6a: buffers are never hardcoded
//! to a region, so splits can come later on the same abstraction).
//!
//! Two presets share the abstraction: Layout B (Decision 15, the default) and reading mode
//! (ADR 0018), whose three columns are three more regions. Switching preset keeps each one's
//! buffers and focus, so leaving reading mode puts Layout B back exactly as it was.

use ratatui::layout::{Constraint, Layout as RatLayout, Rect};

/// Kinds of buffer. Each has its own state and its own buffer-local keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BufferKind {
    /// The side panel: Needs you, Running now, Queued and Idle (task #69).
    Overview,
    /// One agent's conversation.
    Conversation,
    /// One task's detail.
    TaskDetail,
    /// One inbox item in full.
    InboxDetail,
    /// The Activity feed.
    Activity,
    /// The message timeline.
    Messages,
    /// The efforts tree: efforts, their tasks and their agents, full width (ADR 0032 §3).
    Efforts,
    /// One effort's detail: goal, "where was I", acceptance criteria and tasks (ADR 0035).
    EffortDetail,
    /// The side panel: side chats, one at a time, with a chat bar.
    SidePanel,
    /// Reading mode's library: projects, research, decisions and docs (ADR 0018).
    Library,
    /// Reading mode's reading column: one document, citations, images.
    Reader,
    /// Reading mode's Ask: a read-only session about the open report, with a chat bar.
    Ask,
    /// The tangents list: Tangents' tangents, to triage (ADR 0017).
    Tangents,
    /// The home screen: recent projects and one-key actions, shown on launch outside a project.
    Home,
    /// Dedicated MCP servers buffer (task #74): server list, status, tools and actions.
    Mcp,
}

/// A slot in the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegionId {
    /// Side column, top: the whole column unless something is shown below it.
    SideTop,
    /// Side column, bottom: only while a buffer is shown there (the side chats).
    SideBottom,
    /// The main region, left, full height.
    Main,
    /// Reading mode, left column.
    Library,
    /// Reading mode, middle column.
    Reader,
    /// Reading mode, right column.
    Ask,
}

impl RegionId {
    /// Whether the region is in the side column (on the right).
    pub fn is_side(self) -> bool {
        matches!(self, RegionId::SideTop | RegionId::SideBottom)
    }

    /// Whether the region belongs to reading mode.
    pub fn is_reading(self) -> bool {
        matches!(self, RegionId::Library | RegionId::Reader | RegionId::Ask)
    }

    /// Reading mode's columns, left to right.
    pub const READING: [RegionId; 3] = [RegionId::Library, RegionId::Reader, RegionId::Ask];
}

/// Which arrangement of regions is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preset {
    /// Layout B: conversation left, the side panel right (Decision 15, task #69).
    #[default]
    LayoutB,
    /// Reading mode: library, reading column, Ask (ADR 0018).
    Reading,
}

/// The regions, which buffer each shows, and which one has focus.
#[derive(Debug, Clone)]
pub struct Regions {
    side_top: BufferKind,
    /// `None` while the top region has the whole side column.
    side_bottom: Option<BufferKind>,
    main: BufferKind,
    focus: RegionId,
    /// The side region focus last left from, for `l` to return to.
    last_side: RegionId,
    preset: Preset,
    /// The focused column while reading mode is on; Layout B's focus is kept meanwhile.
    reading_focus: RegionId,
}

impl Default for Regions {
    /// Layout B (Decision 15; task #69 replaced ADR 0008's inbox over tree with one panel):
    /// conversation on the left, the side panel on the right. Focus starts on the conversation:
    /// the panel lists no coordinator row, so `i` and Ctrl-C reach the coordinator, and `l`
    /// goes to the panel.
    fn default() -> Self {
        Self {
            side_top: BufferKind::Overview,
            side_bottom: None,
            main: BufferKind::Conversation,
            focus: RegionId::Main,
            last_side: RegionId::SideTop,
            preset: Preset::LayoutB,
            reading_focus: RegionId::Library,
        }
    }
}

impl Regions {
    /// The buffer a region shows. Reading mode's columns always show their own buffers; the
    /// bottom side region, while it shows nothing, is the top one's.
    pub fn buffer(&self, region: RegionId) -> BufferKind {
        match region {
            RegionId::SideTop => self.side_top,
            RegionId::SideBottom => self.side_bottom.unwrap_or(self.side_top),
            RegionId::Main => self.main,
            RegionId::Library => BufferKind::Library,
            RegionId::Reader => BufferKind::Reader,
            RegionId::Ask => BufferKind::Ask,
        }
    }

    /// The preset on screen.
    pub fn preset(&self) -> Preset {
        self.preset
    }

    /// Switches preset. Each keeps its own focus, so going back restores it.
    pub fn set_preset(&mut self, preset: Preset) {
        self.preset = preset;
    }

    /// The side region showing a buffer, if one does.
    pub fn side_showing(&self, kind: BufferKind) -> Option<RegionId> {
        [RegionId::SideTop, RegionId::SideBottom]
            .into_iter()
            .find(|&region| self.buffer(region) == kind)
    }

    /// Whether the side column is split in two: something shows below the top region.
    pub fn side_split(&self) -> bool {
        self.side_bottom.is_some()
    }

    /// Gives the bottom side region back to the top one; focus there moves up.
    pub fn close_side_bottom(&mut self) {
        self.side_bottom = None;
        if self.focus == RegionId::SideBottom {
            self.focus = RegionId::SideTop;
        }
        if self.last_side == RegionId::SideBottom {
            self.last_side = RegionId::SideTop;
        }
    }

    /// Makes a region show another buffer. Reading mode's columns are fixed.
    pub fn show(&mut self, region: RegionId, kind: BufferKind) {
        match region {
            RegionId::SideTop => self.side_top = kind,
            RegionId::SideBottom => self.side_bottom = Some(kind),
            RegionId::Main => self.main = kind,
            RegionId::Library | RegionId::Reader | RegionId::Ask => {}
        }
    }

    /// The focused region.
    pub fn focus(&self) -> RegionId {
        match self.preset {
            Preset::LayoutB => self.focus,
            Preset::Reading => self.reading_focus,
        }
    }

    /// The buffer in the focused region.
    pub fn focused_buffer(&self) -> BufferKind {
        self.buffer(self.focus())
    }

    /// Moves focus to a region of the preset on screen; a region of the other preset becomes
    /// that preset's focus for when it is back.
    pub fn set_focus(&mut self, region: RegionId) {
        if region.is_reading() {
            self.reading_focus = region;
            return;
        }
        if self.focus.is_side() {
            self.last_side = self.focus;
        }
        self.focus = region;
    }

    /// `h`: from the side column to the main region; in reading mode, one column left.
    pub fn focus_left(&mut self) {
        if self.preset == Preset::Reading {
            self.reading_focus = match self.reading_focus {
                RegionId::Ask => RegionId::Reader,
                _ => RegionId::Library,
            };
            return;
        }
        if self.focus.is_side() {
            self.set_focus(RegionId::Main);
        }
    }

    /// `l`: from the main region to the side region used last; in reading mode, one column
    /// right.
    pub fn focus_right(&mut self) {
        if self.preset == Preset::Reading {
            self.reading_focus = match self.reading_focus {
                RegionId::Library => RegionId::Reader,
                _ => RegionId::Ask,
            };
            return;
        }
        if self.focus == RegionId::Main && self.main != BufferKind::Home {
            self.focus = self.last_side;
        }
    }

    /// `Ctrl-j`: down within the side column, when it is split.
    pub fn focus_down(&mut self) {
        if self.preset == Preset::LayoutB && self.focus == RegionId::SideTop && self.side_split() {
            self.set_focus(RegionId::SideBottom);
        }
    }

    /// `Ctrl-k`: up within the side column.
    pub fn focus_up(&mut self) {
        if self.preset == Preset::LayoutB && self.focus == RegionId::SideBottom {
            self.set_focus(RegionId::SideTop);
        }
    }
}

/// Screen areas of reading mode (ADR 0018).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingAreas {
    /// The boxed screens bar (task #20).
    pub tabs: Rect,
    /// The library, left.
    pub library: Rect,
    /// The reading column, middle: everything the side columns leave.
    pub reader: Rect,
    /// Ask, right.
    pub ask: Rect,
    /// Status bar row.
    pub status: Rect,
    /// Prompt row, present while an input is open.
    pub prompt: Option<Rect>,
}

impl ReadingAreas {
    /// The area of a reading-mode region.
    pub fn of(&self, region: RegionId) -> Rect {
        match region {
            RegionId::Library => self.library,
            RegionId::Ask => self.ask,
            _ => self.reader,
        }
    }
}

/// Splits the screen for reading mode: the library about 18 % wide (24 to 40 columns), Ask
/// about 24 % (28 to 56), and the reading column the rest, so at 220 columns it holds the full
/// 120-column reading width with its border and padding.
pub fn reading_layout(screen: Rect, with_prompt: bool) -> ReadingAreas {
    let rows = RatLayout::vertical([
        Constraint::Length(TABS_HEIGHT),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(u16::from(with_prompt)),
    ])
    .split(screen);
    let width = screen.width;
    let library = (width * 18 / 100).clamp(24, 40).min(width / 3);
    let ask = (width * 24 / 100).clamp(28, 56).min(width / 3);
    let columns = RatLayout::horizontal([
        Constraint::Length(library),
        Constraint::Min(10),
        Constraint::Length(ask),
    ])
    .split(rows[1]);
    ReadingAreas {
        tabs: rows[0],
        library: columns[0],
        reader: columns[1],
        ask: columns[2],
        status: rows[2],
        prompt: with_prompt.then_some(rows[3]),
    }
}

/// Rows of the boxed screens bar: a border, one line of tabs, a border.
const TABS_HEIGHT: u16 = 3;

/// Screen areas of Layout B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Areas {
    /// The boxed screens bar (task #20): [`TABS_HEIGHT`] rows, none while hidden.
    pub tabs: Rect,
    /// Side column, top (the side panel), the whole column unless it is split.
    pub side_top: Rect,
    /// Side column, bottom (the side chats, while open); no width while the column is whole.
    pub side_bottom: Rect,
    /// Conversation.
    pub main: Rect,
    /// Status bar row.
    pub status: Rect,
    /// Prompt row, present while an input is open.
    pub prompt: Option<Rect>,
}

impl Areas {
    /// Focus mode: the conversation takes the side column's width too, and the side regions
    /// get none.
    pub fn focused(self) -> Areas {
        let side_right = self.side_top.x + self.side_top.width;
        let none = Rect {
            width: 0,
            ..self.side_top
        };
        Areas {
            main: Rect {
                width: side_right.max(self.main.x + self.main.width) - self.main.x,
                ..self.main
            },
            side_top: none,
            side_bottom: none,
            ..self
        }
    }
}

/// Splits the screen. The side column (right) is about 38 % wide but never narrower than 40
/// columns (when the screen allows) so its rows stay readable. `split`: the top region takes
/// 40 % of it and the bottom region the rest (ADR 0008); otherwise the top region has it all.
/// The conversation takes the rest, on the left.
pub fn layout(screen: Rect, with_prompt: bool, with_tabs: bool, split: bool) -> Areas {
    let rows = RatLayout::vertical([
        Constraint::Length(if with_tabs { TABS_HEIGHT } else { 0 }),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(u16::from(with_prompt)),
    ])
    .split(screen);
    let side_width = (screen.width * 38 / 100).max(40).min(screen.width / 2);
    let columns =
        RatLayout::horizontal([Constraint::Min(10), Constraint::Length(side_width)]).split(rows[1]);
    let (side_top, side_bottom) = if split {
        let left = RatLayout::vertical([Constraint::Percentage(40), Constraint::Percentage(60)])
            .split(columns[1]);
        (left[0], left[1])
    } else {
        let none = Rect {
            width: 0,
            height: 0,
            ..columns[1]
        };
        (columns[1], none)
    };
    Areas {
        tabs: rows[0],
        side_top,
        side_bottom,
        main: columns[0],
        status: rows[2],
        prompt: with_prompt.then_some(rows[3]),
    }
}

/// Full-screen layout (for Home): no tabs, no side panes, no status bar; only the main region
/// and, while prompting, the 1-line prompt row at the bottom.
pub fn full_screen(screen: Rect, with_prompt: bool) -> Areas {
    let rows = RatLayout::vertical([
        Constraint::Min(1),
        Constraint::Length(u16::from(with_prompt)),
    ])
    .split(screen);
    let none = Rect::new(screen.x, screen.y, 0, 0);
    // Zero-height anchor at the bottom of the main area (above the prompt if any) so which-key
    // still docks at the bottom-right without drawing a status bar.
    let status = Rect::new(screen.x, rows[0].bottom(), screen.width, 0);
    Areas {
        tabs: none,
        side_top: none,
        side_bottom: none,
        main: rows[0],
        status,
        prompt: with_prompt.then_some(rows[1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_returns_to_the_side_region_you_came_from() {
        let mut regions = Regions::default();
        regions.show(RegionId::SideBottom, BufferKind::SidePanel);
        regions.focus_right();
        regions.focus_down();
        assert_eq!(regions.focus(), RegionId::SideBottom);
        regions.focus_left();
        assert_eq!(regions.focus(), RegionId::Main);
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::SideBottom);
    }

    #[test]
    fn the_side_panel_has_the_whole_column_until_something_shows_below_it() {
        let mut regions = Regions::default();
        assert_eq!(regions.focused_buffer(), BufferKind::Conversation);
        regions.focus_right();
        assert_eq!(regions.focused_buffer(), BufferKind::Overview);
        assert!(!regions.side_split());
        // Nothing below: Ctrl-j stays.
        regions.focus_down();
        assert_eq!(regions.focus(), RegionId::SideTop);
        regions.show(RegionId::SideBottom, BufferKind::SidePanel);
        regions.focus_down();
        assert_eq!(regions.focused_buffer(), BufferKind::SidePanel);
        regions.close_side_bottom();
        assert_eq!(regions.focus(), RegionId::SideTop);
        assert!(!regions.side_split());
        let whole = layout(Rect::new(0, 0, 100, 30), false, false, false);
        assert_eq!((whole.side_top.height, whole.side_bottom.width), (29, 0));
    }

    #[test]
    fn l_and_h_do_nothing_where_there_is_nowhere_to_go() {
        let mut regions = Regions::default();
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::SideTop);
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::SideTop);
        regions.focus_left();
        regions.focus_left();
        assert_eq!(regions.focus(), RegionId::Main);
        regions.focus_down();
        assert_eq!(regions.focus(), RegionId::Main);
    }

    #[test]
    fn reading_mode_keeps_layout_b_focus_and_moves_between_its_columns() {
        let mut regions = Regions::default();
        regions.set_preset(Preset::Reading);
        assert_eq!(regions.focus(), RegionId::Library);
        regions.focus_right();
        assert_eq!(regions.focused_buffer(), BufferKind::Reader);
        regions.focus_right();
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::Ask);
        regions.focus_up();
        assert_eq!(regions.focus(), RegionId::Ask);
        regions.focus_left();
        assert_eq!(regions.focus(), RegionId::Reader);
        regions.set_preset(Preset::LayoutB);
        assert_eq!(regions.focus(), RegionId::Main);
        assert_eq!(regions.buffer(RegionId::SideTop), BufferKind::Overview);
    }

    #[test]
    fn the_reading_column_gets_the_full_width_at_220() {
        let a = reading_layout(Rect::new(0, 0, 220, 40), false);
        assert_eq!(a.library.width + a.reader.width + a.ask.width, 220);
        // Border and padding take 4 columns.
        assert!(a.reader.width >= 124, "{}", a.reader.width);
        let narrow = reading_layout(Rect::new(0, 0, 100, 30), true);
        assert_eq!((narrow.library.width, narrow.ask.width), (24, 28));
        assert_eq!(narrow.prompt.map(|p| p.y), Some(29));
    }

    #[test]
    fn a_region_can_show_any_buffer() {
        let mut regions = Regions::default();
        regions.show(RegionId::Main, BufferKind::Overview);
        assert_eq!(regions.buffer(RegionId::Main), BufferKind::Overview);
    }

    #[test]
    fn layout_fills_the_screen_and_reserves_the_tabs_box_and_prompt_rows() {
        let screen = Rect::new(0, 0, 100, 30);
        let a = layout(screen, false, true, true);
        assert_eq!((a.tabs.y, a.tabs.height), (0, 3));
        assert_eq!(a.main.y, 3);
        assert_eq!(a.side_top.height + a.side_bottom.height, 26);
        assert_eq!(a.main.height, 26);
        assert_eq!(a.prompt, None);
        let b = layout(screen, true, true, true);
        assert_eq!(b.main.height, 25);
        assert_eq!(b.prompt.map(|p| p.y), Some(29));
        // Hidden tabs give the rows back.
        let c = layout(screen, false, false, true);
        assert_eq!((c.tabs.height, c.main.y, c.main.height), (0, 0, 29));
    }

    #[test]
    fn full_screen_gives_main_the_whole_screen_and_reserves_prompt_only_when_open() {
        let screen = Rect::new(0, 0, 100, 30);
        let a = full_screen(screen, false);
        assert_eq!(a.main, screen);
        assert_eq!(a.tabs.height, 0);
        assert_eq!(a.side_top.width, 0);
        assert_eq!(a.side_bottom.width, 0);
        assert_eq!((a.status.y, a.status.height), (30, 0));
        assert_eq!(a.prompt, None);

        let b = full_screen(screen, true);
        assert_eq!(b.main, Rect::new(0, 0, 100, 29));
        assert_eq!((b.status.y, b.status.height), (29, 0));
        assert_eq!(b.prompt, Some(Rect::new(0, 29, 100, 1)));
    }

    #[test]
    fn focus_right_stays_on_main_while_home_is_shown() {
        let mut regions = Regions::default();
        regions.show(RegionId::Main, BufferKind::Home);
        regions.set_focus(RegionId::Main);
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::Main);
        regions.focus_left();
        assert_eq!(regions.focus(), RegionId::Main);
        regions.show(RegionId::Main, BufferKind::Conversation);
        regions.focus_right();
        assert_eq!(regions.focus(), RegionId::SideTop);
    }
}
