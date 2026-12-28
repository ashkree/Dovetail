import type { ReactNode } from "react";
import { Mark, type State } from "./Mark";
import "./Thread.css";

export type ThreadItem = {
  key: string | number;
  /** A one-line row, which sits closer to its neighbours than a message. */
  row?: boolean;
  /** Your own message: its dot is bright. */
  mine?: boolean;
  /** Goes on with what the item above it says: no dot, and the line runs through. */
  follows?: boolean;
  /** The item below follows this one, so it sits closer. */
  goesOn?: boolean;
  /** The last row before a message: leaves the space a message would. */
  ends?: boolean;
  /** Words of an answer: the chat stops moving once its first line is at the top of the screen. */
  answer?: boolean;
  mark?: State;
  /** A build leaves the line here, or runs beside it. Nothing of it moves in the chat. */
  build?: "leaves" | "beside";
  children: ReactNode;
};
export type ThreadProps = {
  items: ThreadItem[];
  /** The chat goes on above or below what is in the page, so the line does too. */
  above?: boolean;
  below?: boolean;
};

const look = (i: ThreadItem) =>
  [i.row && "row", i.mine && "mine", i.follows && "follows", i.goesOn && "goesOn", i.ends && "ends", i.mark && "marked", i.build].filter(Boolean).join(" ");

/** The one line everything in a chat hangs on. */
export const Thread = ({ items, above, below }: ThreadProps) => {
  // the line ends at the last dot, however many items go on from there
  const end = below ? items.length : items.findLastIndex((item) => !item.follows);
  return (
    <ol className={`Thread${above ? " above" : ""}${below ? " below" : ""}`}>
      {items.map((item, i) => (
        <li key={item.key} data-key={item.key} data-answer={item.answer || undefined} className={look(item) + (i >= end ? " end" : "")}>
          {item.mark ? <Mark state={item.mark} /> : <i className="dot" />}
          {item.children}
        </li>
      ))}
    </ol>
  );
};
