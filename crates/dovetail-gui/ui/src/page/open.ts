import { act } from "../bridge";

/** Set when the user asked for what comes next on the page: the keys go there with it. */
let asked = false;

export const takeKeys = () => {
  const was = asked;
  asked = false;
  return was;
};

const onPage = (item?: number) => document.querySelector<HTMLElement>(item === undefined ? ".Page" : `.Page[data-item="${item}"]`);

/** Shows a request on the page, and puts the keys on it. */
export function openRequest(item: number) {
  const there = onPage(item);
  if (there) return there.focus();
  asked = true;
  void act({ do: "open_request", item });
}

/** `n`: to the page if a request is on it and the keys are not, else to the next thing that waits. */
export function goNext() {
  const page = onPage();
  if (page && !page.contains(document.activeElement)) return page.focus();
  asked = true;
  void act({ do: "next" });
}

/** A request that opens by itself; `covers`: there is no room beside the chat, so the keys go along. */
export function openByItself(item: number, covers: boolean) {
  asked = covers;
  void act({ do: "open_request", item });
}
