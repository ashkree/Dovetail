import { Kbd } from "./Kbd";
import "./KeyHints.css";

export type KeyHintsProps = { keys: [keys: string, does: string][] };

/** The keys that work right now. Several keys for one thing are parted by a space: "j k". */
export const KeyHints = ({ keys }: KeyHintsProps) => (
  <div className="KeyHints">
    {keys.map(([names, does]) => <span key={names}>{names.split(" ").map((k) => <Kbd key={k}>{k}</Kbd>)}{does}</span>)}
  </div>
);
