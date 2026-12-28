import type { ReactNode } from "react";
import "./Heading.css";

export type HeadingProps = { level: 1 | 2 | 3; children: ReactNode };

/** The name of a page, a question, a section. */
export const Heading = ({ level, children }: HeadingProps) => {
  const Tag = `h${level}` as const;
  return <Tag className={`Heading h${level}`}>{children}</Tag>;
};
