import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { type Do, KEYS, type Place } from "./keys";

/** What the screens do for each `Do`. `key` is the one that was pressed. */
export type Does = Partial<Record<Do, (key: string) => void>>;

/** How long (ms) the first of two keys waits for the second, as in the terminal app. */
const SEQUENCE = 1000;
/** How far (px) j and k scroll when nothing to open is in sight. */
const STEP = 120;

const everybody = new Set<{ current: Does }>();

/** Says what this screen does for some keys, as long as it is there. */
export function useDoes(does: Does) {
  const now = useRef(does);
  useLayoutEffect(() => void (now.current = does));
  useLayoutEffect(() => {
    everybody.add(now);
    return () => void everybody.delete(now);
  }, []);
}

const within = (part: string) => !!document.activeElement?.closest(part);

/** Where the keys are now. */
export function place(): Place {
  if (document.querySelector(".over .Ask")) return "ask";
  if (document.querySelector(".Finder")) return "finder";
  if (within("textarea, input")) return "typing";
  return within(".Sidebar") ? "side" : "chat";
}

/** Where the keys are, for what is shown about them. */
export function usePlace(): Place {
  const [now, setNow] = useState(place);
  useEffect(() => {
    // The next element has the focus only after this event.
    const look = () => queueMicrotask(() => setNow(place()));
    document.addEventListener("focusin", look);
    document.addEventListener("focusout", look);
    look();
    return () => {
      document.removeEventListener("focusin", look);
      document.removeEventListener("focusout", look);
    };
  }, []);
  return now;
}

const find = (at: Place, keys: string) => KEYS.find((k) => k.in.includes(at) && k.keys.split(" ").includes(keys))?.does;

let first = { key: "", at: 0 };

function onKeyDown(event: KeyboardEvent) {
  if (event.isComposing || event.metaKey || event.altKey || event.key === "Shift") return;
  const at = place();
  const plain = event.key === " " ? "Space" : event.key;
  // Shift+Enter writes a new line; for letters, Shift is in the letter.
  const key = (event.ctrlKey ? "Ctrl+" : "") + (event.shiftKey && plain.length > 1 ? "Shift+" : "") + plain;
  const two = Date.now() - first.at < SEQUENCE ? `${first.key}>${key}` : key;
  first = { key, at: Date.now() };
  // A question that came by itself is asked beside the chat, whose keys go on working.
  const asked = at === "chat" || at === "side" ? find("ask", key) : undefined;
  for (const does of [asked, find(at, two) ?? find(at, key)]) {
    const it = does && [...everybody].reverse().find((e) => e.current[does]);
    if (!it) continue;
    event.preventDefault();
    first.at = two === key ? first.at : 0;
    it.current[does]!(key);
    return;
  }
}

/** Listens to the keyboard. Once, for the whole window. */
export function useKeys() {
  useEffect(() => {
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, []);
}

/** Takes the keys out of what they are in, back to the chat. */
export const letGo = () => (document.activeElement as HTMLElement | null)?.blur();

const area = () =>
  place() === "side"
    ? { all: document.querySelector(".Sidebar"), scroll: document.querySelector(".Sidebar .sections") }
    : { all: document.querySelector(".ChatPane [data-moves]"), scroll: document.querySelector(".ChatPane [data-scrolls]") };

const stops = (all: Element) =>
  [...all.querySelectorAll<HTMLElement>(".Pressable:not(.is-off), a[href]")].filter((stop) => stop.offsetParent && !stop.closest(".Field"));

/** j and k: to the next thing you can open while it is in sight, else the text scrolls. */
export function move(by: 1 | -1) {
  const { all, scroll } = area();
  if (!all || !scroll) return;
  const view = scroll.getBoundingClientRect();
  const seen = (stop: HTMLElement) => {
    if (!scroll.contains(stop)) return true;
    const at = stop.getBoundingClientRect();
    return at.top >= view.top - 4 && at.bottom <= view.bottom + 4;
  };
  const list = stops(all);
  const here = list.indexOf(document.activeElement as HTMLElement);
  const next = here >= 0 && seen(list[here]!) ? list[here + by] : here >= 0 && by > 0 ? list.find(seen) : list.findLast(seen);
  if (next && seen(next)) return next.focus({ preventScroll: true });
  const was = scroll.scrollTop;
  scroll.scrollBy({ top: by * STEP });
  if (scroll.scrollTop === was) next?.focus();
}

export function page(by: 1 | -1) {
  const { scroll } = area();
  scroll?.scrollBy({ top: by * scroll.clientHeight * 0.85 });
}

/** The first or the last row of the sidebar. */
export function sideEnd(at: 0 | -1) {
  stops(document.querySelector(".Sidebar")!).at(at)?.focus();
}

/** Moves the keys into the sidebar: to what is open, else to the first thing under its top. */
export function toSide() {
  const side = document.querySelector(".Sidebar");
  side?.querySelector<HTMLElement>(".sections .is-open, .sections .Pressable, .Pressable")?.focus();
}

/** Presses what the keys are on. */
export function press() {
  const on = document.activeElement;
  if (on instanceof HTMLElement && on.matches(".Pressable, a[href]")) on.click();
}
