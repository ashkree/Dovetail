import type { ReactNode } from "react";
import { Heading } from "./Heading";
import "./SideSection.css";

export type SideSectionProps = {
  title: string;
  /** Its name where only pictures fit. */
  short: string;
  note?: string;
  children: ReactNode;
};

/** A part of the sidebar: a line from edge to edge, its name, and what happens to the things in it. */
export const SideSection = ({ title, short, note, children }: SideSectionProps) => (
  <section className="SideSection">
    <header data-short={short}><Heading level={3}>{title}</Heading>{note && <small>{note}</small>}</header>
    {children}
  </section>
);
