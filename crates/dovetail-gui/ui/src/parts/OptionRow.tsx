import { Box } from "./Box";
import { Row } from "./Row";
import "./OptionRow.css";

export type OptionRowProps = {
  /** The key that picks it. */
  number: number;
  title: string;
  note?: string;
  /** Beside the title: what the agent would pick, or how the answer got there. */
  hint?: string | null;
  /** It is the one picked. */
  picked: boolean;
  onPress(): void;
};

/** One answer to a question. */
export const OptionRow = ({ number, title, note, hint, picked, onPress }: OptionRowProps) => (
  <Row
    look={picked ? "OptionRow is-open" : "OptionRow"}
    lead={<Box number>{number}</Box>}
    title={<>{title}{hint && <small>{hint}</small>}</>}
    note={note || undefined}
    right={picked ? "picked" : undefined}
    onPress={onPress}
  />
);
