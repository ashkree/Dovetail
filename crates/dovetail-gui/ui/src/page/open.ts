import { act } from "../bridge";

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

const onPage = (item?: number) => document.querySelector<HTMLElement>(item === undefined ? ".Page" : `.Page[data-item="${item}"]`);

/** Shows a request or a question on the page, and puts the keys on it. */
export function openItem(item: number) {
  const there = onPage(item);
  if (there) return there.focus();
  asked = Date.now();
  void act({ do: "open_item", item });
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

/** Called after every change of the screen, until the keys have arrived. */
export function intoBox() {
  if (box === null) return;
  const to = document.querySelector<HTMLTextAreaElement>(`.Writer[data-agent="${CSS.escape(box)}"] textarea`);
  to?.focus();
  if (to && document.activeElement === to) box = null;
}
