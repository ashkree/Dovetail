import type { ReactNode } from "react";
import { Kbd } from "./Kbd";
import { Pressable, type PressableProps } from "./Pressable";
import "./Button.css";

export type ButtonProps = PressableProps & {
  /** The main thing to press: filled, one at most on a screen. */
  main?: boolean;
  shortcut?: string;
  children: ReactNode;
};

/** Does one thing. */
export const Button = ({ main, shortcut, children, look = "", ...press }: ButtonProps & { look?: string; label?: string }) => (
  <Pressable {...press} look={`Button${main ? " main" : ""} ${look}`}>
    {children}
    {shortcut && <Kbd>{shortcut}</Kbd>}
  </Pressable>
);
