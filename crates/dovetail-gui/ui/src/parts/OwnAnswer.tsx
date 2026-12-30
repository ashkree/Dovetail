import { Box } from "./Box";
import { Field, type FieldProps } from "./Field";
import { IconButton } from "./IconButton";
import "./OwnAnswer.css";

export type OwnAnswerProps = FieldProps & {
  /** Its number, when it is the last answer of a question. */
  number?: number;
  /** What stands in it is the picked answer. */
  picked?: boolean;
  /** Sends what stands in it; leave it out where a button beside it does that. */
  onSend?(): void;
};

/** Your own words, where an answer is asked for. */
export const OwnAnswer = ({ number, picked, value, placeholder, onChange, onSend, ref }: OwnAnswerProps) => (
  <Field look={picked ? "OwnAnswer is-open" : "OwnAnswer"}>
    {number !== undefined && <Box quiet number>{number}</Box>}
    <input ref={ref} autoComplete="off" aria-label={placeholder} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
    {picked && <span className="said">picked</span>}
    {onSend && value.trim() !== "" && !picked && <IconButton icon="up" label="Answer with this" onPress={onSend} />}
  </Field>
);
