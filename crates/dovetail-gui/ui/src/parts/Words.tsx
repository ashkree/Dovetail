import { memo, type Ref } from "react";
// what format.rs writes into the words
import "./Tab.css";
import "./FileLink.css";
import "./SourceNumber.css";
import "./CodeBlock.css";
import "./Table.css";
import "./Message.css";

export type WordsProps = {
  /** HTML from `format.rs`: that is where text from outside is made safe. Never pass any other. */
  html: string;
  box?: Ref<HTMLDivElement>;
};

/** Words somebody wrote: the one place HTML goes into the page. Written anew only when they change. */
export const Words = memo(({ html, box }: WordsProps) => <div className="words" ref={box} dangerouslySetInnerHTML={{ __html: html }} />);
