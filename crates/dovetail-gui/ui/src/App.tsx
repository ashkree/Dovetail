import { useEffect, useRef, useState } from "react";
import { Ask } from "./ask/Ask";
import { act, subscribe } from "./bridge";
import { ChatPane } from "./chat/ChatPane";
import type { News } from "./chat/Writer";
import { Finder, type FinderMode } from "./finder/Finder";
import type { Chat } from "./gen/Chat";
import type { Home } from "./gen/Home";
import type { Act } from "./gen/Act";
import type { HostView } from "./gen/HostView";
import type { Question } from "./gen/Question";
import type { Side } from "./gen/Side";
import type { Way } from "./gen/Way";
import { Projects } from "./home/Projects";
import { Waits } from "./home/Waits";
import { Box } from "./parts/Box";
import { Button } from "./parts/Button";
import { Icon } from "./parts/Icon";
import { Loading } from "./parts/Loading";
import { Problem } from "./parts/Problem";
import { Frame, Sidebar } from "./side/Sidebar";
import { letGo, move, page, place, press, sideEnd, toSide, useDoes, useKeys } from "./useKeys";
import "./App.css";

/** Whether `question` is about leaving, which nothing else can wait for. One with a message to send came by itself. */
const leaves = (question?: Question) => question?.act.do === "leave_anyway" && !question.then;

/** Nothing else can be done here, so the keys start on the way out. */
const toWayOut = (alone: HTMLElement | null) => alone?.querySelector<HTMLElement>(".Pressable")?.focus();

/** Where the window is going, and what it sends when it is there. */
type Trip = { to: Way; name: string; then?: Act };

