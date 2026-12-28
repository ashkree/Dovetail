import "./Mark.css";

const ring = <circle cx="8" cy="8" r="5.7" />;
/** Each state: its name for screen readers, and its shape. The shape says it too, not only the colour. */
const MARKS = {
  plan: ["Not started", ring],
  wait: ["Next, or waiting for its turn", <>{ring}<circle cx="8" cy="8" r="2" fill="currentColor" stroke="none" /></>],
  run: ["Working", <><circle cx="8" cy="8" r="5.7" opacity=".3" /><circle className="turn" cx="8" cy="8" r="5.7" strokeDasharray="11 40" /></>],
  need: ["Needs you", <path fill="currentColor" d="M8 2.2 13.8 8 8 13.8 2.2 8z" />],
  done: ["Finished", <path d="m3.5 8.6 3.1 3 5.9-6.9" />],
  bad: ["Went wrong", <>{ring}<path d="M8 5v3.6M8 11.1h.01" /></>],
} as const;
export type State = keyof typeof MARKS;
export type MarkProps = { state: State };

/** The state of something. */
export const Mark = ({ state }: MarkProps) => (
  <span className={`Mark ${state}`} role="img" aria-label={MARKS[state][0]}><svg viewBox="0 0 16 16">{MARKS[state][1]}</svg></span>
);
