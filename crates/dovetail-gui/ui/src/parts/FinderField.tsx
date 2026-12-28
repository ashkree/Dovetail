import { Field, type FieldProps } from "./Field";
import { Icon } from "./Icon";
import "./FinderField.css";

export type FinderFieldProps = FieldProps;

/** What you are looking for. */
export const FinderField = ({ value, placeholder, onChange, ref }: FinderFieldProps) => (
  <Field look="FinderField">
    <Icon name="find" big />
    <input ref={ref} autoComplete="off" spellCheck={false} aria-label={placeholder} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
  </Field>
);
