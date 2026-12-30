import { type MouseEvent, type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { act } from "../bridge";
import type { Brief } from "../gen/Brief";
import type { Cite } from "../gen/Cite";
import type { Proposal } from "../gen/Proposal";
import type { Report } from "../gen/Report";
import { ActionBar } from "../parts/ActionBar";
import { Box } from "../parts/Box";
import { Button } from "../parts/Button";
import { Empty } from "../parts/Empty";
import { Heading } from "../parts/Heading";
import { Kbd } from "../parts/Kbd";
import { Loading } from "../parts/Loading";
import { Problem } from "../parts/Problem";
import { SideRow } from "../parts/SideRow";
import { SourceNote } from "../parts/SourceNote";
import { Steps } from "../parts/Steps";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { Words } from "../parts/Words";
import { useDoes, usePlace } from "../useKeys";
import { openFile, pressWords, toBox } from "./open";
import { close, covers, UNREAD, useKeysOn } from "./shared";
import "./PagePane.css";
import "./Report.css";

/** Where you were in each report, for when you come back to it. */
type Kept = { tab?: string; scroll: number; open: Open | null };
const kept = new Map<string, Kept>();

/** The source that is open: the number or row it was opened from, and what it stands for. */
type Open = { at: number; id: string };

/** What `]` and `[` go through: the numbers in the text, or the rows among the sources. */
const STOPS = "button.SourceNumber, [data-source] > .Pressable";
const stops = (body: HTMLElement) => [...body.querySelectorAll<HTMLElement>(STOPS)];
const idOf = (stop: HTMLElement) => stop.dataset.cite ?? stop.parentElement!.dataset.source!;

/** A research task on the page: what has been found so far, the report, and its sources. */
export function ReportPage({ report }: { report: Report }) {
  const page = useRef<HTMLElement>(null);
  useKeysOn(page, report.task);

  const key = `${report.project}/${report.task}`;
  const [place] = useState(() => {
    const at = kept.get(key) ?? { scroll: 0, open: null };
    kept.set(key, at);
    return at;
  });
  const tabs = [
    ...(report.written ? ["Report"] : []),
    ...(report.running || !report.written ? ["Progress"] : []),
    "Sources",
  ];
  const [picked, setPicked] = useState(place.tab);
  const tab = picked && tabs.includes(picked) ? picked : tabs[0]!;
  const [open, setOpen] = useState(place.open);
  place.tab = picked;
  place.open = open;
  const show = (tab: string) => {
    place.scroll = 0;
    setOpen(null);
    setPicked(tab);
  };

  const body = useRef<HTMLDivElement>(null);
  const full = report.full;
  const whole = full && report.cites.find((c) => c.id === full.id);
  // A new view starts at its top, or where you left it.
  useLayoutEffect(() => {
    body.current!.scrollTop = full ? 0 : place.scroll;
  }, [full?.id, tab, report.html === null]);

  const cite = open && report.cites.find((c) => c.id === open.id);
  useEffect(() => {
    if (cite && !cite.note && !cite.missing) void act({ do: "read_cite", cite: cite.id });
  }, [cite?.id, cite?.missing]);

  const toggle = (stop: HTMLElement) => {
    const at = stops(body.current!).indexOf(stop);
    setOpen(open?.at === at ? null : { at, id: idOf(stop) });
  };
  /** To the next number, and an open source comes along. */
  const step = (by: 1 | -1) => {
    const all = stops(body.current!);
    let at = all.indexOf(document.activeElement as HTMLElement);
    if (at >= 0) at += by;
    else if (open) at = open.at + by;
    else {
      // The first one in sight, or the last with `[`.
      const view = body.current!.getBoundingClientRect();
      const seen = (stop: HTMLElement) => stop.getBoundingClientRect().top >= view.top && stop.getBoundingClientRect().bottom <= view.bottom;
      const near = by > 0 ? all.findIndex(seen) : all.findLastIndex(seen);
      at = near >= 0 ? near : by > 0 ? 0 : all.length - 1;
    }
    const to = all[at];
    if (!to) return;
    to.focus({ preventScroll: true });
    to.scrollIntoView({ block: "nearest" });
    if (open) setOpen({ at, id: idOf(to) });
  };

  const readWhole = (id: string | null) => {
    page.current!.focus();
    void act({ do: "read_whole", cite: id });
  };
  const browse = (of: Cite) => {
    if (of.url) void act({ do: "open_link", url: of.url });
    else if (of.file) openFile(report.agent, of.file);
  };

  /** Puts the message box on the report, and the keys in it. */
  const talk = () => {
    void act({ do: "open_chat", agent: null });
    toBox(report.agent);
    if (covers()) void act({ do: "close_page", talking: true });
  };

  const typing = usePlace() === "typing";
  useDoes({
    nextCite: () => step(1),
    prevCite: () => step(-1),
    browser: () => {
      const on = document.activeElement as HTMLElement;
      const of = full ? whole : on.matches(STOPS) ? report.cites.find((c) => c.id === idOf(on)) : cite;
      if (of) browse(of);
    },
    // On the page it talks about the report; in the chat it only starts typing.
    type: () => (page.current!.contains(document.activeElement) ? talk() : document.querySelector<HTMLTextAreaElement>(".Writer textarea")?.focus()),
  });

  const note = cite && (
    <SourceNote title={cite.title} at={cite.place} kind={cite.note?.what} text={cite.note?.text ?? (cite.missing ? undefined : "Reading it…")}>
      {!cite.missing && <TextLink onPress={() => readWhole(cite.id)}>Read it all</TextLink>}
      {cite.url && <TextLink onPress={() => browse(cite)}>Open in browser<Kbd>o</Kbd></TextLink>}
      {cite.file && <TextLink onPress={() => browse(cite)}>Open the file</TextLink>}
    </SourceNote>
  );

  const press = (event: MouseEvent) => {
    if (pressWords(event.nativeEvent, report.agent)) return;
    const number = (event.target as Element).closest<HTMLElement>("button.SourceNumber");
    if (number && event.button === 0) toggle(number);
  };

  return (
    <aside className="Page Depth Report" ref={page} tabIndex={-1} aria-label={report.title} data-task={report.task}>
      <Tabs tabs={tabs} shown={tabs.indexOf(tab)} onShow={(i) => show(tabs[i]!)} onClose={close} />
      <div className="body" data-scrolls ref={body} onScroll={() => !full && (place.scroll = body.current!.scrollTop)}>
        {report.failed && <Problem title="Something did not load" text={report.failed} />}
        {full ? (
          <Whole key={full.id} cite={whole ?? undefined} html={full.html} onPress={press} onBack={() => readWhole(null)} onBrowse={browse} />
        ) : (
          <>
            {tab === "Report" && (
              <>
                {report.running && <p className="lead">More research is running, so this report may change.</p>}
                {report.html === null
                  ? <Loading text="Reading the report" />
                  : <Written html={report.html} onPress={press} open={open?.at ?? null} note={note} />}
              </>
            )}
            {tab === "Progress" && <Progress report={report} onRead={readWhole} />}
            {tab === "Sources" && <Sources report={report} open={open} note={note} onToggle={toggle} onRead={readWhole} />}
          </>
        )}
      </div>
      {report.proposals.length > 0 && <Proposals key={report.proposals[0]!.item} project={report.project} proposals={report.proposals} page={page} />}
      {!report.proposals.length && report.written && (
        <footer className="narrow">
          <ActionBar question="">
            <Button shortcut="i" off={typing} onPress={talk}>Talk about it</Button>
          </ActionBar>
        </footer>
      )}
    </aside>
  );
}

type Press = (event: MouseEvent) => void;

/** The report, with the open source right under the sentence whose number opened it. */
function Written({ html, onPress, open, note }: { html: string; onPress: Press; open: number | null; note: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const numbers = box.current!.querySelectorAll<HTMLElement>("button.SourceNumber");
    numbers.forEach((n, i) => {
      n.classList.toggle("is-open", i === open);
      n.setAttribute("aria-expanded", String(i === open));
    });
    const number = open === null ? undefined : numbers[open];
    if (!number) return setSlot(null);
    const made = document.createElement("div");
    underSentence(number, made);
    setSlot(made);
    return () => {
      const around = made.parentNode;
      made.remove();
      around?.normalize();
    };
  }, [html, open]);
  return (
    <div onClick={onPress} onAuxClick={onPress}>
      <Words html={html} box={box} />
      {slot && createPortal(note, slot)}
    </div>
  );
}

