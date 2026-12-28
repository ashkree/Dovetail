import { useImperativeHandle, useLayoutEffect, useRef } from "react";
import { Button } from "./Button";
import { Field, type FieldProps } from "./Field";
import { Icon } from "./Icon";
import "./MessageBox.css";

export type MessageBoxProps = FieldProps<HTMLTextAreaElement> & { onSend(): void };

/** Where you write to the coordinator. It grows with the text; the send button fills up once there is something to send. */
export const MessageBox = ({ value, placeholder, onChange, onSend, ref }: MessageBoxProps) => {
  const box = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(ref, () => box.current!);
  useLayoutEffect(() => {
    const el = box.current!;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);
  return (
    <Field look="MessageBox">
      <textarea ref={box} rows={1} aria-label={placeholder} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
      <Button look="send" label="Send" main={value.trim() !== ""} onPress={onSend}><Icon name="up" big /></Button>
    </Field>
  );
};
