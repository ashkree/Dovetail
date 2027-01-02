import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import { doNow } from "../finder/modes";
import { Log, type LogHandle } from "../chat/Log";
import { type News, Writer } from "../chat/Writer";
import type { ChangedFile } from "../gen/ChangedFile";
import type { Chat } from "../gen/Chat";
import type { AreaPart } from "../gen/AreaPart";
import type { HostView } from "../gen/HostView";
import type { WorkerPage as Shown } from "../gen/WorkerPage";
import { AreaPicture } from "../parts/AreaPicture";
import { Button } from "../parts/Button";
import { Field } from "../parts/Field";
import { Fold } from "../parts/Fold";
import { Heading } from "../parts/Heading";
import { Loading } from "../parts/Loading";
import type { State } from "../parts/Mark";
import { Problem } from "../parts/Problem";
import { ProgressStrip, type Step } from "../parts/ProgressStrip";
import { Steps } from "../parts/Steps";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { Words } from "../parts/Words";
import { PICTURE } from "../side/Sidebar";
import { useDoes } from "../useKeys";
import { intoBox, openFile, openItem, pressWords, toBox } from "./open";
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

/** A worker or an area on the page: its job and its steps, its chat, what it changed, and an area's notes. */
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
  const { area } = worker;
  // An area that is off has no copy of the code.
  const tabs = ["Work", ...(talk ? ["Chat"] : []), ...(area && !worker.branch ? [] : ["Changes"]), ...(area && !area.helper ? ["Notes"] : [])];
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
            {tab === "Work" ? <Work worker={worker} project={project} />
              : tab === "Notes" ? <Notes key={key} area={area!} agent={worker.id} project={project} />
              : <Changed worker={worker} />}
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

function Work({ worker, project }: { worker: Shown; project: string }) {
  const { area, at_work: at, branch, changes, todos } = worker;
  const now = (
    <>
      {!at && <p className="quiet">It is closed.</p>}
      {at && (at.asks !== null
        ? <p className="asks"><TextLink onPress={() => openItem(at.asks!)}>{at.what}</TextLink></p>
        : <p className={at.state === "need" ? "asks" : at.state === "bad" ? "bad" : "quiet"}>{at.what}</p>)}
    </>
  );
  return (
    <>
      {area && <Job area={area} now={now} />}
      {!area && worker.job && <p className="job">{worker.job}</p>}
      {!area && now}
      {todos.length > 0 && (
        <section>
          <Heading level={3}>Its steps</Heading>
          {worker.tone && <ProgressStrip tone={worker.tone} steps={todos.map((t) => t.step)} width={STRIP} />}
          <Steps steps={todos.map((t, i) => ({ id: i, row: { state: MARK[t.step], title: t.title } }))} />
        </section>
      )}
      {at && !area && todos.length === 0 && <p className="quiet">It has not written down its steps.</p>}
      {area && <AreaFacts area={area} project={project} />}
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

/** An area's job: its task, its stages, and what each left. */
function Job({ area: { job, next }, now }: { area: AreaPart; now: ReactNode }) {
  if (!job) return next.length > 0 ? <Next tasks={next} /> : <p className="quiet">It has had no job yet. The coordinator gives it one.</p>;
  return (
    <>
      <p className="job">{job.task}</p>
      <p className="quiet">{job.state}</p>
      {job.open && now}
      <Steps steps={job.stages.map((s, i) => ({ id: i, row: { state: MARK[s.step], title: s.name } }))} />
      {job.passed.length > 0 && (
        <section>
          <Heading level={3}>What came of it so far</Heading>
          {job.passed.map((p, i) => (
            <div key={job.passed.length - i} className="passed">
              <p><b>{p.title}.</b> {p.why}</p>
              {p.page && <Words html={p.page} />}
            </div>
          ))}
        </section>
      )}
      {next.length > 0 && <Next tasks={next} />}
    </>
  );
}

const Next = ({ tasks }: { tasks: string[] }) => (
  <section>
    <Heading level={3}>After that</Heading>
    {tasks.map((t) => <p key={t}>{t}</p>)}
  </section>
);

function AreaFacts({ area: { id, helper, job, next, paths }, project }: { area: AreaPart; project: string }) {
  const busy = job?.open || next.length > 0;
  return (
    <section>
      {!helper && <Heading level={3}>What it looks after</Heading>}
      {!helper && paths.length === 0 && <p className="quiet">Nothing is written down.</p>}
      {paths.map((p) => <p key={p}><code>{p}</code></p>)}
      <div className="ways">
        {job?.open && <Button onPress={() => doNow(project, { is: "stop_job", job: job.id, sure: false })}>Stop its job</Button>}
        {!busy && !helper && <Button onPress={() => doNow(project, { is: "close_area", area: id, sure: false })}>Close this area</Button>}
      </div>
    </section>
  );
}

/** Notes being written, by area: they stay while you look at something else. */
const drafts = new Map<string, Draft>();

/** `from`: the notes it was written from. `sent`: what was given to the area, until it has it. */
type Draft = { text: string; from: string; sent?: string };

/** What an area knows, to read and to change. */
function Notes({ area: { id, notes, notes_html, notes_max }, agent, project }: { area: AreaPart; agent: string; project: string }) {
  const key = `${project}/${agent}`;
  const [draft, setDraft] = useState(drafts.get(key));
  const box = useRef<HTMLTextAreaElement>(null);
  const editing = draft !== undefined;
  useEffect(() => {
    if (editing) box.current?.focus();
  }, [editing]);
  const write = (next?: Draft) => {
    if (next === undefined) drafts.delete(key);
    else drafts.set(key, next);
    setDraft(next);
  };
  // It may be refused, so what you wrote stays until the area's notes are that.
  const kept = draft?.sent === notes;
  useEffect(() => {
    if (!kept) return;
    drafts.delete(key);
    setDraft(undefined);
  }, [kept, key]);
  if (!editing) {
    return (
      <>
        {notes ? <div onClick={(e) => pressWords(e.nativeEvent, agent)}><Words html={notes_html} /></div> : <p className="quiet">It has no notes yet. It writes them at the end of each job.</p>}
        <Button onPress={() => write({ text: notes, from: notes })}>Change them</Button>
      </>
    );
  }
  const left = notes_max - [...draft.text].length;
  const moved = draft.from !== notes;
  return (
    <>
      <Field look="Notes">
        <textarea ref={box} aria-label="Notes" value={draft.text} rows={18} onChange={(e) => write({ text: e.target.value, from: draft.from })} />
      </Field>
      {left < 0 && <p className="bad">{-left} characters too many: notes are one page.</p>}
      {moved && (
        <>
          <p className="bad">The notes have changed since you began. Keeping yours replaces these:</p>
          <Words html={notes_html} />
        </>
      )}
      <div className="ways">
        <Button main off={left < 0} onPress={() => {
          write({ ...draft, sent: draft.text.trim() });
          doNow(project, { is: "area_notes", area: id, notes: draft.text.trim(), from: notes });
        }}>{moved ? "Replace them with mine" : "Keep them"}</Button>
        <Button onPress={() => write()}>Leave them as they were</Button>
      </div>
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
