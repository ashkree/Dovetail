import { type ReactNode, useState } from "react";
import { act } from "../bridge";
import type { HostView } from "../gen/HostView";
import type { Side } from "../gen/Side";
import type { Worker } from "../gen/Worker";
import { AreaPicture, type AreaState } from "../parts/AreaPicture";
import { Box } from "../parts/Box";
import { Icon } from "../parts/Icon";
import { Kbd } from "../parts/Kbd";
import { Mark } from "../parts/Mark";
import { ProgressStrip } from "../parts/ProgressStrip";
import { SideRow } from "../parts/SideRow";
import { SideSection } from "../parts/SideSection";
import { TextLink } from "../parts/TextLink";
import { openItem, openReport } from "../page/open";
import { letGo } from "../useKeys";
import "./Sidebar.css";

type SidebarProps = {
  side: Side;
  host: HostView;
  /** Whose chat is open. */
  chat?: string;
  /** The request on the page. */
  shown?: number;
  /** The research task on the page. */
  reading?: number;
  onFind(): void;
};

const PROPOSED = "Waits for your yes";

/** Rows of a long section before "Show more". */
const FEW = 6;
/** Where the words start: the progress is as wide as they are. */
const STRIP = 250;

/** The keys go along to the chat. */
const openChat = (agent: string | null) => {
  letGo();
  void act({ do: "open_chat", agent });
};

/** Who runs the core, when that is worth knowing. A window that runs its own says nothing. */
function connection(host: HostView): ReactNode {
  if (host.state === "connecting") return "Connecting";
  if (host.state === "failed") return <span className="cut">Not connected</span>;
  return host.by === "terminal" ? "Shared with the terminal app" : undefined;
}

/** How a worker's state shows on its picture. */
export const PICTURE: Record<Worker["state"], AreaState | undefined> = { run: "run", need: "need", bad: "bad", idle: undefined };

/** A running worker. Pressing the one that is open goes back to the coordinator. One that waits
    shows what for first, and its chat when that is on the page. */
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
    onPress={() => (worker.asks === null || worker.asks === shown ? openChat(open ? null : worker.id) : openItem(worker.asks))}
  />
);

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
export function Sidebar({ side, host, chat, shown, reading, onFind }: SidebarProps) {
  const name = side.project ?? "Dovetail";
  return (
    <Frame label="Work" host={host} title={name} lead={<Box>{name.charAt(0).toUpperCase()}</Box>} onPress={() => void act({ do: "open_home" })} onFind={onFind}>
      <SideSection title="Building now" short="Now">
        {side.workers.length + side.started.length === 0 && <p>Nothing. Say it in the chat.</p>}
        {side.workers.map((w) => <WorkerRow key={w.id} worker={w} open={w.id === chat} shown={shown} />)}
        {side.started.map((t) => (
          <SideRow key={t.id} lead={<Mark state="wait" />} title={t.title} note={t.review ? "Waits to be checked" : "Begun, and nobody works on it now"} />
        ))}
      </SideSection>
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
          {side.queue.map((q, i) => <SideRow key={q.name} lead={<Box quiet number>{i + 1}</Box>} title={q.job ?? q.name} note={q.job && q.name} />)}
        </SideSection>
      )}
      {side.planned.length > 0 && (
        <SideSection title="Being planned" short="Plans" note="not started">
          <Few all={side.planned} row={(t) => <SideRow key={t.id} lead={<Mark state="plan" />} title={t.title} />} />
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
                open={t.report ? t.id === reading : undefined}
                onPress={t.report || t.waits ? () => openReport(t.id) : undefined}
              />
            )}
          />
        </SideSection>
      )}
    </Frame>
  );
}
