import type { ReactNode } from "react";
import { Pressable, type PressableProps } from "./Pressable";
import "./TextLink.css";

export type TextLinkProps = PressableProps & { children: ReactNode };

/** Something you can press inside a sentence. */
export const TextLink = ({ look = "", ...rest }: TextLinkProps & { look?: string }) => (
  <Pressable {...rest} look={`TextLink ${look}`} />
);
