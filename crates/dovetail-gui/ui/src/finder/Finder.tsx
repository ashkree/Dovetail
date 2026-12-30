import { type ReactNode, useEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Home } from "../gen/Home";
import type { Side } from "../gen/Side";
import { AreaPicture } from "../parts/AreaPicture";
import { FinderField } from "../parts/FinderField";
import { FinderRow } from "../parts/FinderRow";
import { Icon } from "../parts/Icon";
import { openReport, openWorker } from "../page/open";
import { PICTURE } from "../side/Sidebar";
import { useDoes } from "../useKeys";
import "./Finder.css";

/** Looking for something, or adding a project. */
export type FinderMode = "find" | "add";

type FinderProps = {
  mode: FinderMode;
  home: Home;
  /** The open project; none on Home. */
  open?: { id: string; side: Side };
  /** What was typed to add a project that could not be added. */
  typed: string;
  onMode(mode: FinderMode): void;
  /** `went`: something was picked, so the keys go to what it opened. */
  onClose(went: boolean): void;
  onAdd(typed: string): void;
};

type Hit = { group: string; key: string; lead: ReactNode; title: string; note?: string; /** Found by its note too. */ byNote?: boolean; waits?: boolean; go(): void; stays?: boolean };

/** Everything you can go to, in the order it is listed. */
function places({ home, open, onMode }: FinderProps): Hit[] {
  const workers = open?.side.workers.toSorted((a, b) => Number(b.state === "need") - Number(a.state === "need")) ?? [];
  const others = home.projects.filter((p) => p.id !== open?.id);
  const openChat = (agent: string | null) => () => void act({ do: "open_chat", agent });
  return [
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
    ...(open?.side.research ?? []).map((r): Hit => ({
      group: "Research",
      key: `research ${r.id}`,
      lead: <Icon name="book" big />,
      title: r.title,
      waits: r.waits,
      go: () => openReport(r.id),
    })),
    ...(open?.side.finished ?? []).filter((t) => t.report).map((t): Hit => ({
      group: "Reports",
      key: `report ${t.id}`,
      lead: <Icon name="book" big />,
      title: t.title,
      waits: t.waits,
      go: () => openReport(t.id),
    })),
    ...others.map((p): Hit => ({
      group: "Projects",
      key: `project ${p.id}`,
      lead: <Icon name="fold" big />,
      title: p.name,
      note: p.place,
      go: () => void act({ do: "open_project", id: p.id }),
    })),
    ...(open ? [
      { group: "Go to", key: "coordinator", lead: <Icon name="compass" big />, title: "The coordinator", go: openChat(null) },
      { group: "Go to", key: "home", lead: <Icon name="home" big />, title: "Home", go: () => void act({ do: "open_home" }) },
    ] : []),
    { group: "Go to", key: "add", lead: <Icon name="fold" big />, title: "Add a project", go: () => onMode("add"), stays: true },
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

/** Goes anywhere by typing a few letters. It lies over everything. */
export function Finder(props: FinderProps) {
  const { mode, typed, onClose, onAdd } = props;
  const [text, setText] = useState(mode === "add" ? typed : "");
  const [on, setOn] = useState(0);
  const field = useRef<HTMLInputElement>(null);
  const rows = useRef<HTMLDivElement>(null);
  useEffect(() => field.current!.focus(), []);

  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const hits = mode === "add"
    ? addable(text, onAdd)
    : places(props).filter((hit) => words.every((word) => (hit.byNote ? `${hit.title} ${hit.note ?? ""}` : hit.title).toLowerCase().includes(word)));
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
    if (hit.stays) write(typed);
    else onClose(true);
  };
  useDoes({
    next: () => setOn((at + 1) % hits.length || 0),
    prev: () => setOn((at - 1 + hits.length) % hits.length || 0),
    pick: () => pick(hits[at]),
    close: () => onClose(false),
  });

  const name = mode === "add" ? "Add a project" : "Find";
  return (
    <div className="over" onMouseDown={(e) => e.target === e.currentTarget && onClose(false)}>
      <div className="Finder Depth" role="dialog" aria-label={name}>
        <FinderField ref={field} value={text} placeholder={mode === "add" ? "The folder of your project, such as ~/code/garden" : "Find a worker, a report or a project"} onChange={write} />
        <div className="rows" ref={rows}>
          {hits.map((hit, i) => (
            <div key={hit.key}>
              {hit.group !== hits[i - 1]?.group && <small>{hit.group}</small>}
              <FinderRow lead={hit.lead} title={hit.title} note={hit.note} waits={hit.waits} selected={i === at} onPress={() => pick(hit)} />
            </div>
          ))}
          {mode === "find" && hits.length === 0 && <p>Nothing matches. Try fewer letters.</p>}
          {mode === "add" && hits.length === 0 && <p>Type a folder and press Enter. For a project without code, type a name.</p>}
        </div>
      </div>
    </div>
  );
}
