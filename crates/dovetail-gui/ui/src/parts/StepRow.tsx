import { Mark, type State } from "./Mark";
import { Row } from "./Row";
import "./StepRow.css";

export type StepRowProps = {
  state: State;
  title: string;
  /** Under the title: what is going on there, or what was answered. */
  now?: string;
  /** Leave it out for a step that opens nothing. */
  onPress?(): void;
};

/** One step of something. */
export const StepRow = ({ state, title, now, onPress }: StepRowProps) => (
  <Row
    look={state === "plan" ? "StepRow later" : "StepRow"}
    lead={<Mark state={state} />}
    title={title}
    under={now ? <span className="now">{now}</span> : undefined}
    onPress={onPress}
  />
);
