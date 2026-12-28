import { Button, type ButtonProps } from "./Button";
import "./Empty.css";

export type EmptyProps = { title: string; text: string; action?: ButtonProps };

/** Nothing here yet, and what to do about it. */
export const Empty = ({ title, text, action }: EmptyProps) => (
  <div className="Empty"><b>{title}</b><p>{text}</p>{action && <Button {...action} />}</div>
);
