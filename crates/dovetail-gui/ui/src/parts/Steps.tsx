import type { ReactNode } from "react";
import { StepRow, type StepRowProps } from "./StepRow";
import "./Steps.css";

/** Without `row`, only what stands under it shows: the same tree, whether one step or many. */
export type Step = { id: number; row?: StepRowProps; under?: ReactNode };
export type StepsProps = { steps: Step[] };

/** Steps on one line, in order. */
export const Steps = ({ steps }: StepsProps) => (
  <ol className="Steps">
    {steps.map(({ id, row, under }) => (
      <li key={id} className={row?.state}>
        {row && <StepRow {...row} />}
        {under && <div className="under">{under}</div>}
      </li>
    ))}
  </ol>
);
