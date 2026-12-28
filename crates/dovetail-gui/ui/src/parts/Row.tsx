import type { ReactNode } from "react";
import { Pressable, type PressableProps, states } from "./Pressable";
import "./Row.css";

export type RowProps = Omit<PressableProps, "onPress"> & {
  /** Leave it out for a row that opens nothing: it cannot be pressed then. */
  onPress?(): void;
  lead?: ReactNode;
  title: ReactNode;
  note?: ReactNode;
  right?: ReactNode;
  /** Something under the words, such as the progress. */
  under?: ReactNode;
};

/** A line you can press, from edge to edge. */
export const Row = ({ look, lead, title, note, right, under, onPress, ...state }: RowProps & { look: string }) => {
  const classes = `Row${lead ? " leads" : ""}${note ? " two" : ""}${under ? " tall" : ""} ${look}`;
  const inside = (
    <>
      {lead && <span className="lead">{lead}</span>}
      <span className="body">
        <span className="top">
          <span className="title">{title}</span>
          {right && <span className="right">{right}</span>}
        </span>
        {note && <span className="note">{note}</span>}
        {under}
      </span>
    </>
  );
  return onPress ? <Pressable {...state} onPress={onPress} look={classes}>{inside}</Pressable> : <div className={classes + states(state)}>{inside}</div>;
};
