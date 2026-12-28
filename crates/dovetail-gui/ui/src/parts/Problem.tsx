import type { ReactNode } from "react";
import { Mark } from "./Mark";
import "./Problem.css";

export type ProblemProps = { title: string; text: string; children?: ReactNode };

/** What went wrong in plain words, and the way out: its buttons. */
export const Problem = ({ title, text, children }: ProblemProps) => (
  <div className="Problem" role="alert">
    <Mark state="bad" />
    <div><b>{title}</b><p>{text}</p>{children && <div className="ways">{children}</div>}</div>
  </div>
);
