//! The one action registry: every key and `:` command resolves to an [`Action`].

/// Something the user can do. Plain and `Copy` so the keymap can be a constant table; anything
/// an action needs (the selected row, the focused agent) comes from the UI state when it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    // --- movement: the same keys in every buffer ---
    /// Move down one row.
    MoveDown,
    /// Move up one row.
    MoveUp,
    /// Scroll down a page. Also works while typing in the chat bar.
    PageDown,
    /// Scroll up a page. Also works while typing in the chat bar.
    PageUp,
    /// Jump to the first row.
    GoTop,
    /// Jump to the last row.
    GoBottom,
    /// Focus the region to the left (the conversation).
    FocusLeft,
    /// Focus the region to the right (back to the side region last used).
    FocusRight,
    /// Focus the region below in the left column.
    FocusDown,
    /// Focus the region above in the left column.
    FocusUp,
    /// Focus the inbox.
    FocusInbox,
    // --- modes and quitting ---
    /// Enter Command mode.
    EnterCommand,
    /// Quit, asking first when a turn is running (plan B23).
    Quit,
    /// Quit without asking.
    ForceQuit,
    /// Ctrl-C: the first press shows "Press Ctrl-C again to exit", a second within
    /// [`crate::app::EXIT_CONFIRM_MS`] runs [`Action::Quit`] (which asks first when a turn is
    /// running). Any other key or the timeout disarms it.
    QuitOnRepeat,
    /// Fresh coordinator seeded with a handoff (`:handoff`).
    Handoff,
    /// A fresh coordinator with no handoff (`:fresh`).
    FreshSession,
    /// Build the next Dovetail in the background (`:upgrade`, ADR 0014); `:upgrade --local` builds
    /// the checkout instead of `origin/main`.
    Upgrade,
    /// Open a research round on a task (`:round <task> <brief>`), or close the open one
    /// (`:round close`) (R1, `docs/research.md` §5).
    StartRound,
    /// List the tasks that have research (`:research`); choosing one opens its detail (R3).
    ListResearch,
    /// Panic on purpose, to check that the terminal is restored. Debug builds only.
    #[cfg(debug_assertions)]
    DebugPanic,
    /// Enter Insert mode to chat with an agent.
    EnterInsert,
    // --- agents ---
    /// Show the coordinator.
    FocusCoordinator,
    /// Switch to the previous agent (vim's alternate buffer).
    AlternateAgent,
    // --- conversation ---
    /// Jump to the next turn.
    NextTurn,
    /// Jump to the previous turn.
    PrevTurn,
    /// Select the next code block in the conversation (`]c`).
    NextCodeBlock,
    /// Select the previous code block in the conversation (`[c`).
    PrevCodeBlock,
    /// Copy the selected (or last visible) code block to the clipboard (`y`).
    CopyCodeBlock,
    /// Fold the whole turn under the cursor to one line (`zC`; the reader's `zc`).
    FoldTurn,
    /// Unfold the whole turn under the cursor and show its long replies in full (`zO`; the reader's `zo`).
    UnfoldTurn,
    /// Cut the long entry under the cursor to its first lines (`zc`); on a folded turn, nothing.
    FoldEntry,
    /// Show the entry under the cursor in full (`zo`); on a folded turn, unfold the turn.
    UnfoldEntry,
    /// Leave the chat bar for the conversation above it, keeping the draft and its cursor.
    LeaveChatBar,
    /// Ctrl-V in a chat bar: attach the clipboard's image, or paste its text at the cursor.
    PasteClipboard,
    /// Backspace right after an image marker in a chat input: delete the whole marker (and with
    /// it the image). Anywhere else the key edits text as usual.
    DropLastAttachment,
    /// Focus mode: hide the side column and read the conversation alone (`<leader>z`).
    ToggleFocusMode,
    /// Open quick capture.
    QuickCapture,
    /// Start an in-buffer search.
    Search,
    /// Jump to the next search match.
    SearchNext,
    /// Jump to the previous search match.
    SearchPrev,
    /// Open the agent switcher.
    PickAgent,
    /// Open a side chat: ask for its question, or take it from `:ask <question>` (ADR 0011).
    NewSideChat,
    /// Show or hide the side panel (`<leader>?`): side chats in the side column, below the
    /// overview, beside the conversation.
    ToggleSidePanel,
    /// Show the next side chat in the panel (`Tab`).
    NextSideChat,
    /// Show the previous side chat in the panel (`Shift-Tab`).
    PrevSideChat,
    /// Close the side chat shown in the panel (`dd`): its session stops.
    CloseSideChat,
    // --- tangents (ADR 0017) ---
    /// Ask a tangent: a question that does not belong to this project, answered in Tangents
    /// with its sources (`T` in the side panel, `:tangent [question]`).
    NewTangent,
    /// Attach the tangent shown (in the side panel or the tangents list) to a task of this
    /// project: its answers become quick findings there (`a`).
    AttachTangent,
    /// The tangents list (`:tangents`, or the morning's "new tangents" item): triage them.
    ShowTangents,
    /// Read the selected tangent's latest answer in reading mode (`Enter` in the list).
    TangentOpen,
    /// File the selected tangent into a project, picked next (`f`).
    TangentFile,
    /// Start a task from the selected tangent in a project, picked next (`s`).
    TangentStart,
    /// Drop the selected tangent, after a y/n (`d`).
    TangentDrop,
    // --- reading mode (ADR 0018) ---
    /// Reading mode on or off (`<leader>r`): library, reading column and Ask, in place of
    /// Layout B, which comes back as it was.
    ToggleReadingMode,
    /// `Esc` in Normal mode inside reading mode: leave it.
    LeaveReadingMode,
    /// Open the library row under the cursor in the reading column, or fold or unfold it.
    LibraryOpen,
    /// Fold or unfold the library row under the cursor.
    LibraryToggleFold,
    /// Pick a project whose library to browse, read-only, without opening it (`<leader>fr`,
    /// reading mode only; ADR 0018, decided 2026-11-11 later).
    BrowseProjectLibrary,
    /// Select the next citation id in the reading column (`]s`), or in Ask's latest answer.
    NextCitation,
    /// Select the previous citation id (`[s`).
    PrevCitation,
    /// Open the selected citation's finding or source in the reading column (`gd`).
    OpenCitation,
    /// Open the selected citation's web source in the browser (`gx`), through the core.
    BrowseCitation,
    /// Go back to the document read before the last `gd` (`Ctrl-o`).
    ReaderBack,
    /// `i` in the reading column or Ask: type a question about the open report in Ask.
    AskAboutReport,
    /// Close the open report's Ask session (`dd` in Ask): its session stops.
    CloseAsk,
    /// List every key and `:` command with a description (`:keys`); choosing one runs it when it
    /// can run from here.
    ShowKeys,
    /// A key that does nothing in its scope, on purpose, so a global binding on the same key
    /// does not run there (`i` in the library).
    Ignore,
    /// Pick one of the session's slash commands or skills (`:skills`); it goes into the chat
    /// bar as `/name `.
    PickCommand,
    /// Open the picker over tasks, agents and inbox items.
    PickAny,
    /// Show the Activity feed in the main region (or go back if it is showing).
    ShowActivity,
    /// Show the message timeline in the main region (or go back if it is showing).
    ShowMessages,
    /// Show the efforts tree in the main region (or go back if it is showing).
    ShowEfforts,
    /// Show the home screen in the main region (or go back if it is showing): recent projects
    /// and one-key actions. It also shows on launch outside a project.
    ShowHome,
    /// Return the main region to the conversation.
    BackToConversation,
    /// Open the Activity or message item's agent.
    FeedOpen,
    /// Start a slice: asks for a name, then a brief.
    NewSlice,
    /// Interrupt the focused agent's turn.
    Interrupt,
    /// Cycle the focused session's permission mode: auto, acceptEdits, manual.
    CyclePermissionMode,
    /// Open the focused session's MCP servers buffer (task #74): `:mcp`, `/mcp` in the chat bar,
    /// or `<leader>M`.
    ShowMcp,
    /// Reconnect the selected MCP server (`r` in MCP buffer).
    McpReconnect,
    /// Enable or disable the selected MCP server (`t` / `Space` in MCP buffer).
    McpToggle,
    /// Start OAuth login for the selected MCP server (`l` in MCP buffer).
    McpLogIn,
    /// Log out / clear auth for the selected MCP server (`x` in MCP buffer).
    McpLogOut,
    /// Refresh the MCP servers list (`R` in MCP buffer).
    McpRefresh,
    /// Open the usage limits menu of Claude Code and agy (task #46): `:usage`, and `/usage` in
    /// the chat bar. No key.
    ShowUsage,
    /// Pick the focused session's model and effort (task #39): `:model`, and `/model` in the
    /// chat bar. No key, by the user's choice.
    PickModel,
    /// Take the focused session over: native `claude` on it in this terminal, headless again
    /// when it exits (a subagent's goes to its session).
    TakeOver,
    /// Switch project: the project picker (`<leader>pp`, `:project`); opening one stops this
    /// project's sessions and starts the app again on it (B24).
    SwitchProject,
    /// Register the open folder as a project (`:project add`, ADR 0005).
    RegisterProject,
    /// Create a project: `:project new <name> --research` makes a research project.
    NewProject,
    /// The open project's working directory (ADR 0031): `:project dir <path>` sets it,
    /// `:project dir --clear` goes back to Dovetail's internal folder, bare `:project dir` shows it.
    SetWorkingDir,
    /// Re-point a repo the user moved (ADR 0033): `:project move [<repo>] <path>`.
    MoveRepo,
    /// Edit the selected research file (or task notes once supported) in `$EDITOR`.
    TaskEditNotes,
    /// Relate the task to another, or remove the relation, through the picker.
    TaskRelate,
    /// Add an entry to the task's decision log.
    TaskAddDecision,
    /// Open the research row under the cursor (report, round brief, finding, source) in the
    /// task detail's reading view (R3).
    ResearchOpen,
    /// Task detail `Tab`: select the next research row (the one `Enter` opens and `e` edits).
    ResearchNext,
    /// Task detail `Shift-Tab`: select the previous research row.
    ResearchPrev,
    // --- the side panel (task #69) ---
    /// `Enter`: open the row: an inbox item in full, a running agent's chat, a queued task; on
    /// an effort heading, fold or unfold it.
    PanelOpen,
    /// `Tab`: the first row of the next section.
    PanelNextSection,
    /// `Shift-Tab`: the first row of the previous section.
    PanelPrevSection,
    /// `o`: open the row's effort.
    PanelOpenEffort,
    /// `s`: start a slice on a queued task.
    PanelStart,
    // --- tree ---
    /// Open the selected agent's conversation, or the selected task's detail.
    TreeOpen,
    /// Fold or unfold the selected node.
    TreeToggleFold,
    /// Edit the selected task's title.
    TaskEditTitle,
    /// Cycle the selected task's status: todo, in progress, done.
    TaskCycleStatus,
    /// Cycle the selected task's bucket.
    TaskCycleBucket,
    /// Cycle the selected task's P-level.
    TaskCyclePLevel,
    /// Archive the selected task.
    TaskArchive,
    // --- efforts ---
    /// Create a new effort (`A` in Tree/Efforts, `:effort new <name> [--kind <kind>] [goal]`).
    EffortNew,
    /// Rename the selected or focused effort (`:effort rename <name>`).
    EffortRename,
    /// Set the selected or focused effort's goal (`:effort goal <text>`).
    EffortGoal,
    /// Close the selected or focused effort (`:effort close`).
    EffortClose,
    /// Reopen a closed effort (`:effort reopen`).
    EffortReopen,
    /// Move the selected task to another effort (`m` in Tree/Efforts, `:effort move`).
    EffortMoveTask,
    /// Focus an effort (`:effort focus [name]`).
    EffortFocus,
    /// Approve the selected acceptance criterion (`y` in EffortDetail).
    EffortApproveCriterion,
    /// Send the selected acceptance criterion back (`r` in EffortDetail).
    EffortReturnCriterion,
    /// Add an acceptance criterion to the open effort (`c` in EffortDetail).
    EffortAddCriterion,
    /// Edit the open effort's goal (`e` in EffortDetail).
    EffortEditGoal,
    /// Start an opt-in effort lead session for the selected effort (`L` in Tree/Efforts/EffortDetail, `:effort chat`).
    StartEffortLead,
    // --- efforts tree ---
    /// Fold the selected node, or move to its parent when it is folded or has nothing to fold.
    /// Where there is no parent, it focuses the region to the left, as `h` does elsewhere.
    TreeCollapse,
    /// Unfold the selected node, or step onto its first child when it is unfolded. On a leaf it
    /// focuses the region to the right, as `l` does elsewhere.
    TreeExpand,
    // --- slice worktree ---
    /// Open the focused slice's worktree in the editor, with the UI suspended.
    OpenSliceWorktree,
    /// Copy the focused slice's worktree path to the clipboard.
    CopySliceWorktreePath,
    // --- home screen ---
    /// Run the home row under the cursor: open its project, or run its action.
    HomeOpen,
    /// Home: move to the left column (the chat), typing at once when it has no transcript yet.
    HomeFocusLeft,
    /// Home: move to the right column (Needs you and recent projects).
    HomeFocusRight,
    /// Home: switch between the two columns.
    HomeSwitchSide,
    /// Open the first recent project on the home screen (`1`; the others are `2` to `9`).
    HomeProject1,
    /// Open the second recent project on the home screen.
    HomeProject2,
    /// Open the third recent project on the home screen.
    HomeProject3,
    /// Open the fourth recent project on the home screen.
    HomeProject4,
    /// Open the fifth recent project on the home screen.
    HomeProject5,
    /// Open the sixth recent project on the home screen.
    HomeProject6,
    /// Open the seventh recent project on the home screen.
    HomeProject7,
    /// Open the eighth recent project on the home screen.
    HomeProject8,
    /// Open the ninth recent project on the home screen.
    HomeProject9,
    // --- inbox ---
    /// Allow a permission request once.
    InboxAllow,
    /// Allow it and add the offered rule.
    InboxAllowAlways,
    /// Deny it.
    InboxDeny,
    /// Deny it with a reason typed in.
    InboxDenyWithReason,
    /// Reply to a question or a finished turn.
    InboxReply,
    /// Dismiss a finished turn or error.
    InboxDismiss,
    /// Open the item in full (a finished turn: its agent); from the item, open its agent.
    InboxOpen,
    // --- confirm modal ---
    /// Confirm the selected choice in a modal dialog.
    ConfirmAccept,
    /// Select the next choice in a modal dialog.
    ConfirmNext,
    /// Select the previous choice in a modal dialog.
    ConfirmPrev,
    /// Toggle between choices in a modal dialog.
    ConfirmToggle,
    /// Cancel a modal dialog.
    ConfirmCancel,
}

