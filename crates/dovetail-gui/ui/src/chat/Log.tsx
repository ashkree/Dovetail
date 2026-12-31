import { type Ref, type RefObject, use, useImperativeHandle, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { Chat } from "../gen/Chat";
import type { Row } from "../gen/Row";
import { pressWords } from "../page/open";
import type { Area } from "../parts/area";
import { Fold } from "../parts/Fold";
import { Message } from "../parts/Message";
import { Pictures } from "../parts/Pictures";
import { Thread, type ThreadItem } from "../parts/Thread";
import { OpenPicture } from "../picture/FullPicture";
import { useDoes } from "../useKeys";
import { useRows } from "./useRows";

/** What the message box asks of the log. */
export type LogHandle = {
  /** Goes to the end of the chat; after sending, to where the answer will come. */
  toEnd(follow: "answer" | "end"): void;
};
type LogProps = {
  chat: Chat;
  onEnd(atEnd: boolean): void;
  /** The page it is on; without one it is the open chat. */
  part?: RefObject<HTMLElement | null>;
  ref: Ref<LogHandle>;
};

/** The messages, on one line. */
export function Log({ chat, onEnd, part, ref }: LogProps) {
  const box = useRef<HTMLDivElement>(null);
  const show = use(OpenPicture);
  const { shown, atEnd, look, toEnd, toStart } = useRows(chat, box);
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  useImperativeHandle(ref, () => ({ toEnd }), [toEnd]);
  const end = () => toEnd("end");
  useDoes(part ? { first: toStart, last: end } : { top: toStart, bottom: end }, part);

  const reported = useRef(true);
  if (reported.current !== atEnd) {
    reported.current = atEnd;
    queueMicrotask(() => onEnd(atEnd));
  }

  const them: Area = { name: chat.name, tone: chat.tone ?? "grey", picture: chat.tone ? undefined : chat.idea ? "bulb" : "compass" };
  const fold = (id: number) => {
    flushSync(() => setOpen((old) => new Set(old.has(id) ? [...old].filter((o) => o !== id) : [...old, id])));
    look();
  };

  const item = (row: Row): ThreadItem => {
    const folded = row.fold !== null && !open.has(row.id);
    const words = folded ? undefined : row.html;
    const title = row.fold !== null && <Fold open={!folded} onPress={() => fold(row.id)}>{row.fold}</Fold>;
    if (row.from === "note") {
      return {
        key: row.id,
        row: true,
        ends: !row.goes_on,
        children: <div className="note">{title}{words && <div className="words" dangerouslySetInnerHTML={{ __html: words }} />}</div>,
      };
    }
    return {
      key: row.id,
      mine: row.from === "me",
      follows: !row.starts,
      goesOn: row.goes_on,
      answer: row.from === "them" && row.fold === null,
      children: <Message from={row.from === "me" ? "me" : { ...them, name: row.starts ? them.name : "" }} html={words}>{title}{row.pictures.length > 0 && <Pictures pictures={row.pictures} onOpen={show} />}</Message>,
    };
  };
  const rows = shown?.rows.map(item) ?? [];

  return (
    <div className="Log" data-moves data-scrolls ref={box} onScroll={look} onClick={(e) => pressWords(e.nativeEvent, chat.agent)} onAuxClick={(e) => pressWords(e.nativeEvent, chat.agent)} tabIndex={0} role="log" aria-label={`Chat with ${chat.name}`}>
      <Thread items={rows} above={shown?.above || shown?.chat.older} below={shown?.below} />
    </div>
  );
}
