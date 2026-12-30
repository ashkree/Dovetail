import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import { Log, type LogHandle } from "../chat/Log";
import { type News, Writer } from "../chat/Writer";
import type { ChangedFile } from "../gen/ChangedFile";
import type { Chat } from "../gen/Chat";
import type { HostView } from "../gen/HostView";
import type { WorkerPage as Shown } from "../gen/WorkerPage";
import { AreaPicture } from "../parts/AreaPicture";
import { Button } from "../parts/Button";
import { Fold } from "../parts/Fold";
import { Heading } from "../parts/Heading";
import { Loading } from "../parts/Loading";
import type { State } from "../parts/Mark";
import { Problem } from "../parts/Problem";
import { ProgressStrip, type Step } from "../parts/ProgressStrip";
import { Steps } from "../parts/Steps";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { PICTURE } from "../side/Sidebar";
import { useDoes } from "../useKeys";
import { intoBox, openFile, openItem, toBox } from "./open";
import { close, useKeysOn } from "./shared";
import "./PagePane.css";
import "./Worker.css";

const MARK: Record<Step, State> = { done: "done", run: "run", held: "need", next: "plan" };
/** As wide as the words beside it, at most. */
const STRIP = 380;

/** Where you were on each worker's page, for when you come back to it. */
const kept = new Map<string, { tab: string; scroll: Record<string, number> }>();

type WorkerPageProps = {
  worker: Shown;
  /** Its chat; `null` once it is closed. */
  chat: Chat | null;
  project: string;
  host: HostView;
  news?: News;
  onNewsSeen(): void;
};

/** A worker on the page: its job and its steps, its chat, and what it changed. */
export function WorkerPage({ worker, chat, project, host, news, onNewsSeen }: WorkerPageProps) {
  const page = useRef<HTMLElement>(null);
  const body = useRef<HTMLDivElement>(null);
  useKeysOn(page, worker.id);

  const key = `${project}/${worker.id}`;
  const [place] = useState(() => {
    const at = kept.get(key) ?? { tab: "Work", scroll: {} };
    kept.set(key, at);
    return at;
  });
  const talk = chat?.agent === worker.id ? chat : null;
  const tabs = ["Work", ...(talk ? ["Chat"] : []), "Changes"];
  const [picked, setPicked] = useState(place.tab);
  const tab = tabs.includes(picked) ? picked : "Work";
  place.tab = picked;
  const loading = worker.changes.is === "loading";
  useLayoutEffect(() => {
    if (body.current) body.current.scrollTop = place.scroll[tab] ?? 0;
  }, [tab, loading]);

  // The window looks for the box when it changes, and a tab is not the window's.
  useEffect(intoBox, [tab]);

  const show = (to: string) => {
    // What has the keys in it may go, and the page keeps them.
    page.current!.focus();
    setPicked(to);
  };
  const at = worker.at_work;
  useDoes({ nextTab: () => show(tabs[(tabs.indexOf(tab) + 1) % tabs.length]!) });
  useDoes({
    // The chat's own box takes this once it is there.
    type: talk && tab !== "Chat" ? () => {
      show("Chat");
      toBox(worker.id);
    } : undefined,
    // On its page, never the coordinator's turn.
    interrupt: () => talk?.now && void act({ do: "stop", agent: worker.id }),
  }, page);

  return (
    <aside className="Page Depth WorkerPage" ref={page} tabIndex={-1} aria-label={worker.name} data-worker={worker.id}>
      <Tabs tabs={tabs} shown={tabs.indexOf(tab)} onShow={(i) => show(tabs[i]!)} onClose={close} />
      <div className="name">
        <AreaPicture area={{ name: worker.name, tone: worker.tone ?? "grey" }} state={at ? PICTURE[at.state] : "off"} />
        <Heading level={2}>{worker.name}</Heading>
      </div>
      {tab === "Chat"
        ? <Talk key={key} chat={talk!} host={host} news={news} onNewsSeen={onNewsSeen} page={page} />
        : (
          <div className="body" data-scrolls ref={body} onScroll={() => (place.scroll[tab] = body.current!.scrollTop)}>
            {tab === "Work" ? <Work worker={worker} /> : <Changed worker={worker} />}
          </div>
        )}
    </aside>
  );
}

type TalkProps = Pick<WorkerPageProps, "host" | "news" | "onNewsSeen"> & { chat: Chat; page: RefObject<HTMLElement | null> };

/** Its own chat, beside the coordinator's. */
function Talk({ chat, page, ...rest }: TalkProps) {
  const log = useRef<LogHandle>(null);
  const [atEnd, setAtEnd] = useState(true);
  return (
    <>
      <Log chat={chat} onEnd={setAtEnd} part={page} ref={log} />
      <Writer chat={chat} log={log} atEnd={atEnd} startsTyping={false} part={page} {...rest} />
    </>
  );
}

