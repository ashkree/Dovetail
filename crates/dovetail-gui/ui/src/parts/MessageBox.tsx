import { useImperativeHandle, useLayoutEffect, useRef } from "react";
import { Button } from "./Button";
import { Field, type FieldProps } from "./Field";
import { Icon } from "./Icon";
import { IconButton } from "./IconButton";
import { TextLink } from "./TextLink";
import "./MessageBox.css";

export type MessageBoxProps = FieldProps<HTMLTextAreaElement> & {
  onSend(): void;
  /** What the message is about, when it is about something that is open. */
  about?: {
    what: string;
    onDrop(): void;
    /** Leads back to it, when it is not on the screen. */
    onOpen?(): void;
  };
};

/** Where you write to the coordinator. It grows with the text; the send button fills up once there is something to send. */
export const MessageBox = ({ value, placeholder, onChange, onSend, about, ref }: MessageBoxProps) => {
  const box = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(ref, () => box.current!);
  useLayoutEffect(() => {
    const el = box.current!;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);
  return (
    <>
      {about && (
        <div className="About">
          <span>About <b>{about.what}</b></span>
          {about.onOpen && <TextLink onPress={about.onOpen}>Open it</TextLink>}
          <IconButton icon="x" label="Not about this" onPress={about.onDrop} />
        </div>
      )}
      <Field look="MessageBox">
        <textarea ref={box} rows={1} aria-label={placeholder} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
        <Button look="send" label="Send" main={value.trim() !== ""} onPress={onSend}><Icon name="up" big /></Button>
      </Field>
    </>
  );
};
