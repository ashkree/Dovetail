import { useLayoutEffect, useRef } from "react";
import { keysGone } from "../useKeys";
import { IconButton } from "./IconButton";
import "./ToEnd.css";

export type ToEndProps = { onPress(): void };

/** The round arrow that floats over the bottom of what goes on below. It takes no room: put it
    right under what scrolls, and show it only while there is more. `G` does the same. */
export const ToEnd = ({ onPress }: ToEndProps) => {
  const box = useRef<HTMLDivElement>(null);
  // It goes once the end is reached. The keys, if they were on it, stay on its page.
  useLayoutEffect(() => {
    const shown = box.current!;
    return () => {
      if (!shown.contains(document.activeElement)) return;
      shown.closest<HTMLElement>(".Page")?.focus();
      keysGone();
    };
  }, []);
  return (
    // A click leaves the keys where they were, in the message box too.
    <div className="ToEnd" ref={box} onMouseDown={(e) => e.preventDefault()}>
      <IconButton icon="down" label="Go to the end" onPress={onPress} />
    </div>
  );
};
