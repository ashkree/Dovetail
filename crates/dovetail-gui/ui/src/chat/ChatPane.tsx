import { useRef, useState } from "react";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import { Log, type LogHandle } from "./Log";
import { type Failure, Writer } from "./Writer";
import "./ChatPane.css";

type ChatPaneProps = { chat: Chat; host: HostView; failure?: Failure; onFailureSeen(): void };

/** A chat: the messages, and the box to write the next one. Give it a new `key` for another chat. */
export function ChatPane({ chat, ...rest }: ChatPaneProps) {
  const log = useRef<LogHandle>(null);
  const [atEnd, setAtEnd] = useState(true);
  return (
    <main className="ChatPane">
      <Log chat={chat} onEnd={setAtEnd} ref={log} />
      <Writer chat={chat} log={log} atEnd={atEnd} {...rest} />
    </main>
  );
}
