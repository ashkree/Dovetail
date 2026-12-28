// Every key of the window. They follow the terminal app's (crates/dovetail-tui/src/keymap/table.rs).
// `useKeys.ts` finds the key that was pressed in here; the screens say what each thing does.

/** Where the keys are. Each has its own keys: a letter you type is not a command. */
export type Place = "chat" | "side" | "typing" | "finder" | "ask";

/** What a key does. */
export type Do =
  | "down" | "up" | "pageDown" | "pageUp" | "top" | "bottom" | "first" | "last"
  | "open" | "back" | "out" | "type" | "stop" | "send"
  | "side" | "find" | "add" | "project"
  | "next" | "prev" | "pick" | "close"
  | "yes" | "no";

/** Outside a text field. */
const READING: Place[] = ["chat", "side"];

/** `keys`: several for one thing are parted by a space, and "g>g" is one after the other. */
export const KEYS: { in: Place[]; keys: string; does: Do }[] = [
  { in: READING, keys: "j ArrowDown", does: "down" },
  { in: READING, keys: "k ArrowUp", does: "up" },
  { in: [...READING, "typing"], keys: "PageDown", does: "pageDown" },
  { in: [...READING, "typing"], keys: "PageUp", does: "pageUp" },
  { in: ["chat"], keys: "g>g", does: "top" },
  { in: ["chat"], keys: "G", does: "bottom" },
  { in: ["side"], keys: "g>g", does: "first" },
  { in: ["side"], keys: "G", does: "last" },
  { in: READING, keys: "l ArrowRight", does: "open" },
  { in: READING, keys: "h ArrowLeft", does: "back" },
  { in: READING, keys: "Escape", does: "out" },
  { in: READING, keys: "i Ctrl+j", does: "type" },
  { in: READING, keys: "b", does: "side" },
  { in: READING, keys: "Space", does: "find" },
  // on Home
  { in: READING, keys: "a", does: "add" },
  { in: READING, keys: "1 2 3 4 5 6 7 8 9", does: "project" },

  { in: ["typing"], keys: "Enter", does: "send" },
  { in: ["typing"], keys: "Escape Ctrl+k", does: "stop" },

  { in: ["finder"], keys: "ArrowDown Ctrl+j", does: "next" },
  { in: ["finder"], keys: "ArrowUp Ctrl+k", does: "prev" },
  { in: ["finder"], keys: "Enter", does: "pick" },
  { in: ["finder"], keys: "Escape", does: "close" },

  { in: ["ask"], keys: "y", does: "yes" },
  { in: ["ask"], keys: "n Escape", does: "no" },
];

/** The keys shown under the message box. */
export const HINTS: Record<Place, [keys: string, does: string][]> = {
  chat: [["j k", "move"], ["l", "open"], ["i", "type"], ["b", "sidebar"]],
  side: [["j k", "move"], ["l", "open"], ["h", "back to the chat"]],
  typing: [["Enter", "send"], ["Shift+Enter", "new line"], ["Esc", "stop typing"]],
  finder: [],
  ask: [],
};
