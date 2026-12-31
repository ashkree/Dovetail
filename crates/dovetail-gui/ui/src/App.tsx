import { useEffect, useRef, useState } from "react";
import { Ask } from "./ask/Ask";
import { act, subscribe } from "./bridge";
import { ChatPane } from "./chat/ChatPane";
import { addDraft, dropInto, type News, typeInto } from "./chat/Writer";
import { Finder } from "./finder/Finder";
import { doNow, type FinderMode, isAside, OpenFinder } from "./finder/modes";
import type { Chat } from "./gen/Chat";
import type { Home } from "./gen/Home";
import type { HostView } from "./gen/HostView";
import type { Page } from "./gen/Page";
import type { Picture } from "./gen/Picture";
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
import { COVERS, goNext, ideaOpened, intoBox, openByItself, takeKeys } from "./page/open";
import { BuildPage, GoalsPage, IdeaPage, SettingsPage, TaskPage, UsagePage } from "./page/Board";
import { FilePage } from "./page/File";
import { PagePane } from "./page/PagePane";
import { ReportPage } from "./page/Report";
import { WorkerPage } from "./page/Worker";
import { FullPicture, OpenPicture } from "./picture/FullPicture";
import { buildAtKeys, Frame, Sidebar } from "./side/Sidebar";
import { lastTyped, letGo, move, page, pageEnd, PAUSE, place, press, sideEnd, toSide, useDoes, useKeys } from "./useKeys";
import "./App.css";

/** Whether `question` is about leaving, which nothing else can wait for. */
const leaves = (question?: Question) => question?.act.do === "leave_anyway";

/** Nothing else can be done here, so the keys start on the way out. */
const toWayOut = (alone: HTMLElement | null) => alone?.querySelector<HTMLElement>(".Pressable")?.focus();

/** Whether the window is as `query` says. */
function useWindow(query: string) {
  const [now, setNow] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const media = matchMedia(query);
    const look = () => setNow(media.matches);
    look();
    media.addEventListener("change", look);
    return () => media.removeEventListener("change", look);
  }, [query]);
  return now;
}

/** Where the window is going. `kept`: a message for it was not sent and waits in its message box. */
type Trip = { to: Way; name: string; kept?: boolean };

