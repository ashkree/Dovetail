import type { ReactNode } from "react";
import "./Pressable.css";

export type PressableProps = {
  /** The keys are here. */
  selected?: boolean;
  /** What it opens is showing. Leave it out for something that opens nothing. */
  open?: boolean;
  /** It waits for the user. */
  waits?: boolean;
  /** Not available. */
  off?: boolean;
  onPress(): void;
};
/** What a part made from Pressable adds: its class names, and a name when it shows no words. */
type Made = { look: string; label?: string; children: ReactNode };

/** The states every part shares, as class names. */
export const states = (p: Partial<PressableProps>) =>
  (p.selected ? " is-selected" : "") + (p.open ? " is-open" : "") + (p.waits ? " is-waits" : "") + (p.off ? " is-off" : "");

/** Everything you can press. The only place that knows how mouse over, selected, open, pressed and off work. */
export const Pressable = ({ look, label, children, onPress, ...state }: PressableProps & Made) => (
  <button
    type="button"
    className={`Pressable Corners ${look}${states(state)}`}
    aria-label={label}
    aria-expanded={state.open}
    aria-disabled={state.off}
    onClick={state.off ? undefined : onPress}
    // A held Enter would press again and again: one press, one thing done.
    onKeyDown={(e) => e.repeat && e.key === "Enter" && e.preventDefault()}
  >
    {children}
  </button>
);
