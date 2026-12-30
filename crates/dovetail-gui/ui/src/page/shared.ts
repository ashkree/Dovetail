import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import { keysGone } from "../useKeys";
import { stayOnPage, takeKeys } from "./open";

/** What is asked takes no answer for this long (ms), so a second press never answers one unread. */
export const UNREAD = 500;

/** Whether the page lies over the chat, so talking has to make way for it. */
export const covers = () => matchMedia("(max-width: 800px)").matches;

export const close = () => void act({ do: "close_page", talking: false });
export const copy = (text: string) => void act({ do: "copy", text });

/** Takes the keys to the page when they were asked for, each time `of` changes, and says when
    the page goes. */
export function useKeysOn(page: RefObject<HTMLElement | null>, of: unknown) {
  useEffect(() => {
    if (takeKeys()) page.current!.focus();
  }, [of]);
  useLayoutEffect(() => {
    const shown = page.current!;
    return () => {
      if (shown.contains(document.activeElement)) stayOnPage();
      keysGone();
    };
  }, []);
}

/** Whether the page's body, which gets `body` and `look`, has more below, and the way there. */
export function useMore() {
  const [more, setMore] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const look = () => {
    const el = body.current;
    // The observers may still have something to say when the page has gone.
    if (!el) return;
    setMore(el.scrollHeight - el.scrollTop - el.clientHeight > 4);
  };
  useEffect(() => {
    const seen = new ResizeObserver(look);
    // The body keeps its size while what is in it grows.
    for (const el of [body.current!, ...body.current!.children]) seen.observe(el);
    const made = new MutationObserver(look);
    made.observe(body.current!, { childList: true, subtree: true });
    return () => {
      seen.disconnect();
      made.disconnect();
    };
  }, []);
  const toEnd = () => body.current!.scrollTo({ top: body.current!.scrollHeight });
  return { body, more, look, toEnd };
}
