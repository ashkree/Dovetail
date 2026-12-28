import { type MouseEvent, type Ref, useImperativeHandle, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { act } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { Row } from "../gen/Row";
import type { Area } from "../parts/area";
import { Fold } from "../parts/Fold";
import { Message } from "../parts/Message";
import { Thread, type ThreadItem } from "../parts/Thread";
import { useDoes } from "../useKeys";
import { useRows } from "./useRows";

/** What the message box asks of the log. */
export type LogHandle = {
  /** Goes to the end of the chat; after sending, to where the answer will come. */
  toEnd(follow: "answer" | "end"): void;
};
type LogProps = {
  chat: Chat;
  /** Whether anybody is there: without a connection nothing says that it is working. */
  connected: boolean;
  onEnd(atEnd: boolean): void;
  ref: Ref<LogHandle>;
};

/** A link opens in the browser, and Copy copies: format.rs writes both into the words. */
function press(event: MouseEvent) {
  const pressed = (event.target as Element).closest<HTMLElement>("a[href], [data-do=copy]");
  if (!pressed) return;
  event.preventDefault();
  if (pressed instanceof HTMLAnchorElement) return void act({ do: "open_link", url: pressed.href });
  void act({ do: "copy", text: pressed.closest(".CodeBlock")!.querySelector("code")!.textContent });
  pressed.textContent = "Copied";
  setTimeout(() => (pressed.textContent = "Copy"), 1500);
}

/** The messages, on one line. */
export function Log({ chat, connected, onEnd, ref }: LogProps) {
  const box = useRef<HTMLDivElement>(null);
  const { shown, atEnd, look, toEnd, toStart } = useRows(chat, box);
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  useImperativeHandle(ref, () => ({ toEnd }), [toEnd]);
  useDoes({ top: toStart, bottom: () => toEnd("end") });

  const reported = useRef(true);
  if (reported.current !== atEnd) {
    reported.current = atEnd;
    queueMicrotask(() => onEnd(atEnd));
  }

  const them: Area = { name: chat.name, tone: chat.tone ?? "grey", picture: chat.tone ? undefined : "compass" };
  const fold = (id: number) => {
    flushSync(() => setOpen((old) => new Set(old.has(id) ? [...old].filter((o) => o !== id) : [...old, id])));
    look();
  };

  const wait = connected && !shown?.below && shown?.chat.wait;
  const last = shown?.rows.at(-1);
  const item = (row: Row): ThreadItem => {
    const goesOn = row.goes_on || (row === last && row.from === "them" && !!wait);
    const folded = row.fold !== null && !open.has(row.id);
    const words = folded ? undefined : row.html;
    const title = row.fold !== null && <Fold open={!folded} onPress={() => fold(row.id)}>{row.fold}</Fold>;
    if (row.from === "note") {
      return {
        key: row.id,
        row: true,
        ends: !goesOn,
        children: <div className="note">{title}{words && <div className="words" dangerouslySetInnerHTML={{ __html: words }} />}</div>,
      };
    }
    return {
      key: row.id,
      mine: row.from === "me",
      follows: !row.starts,
      goesOn,
      answer: row.from === "them" && row.fold === null,
      children: <Message from={row.from === "me" ? "me" : { ...them, name: row.starts ? them.name : "" }} html={words}>{title}</Message>,
    };
  };
  const rows = shown?.rows.map(item) ?? [];
  if (wait) {
    const starts = last?.from !== "them";
    rows.push({ key: "wait", follows: !starts, children: <Message from={{ ...them, name: starts ? them.name : "" }} wait={wait} /> });
  }

  return (
    <div className="Log" data-moves data-scrolls ref={box} onScroll={look} onClick={press} onAuxClick={press} tabIndex={0} role="log" aria-label={`Chat with ${chat.name}`}>
      <Thread items={rows} above={shown?.above || shown?.chat.older} below={shown?.below} />
    </div>
  );
}
