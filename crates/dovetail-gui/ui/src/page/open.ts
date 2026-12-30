import { act } from "../bridge";

/** Set when the user asked for what comes next on the page: the keys go there with it. */
let asked = false;

export const takeKeys = () => {
  const was = asked;
  asked = false;
  return was;
};

const onPage = (item?: number) => document.querySelector<HTMLElement>(item === undefined ? ".Page" : `.Page[data-item="${item}"]`);

/** Shows a request or a question on the page, and puts the keys on it. */
export function openItem(item: number) {
  const there = onPage(item);
  if (there) return there.focus();
  asked = true;
  void act({ do: "open_item", item });
}

/** `n`: to the page if something is on it and the keys are not, else to the next thing that waits. */
export function goNext() {
  const page = onPage();
  if (page && !page.contains(document.activeElement)) return page.focus();
  asked = true;
  void act({ do: "next" });
}

/** A request or a question that opens by itself; `covers`: there is no room beside the chat, so the keys go along. */
export function openByItself(item: number, covers: boolean) {
  asked = covers;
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