/** The window: the sidebar, and the chat beside it. It keeps what Rust last sent of each. */
export function App() {
  const [host, setHost] = useState<HostView>({ state: "connecting" });
  const [side, setSide] = useState<Side>();
  const [chat, setChat] = useState<Chat>();
  const [home, setHome] = useState<Home>();
  const [news, setNews] = useState<News>();
  const [questions, setQuestions] = useState<Question[]>([]);
  const [finder, setFinder] = useState<FinderMode>();
  /** What was typed to add a project, until there is one. */
  const [typed, setTyped] = useState("");
  const [added, setAdded] = useState<string>();
  const [trip, setTrip] = useState<Trip>();
  /** What the user said yes to, to be sent after the way there that begins now. */
  const then = useRef<Act>(undefined);
  /** Where the keys were before something came over the window. */
  const before = useRef<Element>(null);

  useEffect(() => {
    void subscribe((msg) => {
      if (msg.view === "host") setHost(msg.data);
      if (msg.view === "side") setSide(msg.data);
      if (msg.view === "chat") setChat(msg.data);
      if (msg.view === "home") setHome(msg.data);
      if (msg.view === "answer") {
        const answer = msg.data;
        if (answer.kind === "failed") setNews({ text: answer.message });
        if (answer.kind === "leaving") {
          setTrip({ to: answer.to, name: answer.name, then: then.current });
          then.current = undefined;
        }
        if (answer.kind === "ask") {
          // The one about leaving is what the user is doing now. Asked again, it is the same question.
          const { question } = answer;
          if (leaves(question)) before.current ??= document.activeElement;
          setQuestions((old) => (leaves(question) ? [question, ...old.filter((q) => !leaves(q))] : [...old, question]));
        }
      }
    });
  }, []);

  // A project that was not there a moment ago was just added.
  const known = useRef<Home>(null);
  useEffect(() => {
    const last = known.current;
    known.current = home ?? null;
    if (!home || !last || last.open !== home.open) return;
    const at = home.projects.findIndex((p) => !last.projects.some((l) => l.id === p.id));
    const project = home.projects[at];
    if (!project) return;
    setTyped("");
    setAdded(project.id);
    setNews({ done: `${project.name} is added`, text: `It is in your projects, number ${at + 1}.` });
  }, [home]);

  // What was asked and what went wrong belong to the project they came from.
  useEffect(() => {
    setNews(undefined);
    setQuestions([]);
  }, [chat?.project]);

  const there = !trip || (host.state === "connected" && chat?.project === (trip.to.way === "project" ? trip.to.id : ""));
  useEffect(() => {
    if (!trip || !there) return;
    if (trip.then) void act(trip.then);
    setTrip(undefined);
  }, [trip, there]);

  const open = (mode: FinderMode) => {
    // Nothing to find before the first core has said what there is.
    if (!home) return;
    before.current = document.activeElement;
    setFinder(mode);
  };
  /** Gives the keys back to where they were, once what lay over the window is gone. */
  const back = () => {
    const last = before.current;
    before.current = null;
    if (last instanceof HTMLElement) setTimeout(() => last.focus());
  };
  const answer = (yes: boolean) => {
    const [question, ...rest] = questions;
    setQuestions(rest);
    if (yes) {
      then.current = question!.then ?? undefined;
      void act(question!.act);
    }
    if (leaves(question)) back();
  };

  useKeys();
  useDoes({
    down: () => move(1),
    up: () => move(-1),
    pageDown: () => page(1),
    pageUp: () => page(-1),
    first: () => sideEnd(0),
    last: () => sideEnd(-1),
    open: press,
    find: () => open("find"),
    side: () => (place() === "side" ? letGo() : toSide()),
    back: () => {
      if (place() === "side") letGo();
      else if (chat?.tone) void act({ do: "open_chat", agent: null });
      else toSide();
    },
    out: () => {
      if (place() === "chat" && document.activeElement === document.body && chat?.tone) void act({ do: "open_chat", agent: null });
      letGo();
    },
  });

  const [question] = questions;
  const over = !!finder || leaves(question);
  // Home keeps nothing that would be missed. A project whose core ended stays readable.
  const showing = there && chat && side && home && !(home.open && host.state === "failed");
  const name = trip?.name ?? "Dovetail";
  return (
    <div className="App">
      <div className="window" inert={over}>
        {showing && home.open && <Projects home={home} host={host} added={added} onFind={() => open("find")} onAdd={() => open("add")} />}
        {showing && !home.open && <Sidebar side={side} host={host} chat={chat.agent} onFind={() => open("find")} />}
        {!showing && (
          <Frame
            label={name}
            host={host}
            title={name}
            lead={trip?.to.way === "project" ? <Box>{name.charAt(0).toUpperCase()}</Box> : <Icon name="home" big />}
            onPress={trip?.to.way === "project" ? () => void act({ do: "open_home" }) : undefined}
            onFind={() => open("find")}
          />
        )}
        <div className="center">
          {showing ? (
            <ChatPane
              key={`${chat.project}/${chat.agent}`}
              chat={chat}
              host={host}
              news={news}
              onNewsSeen={() => setNews(undefined)}
              ask={question && !leaves(question) && <Ask key={question.title} question={question} onAnswer={answer} />}
            >
              {home.waits.length > 0 && <Waits waits={home.waits} />}
            </ChatPane>
          ) : host.state === "failed" ? (
            <div className="alone" data-moves data-scrolls ref={toWayOut}>
              <Problem title={trip ? `${trip.name} did not open` : "It did not open"} text={host.message}>
                {trip && (
                  <Button main onPress={() => {
                    then.current = trip.then;
                    void act({ do: "leave_anyway", to: trip.to });
                  }}>Try again</Button>
                )}
                {trip?.to.way !== "home" && <Button main={!trip} onPress={() => void act({ do: "open_home" })}>Go Home</Button>}
              </Problem>
            </div>
          ) : (
            <Loading text={trip ? `Opening ${trip.name}` : "Opening"} />
          )}
        </div>
      </div>
      {leaves(question) && <Ask first question={question!} onAnswer={answer} />}
      {finder && home && !leaves(question) && (
        <Finder
          key={finder}
          mode={finder}
          home={home}
          open={showing && !home.open ? { id: chat.project, side } : undefined}
          typed={typed}
          onMode={setFinder}
          onAdd={setTyped}
          onClose={(went) => {
            setFinder(undefined);
            if (!went) back();
          }}
        />
      )}
    </div>
  );
}
