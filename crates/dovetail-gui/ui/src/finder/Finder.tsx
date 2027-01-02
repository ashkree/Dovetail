import { type ReactNode, useEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Chat } from "../gen/Chat";
import type { Home } from "../gen/Home";
import type { Offer } from "../gen/Offer";
import type { Page } from "../gen/Page";
import type { Side } from "../gen/Side";
import { AreaPicture } from "../parts/AreaPicture";
import { FinderField } from "../parts/FinderField";
import { FinderRow } from "../parts/FinderRow";
import { Icon } from "../parts/Icon";
import { openBoard, openIdea, openReport, openWorker } from "../page/open";
import { PICTURE } from "../side/Sidebar";
import { useDoes } from "../useKeys";
import { addCriterion, addRepo, changeBuild, closeWorker, doNow, type FinderMode, howItRuns, isAside, justHappens, newIdea, newTask, renameTask, returnCriterion, setTo, startWorker } from "./modes";
import "./Finder.css";

type FinderProps = {
  mode: FinderMode;
  home: Home;
  /** The open project; none on Home. */
  open?: { id: string; side: Side };
  /** The open chat. */
  chat?: Chat;
  /** The chat of the worker on the page. */
  talk?: Chat | null;
  /** What is on the page. */
  page?: Page;
  /** What was typed to add a project that could not be added. */
  typed: string;
  onMode(mode: FinderMode): void;
  /** `went`: something was picked, so the keys go to what it opened. */
  onClose(went: boolean): void;
  onAdd(typed: string): void;
};

type Hit = { group: string; key: string; lead: ReactNode; title: string; note?: string; /** Found by its note too. */ byNote?: boolean; waits?: boolean; /** It is so now. */ on?: boolean; /** Other words it is found by. */ also?: string; go(): void; stays?: boolean; /** It opens nothing, so the keys go back to where they were. */ done?: boolean };

const offered = (offers: Offer[]): Hit[] => offers.map((o) => ({
  group: o.group,
  key: `${o.group} ${o.title}`,
  lead: undefined,
  title: o.title,
  note: o.note ?? undefined,
  byNote: true,
  also: o.group,
  on: o.on,
  go: () => void act(o.act),
  done: justHappens(o.act),
}));

/** Everything that Dovetail does by itself. What the page is about comes first. */
function doing({ open, chat, talk, page, onMode }: FinderProps): { here: Hit[]; any: Hit[] } {
  const hit = (group: string, title: string, go: () => void, more?: Partial<Hit>): Hit => ({ group, key: `${group} ${title}`, lead: undefined, title, go, ...more });
  const on = (title: string, mode: () => FinderMode, more?: Partial<Hit>) => hit("Do", title, () => onMode(mode()), { stays: true, ...more });
  const stop = (chat: Chat) => () => void act({ do: "stop", agent: chat.agent });
  const project = open?.id ?? "";
  const here: Hit[] = [];
  if (open && page?.kind === "task") {
    here.push(...offered(page.offers), hit("This task", "Give it another title", () => onMode(renameTask(project, page.id, page.title)), { stays: true }));
  }
  if (open && page?.kind === "build") {
    here.push(...offered(page.offers));
    if (page.changes) here.push(hit("This work", "Change this", () => onMode(changeBuild(project, page.id)), { stays: true }));
  }
  if (open && page?.kind === "idea") here.push(...offered(page.offers));
  if (open && page?.kind === "worker" && page.at_work) {
    const group = page.name;
    if (talk?.now) here.push(hit(group, "Stop it", stop(talk)));
    if (talk?.runs) here.push(hit(group, "Its model, effort and permissions", () => onMode(howItRuns(talk)), { note: talk.runs.line, stays: true }));
    here.push(hit(group, "Close it", () => doNow(project, { is: "close_worker", agent: page.id, sure: false })));
  }
  if (open && page?.kind === "goals") {
    for (const goal of page.goals) {
      for (const c of goal.criteria.filter((c) => c.state === "claimed")) {
        const more = { key: `criterion ${c.id}`, note: goal.name, waits: true };
        here.push(
          hit("Said to be met", `It is met: ${c.text}`, () => doNow(project, { is: "approve_criterion", criterion: c.id }), { ...more, done: true }),
          hit("Said to be met", `Not yet: ${c.text}`, () => onMode(returnCriterion(project, c.id)), { ...more, key: `not ${c.id}`, stays: true }),
        );
      }
    }
    here.push(...page.goals.map((g) => hit("Add what must be true", `For ${g.name}`, () => onMode(addCriterion(project, g.id, g.name)), { key: `goal ${g.id}`, also: "add what must be true", stays: true })));
  }
  if (page?.kind === "settings") {
    here.push(...page.groups.flatMap((g) => g.settings.map((s) => hit(g.title, s.name, () => onMode(setTo(s)), { note: s.value, stays: true }))));
  }
  const any: Hit[] = [];
  if (open) {
    any.push(on("New task", () => newTask(project)));
    any.push(on("Work out an idea", () => newIdea(project), { also: "new ideate brainstorm" }));
    any.push(on("Start a worker on a task", () => startWorker(project, open.side)));
    if (open.side.workers.length > 0) any.push(on("Close a worker", () => closeWorker(project, open.side)));
  }
  if (chat) {
    const name = chat.tone ? chat.name : chat.agent === "home" ? "Dovetail" : chat.idea ? "this chat" : "the coordinator";
    if (chat.now) any.push(hit("Do", `Stop ${name}`, stop(chat)));
    if (chat.runs) any.push(on("Model, effort and permissions", () => howItRuns(chat), { note: chat.runs.line }));
    if (!isAside(chat)) {
      any.push(hit("Do", "Handoff", () => doNow(project, { is: "handoff", agent: chat.agent }), { note: "Go on in a new session that is told where this one was" }));
      any.push(hit("Do", "Fresh start", () => doNow(project, { is: "fresh_start", agent: chat.agent, sure: false }), { note: "Go on in a new session that knows nothing of this chat" }));
    }
    any.push(hit("Do", "Paste a picture", () => void act({ do: "paste", agent: chat.agent }), { note: `For ${chat.tone ? chat.name : "your next message"}, also with Ctrl+V` }));
  }
  if (open) {
    any.push(on("Add a repo to this project", () => addRepo(project)));
    any.push(hit("Do", "Choose the account of this project", () => openBoard({ is: "settings" })));
  }
  return { here, any };
}

