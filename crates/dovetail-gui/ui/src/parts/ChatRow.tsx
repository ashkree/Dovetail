import { Row, type RowProps } from "./Row";
import "./ChatRow.css";

export type ChatRowProps = RowProps & { done?: boolean };

/** On one line in the chat: something you can open or start. */
export const ChatRow = ({ done, ...row }: ChatRowProps) => <Row {...row} look={done ? "ChatRow done" : "ChatRow"} />;
