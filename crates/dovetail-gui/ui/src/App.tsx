// Where the page starts. For now it shows that every call works, without any design.
import { useEffect, useState } from "react";
import { act, chatSlice, subscribe } from "./bridge";
import type { Chat } from "./gen/Chat";
import type { HostView } from "./gen/HostView";
import type { Row } from "./gen/Row";
import type { Side } from "./gen/Side";

const LAST = 8;

export function App() {
  const [host, setHost] = useState<HostView>({ state: "connecting" });
  const [side, setSide] = useState<Side>();
  const [chat, setChat] = useState<Chat>();
  const [rows, setRows] = useState<Row[]>([]);
  const [failure, setFailure] = useState("");

  useEffect(() => {
    void subscribe((msg) => {
      if (msg.view === "host") setHost(msg.data);
      if (msg.view === "side") setSide(msg.data);
      if (msg.view === "chat") setChat(msg.data);
      if (msg.view === "answer") setFailure(msg.data.message);
    });
  }, []);

  useEffect(() => {
    if (!chat) return;
    let current = true;
    void chatSlice(chat.agent, Math.max(0, chat.total - LAST), LAST).then((slice) => {
      if (current) setRows(slice.rows);
    });
    return () => {
      current = false;
    };
  }, [chat]);

  const say = (form: FormData) => {
    const text = String(form.get("text")).trim();
    if (chat && text) void act({ do: "say", agent: chat.agent, text });
  };

  return (
    <>
      <h1>{side?.project ?? "Home"}</h1>
      <p>{host.state === "failed" ? host.message : host.state}</p>
      {failure && <p role="alert">{failure}</p>}
      <ul>
        {side?.agents.map((agent) => (
          <li key={agent.id}>
            <button
              type="button"
              aria-current={agent.id === chat?.agent}
              onClick={() => void act({ do: "open_chat", agent: agent.id })}
            >
              {agent.name}
            </button>
            {agent.working && " working"}
          </li>
        ))}
      </ul>
      {rows.map((row) => (
        <p key={row.id}>
          {row.mine && <b>You: </b>}
          <span dangerouslySetInnerHTML={{ __html: row.html }} />
        </p>
      ))}
      <form action={say}>
        <input name="text" aria-label="Message" />
        <button>Send</button>
      </form>
    </>
  );
}