function Work({ worker }: { worker: Shown }) {
  const { at_work: at, branch, changes, todos } = worker;
  return (
    <>
      {worker.job && <p className="job">{worker.job}</p>}
      {!at && <p className="quiet">This worker is closed.</p>}
      {at && (at.asks !== null
        ? <p className="asks"><TextLink onPress={() => openItem(at.asks!)}>{at.what}</TextLink></p>
        : <p className={at.state === "need" ? "asks" : at.state === "bad" ? "bad" : "quiet"}>{at.what}</p>)}
      {todos.length > 0 && (
        <section>
          <Heading level={3}>Its steps</Heading>
          {worker.tone && <ProgressStrip tone={worker.tone} steps={todos.map((t) => t.step)} width={STRIP} />}
          <Steps steps={todos.map((t, i) => ({ id: i, row: { state: MARK[t.step], title: t.title } }))} />
        </section>
      )}
      {at && todos.length === 0 && <p className="quiet">It has not written down its steps.</p>}
      {branch && (
        <section>
          <Heading level={3}>Its branch</Heading>
          <table className="Table">
            <tbody>
              <tr><th scope="row">Name</th><td><code>{branch.name}</code></td></tr>
              {branch.holds && <tr><th scope="row">Holds</th><td>{branch.holds}</td></tr>}
              {changes.is === "files" && <tr><th scope="row">Changes</th><td>{total(changes)}</td></tr>}
              {branch.pull_request && (
                <tr><th scope="row">Pull request</th><td><TextLink onPress={() => void act({ do: "open_link", url: branch.url! })}>{branch.pull_request}</TextLink></td></tr>
              )}
            </tbody>
          </table>
        </section>
      )}
    </>
  );
}

/** "4 files, 7 lines added, 2 removed". */
const total = ({ files, omitted, added, removed }: { files: unknown[]; omitted: number; added: number; removed: number }) => {
  const n = files.length + omitted;
  return n === 0 ? "None yet" : `${n} file${n === 1 ? "" : "s"}, ${added} line${added === 1 ? "" : "s"} added, ${removed} removed`;
};

function Changed({ worker }: { worker: Shown }) {
  const { changes } = worker;
  const again = <Button onPress={() => void act({ do: "look_again" })}>Read them again</Button>;
  if (changes.is === "loading") return worker.at_work ? <Loading text="Reading its changes" /> : <p className="quiet">It is closed, and its copy of the code went with it.</p>;
  if (changes.is === "refused") return <><Problem title="Its changes cannot be shown" text={changes.why} />{worker.at_work && again}</>;
  if (changes.files.length + changes.omitted === 0) return <p className="quiet">Nothing yet that {changes.base} does not have.</p>;
  return (
    <>
      <p className="quiet">{total(changes)}, since it began from {changes.base}.{changes.stale && " Reading them again."}</p>
      <div className="files">
        {changes.files.map((file) => <OneFile key={file.path} file={file} agent={worker.id} />)}
      </div>
      {changes.omitted > 0 && <p className="quiet">And {changes.omitted} more file{changes.omitted === 1 ? "" : "s"}, too many to list here.</p>}
      {worker.at_work && again}
    </>
  );
}

const SIGN = { add: "+", del: "-" };

/** One file: its name and counts, and under them its lines while it is open. All of it is untrusted text. */
function OneFile({ file, agent }: { file: ChangedFile; agent: string }) {
  const { stretches } = file;
  return (
    <div className="CodeBlock">
      <header>
        <Fold open={!!stretches} onPress={() => void act({ do: "show_change", path: file.path })}>
          <span className="name">{file.name}</span>
          {file.what && <span className="what">{file.what}</span>}
        </Fold>
        <span className="counts">
          {file.added > 0 && <span className="add">+{file.added}</span>}
          {file.removed > 0 && <span className="del">-{file.removed}</span>}
        </span>
      </header>
      {stretches?.map((stretch, i) => {
        let n = stretch.from;
        return (
          <pre key={i} style={{ ["--wide" as string]: `${Math.max(3, String(stretch.from + stretch.lines.length).length)}ch` }}>
            <code>
              {stretch.lines.map((l, j) => (
                <span key={j} className={`line ${l.change ?? ""}`}>
                  <i>{l.change === "del" ? "" : n++}</i>
                  <b>{l.change ? SIGN[l.change] : " "}</b>
                  <span>{l.text}{"\n"}</span>
                </span>
              ))}
            </code>
          </pre>
        );
      })}
      {file.note && <p className="note">{file.note}</p>}
      {stretches && file.there && <p className="note"><TextLink onPress={() => openFile(agent, file.path)}>Open the whole file</TextLink></p>}
    </div>
  );
}
