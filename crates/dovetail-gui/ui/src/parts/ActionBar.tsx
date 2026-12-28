import type { ReactNode } from "react";
import "./ActionBar.css";

export type ActionBarProps = { question: string; children: ReactNode };

/** The decision at the end of a page. */
export const ActionBar = ({ question, children }: ActionBarProps) => (
  <div className="ActionBar">
    <b>{question}</b>
    <div>{children}</div>
  </div>
);
