import { useEffect, useState } from "react";
import { subscribe } from "./bridge";
import { ChatPane } from "./chat/ChatPane";
import type { Failure } from "./chat/Writer";
import type { Chat } from "./gen/Chat";
import type { HostView } from "./gen/HostView";
import type { Side } from "./gen/Side";
import { setLight } from "./light";
import { Loading } from "./parts/Loading";
import { Sidebar } from "./side/Sidebar";
import "./tokens.css";
import "./App.css";

setLight(new URLSearchParams(location.search).has("day") ? "day" : "night");

/** The window: the sidebar, and the chat beside it. It keeps what Rust last sent of each. */
export function App() {
  const [host, setHost] = useState<HostView>({ state: "connecting" });
  const [side, setSide] = useState<Side>();
  const [chat, setChat] = useState<Chat>();
  const [failure, setFailure] = useState<Failure>();

  useEffect(() => {
    void subscribe((msg) => {
      if (msg.view === "host") setHost(msg.data);
      if (msg.view === "side") setSide(msg.data);
      if (msg.view === "chat") setChat(msg.data);
      if (msg.view === "answer") setFailure({ message: msg.data.message });
    });
  }, []);

  return (
    <div className="App">
      <div className="window">
        {side && <Sidebar side={side} host={host} chat={chat?.agent} />}
        <div className="center">
          {chat ? (
            <ChatPane key={`${chat.project}/${chat.agent}`} chat={chat} host={host} failure={failure} onFailureSeen={() => setFailure(undefined)} />
          ) : (
            <Loading text="Opening" />
          )}
        </div>
      </div>
    </div>
  );
}
