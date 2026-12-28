import { IconButton } from "./IconButton";
import { Mark } from "./Mark";
import "./Notice.css";

export type NoticeProps = { state: "done" | "need" | "bad"; title: string; text: string; onClose(): void };

/** Something happened by itself. The line above it runs out in 8 seconds and closes it; it waits under the mouse. */
export const Notice = ({ state, title, text, onClose }: NoticeProps) => (
  <div className="Notice" role="status">
    <i className="time" onAnimationEnd={onClose} />
    <Mark state={state} />
    <div>{title}<small>{text}</small></div>
    <IconButton icon="x" label="Close" onPress={onClose} />
  </div>
);
