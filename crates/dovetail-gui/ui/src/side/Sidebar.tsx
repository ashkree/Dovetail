import { type ReactNode, useState } from "react";
import { act } from "../bridge";
import type { HostView } from "../gen/HostView";
import type { Side } from "../gen/Side";
import type { Worker } from "../gen/Worker";
import { AreaPicture, type AreaState } from "../parts/AreaPicture";
import { Box } from "../parts/Box";
import { Icon } from "../parts/Icon";
import { IconButton } from "../parts/IconButton";
import { Kbd } from "../parts/Kbd";
import { Mark } from "../parts/Mark";
import { ProgressStrip } from "../parts/ProgressStrip";
import { SideRow } from "../parts/SideRow";
import { SideSection } from "../parts/SideSection";
import { TextLink } from "../parts/TextLink";
import { openBoard, openIdea, openItem, openReport, openWorker } from "../page/open";
import "./Sidebar.css";

type SidebarProps = {
  side: Side;
  host: HostView;
  /** Whose chat is open. */
  chat?: string;
  /** The worker on the page. */
  worker?: string;
  /** The request on the page. */
  shown?: number;
  /** The research task on the page. */
  reading?: number;
  /** The task on the page. */
  task?: number;
  /** The work to try on the page. */
  trial?: number;
  /** Moves a build one place up in the queue. */
  onRaise(build: number): void;
  onFind(): void;
};

const PROPOSED = "Waits for your yes";

/** The build in the queue whose row has the keys. */
export function buildAtKeys() {
  const id = document.activeElement?.closest<HTMLElement>(".Sidebar [data-build]")?.dataset.build;
  return id === undefined ? undefined : Number(id);
}

/** Rows of a long section before "Show more". */
const FEW = 6;
/** Where the words start: the progress is as wide as they are. */
const STRIP = 250;

/** Who runs the core, when that is worth knowing. A window that runs its own says nothing. */
function connection(host: HostView): ReactNode {
  if (host.state === "connecting") return "Connecting";
  if (host.state === "failed") return <span className="cut">Not connected</span>;
  return host.by === "terminal" ? "Shared with the terminal app" : undefined;
}

/** How a worker's state shows on its picture. */
export const PICTURE: Record<Worker["state"], AreaState | undefined> = { run: "run", need: "need", bad: "bad", idle: undefined };

/** A running worker. Pressing it shows its page. One that waits shows what for first, and its
    page when that is there already. */
const WorkerRow = ({ worker, open, shown }: { worker: Worker; open: boolean; shown?: number }) => (
  <SideRow
    area={worker}
    lead={<AreaPicture area={worker} state={PICTURE[worker.state]} />}
    title={worker.name}
    right={worker.now}
    note={worker.job}
    under={worker.steps.length > 0 && <ProgressStrip tone={worker.tone} steps={worker.steps} width={STRIP} />}
    waits={worker.state === "need"}
    open={open}
    onPress={() => (worker.asks === null || worker.asks === shown ? openWorker(worker.id) : openItem(worker.asks))}
  />
);

/** The areas without a job: a line, and the whole list when asked for. */
function Off({ areas, open }: { areas: Worker[]; open?: string }) {
  const [all, setAll] = useState(false);
  const one = areas.length === 1;
  return (
    <>
      {all && areas.map((a) => (
        <SideRow key={a.id} area={a} lead={<AreaPicture area={a} state="off" />} title={a.name} right="off" open={a.id === open} onPress={() => openWorker(a.id)} />
      ))}
      <div className="more"><TextLink onPress={() => setAll(!all)}>{all ? "Hide the areas that are off" : `${areas.length} ${one ? "area" : "areas"}, off`}</TextLink></div>
    </>
  );
}

/** The first few of a long list, and the rest when asked for. */
function Few<T>({ all, row }: { all: T[]; row(item: T): ReactNode }) {
  const [more, setMore] = useState(false);
  return (
    <>
      {(more ? all : all.slice(0, FEW)).map(row)}
      {all.length > FEW && (
        <div className="more"><TextLink onPress={() => setMore(!more)}>{more ? "Show fewer" : `${all.length - FEW} more`}</TextLink></div>
      )}
    </>
  );
}

type FrameProps = {
  /** For screen readers. */
  label: string;
  host: HostView;
  title: string;
  lead: ReactNode;
  onPress?(): void;
  onFind(): void;
  children?: ReactNode;
};

/** Always there. On a small screen only its pictures are, until the keys go in. */
export const Frame = ({ label, host, title, lead, onPress, onFind, children }: FrameProps) => (
  <nav className={`Sidebar Depth${host.state === "connected" ? "" : " is-cut"}`} aria-label={label}>
    <div className="inside">
      <div className="top">
        <SideRow lead={lead} title={title} note={connection(host)} onPress={onPress} />
        <SideRow lead={<Icon name="find" big />} title="Find" right={<Kbd>Space</Kbd>} onPress={onFind} />
      </div>
      <div className="sections">{children}</div>
    </div>
  </nav>
);

