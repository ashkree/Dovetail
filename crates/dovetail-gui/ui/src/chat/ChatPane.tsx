import { type ReactNode, useRef, useState } from "react";
import { act } from "../bridge";
import { isAside } from "../finder/modes";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import { Heading } from "../parts/Heading";
import { Icon } from "../parts/Icon";
import { TextLink } from "../parts/TextLink";
import { Log, type LogHandle } from "./Log";
import { type News, Writer } from "./Writer";
import "./ChatPane.css";

type ChatPaneProps = {
  chat: Chat;
  host: HostView;
  news?: News;
  onNewsSeen(): void;
  /** A question that waits above the message box. */
  ask?: ReactNode;
  /** Under the message box on Home, until you say something. */
  children?: ReactNode;
};

/** A chat: the messages, and the box to write the next one. Give it a new `key` for another chat. */
export function ChatPane({ chat, host, children, ...rest }: ChatPaneProps) {
  const log = useRef<LogHandle>(null);
  const [atEnd, setAtEnd] = useState(true);
  // Home starts anew each time you come to it. What was said there before is kept, one step away.
  const [before] = useState(chat.last_mine);
  const [earlier, setEarlier] = useState(false);
  // Once something is going on, the chat stays: the end of the turn must not take the answer away.
  if (chat.now && !earlier) setEarlier(true);
  const fresh = chat.agent === "home" && chat.last_mine === before && !chat.now && !earlier;
  return (
    <main className={`ChatPane${fresh ? " fresh" : ""}`} data-moves={fresh || undefined} data-scrolls={fresh || undefined}>
      {isAside(chat) && (
        <header>
          <TextLink onPress={() => void act({ do: "open_chat", agent: null })}><Icon name="back" />Back to the coordinator</TextLink>
          {chat.idea?.away && <TextLink onPress={() => void act({ do: "open_idea", idea: chat.idea!.id, page: true })}>Show its page</TextLink>}
        </header>
      )}
      {fresh ? <Heading level={1}>What are we working on?</Heading> : <Log chat={chat} onEnd={setAtEnd} ref={log} />}
      <Writer chat={chat} host={host} log={log} atEnd={atEnd || fresh} startsTyping={fresh} {...rest} />
      {fresh && children}
      {fresh && before && <div className="earlier"><TextLink onPress={() => setEarlier(true)}><Icon name="back" />What we said before</TextLink></div>}
    </main>
  );
}
