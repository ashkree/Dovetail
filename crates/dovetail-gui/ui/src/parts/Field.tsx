import type { ReactNode, Ref } from "react";
import "./Field.css";

export type FieldProps<E extends HTMLElement = HTMLInputElement> = {
  value: string;
  placeholder: string;
  onChange(value: string): void;
  /** To move the keys here. */
  ref?: Ref<E>;
};

/** Everything you type in. The corners show while you type, and a press anywhere in it starts typing. */
export const Field = ({ look, children }: { look: string; children: ReactNode }) => (
  <div
    className={`Field Corners ${look}`}
    onMouseDown={(e) => {
      if ((e.target as Element).closest("button, textarea, input")) return;
      e.preventDefault();
      e.currentTarget.querySelector<HTMLElement>("textarea, input")?.focus();
    }}
  >
    {children}
  </div>
);
