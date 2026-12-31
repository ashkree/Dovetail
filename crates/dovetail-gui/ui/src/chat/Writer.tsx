import { type ReactNode, type RefObject, use, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import { KeyHints } from "../parts/KeyHints";
import { Mark } from "../parts/Mark";
import { MessageBox } from "../parts/MessageBox";
import { Notice } from "../parts/Notice";
import { Problem } from "../parts/Problem";
import { TextLink } from "../parts/TextLink";
import { ToEnd } from "../parts/ToEnd";
import { howItRuns, OpenFinder } from "../finder/modes";
import { HINTS } from "../keys";
import { openItem, openReport } from "../page/open";
import { OpenPicture } from "../picture/FullPicture";
import { letGo, useDoes, usePlace } from "../useKeys";
import type { LogHandle } from "./Log";
import { Working } from "./Working";

/** What came of something the user did. A new object each time. */
export type News = {
  /** `bad` comes without a title: the box itself knows whether a message was lost. */
  state: "done" | "need" | "bad";
  title?: string;
  text: string;
};

type WriterProps = {
  chat: Chat;
  host: HostView;
  news?: News;
  onNewsSeen?(): void;
  ask?: ReactNode;
  /** The keys start in the box. */
  startsTyping: boolean;
  log: RefObject<LogHandle | null>;
  atEnd: boolean;
  /** The page it is on; without one it is the open chat's. */
  part?: RefObject<HTMLElement | null>;
};

/** A key that works only while something waits. */
const WAITS: typeof HINTS.chat = [["n", "next that waits"]];
/** On a worker's page. */
const WORKER: typeof HINTS.chat = [["j k", "move"], ["l", "open"], ["t", "next tab"], ["i", "type to it"], ["h", "close"]];
/** On a written report. */
const REPORT: typeof HINTS.chat = [["j k", "move"], ["] [", "sources"], ["l", "open"], ["o", "browser"], ["h", "close"]];

/** What is typed in each chat and not sent, so that going to another one and back loses nothing. */
const drafts = new Map<string, string>();

/** Puts a message that was not sent into the box of its chat, under what is already in there. */
export const addDraft = ({ project, agent, text }: { project: string; agent: string; text: string }) => {
  const place = `${project}/${agent}`;
  drafts.set(place, [drafts.get(place), text].filter(Boolean).join("\n\n"));
};

/** Puts text where the cursor is in the message box of `agent`'s chat, as if it was typed. */
export const typeInto = (agent: string, text: string) => {
  document.querySelector<HTMLTextAreaElement>(`.Writer[data-agent="${CSS.escape(agent)}"] textarea`)?.focus();
  // The only way to write into a field that Ctrl+Z can take back.
  if (document.activeElement instanceof HTMLTextAreaElement) document.execCommand("insertText", false, text);
};

/** Files were dropped at this place in the window: for the message box of the chat there, else of the open one. */
export const dropInto = (x: number, y: number, paths: string[]) => {
  const on = document.elementFromPoint(x, y)?.closest(".Page");
  const writer = on?.querySelector<HTMLElement>(".Writer") ?? document.querySelector<HTMLElement>(".center .Writer");
  if (!writer) return;
  writer.querySelector("textarea")!.focus();
  for (const text of paths) void act({ do: "paste_text", agent: writer.dataset.agent!, text });
};

/** One line that begins like the path of a file, as the core reads it (`paste_text`). */
const PATH = /^\s*['"]?(\/|~\/|file:\/\/)[^\n]+$/;

/** What is on its way counts as lost after this long (ms), and can be sent again. */
const LOST = 5000;

/** Where you write. The text stays in the box until it shows up in the chat: whatever goes wrong, it is still there. */
export function Writer({ chat, host, news, onNewsSeen, ask, startsTyping, log, atEnd, part }: WriterProps) {
  const place = `${chat.project}/${chat.agent}`;
  const [text, setText] = useState(drafts.get(place) ?? "");
  const [title, setTitle] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  const at = usePlace();
  const find = use(OpenFinder);
  const show = use(OpenPicture);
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
    if (!news || news.state !== "bad") return;
    setTitle(sending.current ? "Your message was not sent" : "That did not work");
    sending.current = null;
  }, [news]);

  useEffect(() => {
    if (startsTyping) box.current!.focus();
  }, []);

  const send = () => {
    const last = sending.current;
    if ((!text.trim() && !chat.pictures.length) || (last && Date.now() - last.at < LOST)) return;
    sending.current = { text, before: chat.last_mine, at: Date.now() };
    const said = text.trim();
    void act(chat.about
      ? { do: "talk_about", project: chat.project, item: chat.about.item, text: said }
      // Words about a report name it in the message itself, where you read them.
      : { do: "say", agent: chat.agent, text: (chat.report?.lead ?? "") + said });
  };
  const paste = (text: string) => {
    if (!text) void act({ do: "paste", agent: chat.agent });
    // The core knows whether that is a picture; if not, the text comes back. Nothing may get lost on the way.
    else if (host.state === "connected" && PATH.test(text)) void act({ do: "paste_text", agent: chat.agent, text });
    else return false;
    return true;
  };
  const turn = host.state === "connected" ? chat.now : null;
  const halt = () => void act({ do: "stop", agent: chat.agent });
  useDoes({ send, type: () => box.current!.focus(), stop: () => (part ? part.current!.focus() : letGo()), interrupt: turn ? halt : undefined }, part);

  const { about, report, trouble, questions, pictures, runs } = chat;
  const keys = at === "page" && report && !report.away ? REPORT : at === "page" && document.querySelector(".WorkerPage") ? WORKER : HINTS[at];
  return (
    <div className="Writer" data-agent={chat.agent}>
      {!atEnd && <ToEnd onPress={() => log.current?.toEnd("end")} />}
      {ask}
      {/* what holds for the whole window is said once, by the open chat */}
      {!part && host.state === "failed" && <Problem title="Nothing is connected" text={`${host.message} What you type stays here.`} />}
      {!part && host.state === "connecting" && <p className="connecting" role="status"><Mark state="run" />Connecting. What you type stays here.</p>}
      {news && <Notice key={news.text} state={news.state} title={news.title ?? title} text={news.text} onClose={() => onNewsSeen?.()} />}
      {!part && trouble && <Problem title={trouble.title} text={trouble.text} />}
      <Working
        now={turn}
        onOpen={chat.asks === null ? undefined : () => openItem(chat.asks!)}
        questions={questions ? { count: questions.count, onOpen: () => openItem(questions.item) } : undefined}
        onStop={halt}
      />
      <MessageBox
        ref={box}
        value={text}
        placeholder={chat.agent === "home" ? "Tell me what you want to do" : chat.idea ? "Talk about this idea" : `Message ${chat.tone ? chat.name : "the coordinator"}`}
        onChange={write}
        onSend={send}
        pictures={pictures}
        onOpenPicture={show}
        onPaste={paste}
        onDropPicture={(at) => void act({ do: "drop_picture", agent: chat.agent, at })}
        about={about ? {
          what: about.what,
          onDrop: () => void act({ do: "subject", item: about.item, on: false }),
          onOpen: about.away ? () => openItem(about.item) : undefined,
        } : report ? {
          what: "the report",
          onDrop: () => void act({ do: "drop_about" }),
          onOpen: report.away ? () => openReport(report.task) : undefined,
        } : undefined}
      />
      <div className="under">
        {!part && <KeyHints keys={[...keys, ...(chat.waiting && (at === "chat" || at === "side") ? WAITS : [])]} />}
        {runs && <span className="runs"><TextLink onPress={() => find(howItRuns(chat))}>{runs.line}</TextLink></span>}
      </div>
    </div>
  );
}