/** A full stop, a question mark or the like that ends a sentence. */
const END = /[.!?…]["')\]”’]*(?=\s|$)/;

/** Puts `slot` after the sentence that `number` stands in, or that ends right before it. */
function underSentence(number: HTMLElement, slot: HTMLElement) {
  const table = number.closest(".words table");
  if (table) return table.after(slot);
  const block = number.closest("p, li, h1, h2, h3, h4, h5, h6, blockquote") ?? number.parentElement!;

  const before = document.createRange();
  before.setStart(block, 0);
  before.setEndBefore(number);
  const said = before.cloneContents();
  said.querySelectorAll("button.SourceNumber").forEach((n) => n.remove());
  // "…is so. [1][2]": the sentence is over, and these numbers belong to it.
  let after: Node = number;
  if (/[.!?…]["')\]”’]*\s*$/.test(said.textContent ?? "")) {
    while (after.nextSibling instanceof HTMLElement && after.nextSibling.matches("button.SourceNumber")) after = after.nextSibling;
    return (after as HTMLElement).after(slot);
  }
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const text = walker.currentNode as Text;
    if (!(number.compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING)) continue;
    // Not inside a number, a link or code: a full stop there ends nothing.
    if (text.parentElement!.closest("button, a, code, ul, ol")) continue;
    const end = END.exec(text.data);
    if (!end) continue;
    text.splitText(end.index + end[0].length);
    return text.after(slot);
  }
  // The sentence has no end: under the block, before a list inside it.
  const list = block.querySelector(":scope > ul, :scope > ol");
  if (list) list.before(slot);
  else block.append(slot);
}

/** What was asked and what the helpers have found, while there is no more to show. */
function Progress({ report, onRead }: { report: Report; onRead(id: string): void }) {
  const found = report.findings.length;
  const outside = report.findings.filter((f) => !report.rounds.some((r) => r.n === f.round));
  const rows = (of: Report["findings"]) =>
    of.map((f) => {
      const cite = report.cites.find((c) => c.id === f.id);
      return <SideRow key={f.id} lead={<Box quiet number>{f.sources.length}</Box>} title={cite?.title ?? "Loading"} note={cite?.place} onPress={() => onRead(f.id)} />;
    });
  const state = { run: "run", wait: "plan", done: "done" } as const satisfies Record<Brief["state"], string>;
  return (
    <>
      <Heading level={2}>{report.title}</Heading>
      <p className="lead">
        {report.running ? "Being researched" : "Waits for its turn"}. {found || "No"} finding{found === 1 ? "" : "s"} so far. What a helper reads shows once it has finished.
      </p>
      {report.rounds.length > 0 && (
        <Steps
          steps={report.rounds.map((r) => {
            const under = rows(report.findings.filter((f) => f.round === r.n));
            return { id: r.n, row: { state: state[r.state], title: r.text }, under: under.length > 0 ? under : undefined };
          })}
        />
      )}
      {outside.length > 0 && (
        <section>
          {report.rounds.length > 0 && <Heading level={3}>Outside a round</Heading>}
          {rows(outside)}
        </section>
      )}
      {found === 0 && <Empty title="Nothing found yet" text="Findings show here as helpers finish." />}
    </>
  );
}

type SourcesProps = { report: Report; open: Open | null; note: ReactNode; onToggle(stop: HTMLElement): void; onRead(id: string): void };

/** Every finding with what it read. A row opens the source under it. */
function Sources({ report, open, note, onToggle, onRead }: SourcesProps) {
  const of = (id: string) => report.cites.find((c) => c.id === id);
  // Named by the report, and in no finding's list.
  const listed = new Set(report.findings.flatMap((f) => [f.id, ...f.sources]));
  const others = report.cites.filter((c) => !listed.has(c.id));
  if (report.findings.length === 0 && others.length === 0) return <Empty title="No sources yet" text="They show here as helpers finish." />;
  let at = 0;
  const row = (id: string) => {
    const cite = of(id);
    const here = at++;
    return (
      <div key={`${id} ${here}`} data-source={id} onClick={(e) => e.currentTarget.firstElementChild!.contains(e.target as Node) && onToggle(e.currentTarget.firstElementChild as HTMLElement)}>
        <SideRow
          lead={<Box quiet={!cite?.n} number>{cite?.n ?? "·"}</Box>}
          title={cite?.title ?? "Loading"}
          note={cite?.place}
          open={open?.at === here}
          onPress={() => {}}
        />
        {open?.at === here && note}
      </div>
    );
  };
  return (
    <>
      {report.findings.map((f) => (
        <section key={f.id}>
          <Heading level={3}>{of(f.id)?.title ?? "Loading"}</Heading>
          <p className="of">
            {of(f.id)?.n ? `Number ${of(f.id)!.n} in the report · ` : ""}
            {f.id} · <TextLink onPress={() => onRead(f.id)}>Read what it found</TextLink>
          </p>
          {f.sources.map(row)}
        </section>
      ))}
      {others.length > 0 && (
        <section>
          {report.findings.length > 0 && <Heading level={3}>Also named</Heading>}
          {others.map((c) => row(c.id))}
        </section>
      )}
    </>
  );
}

type WholeProps = { cite?: Cite; html: string | null; onPress: Press; onBack(): void; onBrowse(of: Cite): void };

/** All of one finding or source, over the report. */
function Whole({ cite, html, onPress, onBack, onBrowse }: WholeProps) {
  // `h` and Esc go back to the report first, and only then close it.
  useDoes({ back: onBack, out: onBack });
  return (
    <>
      {/* What opens whole says at its top what it is. */}
      <TextLink onPress={onBack}>Back<Kbd>h</Kbd></TextLink>
      {cite?.url && <TextLink onPress={() => onBrowse(cite)}>Open in browser<Kbd>o</Kbd></TextLink>}
      {cite?.file && <TextLink onPress={() => onBrowse(cite)}>Open the file</TextLink>}
      {html === null ? <Loading text="Reading it" /> : <div onClick={onPress} onAuxClick={onPress}><Words html={html} /></div>}
    </>
  );
}

/** What the coordinator wants a yes for, the first one first. */
function Proposals({ project, proposals, page }: { project: string; proposals: Proposal[]; page: RefObject<HTMLElement | null> }) {
  const [shownAt] = useState(Date.now);
  const sent = useRef(false);
  const proposal = proposals[0]!;
  const answer = (is: "allow" | "always" | "deny") => {
    if (sent.current || Date.now() - shownAt < UNREAD) return;
    sent.current = true;
    page.current!.focus();
    const decision = is === "deny" ? { is, why: null } : { is };
    void act({ do: "decide", project, item: proposal.item, decision });
  };
  const allow = () => answer("allow");
  const always = () => answer("always");
  const deny = () => answer("deny");
  useDoes({ allow, always: proposal.idea ? always : undefined, deny });
  return (
    <footer className="proposal">
      <p className="who">
        {proposal.idea ? "An idea" : "A decision"} for your yes
        {proposals.length > 1 && ` · ${proposals.length - 1} more after this one`}
      </p>
      <p>{proposal.text}</p>
      {proposal.why && <p className="why">{proposal.why}</p>}
      {proposal.rejected.map((r, i) => <p key={i} className="why">Not {r}</p>)}
      <ActionBar question="">
        <Button shortcut="d" onPress={deny}>Drop it</Button>
        {proposal.idea && <Button shortcut="A" onPress={always}>Research it next</Button>}
        <Button main shortcut="y" onPress={allow}>{proposal.idea ? "Make it a task" : "Accept"}</Button>
      </ActionBar>
    </footer>
  );
}
