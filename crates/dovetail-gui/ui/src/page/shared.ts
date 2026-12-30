import { useEffect, useRef, useState } from "react";

/** What is asked takes no answer for this long (ms), so a second press never answers one unread. */
export const UNREAD = 500;

/** Whether the page's body, which gets `body` and `look`, has more below. */
export function useMore() {
  const [more, setMore] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const look = () => {
    const el = body.current!;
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
  return { body, more, look };
}
