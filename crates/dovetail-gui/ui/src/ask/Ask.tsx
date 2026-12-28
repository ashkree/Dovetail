import { useEffect, useRef } from "react";
import type { Question } from "../gen/Question";
import { Button } from "../parts/Button";
import { Heading } from "../parts/Heading";
import { Mark } from "../parts/Mark";
import { Message } from "../parts/Message";
import { useDoes, usePlace } from "../useKeys";
import "./Ask.css";

type AskProps = {
  question: Question;
  /** Nothing else can be done before it is answered. Otherwise it stands above the message box and waits. */
  first?: boolean;
  onAnswer(yes: boolean): void;
};

/** A question with two answers, y and n. It never takes a key while you type. */
export function Ask({ question, first, onAnswer }: AskProps) {
  const box = useRef<HTMLDivElement>(null);
  const typing = usePlace() === "typing";
  useDoes({ yes: () => onAnswer(true), no: () => onAnswer(false) });
  useEffect(() => {
    if (first) box.current!.focus();
  }, [first]);

  const ask = (
    <div className={`Ask${first ? " first" : ""}`} ref={box} tabIndex={-1} role={first ? "alertdialog" : "group"} aria-label={question.title}>
      <div className="inside">
        <Mark state="need" />
        <div>
          <Heading level={2}>{question.title}</Heading>
          <p>{question.text}</p>
          {question.message && <div className="message" tabIndex={0}><Message from="me" html={question.message} /></div>}
          <div className="ways">
            <Button main shortcut="y" onPress={() => onAnswer(true)}>{question.yes}</Button>
            <Button shortcut="n" onPress={() => onAnswer(false)}>{question.no}</Button>
            {!first && typing && <small>Esc first, then y or n</small>}
          </div>
        </div>
      </div>
    </div>
  );
  return first ? <div className="over">{ask}</div> : ask;
}