/// What an action is for: the which-key popup and `:keys` group by it, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// Moving the cursor and the focus.
    Move,
    /// Talking to an agent and reading a conversation.
    Chat,
    /// Switching what the main region shows.
    Views,
    /// Starting, switching and steering agents.
    Agents,
    /// The efforts tree, the task detail and the side panel's overview.
    Tasks,
    /// Projects.
    Projects,
    /// Reading mode, citations and tangents.
    Reading,
    /// Answering the inbox.
    Inbox,
    /// The app itself: quitting, handoffs, upgrades, help.
    App,
}

impl Group {
    /// The heading shown for the group.
    pub fn name(self) -> &'static str {
        match self {
            Group::Move => "Move",
            Group::Chat => "Chat",
            Group::Views => "Views",
            Group::Agents => "Agents",
            Group::Tasks => "Tasks",
            Group::Projects => "Projects",
            Group::Reading => "Reading",
            Group::Inbox => "Inbox",
            Group::App => "App",
        }
    }
}

/// The registry: one line per action with its group and one-line description. [`Action::ALL`] and
/// the exhaustive `match` behind [`Action::describe`] both come from these lines, so an action
/// added to the enum without a line here does not compile.
macro_rules! registry {
    ($($variant:ident: $group:ident, $text:literal;)*) => {
        impl Action {
            /// Every action, in registry order (`DebugPanic` is left out: it only exists in
            /// debug builds and is not for users).
            pub const ALL: &'static [Action] = &[$(Action::$variant),*];

            fn entry(self) -> (Group, &'static str) {
                match self {
                    $(Action::$variant => (Group::$group, $text),)*
                    #[cfg(debug_assertions)]
                    Action::DebugPanic => (Group::App, "panic on purpose (debug builds)"),
                }
            }
        }
    };
}

