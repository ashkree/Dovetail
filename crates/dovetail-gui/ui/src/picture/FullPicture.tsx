import { createContext, useEffect, useRef, useState } from "react";
import { pictureUrl } from "../bridge";
import type { Picture } from "../gen/Picture";
import { IconButton } from "../parts/IconButton";
import { KeyHints } from "../parts/KeyHints";
import { useDoes } from "../useKeys";
import "./FullPicture.css";

/** Opens a picture over the window, from anywhere in it. */
export const OpenPicture = createContext<(picture: Picture) => void>(() => {});

/** A picture at its full size, or as large as the window lets it be. It lies over everything. */
export function FullPicture({ picture, onClose }: { picture: Picture; onClose(): void }) {
  const box = useRef<HTMLElement>(null);
  const [gone, setGone] = useState(false);
  useEffect(() => box.current!.focus(), []);
  useDoes({ close: onClose });
  return (
    <div className="over" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <figure className="FullPicture" ref={box} tabIndex={-1} role="dialog" aria-modal aria-label={`Picture (${picture.what})`}>
        {gone
          ? <p>This picture is no longer there.</p>
          : <img src={pictureUrl(picture.name)} alt={`Picture (${picture.what})`} onError={() => setGone(true)} />}
        <figcaption>
          <span>{picture.what}</span>
          <KeyHints keys={[["Esc", "close"]]} />
          <IconButton icon="x" label="Close" onPress={onClose} />
        </figcaption>
      </figure>
    </div>
  );
}
