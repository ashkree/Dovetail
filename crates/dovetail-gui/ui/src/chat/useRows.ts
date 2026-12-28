import { type RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { act, chatSlice } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { Row } from "../gen/Row";
import type { Slice } from "../gen/Slice";

/** Rows in the page at first, and how many more when they are too short to fill the screen. Rust sets the most. */
const SIZE = 16;
const MORE = 8;
const MOST = 48;
/** This close to an end of the rows (px), the next ones are fetched. */
const NEAR = 800;
/** This close to the end of the chat (px) counts as being there. */
const THERE = 24;
/** Asks for the newest rows, and for the first ones that are loaded. */
const NEWEST = 0xffffffff;
const OLDEST = 0;
/** The space above an answer that has reached the top of the screen (px). */
const AIR = 16;

/** The rows, and the chat they belong to: put on screen together, so that "Thinking" gives way to the first words at once. */
type Shown = Slice & { chat: Chat };

/** Whether new messages move the text: not while reading; up to the top of an answer; always to the very end. */
type Follow = false | "answer" | "end";

const items = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>("li[data-key]")];

/** The row in the middle of the screen. */
function middle(el: HTMLElement): number | undefined {
  const at = el.getBoundingClientRect().top + el.clientHeight / 2;
  const rows = items(el).filter((li) => Number(li.dataset.key));
  return Number((rows.find((li) => li.getBoundingClientRect().bottom > at) ?? rows.at(-1))?.dataset.key) || undefined;
}

/** The first row on screen that stays in the page, and where it is. */
function anchor(el: HTMLElement, next: Row[]) {
  const edge = el.getBoundingClientRect().top;
  const stays = new Set(next.map((row) => String(row.id)));
  const li = items(el).find((li) => stays.has(li.dataset.key!) && li.getBoundingClientRect().bottom > edge);
  return li && { key: li.dataset.key!, top: li.getBoundingClientRect().top };
}

/**
 * The few rows of a chat that are near the screen. What is being read never moves: not when rows come and go around it,
 * not when older messages load, and not while an answer grows below it. At the end of the chat a new answer comes up
 * until its first line is at the top of the screen; from there on it grows out of sight.
 */
export function useRows(chat: Chat, box: RefObject<HTMLDivElement | null>) {
  const [shown, setShown] = useState<Shown>();
  const [atEnd, setAtEnd] = useState(true);
  const now = useRef({
    chat,
    shown,
    follow: "answer" as Follow,
    size: SIZE,
    /** The row last asked for. */
    around: 0,
    busy: false,
    again: false,
    /** On the way to the first message. */
    start: false,
    /** The first message when older ones were last asked for: ask once. */
    asked: 0,
  }).current;
  now.chat = chat;
  now.shown = shown;

  const settle = useCallback(() => {
    const el = box.current;
    if (!el || !now.follow) return;
    const bottom = el.scrollHeight - el.clientHeight;
    const last = items(el).at(-1);
    const answer = now.follow === "answer" && last?.dataset.answer !== undefined;
    // Never back up: the user may have gone on reading.
    el.scrollTop = Math.max(el.scrollTop, answer ? Math.min(bottom, last!.offsetTop - AIR) : bottom);
  }, [box, now]);

  const refresh = useCallback(async () => {
    if (now.busy) {
      now.again = true;
      return;
    }
    now.busy = true;
    try {
      do {
        now.again = false;
        if (!box.current) return;
        now.around = now.follow ? NEWEST : now.start ? OLDEST : (middle(box.current) ?? NEWEST);
        const next = await chatSlice(now.chat.agent, now.around, now.size);
        const el = box.current;
        if (!el) return;
        const kept = anchor(el, next.rows);
        flushSync(() => setShown({ ...next, chat: now.chat }));
        if (now.follow && !next.below) settle();
        else if (now.start) {
          now.start = false;
          el.scrollTop = 0;
        }
        else if (kept) {
          const li = el.querySelector(`li[data-key="${kept.key}"]`)!; // `anchor` took it from the new rows
          el.scrollTop += li.getBoundingClientRect().top - kept.top;
        }
        if ((next.above || next.below) && now.size < MOST && el.scrollHeight < 3 * el.clientHeight) {
          now.size += MORE;
          now.again = true;
        }
      } while (now.again);
    } finally {
      now.busy = false;
    }
    look();
  }, [box, now, settle]);

  /** Looks where the screen is in the chat, and fetches what comes next. */
  const look = useCallback(() => {
    const el = box.current;
    if (!el || !now.shown) return;
    const left = el.scrollHeight - el.clientHeight - el.scrollTop;
    const end = left < THERE && !now.shown.below;
    now.follow = end ? now.follow || "end" : false;
    setAtEnd(end);
    const top = el.scrollTop < NEAR;
    if ((top && now.shown.above) || (left < NEAR && now.shown.below)) {
      if (!now.follow && middle(el) !== now.around) void refresh();
    } else if (top && now.chat.older && now.shown.rows.length) {
      const first = now.shown.rows[0]!.id;
      if (now.asked === first) return;
      now.asked = first;
      void act({ do: "load_older", agent: now.chat.agent });
    }
  }, [box, now, refresh]);

  useEffect(() => void refresh(), [chat, refresh]);

  // The message box grew, the window changed, the letters arrived.
  useLayoutEffect(() => {
    const sizes = new ResizeObserver(settle);
    sizes.observe(box.current!);
    sizes.observe(box.current!.firstElementChild!);
    return () => sizes.disconnect();
  }, [box, settle]);

  /** Goes to the end: to read on, or to wait for the answer to something just sent. */
  const toEnd = useCallback(
    (follow: "answer" | "end") => {
      now.follow = follow;
      if (now.shown?.below) void refresh();
      else {
        const el = box.current!;
        el.scrollTop = el.scrollHeight;
      }
    },
    [box, now, refresh],
  );

  /** Goes to the first message that is loaded. Older ones then load, and it stays where it is. */
  const toStart = useCallback(() => {
    now.follow = false;
    now.start = true;
    void refresh();
  }, [now, refresh]);

  return { shown, atEnd, look, toEnd, toStart };
}
