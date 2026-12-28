import { useRef, useState } from "react";
import { act } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import { Icon } from "../parts/Icon";
import { TextLink } from "../parts/TextLink";
import { Log, type LogHandle } from "./Log";
import { type Failure, Writer } from "./Writer";
import "./ChatPane.css";

type ChatPaneProps = { chat: Chat; host: HostView; failure?: Failure; onFailureSeen(): void };

/** A chat: the messages, and the box to write the next one. Give it a new `key` for another chat. */
export function ChatPane({ chat, host, ...rest }: ChatPaneProps) {
  const log = useRef<LogHandle>(null);
  const [atEnd, setAtEnd] = useState(true);
  return (
    <main className="ChatPane">
      {/* only workers have a colour */}
      {chat.tone && (
        <header><TextLink onPress={() => void act({ do: "open_chat", agent: null })}><Icon name="back" />Back to the coordinator</TextLink></header>
      )}
      <Log chat={chat} connected={host.state === "connected"} onEnd={setAtEnd} ref={log} />
      <Writer chat={chat} host={host} log={log} atEnd={atEnd} {...rest} />
    </main>
  );
}
