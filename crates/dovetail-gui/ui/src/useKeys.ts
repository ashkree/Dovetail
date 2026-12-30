import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { type Do, KEYS, type Place } from "./keys";

/** What the screens do for each `Do`. `key` is the one that was pressed. */
export type Does = Partial<Record<Do, (key: string) => void>>;

/** How long (ms) the first of two keys waits for the second, as in the terminal app. */
const SEQUENCE = 1000;
/** How far (px) j and k scroll when nothing to open is in sight. */
const STEP = 120;

type Part = RefObject<HTMLElement | null>;

const everybody = new Set<{ current: Does; part?: Part }>();

/** Says what this screen does for some keys, as long as it is there. With `part`, only while the
    keys are in there, and then before everybody else: two chats can be on the screen. */
export function useDoes(does: Does, part?: Part) {
  const now = useRef(does);
  useLayoutEffect(() => void (now.current = does));
  useLayoutEffect(() => {
    const one = { get current() { return now.current; }, part };
    everybody.add(one);
    return () => void everybody.delete(one);
  }, []);
}

/** Who does it: the screen that came last. */
function whoDoes(does: Do) {
  const can = [...everybody].reverse().filter((one) => one.current[does]);
  return can.find((one) => one.part?.current?.contains(document.activeElement)) ?? can.find((one) => !one.part);
}

const within = (part: string) => !!document.activeElement?.closest(part);

/** Where the keys are now. */
export function place(): Place {
  if (document.querySelector(".over .Ask")) return "ask";
  if (document.querySelector(".FullPicture")) return "picture";
  if (document.querySelector(".Finder")) return "finder";
  if (within(".Question input")) return "own";
  if (within(".Page input")) return "reason";
  if (within("textarea, input")) return "typing";
  if (within(".Page")) return "page";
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
    // What goes away with the keys in it says nothing.
    document.addEventListener("keysgone", look);
    look();
    return () => {
      document.removeEventListener("focusin", look);
      document.removeEventListener("focusout", look);
      document.removeEventListener("keysgone", look);
    };
  }, []);
  return now;
}

const find = (at: Place, keys: string) => KEYS.find((k) => k.in.includes(at) && k.keys.split(" ").includes(keys))?.does;

let first = { key: "", at: 0 };

/** When something was last typed, in Unix milliseconds: nothing opens by itself right after. */
let typed = 0;
export const lastTyped = () => typed;
/** Typing that stops for this long (ms) is over. */
export const PAUSE = 2000;

/** A field with the keys in it went away: what follows was meant for it, until a pause. */
let cut = false;
export function fieldGone() {
  cut = true;
  typed = Date.now();
}

/** Held down, these do nothing more: one press, one answer. `open` presses what the keys are on. */
const ONCE: Do[] = ["open", "allow", "always", "deny", "interrupt", "number", "answer", "explain", "ideas", "dismiss", "browser", "nextTab"];

/** Whether some text is selected, which Ctrl+C then copies. */
function selected() {
  const on = document.activeElement;
  if (on instanceof HTMLTextAreaElement || on instanceof HTMLInputElement) {
    if (on.selectionStart !== on.selectionEnd) return true;
  }
  return !!window.getSelection()?.toString();
}

function onKeyDown(event: KeyboardEvent) {
  if (event.isComposing || event.metaKey || event.altKey || event.key === "Shift") return;
  const at = place();
  const inField = at === "typing" || at === "reason" || at === "own";
  if (cut) {
    cut = !inField && event.key !== "Escape" && !event.ctrlKey && Date.now() - typed < PAUSE;
    if (cut) {
      typed = Date.now();
      return event.preventDefault();
    }
  }
  if (inField) typed = Date.now();
  const plain = event.key === " " ? "Space" : event.key;
  // Shift+Enter writes a new line; for letters, Shift is in the letter.
  const key = (event.ctrlKey ? "Ctrl+" : "") + (event.shiftKey && plain.length > 1 ? "Shift+" : "") + plain;
  if (key === "Ctrl+c" && selected()) return;
  const two = Date.now() - first.at < SEQUENCE ? `${first.key}>${key}` : key;
  first = { key, at: Date.now() };
  // A question that came by itself is asked beside the chat, whose keys go on working.
  const asked = at === "chat" || at === "side" || at === "page" ? find("ask", key) : undefined;
  for (const does of [asked, find(at, two) ?? find(at, key)]) {
    const it = does && whoDoes(does);
    if (!it) continue;
    event.preventDefault();
    if (event.repeat && ONCE.includes(does)) return;
    first.at = two === key ? first.at : 0;
    it.current[does]!(key);
    return;
  }
}

/** Listens to the keyboard. Once, for the whole window. */
export function useKeys() {
  useEffect(() => {
    // Also what is pasted or put together from several keys.
    const wrote = () => (typed = Date.now());
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("input", wrote);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("input", wrote);
    };
  }, []);
}

/** Says that something is going away, and the keys with it: no event of the browser's does. */
export const keysGone = () => queueMicrotask(() => document.dispatchEvent(new Event("keysgone")));

/** Takes the keys out of what they are in, back to the chat. */
export const letGo = () => (document.activeElement as HTMLElement | null)?.blur();

const area = () => {
  const part = (all: string, scroll: string) => ({ all: document.querySelector(all), scroll: document.querySelector(scroll) });
  if (place() === "side") return part(".Sidebar", ".Sidebar .sections");
  if (place() === "page") return part(".Page", ".Page [data-scrolls]");
  return part(".center [data-moves], .center[data-moves]", ".center [data-scrolls]");
};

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
  const next = here >= 0 && seen(list[here]!) ? list[here + by] : by > 0 ? list.find(seen) : list.findLast(seen);
  if (next && seen(next)) return next.focus({ preventScroll: true });
  const was = scroll.scrollTop;
  scroll.scrollBy({ top: by * STEP });
  if (scroll.scrollTop === was) next?.focus();
}

export function page(by: 1 | -1) {
  const { scroll } = area();
  scroll?.scrollBy({ top: by * scroll.clientHeight * 0.85 });
}

/** Scrolls `el` to its top or its end. */
export const scrollToEnd = (el: Element, at: 0 | -1) => el.scrollTo({ top: at === 0 ? 0 : el.scrollHeight });

/** The top or the end of the page. */
export function pageEnd(at: 0 | -1) {
  const { scroll } = area();
  if (scroll) scrollToEnd(scroll, at);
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