/** A project's sidebar: who is working, what comes next and what is finished. */
export function Sidebar({ side, host, chat, worker, shown, reading, task, trial, onRaise, onFind }: SidebarProps) {
  const openTask = (id: number) => () => openBoard({ is: "task", task: id });
  const name = side.project ?? "Dovetail";
  return (
    <Frame label="Work" host={host} title={name} lead={<Box>{name.charAt(0).toUpperCase()}</Box>} onPress={() => void act({ do: "open_home" })} onFind={onFind}>
      <SideSection title="Building now" short="Now">
        {side.workers.length + side.areas.length + side.started.length === 0 && <p>Nothing. Say it in the chat.</p>}
        {side.areas.map((a) => <WorkerRow key={a.id} worker={a} open={a.id === worker} shown={shown} />)}
        {side.workers.map((w) => <WorkerRow key={w.id} worker={w} open={worker ? w.id === worker : w.id === chat} shown={shown} />)}
        {side.started.map((t) => (
          <SideRow key={t.id} lead={<Mark state="wait" />} title={t.title} note={t.note} open={t.id === task} onPress={openTask(t.id)} />
        ))}
        {side.off.length > 0 && <Off areas={side.off} open={worker} />}
      </SideSection>
      {side.trials.length > 0 && (
        <SideSection title="To try" short="Try">
          {side.trials.map((t) => (
            <SideRow key={t.id} lead={<Mark state={t.waits ? "need" : "wait"} />} title={t.title} note={t.note} waits={t.waits} open={t.id === trial} onPress={() => openBoard({ is: "build", build: t.id })} />
          ))}
        </SideSection>
      )}
      {side.claims > 0 && (
        <SideSection title="Goals" short="Goals">
          <SideRow lead={<Mark state="need" />} title={side.claims === 1 ? "Something is said to be met" : `${side.claims} things are said to be met`} note={PROPOSED} waits onPress={() => openBoard({ is: "goals" })} />
        </SideSection>
      )}
      {side.research.length > 0 && (
        <SideSection title="Research" short="Study">
          {side.research.map((r) => (
            <SideRow
              key={r.id}
              lead={<AreaPicture area={{ name: r.title, tone: "grey", picture: "book" }} state={r.running ? "run" : "plan"} />}
              title={r.title}
              note={r.waits ? PROPOSED : r.running ? `${r.findings || "No"} finding${r.findings === 1 ? "" : "s"} so far` : "Waits for its turn"}
              waits={r.waits}
              open={r.id === reading}
              onPress={() => openReport(r.id)}
            />
          ))}
        </SideSection>
      )}
      {side.queue.length > 0 && (
        <SideSection title="Queue" short="Queue" note="starts by itself, in order">
          {side.queue.map((q, i) => (
            <div key={q.build ?? q.name} className="queued" data-build={q.build ?? undefined}>
              <SideRow lead={<Box quiet number>{i + 1}</Box>} title={q.job ?? q.name} note={q.job && q.name} open={q.build === null ? q.task !== null && q.task === task : q.build === trial} onPress={q.build !== null ? () => openBoard({ is: "build", build: q.build! }) : q.task === null ? undefined : openTask(q.task)} />
              {q.build !== null && i > 0 && <IconButton icon="raise" label="Move up in the queue" onPress={() => onRaise(q.build!)} />}
            </div>
          ))}
        </SideSection>
      )}
      {side.ideas.length > 0 && (
        <SideSection title="Ideas" short="Ideas" note="no work yet">
          <Few all={side.ideas} row={(i) => (
            <SideRow
              key={i.id}
              lead={<AreaPicture area={{ name: i.title, tone: "grey", picture: "bulb" }} state={PICTURE[i.state]} />}
              title={i.title}
              right={i.now || undefined}
              note={i.note}
              waits={i.state === "need"}
              open={chat === `idea-${i.id}`}
              onPress={() => openIdea(i.id)}
            />
          )} />
        </SideSection>
      )}
      {side.planned.length > 0 && (
        <SideSection title="Being planned" short="Plans" note="not started">
          <Few all={side.planned} row={(t) => (
            <SideRow
              key={t.id}
              lead={<Mark state={t.asks === null ? "plan" : "need"} />}
              title={t.title}
              note={t.note ?? undefined}
              waits={t.asks !== null}
              open={t.asks === null ? t.id === task : t.asks === shown}
              onPress={t.asks === null ? openTask(t.id) : () => openItem(t.asks!)}
            />
          )} />
        </SideSection>
      )}
      {side.finished.length > 0 && (
        <SideSection title="Finished" short="Done">
          <Few
            all={side.finished}
            row={(t) => (
              <SideRow
                key={t.id}
                lead={t.report ? <span className="report"><Icon name="book" big /></span> : <Mark state="done" />}
                title={t.title}
                note={t.waits ? PROPOSED : undefined}
                waits={t.waits}
                open={t.id === (t.report ? reading : task)}
                onPress={t.report || t.waits ? () => openReport(t.id) : openTask(t.id)}
              />
            )}
          />
        </SideSection>
      )}
    </Frame>
  );
}