registry! {
    MoveDown: Move, "move down one row";
    MoveUp: Move, "move up one row";
    PageDown: Move, "scroll down a page";
    PageUp: Move, "scroll up a page";
    GoTop: Move, "jump to the top";
    GoBottom: Move, "jump to the bottom";
    FocusLeft: Move, "focus the conversation (left)";
    FocusRight: Move, "focus the side column (right)";
    FocusDown: Move, "focus the region below";
    FocusUp: Move, "focus the region above";
    FocusInbox: Move, "focus the side panel's Needs you";
    EnterCommand: App, "open the command palette";
    Quit: App, "quit (asks first while a turn runs)";
    ForceQuit: App, "quit without asking";
    QuitOnRepeat: App, "quit: press twice";
    Handoff: App, "fresh coordinator seeded with a handoff";
    FreshSession: App, "fresh coordinator, no handoff";
    Upgrade: App, "build the next Dovetail (--local: this checkout)";
    StartRound: Reading, "open or close a research round on a task";
    ListResearch: Views, "list tasks that have research";
    EnterInsert: Chat, "chat with the agent in view";
    FocusCoordinator: Agents, "show the coordinator";
    AlternateAgent: Agents, "back to the previous agent";
    NextTurn: Chat, "next turn";
    PrevTurn: Chat, "previous turn";
    NextCodeBlock: Chat, "next code block";
    PrevCodeBlock: Chat, "previous code block";
    CopyCodeBlock: Chat, "copy code block";
    FoldTurn: Chat, "fold the turn under the cursor";
    UnfoldTurn: Chat, "unfold the turn, long replies in full";
    FoldEntry: Chat, "cut the long entry to its first lines";
    UnfoldEntry: Chat, "show the entry in full";
    LeaveChatBar: Chat, "leave the chat bar, keep the draft";
    PasteClipboard: Chat, "paste the clipboard (image or text)";
    DropLastAttachment: Chat, "delete the image marker before the cursor";
    ToggleFocusMode: Views, "focus mode: hide the side column";
    QuickCapture: Tasks, "capture a task";
    Search: Move, "search in this view";
    SearchNext: Move, "next search match";
    SearchPrev: Move, "previous search match";
    PickAgent: Agents, "switch agent";
    NewSideChat: Agents, "ask a side question";
    ToggleSidePanel: Views, "show or hide the side chats";
    NextSideChat: Chat, "next side chat";
    PrevSideChat: Chat, "previous side chat";
    CloseSideChat: Chat, "close this side chat";
    NewTangent: Reading, "ask a tangent (a question outside this project)";
    AttachTangent: Reading, "attach the tangent to a task";
    ShowTangents: Reading, "list tangents to triage";
    TangentOpen: Reading, "read the tangent's latest answer";
    TangentFile: Reading, "file the tangent into a project";
    TangentStart: Reading, "start a task from the tangent";
    TangentDrop: Reading, "drop the tangent";
    ToggleReadingMode: Views, "reading mode: library, reader and Ask";
    LeaveReadingMode: Reading, "leave reading mode";
    LibraryOpen: Reading, "open the library row";
    LibraryToggleFold: Reading, "fold or unfold the library row";
    BrowseProjectLibrary: Reading, "browse another project's library";
    NextCitation: Reading, "next citation";
    PrevCitation: Reading, "previous citation";
    OpenCitation: Reading, "open the citation's finding or source";
    BrowseCitation: Reading, "open the citation's web page";
    ReaderBack: Reading, "back to the previous document";
    AskAboutReport: Reading, "ask about the open report";
    CloseAsk: Reading, "close this Ask session";
    ShowKeys: App, "every key and command (this list)";
    Ignore: App, "does nothing here, on purpose";
    PickCommand: Chat, "pick a slash command or skill";
    PickAny: Move, "find any task, agent or inbox item";
    ShowActivity: Views, "activity feed";
    ShowMessages: Views, "message timeline";
    ShowEfforts: Views, "efforts tree";
    ShowHome: Views, "home: recent projects and actions";
    BackToConversation: Views, "back to the conversation";
    FeedOpen: Views, "open the item's agent";
    NewSlice: Agents, "start a slice (name, then brief)";
    Interrupt: Agents, "interrupt the agent's turn";
    CyclePermissionMode: Agents, "cycle permission mode: auto, acceptEdits, manual";
    PickModel: Agents, "pick the session's model and effort";
    ShowMcp: Agents, "MCP servers of the session";
    McpReconnect: Agents, "reconnect the selected MCP server";
    McpToggle: Agents, "enable or disable the selected MCP server";
    McpLogIn: Agents, "log in to the selected MCP server";
    McpLogOut: Agents, "log out of the selected MCP server";
    McpRefresh: Agents, "refresh MCP servers";
    ShowUsage: Agents, "usage limits of Claude Code and agy (⇥ refresh)";
    TakeOver: Agents, "take the session over in this terminal";
    SwitchProject: Projects, "switch project";
    RegisterProject: Projects, "register this folder as a project";
    NewProject: Projects, "create a project (--research for a research one)";
    SetWorkingDir: Projects, "show or set the project's folder (<path>, --clear for the internal one)";
    MoveRepo: Projects, "re-point a repo you moved ([<repo>] <path>)";
    TaskEditNotes: Tasks, "edit the task's notes in $EDITOR";
    TaskRelate: Tasks, "relate to another task";
    TaskAddDecision: Tasks, "add to the task's decision log";
    ResearchOpen: Tasks, "read the research row";
    ResearchNext: Tasks, "next research row";
    ResearchPrev: Tasks, "previous research row";
    PanelOpen: Views, "open the row (an effort heading: fold or unfold)";
    PanelNextSection: Move, "next section";
    PanelPrevSection: Move, "previous section";
    PanelOpenEffort: Views, "open the row's effort";
    PanelStart: Agents, "start a slice on the queued task";
    TreeOpen: Tasks, "open the agent or task";
    TreeToggleFold: Tasks, "fold or unfold";
    TaskEditTitle: Tasks, "edit the task's title (on a slice: open its worktree in the editor)";
    TaskCycleStatus: Tasks, "cycle status: todo, in progress, done";
    TaskCycleBucket: Tasks, "cycle bucket";
    TaskCyclePLevel: Tasks, "cycle P-level";
    TaskArchive: Tasks, "archive the task";
    EffortNew: Tasks, "create a new effort (:effort new <name> [--kind <kind>] [goal])";
    EffortRename: Tasks, "rename the selected or focused effort";
    EffortGoal: Tasks, "set the effort's goal";
    EffortClose: Tasks, "close the selected or focused effort";
    EffortReopen: Tasks, "reopen a closed effort";
    EffortMoveTask: Tasks, "move the selected task to another effort";
    EffortFocus: Tasks, "focus an effort";
    EffortApproveCriterion: Tasks, "approve the selected acceptance criterion";
    EffortReturnCriterion: Tasks, "send the selected acceptance criterion back";
    EffortAddCriterion: Tasks, "add an acceptance criterion";
    EffortEditGoal: Tasks, "edit the effort's goal";
    StartEffortLead: Tasks, "start an effort lead session (:effort chat)";
    TreeCollapse: Tasks, "fold, or go to the parent";
    TreeExpand: Tasks, "unfold, or go to the first child";
    OpenSliceWorktree: Agents, "open the slice's worktree in the editor";
    CopySliceWorktreePath: Agents, "copy the slice's worktree path";
    HomeOpen: Projects, "open the project or run the action";
    HomeFocusLeft: Projects, "home: focus the chat (left)";
    HomeFocusRight: Projects, "home: focus Needs you and projects (right)";
    HomeSwitchSide: Projects, "home: switch between chat and projects";
    HomeProject1: Projects, "open recent project 1";
    HomeProject2: Projects, "open recent project 2";
    HomeProject3: Projects, "open recent project 3";
    HomeProject4: Projects, "open recent project 4";
    HomeProject5: Projects, "open recent project 5";
    HomeProject6: Projects, "open recent project 6";
    HomeProject7: Projects, "open recent project 7";
    HomeProject8: Projects, "open recent project 8";
    HomeProject9: Projects, "open recent project 9";
    InboxAllow: Inbox, "allow once";
    InboxAllowAlways: Inbox, "allow and add the offered rule";
    InboxDeny: Inbox, "deny";
    InboxDenyWithReason: Inbox, "deny with a reason";
    InboxReply: Inbox, "reply";
    InboxDismiss: Inbox, "dismiss";
    InboxOpen: Inbox, "open the item in full";
    ConfirmAccept: App, "confirm the selected choice";
    ConfirmNext: App, "select the next choice";
    ConfirmPrev: App, "select the previous choice";
    ConfirmToggle: App, "toggle the selected choice";
    ConfirmCancel: App, "cancel the confirm dialog";
}

impl Action {
    /// For `HomeProject1` to `HomeProject9`: which recent project, from 0.
    pub fn home_project(self) -> Option<usize> {
        const PROJECTS: [Action; 9] = [
            Action::HomeProject1,
            Action::HomeProject2,
            Action::HomeProject3,
            Action::HomeProject4,
            Action::HomeProject5,
            Action::HomeProject6,
            Action::HomeProject7,
            Action::HomeProject8,
            Action::HomeProject9,
        ];
        PROJECTS.iter().position(|a| *a == self)
    }

    /// One line saying what the action does.
    pub fn describe(self) -> &'static str {
        self.entry().1
    }

    /// The group the action is listed under.
    pub fn group(self) -> Group {
        self.entry().0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_a_description_and_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for action in Action::ALL {
            assert!(
                !action.describe().trim().is_empty(),
                "{action:?} has no description"
            );
            assert!(seen.insert(*action), "{action:?} is listed twice");
        }
    }
}
