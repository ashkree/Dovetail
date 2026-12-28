import type { Tone } from "./area";
import "./ProgressStrip.css";

/** Drawn is done, moving is being worked on, still and orange waits for the user, faint is to come. */
export type Step = "done" | "run" | "held" | "next";
export type ProgressStripProps = { tone: Tone; steps: Step[]; width?: number };

const HEIGHT = 34;
const RAILS = [-1, 0, 1];
const round = (n: number) => Math.round(n * 10) / 10;
/** How far along the strip a step ends: they get wider as they come closer. */
const depth = (part: number) => (1 / (1 - part * 0.45) - 1) / (1 / 0.55 - 1);

/** How far a job is, one piece for each step. */
export const ProgressStrip = ({ tone, steps, width = 250 }: ProgressStripProps) => {
  const x = (part: number) => round(1.5 + (width - 3) * depth(part));
  const y = (part: number, rail: number) => round(HEIGHT / 2 + rail * (3.5 + 12.5 * depth(part)));
  const post = (part: number) => `M${x(part)} ${y(part, -1)}V${y(part, 1)}`;
  return (
    <svg className={`ProgressStrip ${tone}`} viewBox={`0 0 ${width} ${HEIGHT}`} style={{ width }} aria-hidden="true">
      <g className="done"><path className="drawn" pathLength="1" d={post(0)} /></g>
      {steps.map((step, i) => {
        const from = i / steps.length, to = (i + 1) / steps.length;
        const rails = RAILS.map((r) => `M${x(from)} ${y(from, r)}L${x(to)} ${y(to, r)}`);
        return (
          <g key={i} className={step}>
            <path className="faint" d={rails.join("") + post(to)} />
            {rails.map((d) => <path key={d} className="drawn" pathLength="1" d={d} />)}
            <path className="drawn post" pathLength="1" d={post(to)} />
            {step === "run" && rails.map((d) => <path key={d} className="light" pathLength="1" d={d} />)}
            <path className="node" d={RAILS.map((r) => `M${x(to)} ${y(to, r)}h.01`).join("")} />
          </g>
        );
      })}
    </svg>
  );
};
