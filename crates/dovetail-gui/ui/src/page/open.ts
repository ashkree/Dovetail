import { act } from "../bridge";
import type { Board } from "../gen/Board";

/** The window is so small that the page lies over the chat. */
export const COVERS = "(max-width: 800px)";

/** When the user asked for what comes next on the page, so that the keys go there with it. */
let asked = 0;
/** What is asked for comes at once, or not at all: `n` may find nothing further. */
const SOON = 1000;

/** Whether the keys go to the page now. They never leave a field with something written in it. */
export const takeKeys = () => {
  const wanted = Date.now() - asked < SOON;
  asked = 0;
  const on = document.activeElement;
  const writing = (on instanceof HTMLTextAreaElement || on instanceof HTMLInputElement) && on.value !== "";
  return wanted && !writing;
};

/** The keys were on a page that is going: the one that takes its place gets them. */
export function stayOnPage() {
  asked = Date.now();
}

const onPage = (item?: number) => document.querySelector<HTMLElement>(item === undefined ? ".Page" : `.Page[data-item="${item}"]`);

/** Shows a request or a question on the page, and puts the keys on it. */
export function openItem(item: number) {
  const there = onPage(item);
  if (there) return there.focus();
  asked = Date.now();
  void act({ do: "open_item", item });
}

/** Shows a research task on the page, and puts the keys on it. */
export function openReport(task: number) {
  const there = document.querySelector<HTMLElement>(`.Page[data-task="${task}"]`);
  if (there) return there.focus();
  asked = Date.now();
  void act({ do: "open_report", task });
}

/** Shows a worker on the page, and puts the keys on it. */
export function openWorker(agent: string) {
  const there = document.querySelector<HTMLElement>(`.Page[data-worker="${CSS.escape(agent)}"]`);
  if (there) return there.focus();
  asked = Date.now();
  void act({ do: "open_worker", agent });
}

/** What a board's page is known by. */
export const boardKey = (board: Board) => (board.is === "task" ? `task ${board.task}` : board.is === "build" ? `build ${board.build}` : board.is);

/** Shows a task, work to try, the goals, the usage limits or the settings on the page, and puts the keys on it. */
export function openBoard(board: Board) {
  const there = document.querySelector<HTMLElement>(`.Page[data-board="${boardKey(board)}"]`);
  if (there) return there.focus();
  asked = Date.now();
  void act({ do: "open_board", board });
}

/** Shows a file that `agent` named, and puts the keys on the page. */
export function openFile(agent: string, path: string, from: number | null = null, to: number | null = null) {
  asked = Date.now();
  void act({ do: "open_file", agent, path, from, to });
}

/** What was pressed in words that `format.rs` wrote: a file, a web link or Copy. Says whether
    it was one of these. `agent`: who wrote them. */
export function pressWords(event: MouseEvent, agent: string) {
  const pressed = (event.target as Element).closest<HTMLElement>("a[href], [data-file], [data-do=copy]");
  if (!pressed) return false;
  event.preventDefault();
  if (event.button !== 0 && !(pressed instanceof HTMLAnchorElement)) return true;
  if (pressed instanceof HTMLAnchorElement) void act({ do: "open_link", url: pressed.href });
  else if (pressed.dataset.file !== undefined) {
    const { file, from, to } = pressed.dataset;
    openFile(agent, file!, from ? Number(from) : null, to ? Number(to) : null);
  } else {
    void act({ do: "copy", text: pressed.closest(".CodeBlock")!.querySelector("code")!.textContent });
    pressed.textContent = "Copied";
    setTimeout(() => (pressed.textContent = "Copy"), 1500);
  }
  return true;
}

/** `n`: to the page if something is on it and the keys are not, else to the next thing that waits. */
export function goNext() {
  const page = onPage();
  if (page && !page.contains(document.activeElement)) return page.focus();
  asked = Date.now();
  void act({ do: "next" });
}

/** A request or a question that opens by itself; `covers`: there is no room beside the chat, so the keys go along. */
export function openByItself(item: number, covers: boolean) {
  asked = covers ? Date.now() : 0;
  void act({ do: "open_item", item });
}

/** Whose message box the keys are on their way to. */
let box: string | null = null;

/** Puts the keys in the message box of `agent`'s chat, as soon as that is on the screen. */
export function toBox(agent: string) {
  box = agent;
  intoBox();
}

/** Puts the keys in the message box of the idea that is being started, once its chat is there. */
let toStart = false;
export const toNewIdea = () => void (toStart = true);
/** An idea's chat opened. */
export function ideaOpened(agent: string) {
  if (toStart) toBox(agent);
  toStart = false;
}

/** Shows an idea: its chat, with the keys in its message box, and its page. */
export function openIdea(idea: number, agent = `idea-${idea}`) {
  toBox(agent);
  void act({ do: "open_idea", idea, page: !matchMedia(COVERS).matches });
}

/** Called after every change of the screen, until the keys have arrived. */
export function intoBox() {
  if (box === null) return;
  const to = document.querySelector<HTMLTextAreaElement>(`.Writer[data-agent="${CSS.escape(box)}"] textarea`);
  to?.focus();
  if (to && document.activeElement === to) box = null;
}
