import { useState } from "react";
import { pictureUrl } from "../bridge";
import type { Picture } from "../gen/Picture";
import { IconButton } from "./IconButton";
import { Pressable } from "./Pressable";
import "./Pictures.css";

export type PicturesProps = {
  pictures: Picture[];
  onOpen(picture: Picture): void;
  /** They can be taken away again: each gets a ✕. */
  onDrop?(at: number): void;
};

/** One picture, small. Always the same size, so nothing moves when it arrives. */
const Thumbnail = ({ picture, onOpen }: { picture: Picture; onOpen(): void }) => {
  const [gone, setGone] = useState(false);
  return (
    <Pressable look="Thumbnail" label={gone ? `Picture (${picture.what}), not available` : `Open the picture (${picture.what})`} off={gone} onPress={onOpen}>
      {gone ? "Not available" : <img src={pictureUrl(picture.name, true)} alt="" draggable={false} onError={() => setGone(true)} />}
    </Pressable>
  );
};

/** Pasted pictures side by side, each a press away from its full size. */
export const Pictures = ({ pictures, onOpen, onDrop }: PicturesProps) => (
  <div className="Pictures">
    {pictures.map((picture, i) => (
      <div key={picture.name}>
        <Thumbnail picture={picture} onOpen={() => onOpen(picture)} />
        {onDrop && <IconButton icon="x" label="Without this picture" onPress={() => onDrop(i)} />}
      </div>
    ))}
  </div>
);