/** Everything you can go to or do, in the order it is listed. */
function places(props: FinderProps): Hit[] {
  const { home, open, onMode } = props;
  const { here, any } = doing(props);
  const workers = [...(open?.side.areas ?? []), ...(open?.side.workers ?? [])].toSorted((a, b) => Number(b.state === "need") - Number(a.state === "need"));
  const others = home.projects.filter((p) => p.id !== open?.id);
  const openChat = (agent: string | null) => () => void act({ do: "open_chat", agent });
  return [
    ...here,
    ...workers.map((w): Hit => ({
      group: "Building now",
      key: `worker ${w.id}`,
      lead: <AreaPicture area={w} state={PICTURE[w.state]} />,
      title: w.name,
      note: w.job ?? undefined,
      byNote: true,
      waits: w.state === "need",
      go: () => openWorker(w.id),
    })),
    ...(open?.side.trials ?? []).map((t): Hit => ({
      group: "To try",
      key: `build ${t.id}`,
      lead: <Icon name="list" big />,
      title: t.title,
      waits: t.waits,
      go: () => openBoard({ is: "build", build: t.id }),
    })),
    ...(open?.side.research ?? []).map((r): Hit => ({
      group: "Research",
      key: `research ${r.id}`,
      lead: <Icon name="book" big />,
      title: r.title,
      waits: r.waits,
      go: () => openReport(r.id),
    })),
    ...(open?.side.ideas ?? []).map((i): Hit => ({
      group: "Ideas",
      key: `idea ${i.id}`,
      lead: <Icon name="bulb" big />,
      title: i.title,
      waits: i.state === "need",
      go: () => openIdea(i.id),
    })),
    ...any,
    ...(open ? [
      { group: "Go to", key: "coordinator", lead: <Icon name="compass" big />, title: "The coordinator", go: openChat(null) },
      { group: "Go to", key: "home", lead: <Icon name="home" big />, title: "Home", go: () => void act({ do: "open_home" }) },
      { group: "Go to", key: "goals", lead: <Icon name="list" big />, title: "Goals", waits: open.side.claims > 0, go: () => openBoard({ is: "goals" }) },
    ] : []),
    { group: "Go to", key: "usage", lead: <Icon name="logic" big />, title: "Usage limits", go: () => openBoard({ is: "usage" }) },
    { group: "Go to", key: "settings", lead: <Icon name="logic" big />, title: "Settings", go: () => openBoard({ is: "settings" }) },
    { group: "Go to", key: "add", lead: <Icon name="fold" big />, title: "Add a project", go: () => onMode("add"), stays: true },
    ...others.map((p): Hit => ({
      group: "Projects",
      key: `project ${p.id}`,
      lead: <Icon name="fold" big />,
      title: p.name,
      note: p.place,
      go: () => void act({ do: "open_project", id: p.id }),
    })),
    ...(open?.side.finished ?? []).filter((t) => t.report).map((t): Hit => ({
      group: "Reports",
      key: `report ${t.id}`,
      lead: <Icon name="book" big />,
      title: t.title,
      waits: t.waits,
      go: () => openReport(t.id),
    })),
    ...[...(open?.side.started ?? []), ...(open?.side.planned ?? [])].map((t): Hit => ({
      group: "Tasks",
      key: `task ${t.id}`,
      lead: <Icon name="list" big />,
      title: t.title,
      go: () => openBoard({ is: "task", task: t.id }),
    })),
  ];
}

