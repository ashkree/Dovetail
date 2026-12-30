import type { ReactNode, Ref } from "react";
import type { Choice } from "../gen/Choice";
import { Heading } from "./Heading";
import { OptionRow } from "./OptionRow";
import { OwnAnswer } from "./OwnAnswer";
import "./Question.css";

export type QuestionProps = {
  title: string;
  why?: string;
  options: Choice[];
  /** An option was pressed; `number` counts from one. */
  onPick(number: number): void;
  /** The user's own words, the last answer. */
  own: { value: string; picked: boolean; onChange(value: string): void; onSend(): void; ref: Ref<HTMLInputElement> };
  /** Ways to talk about it. */
  children?: ReactNode;
};

/** A question for the user: never looks like its answers. */
export const Question = ({ title, why, options, onPick, own, children }: QuestionProps) => (
  <div className="Question">
    <Heading level={2}>{title}</Heading>
    {why && <p className="why">{why}</p>}
    <div className="Options">
      {options.map((o, i) => (
        <OptionRow key={i} number={i + 1} title={o.label} note={o.why} hint={o.hint} picked={o.picked} onPress={() => onPick(i + 1)} />
      ))}
      <OwnAnswer
        ref={own.ref}
        number={options.length + 1}
        picked={own.picked}
        value={own.value}
        placeholder={options.length > 0 ? "Or say it your own way" : "Your answer"}
        onChange={own.onChange}
        onSend={own.onSend}
      />
    </div>
    {children}
  </div>
);
