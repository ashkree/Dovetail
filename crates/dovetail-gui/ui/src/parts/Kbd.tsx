import "./Kbd.css";

export type KbdProps = { children: string };

/** A key you can press. */
export const Kbd = ({ children }: KbdProps) => <kbd className="Kbd">{children}</kbd>;
