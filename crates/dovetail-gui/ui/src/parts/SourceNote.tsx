import type { ReactNode } from "react";
import "./SourceNote.css";

export type SourceNoteProps = {
  title: string;
  at: string;
  /** What kind of text it is, when it is not the source itself. */
  kind?: string;
  text?: string;
  /** What can be done with it. */
  children?: ReactNode;
};

/** What a source says, and where it is. All of it is untrusted: it goes in as text. */
export const SourceNote = ({ title, at, kind, text, children }: SourceNoteProps) => (
  <span className="SourceNote">
    <b>{title}</b>
    {at && <small>{at}</small>}
    {kind && <p className="kind">{kind}</p>}
    {text && <p>{text}</p>}
    {children && <span className="ways">{children}</span>}
  </span>
);
