import type { ReactNode } from "react";
import type { Area } from "./area";
import { Icon } from "./Icon";
import { Mark } from "./Mark";
// what format.rs writes into the words
import "./Tab.css";
import "./FileLink.css";
import "./CodeBlock.css";
import "./Table.css";
import "./Message.css";

export type MessageProps = {
  /** An empty name shows none: the message goes on with the one above it. */
  from: "me" | Area;
  /** The words, as HTML from `format.rs`: that is where text from outside is made safe. Never pass any other. */
  html?: string;
  /** No words yet: what is happening, such as "Thinking". */
  wait?: string;
  /** Between the name and the words, such as a Fold with what was looked at. */
  children?: ReactNode;
};

/** What somebody said: you on the right, everybody else on the left with a name. */
export const Message = ({ from, html, wait, children }: MessageProps) => (
  <div className={from === "me" ? "Message mine" : "Message"}>
    {from !== "me" && from.name && <div className="who">{from.picture && <Icon name={from.picture} />}{from.name}</div>}
    {children}
    {html && <div className="words" dangerouslySetInnerHTML={{ __html: html }} />}
    {wait && <p className="wait"><Mark state="run" />{wait}</p>}
  </div>
);