/** The window: the sidebar, and the chat beside it. It keeps what Rust last sent of each. */
export function App() {
  const [host, setHost] = useState<HostView>({ state: "connecting" });
  const [side, setSide] = useState<Side>();
  const [chat, setChat] = useState<Chat>();
  const [home, setHome] = useState<Home>();
  /** The chat of the worker on the page. */
  const [talk, setTalk] = useState<Chat | null>(null);
  const [beside, setBeside] = useState<Page>();
  const [news, setNews] = useState<News>();
  const [questions, setQuestions] = useState<Question[]>([]);
  const [finder, setFinder] = useState<FinderMode>();
  const [picture, setPicture] = useState<Picture>();
  /** What was typed to add a project, until there is one. */
  const [typed, setTyped] = useState("");
  const [added, setAdded] = useState<string>();
  const [trip, setTrip] = useState<Trip>();
  /** Where the keys were before something came over the window. */
  const before = useRef<Element>(null);

  useEffect(() => {
    void subscribe((msg) => {
      if (msg.view === "host") setHost(msg.data);
      if (msg.view === "side") setSide(msg.data);
      if (msg.view === "chat") {
        setChat(msg.data);
        setTrip(undefined);
      }
      if (msg.view === "beside") setTalk(msg.data);
      if (msg.view === "home") setHome(msg.data);
      if (msg.view === "page") {
        // The page was closed: what was asked for before has nothing to take the keys to.
        if (msg.data.kind === "closed") takeKeys();
        setBeside(msg.data);
      }
      if (msg.view === "answer") {
        const answer = msg.data;
        if (answer.kind === "failed") setNews({ state: "bad", text: answer.message });
        if (answer.kind === "note") setNews({ state: answer.waits ? "need" : "done", title: answer.title, text: answer.text });
        if (answer.kind === "text") typeInto(answer.agent, answer.text);
        if (answer.kind === "dropped") dropInto(answer.x, answer.y, answer.paths);
        if (answer.kind === "leaving") {
          // Everything of the last project goes, and what was asked or went wrong in it.
          setTrip(answer);
          setSide(undefined);
          setChat(undefined);
          setTalk(null);
          setBeside(undefined);
          setNews(undefined);
          setQuestions([]);
          setPicture(undefined);
        }
        if (answer.kind === "draft") {
          addDraft(answer);
          setTrip((trip) => trip && { ...trip, kept: true });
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
    setNews({ state: "done", title: `${project.name} is added`, text: `It is in your projects, number ${at + 1}.` });
  }, [home]);

  const find = (mode: FinderMode) => {
    // Nothing to find before the first core has said what there is.
    if (!home) return;
    // From one step of it to the next, the keys go back to where they were at first.
    if (!finder) before.current = document.activeElement;
    setFinder(mode);
  };
  const show = (picture: Picture) => {
    before.current = document.activeElement;
    setPicture(picture);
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
    if (yes) void act(question!.act);
    if (leaves(question)) back();
  };

  // What is open stays readable when its core ends.
  const showing = chat && side && home;
  const open = showing && beside && beside.kind !== "closed" ? beside : undefined;
  const due = showing && beside?.kind === "closed" ? beside.due : null;
  const dueQuestion = beside?.kind === "closed" && beside.due_question;
  const covers = useWindow(COVERS);
  const tight = useWindow("(max-width: 1679px)");
  const rail = covers || (!!open && tight);
  useEffect(() => {
    if (due === null) return;
    let timer: number;
    const wait = () => {
      // A message that is begun would become words about the question: that counts as typing.
      const begun = dueQuestion && document.querySelector<HTMLTextAreaElement>(".Writer textarea")?.value;
      const left = lastTyped() + PAUSE - Date.now();
      if (left > 0 || begun) timer = window.setTimeout(wait, left > 0 ? left : PAUSE);
      else openByItself(due, covers);
    };
    wait();
    return () => clearTimeout(timer);
  }, [due]);
  useEffect(() => {
    if (chat?.idea) ideaOpened(chat.agent);
  }, [chat?.idea?.id]);
  useEffect(intoBox);

  const moveBuild = (build: number | undefined, up: boolean) => {
    if (build !== undefined && chat) doNow(chat.project, { is: "move_build", build, up });
  };

  useKeys();
  useDoes({
    waiting: goNext,
    down: () => move(1),
    up: () => move(-1),
    pageDown: () => page(1),
    pageUp: () => page(-1),
    first: () => (place() === "page" ? pageEnd(0) : sideEnd(0)),
    last: () => (place() === "page" ? pageEnd(-1) : sideEnd(-1)),
    open: press,
    lower: () => moveBuild(buildAtKeys(), false),
    raise: () => moveBuild(buildAtKeys(), true),
    find: () => find("find"),
    side: () => (place() === "side" ? letGo() : toSide()),
    back: () => {
      if (place() === "side") letGo();
      else if (open) void act({ do: "close_page", talking: false });
      else if (isAside(chat)) void act({ do: "open_chat", agent: null });
      else toSide();
    },
    out: () => {
      const free = place() === "chat" && document.activeElement === document.body;
      if (open && (free || place() === "page")) void act({ do: "close_page", talking: false });
      else if (free && isAside(chat)) void act({ do: "open_chat", agent: null });
      letGo();
    },
  });

  const [question] = questions;
  const over = !!finder || !!picture || leaves(question);
  const name = trip?.name ?? "Dovetail";
  return (
    <OpenFinder value={find}><OpenPicture value={show}>
      <div className="App">
        <div className={`window${open ? " has-page" : ""}${rail ? " rail" : ""}`} inert={over}>
          {showing && home.open && <Projects home={home} host={host} added={added} onFind={() => find("find")} onAdd={() => find("add")} />}
          {showing && !home.open && <Sidebar side={side} host={host} chat={chat.agent} worker={open?.kind === "worker" ? open.id : undefined} shown={open?.kind === "request" ? open.item : undefined} reading={open?.kind === "report" ? open.task : undefined} task={open?.kind === "task" ? open.id : undefined} trial={open?.kind === "build" ? open.id : undefined} onRaise={(build) => moveBuild(build, true)} onFind={() => find("find")} />}
          {!showing && (
            <Frame
              label={name}
              host={host}
              title={name}
              lead={trip?.to.way === "project" ? <Box>{name.charAt(0).toUpperCase()}</Box> : <Icon name="home" big />}
              onPress={trip?.to.way === "project" ? () => void act({ do: "open_home" }) : undefined}
              onFind={() => find("find")}
            />
          )}
          <div className="center" inert={!!open && covers}>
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
                  {trip?.kept && <p>Your message was not sent. It waits in the message box there.</p>}
                  {trip && <Button main onPress={() => void act({ do: "leave_anyway", to: trip.to })}>Try again</Button>}
                  {trip?.to.way !== "home" && <Button main={!trip} onPress={() => void act({ do: "open_home" })}>Go Home</Button>}
                </Problem>
              </div>
            ) : (
              <Loading text={trip ? `Opening ${trip.name}` : "Opening"} />
            )}
          </div>
          {open?.kind === "report" ? <ReportPage key={`${open.project}/${open.task}`} report={open} />
            : open?.kind === "file" ? <FilePage file={open} />
            : open?.kind === "worker" ? <WorkerPage key={`${chat!.project}/${open.id}`} worker={open} chat={talk} project={chat!.project} host={host} news={covers ? news : undefined} onNewsSeen={() => setNews(undefined)} />
            : open?.kind === "task" ? <TaskPage key={open.id} task={open} project={chat!.project} />
            : open?.kind === "build" ? <BuildPage key={`build ${open.id}`} build={open} project={chat!.project} />
            : open?.kind === "idea" ? <IdeaPage key={`idea ${open.id}`} idea={open} />
            : open?.kind === "goals" ? <GoalsPage goals={open} project={chat!.project} />
            : open?.kind === "usage" ? <UsagePage usage={open} />
            : open?.kind === "settings" ? <SettingsPage settings={open} project={chat!.project} />
            : open && <PagePane shown={open} />}
        </div>
        {leaves(question) && <Ask first question={question!} onAnswer={answer} />}
        {finder && home && !leaves(question) && (
          <Finder
            key={typeof finder === "object" ? finder.name : finder}
            mode={finder}
            home={home}
            open={showing && !home.open ? { id: chat.project, side } : undefined}
            chat={showing ? chat : undefined}
            talk={talk}
            page={open}
            typed={typed}
            onMode={setFinder}
            onAdd={setTyped}
            onClose={(went) => {
              setFinder(undefined);
              if (!went) back();
            }}
          />
        )}
        {picture && !leaves(question) && (
          <FullPicture
            picture={picture}
            onClose={() => {
              setPicture(undefined);
              back();
            }}
          />
        )}
      </div>
    </OpenPicture></OpenFinder>
  );
}
