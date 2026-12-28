import { type KeyboardEvent, type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import { KeyHints } from "../parts/KeyHints";
import { Mark } from "../parts/Mark";
import { MessageBox } from "../parts/MessageBox";
import { Notice } from "../parts/Notice";
import { Problem } from "../parts/Problem";
import { TextLink } from "../parts/TextLink";
import type { LogHandle } from "./Log";

/** Something the user did that did not work. A new object each time. */
export type Failure = { message: string };

type WriterProps = {
  chat: Chat;
  host: HostView;
  failure?: Failure;
  onFailureSeen(): void;
  log: RefObject<LogHandle | null>;
  atEnd: boolean;
};

/** What is typed in each chat and not sent, so that going to another one and back loses nothing. */
const drafts = new Map<string, string>();

/** What is on its way counts as lost after this long (ms), and can be sent again. */
const LOST = 5000;

/** Where you write. The text stays in the box until it shows up in the chat: whatever goes wrong, it is still there. */
export function Writer({ chat, host, failure, onFailureSeen, log, atEnd }: WriterProps) {
  const place = `${chat.project}/${chat.agent}`;
  const [text, setText] = useState(drafts.get(place) ?? "");
  const [title, setTitle] = useState("");
  const sending = useRef<{ text: string; before: string | null; at: number }>(null);
  const write = (text: string) => {
    drafts.set(place, text);
    setText(text);
  };

  // Before the next key is handled: that key would bring back the text the box still shows.
  useLayoutEffect(() => {
    const sent = sending.current;
    if (!sent || sent.before === chat.last_mine) return;
    sending.current = null;
    // What was typed since then stays.
    const now = drafts.get(place) ?? "";
    if (now.startsWith(sent.text)) write(now.slice(sent.text.length).trimStart());
    log.current?.toEnd("answer");
  }, [chat.last_mine]);

  useEffect(() => {
    if (!failure) return;
    setTitle(sending.current ? "Your message was not sent" : "That did not work");
    sending.current = null;
  }, [failure]);

  const send = () => {
    const last = sending.current;
    if (!text.trim() || (last && Date.now() - last.at < LOST)) return;
    sending.current = { text, before: chat.last_mine, at: Date.now() };
    void act({ do: "say", agent: chat.agent, text: text.trim() });
  };
  const key = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    if (!(event.target instanceof HTMLTextAreaElement)) return;
    event.preventDefault();
    send();
  };

  return (
    <div className="Writer" onKeyDown={key}>
      {host.state === "failed" && <Problem title="Nothing is connected" text={`${host.message} What you type stays here.`} />}
      {host.state === "connecting" && <p className="connecting" role="status"><Mark state="run" />Connecting. What you type stays here.</p>}
      {failure && <Notice key={failure.message} state="bad" title={title} text={failure.message} onClose={onFailureSeen} />}
      <MessageBox
        value={text}
        placeholder={chat.agent === "home" ? "Tell me what you want to do" : `Message ${chat.tone ? chat.name : "the coordinator"}`}
        onChange={write}
        onSend={send}
      />
      <div className="under">
        <KeyHints keys={[["Enter", "send"], ["Shift+Enter", "new line"]]} />
        {!atEnd && <TextLink onPress={() => log.current?.toEnd("end")}>More below</TextLink>}
      </div>
    </div>
  );
}
