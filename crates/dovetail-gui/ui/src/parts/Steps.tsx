import type { ReactNode } from "react";
import { StepRow, type StepRowProps } from "./StepRow";
import "./Steps.css";

export type Step = StepRowProps & { id: number; under?: ReactNode };
export type StepsProps = { steps: Step[] };

/** Steps on one line, in order. */
export const Steps = ({ steps }: StepsProps) => (
  <ol className="Steps">
    {steps.map(({ id, under, ...row }) => (
      <li key={id} className={row.state}>
        <StepRow {...row} />
        {under && <div className="under">{under}</div>}
      </li>
    ))}
  </ol>
);
