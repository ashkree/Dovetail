import { Box } from "./Box";
import { Field, type FieldProps } from "./Field";
import "./OwnAnswer.css";

export type OwnAnswerProps = FieldProps & {
  /** Its number, when it is the last answer of a question. */
  number?: number;
};

/** Your own words, where an answer is asked for. */
export const OwnAnswer = ({ number, value, placeholder, onChange, ref }: OwnAnswerProps) => (
  <Field look="OwnAnswer">
    {number !== undefined && <Box quiet number>{number}</Box>}
    <input ref={ref} autoComplete="off" aria-label={placeholder} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
  </Field>
);
