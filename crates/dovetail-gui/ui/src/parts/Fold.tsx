import type { ReactNode } from "react";
import { Icon } from "./Icon";
import { TextLink, type TextLinkProps } from "./TextLink";
import "./Fold.css";

export type FoldProps = TextLinkProps & { open: boolean; children: ReactNode };

/** Shows or hides details most people skip. */
export const Fold = ({ children, ...press }: FoldProps) => (
  <TextLink {...press} look="Fold"><Icon name="next" />{children}</TextLink>
);
