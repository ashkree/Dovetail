import type { ReactNode } from "react";
import { Pressable, type PressableProps } from "./Pressable";
import "./Row.css";

export type RowProps = PressableProps & {
  lead?: ReactNode;
  title: ReactNode;
  note?: ReactNode;
  right?: ReactNode;
  /** Something under the words, such as the progress. */
  under?: ReactNode;
};

/** A line you can press, from edge to edge. */
export const Row = ({ look, lead, title, note, right, under, ...press }: RowProps & { look: string }) => (
  <Pressable {...press} look={`Row${lead ? " leads" : ""}${note ? " two" : ""}${under ? " tall" : ""} ${look}`}>
    {lead && <span className="lead">{lead}</span>}
    <span className="body">
      <span className="top">
        <span className="title">{title}</span>
        {right && <span className="right">{right}</span>}
      </span>
      {note && <span className="note">{note}</span>}
      {under}
    </span>
  </Pressable>
);
