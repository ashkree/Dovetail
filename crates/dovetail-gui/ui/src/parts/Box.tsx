import type { ReactNode } from "react";
import type { Tone } from "./area";
import "./Box.css";

export type BoxProps = { tone?: Tone; quiet?: boolean; number?: boolean; children: ReactNode };

/** An outlined square for a number, a letter or a picture. */
export const Box = ({ tone, quiet, number, children }: BoxProps) => (
  <span className={["Box", tone, quiet && "quiet", number && "number"].filter(Boolean).join(" ")}>{children}</span>
);