/** What can be added from what was typed: a folder, or a name. */
function addable(typed: string, onAdd: FinderProps["onAdd"]): Hit[] {
  const text = typed.trim();
  if (!text) return [];
  const lead = <Icon name="fold" big />;
  return /^[~/.]/.test(text)
    ? [{ group: "Add a project", key: "folder", lead, title: `Add ${text}`, note: "The code in this folder", go: () => { onAdd(typed); void act({ do: "add_folder", path: text }); } }]
    : [{ group: "Add a project", key: "name", lead, title: `Add ${text}, without code`, note: "For research. For code, type its folder: ~/ or /", go: () => { onAdd(typed); void act({ do: "create_project", name: text, research: true, path: null }); } }];
}

/** Goes anywhere, and does anything that needs no agent, by typing a few letters. It lies over everything. */
export function Finder(props: FinderProps) {
  const { mode, typed, onClose, onAdd } = props;
  const writes = typeof mode === "object" && "what" in mode ? mode : undefined;
  const picks = typeof mode === "object" && "offers" in mode ? mode : undefined;
  const [text, setText] = useState(mode === "add" ? typed : (writes?.text ?? ""));
  const [on, setOn] = useState(0);
  const field = useRef<HTMLInputElement>(null);
  const rows = useRef<HTMLDivElement>(null);
  useEffect(() => field.current!.select(), []);

  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const matches = (hit: Hit) => {
    const said = `${hit.title} ${hit.byNote ? (hit.note ?? "") : ""} ${hit.also ?? ""}`.toLowerCase();
    return words.every((word) => said.includes(word));
  };
  const said = text.trim();
  const hits: Hit[] = mode === "add" ? addable(text, onAdd)
    : writes ? (said || writes.bare ? [{ group: writes.name, key: "write", lead: undefined, ...writes.say(said), go: () => void act(writes.what(said)), done: true }] : [])
    : (picks ? offered(picks.offers) : places(props)).filter(matches);
  const at = Math.min(on, hits.length - 1);
  // `void`: newer engines hand back a promise, which React would take for a clean-up.
  useEffect(() => void rows.current!.querySelector(".is-selected")?.scrollIntoView({ block: "nearest" }), [at, text]);

  const write = (text: string) => {
    setText(text);
    setOn(0);
  };
  const pick = (hit?: Hit) => {
    if (!hit) return;
    hit.go();
    if (!hit.stays) onClose(!hit.done);
  };
  useDoes({
    next: () => setOn((at + 1) % hits.length || 0),
    prev: () => setOn((at - 1 + hits.length) % hits.length || 0),
    pick: () => pick(hits[at]),
    close: () => onClose(false),
  });

  const name = typeof mode === "object" ? mode.name : mode === "add" ? "Add a project" : "Find";
  const placeholder = typeof mode === "object" ? mode.placeholder : mode === "add" ? "The folder of your project, such as ~/code/garden" : "Find anything, or say what to do";
  return (
    <div className="over" onMouseDown={(e) => e.target === e.currentTarget && onClose(false)}>
      <div className="Finder Depth" role="dialog" aria-label={name}>
        <FinderField ref={field} value={text} placeholder={placeholder} onChange={write} />
        <div className="rows" ref={rows}>
          {hits.map((hit, i) => (
            <div key={hit.key}>
              {hit.group !== hits[i - 1]?.group && <small>{hit.group}</small>}
              <FinderRow lead={hit.lead} title={hit.title} note={hit.note} right={hit.on && "now"} waits={hit.waits} selected={i === at} onPress={() => pick(hit)} />
            </div>
          ))}
          {writes && hits.length === 0 && <p>{writes.empty}</p>}
          {(mode === "find" || picks) && hits.length === 0 && <p>{(!said && picks?.empty) || "Nothing matches. Try fewer letters."}</p>}
          {mode === "add" && hits.length === 0 && <p>Type a folder and press Enter. For a project without code, type a name.</p>}
        </div>
      </div>
    </div>
  );
}
