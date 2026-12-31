import { type ReactNode, use, useLayoutEffect, useRef } from "react";
import { act } from "../bridge";
import { addCriterion, addRepo, changeBuild, doNow, editCriterion, OpenFinder, renameTask, returnCriterion, setTo } from "../finder/modes";
import type { BuildPage as Build } from "../gen/BuildPage";
import type { Criterion } from "../gen/Criterion";
import type { Fact } from "../gen/Fact";
import type { Goals } from "../gen/Goals";
import type { IdeaPage as Idea } from "../gen/IdeaPage";
import type { SettingsPage as Settings } from "../gen/SettingsPage";
import type { Stand } from "../gen/Stand";
import type { TaskPage as Task } from "../gen/TaskPage";
import type { Usage } from "../gen/Usage";
import { ActionBar } from "../parts/ActionBar";
import { Button } from "../parts/Button";
import { CodeBlock } from "../parts/CodeBlock";
import { Heading } from "../parts/Heading";
import { Loading } from "../parts/Loading";
import { Mark, type State } from "../parts/Mark";
import { Problem } from "../parts/Problem";
import { SideRow } from "../parts/SideRow";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { Words } from "../parts/Words";
import { openWorker, pressWords } from "./open";
import { close, copy, useKeysOn } from "./shared";
import "./PagePane.css";
import "./Board.css";

type SheetProps = {
  /** What `boardKey` calls it. */
  board: string;
  tab: string;
  name: string;
  children: ReactNode;
  footer?: ReactNode;
};

/** A page with one view. */
function Sheet({ board, tab, name, children, footer }: SheetProps) {
  const page = useRef<HTMLElement>(null);
  useKeysOn(page, board);
  // What was pressed may be gone once it is done: the page keeps the keys then.
  const had = useRef(false);
  useLayoutEffect(() => {
    if (had.current && document.activeElement === document.body) page.current!.focus();
  });
  return (
    <aside className="Page Depth Board" ref={page} tabIndex={-1} aria-label={name} data-board={board}
      onFocus={() => void (had.current = true)}
      onBlur={(e) => e.target.isConnected && (had.current = e.currentTarget.contains(e.relatedTarget))}
    >
      <Tabs tabs={[tab]} shown={0} onShow={() => {}} onClose={close} />
      <div className="body" data-scrolls>{children}</div>
      {footer && <footer>{footer}</footer>}
    </aside>
  );
}

const Facts = ({ facts }: { facts: Fact[] }) => (
  <table className="Table">
    <tbody>{facts.map((f) => <tr key={f.name}><th scope="row">{f.name}</th><td>{f.value}</td></tr>)}</tbody>
  </table>
);

/** A task: what it is, where it stands, and everything to do with it. */
export function TaskPage({ task, project }: { task: Task; project: string }) {
  const find = use(OpenFinder);
  return (
    <Sheet
      board={`task ${task.id}`}
      tab={`Task #${task.id}`}
      name={task.title}
      footer={(
        <ActionBar question="">
          {task.offers.map((o, i) => <Button key={o.title} main={i === 0} onPress={() => void act(o.act)}>{o.title}</Button>)}
        </ActionBar>
      )}
    >
      <Heading level={2}>{task.title}</Heading>
      <p className="quiet">
        {task.worker ? <TextLink onPress={() => openWorker(task.worker!)}>{task.state}</TextLink> : task.state}
        {" · "}
        <TextLink onPress={() => find(renameTask(project, task.id, task.title))}>Give it another title</TextLink>
      </p>
      {task.facts.length > 0 && <Facts facts={task.facts} />}
      {task.notes && <div onClick={(e) => pressWords(e.nativeEvent, "coordinator")}><Words html={task.notes} /></div>}
    </Sheet>
  );
}

/** Work that is built: how to try it, what it is, and what to say about it. */
export function BuildPage({ build, project }: { build: Build; project: string }) {
  const find = use(OpenFinder);
  const [main, ...others] = build.offers;
  const agent = build.area ?? "coordinator";
  const words = (html: string) => <div onClick={(e) => pressWords(e.nativeEvent, agent)}><Words html={html} /></div>;
  const failed = build.trying?.failed;
  return (
    <Sheet
      board={`build ${build.id}`}
      tab={build.tab}
      name={build.title}
      footer={main && (
        <ActionBar question="">
          <Button key={main.title} main={build.changes} onPress={() => void act(main.act)}>{main.title}</Button>
          {build.changes && <Button onPress={() => find(changeBuild(project, build.id))}>Change this</Button>}
          {others.map((o) => <Button key={o.title} onPress={() => void act(o.act)}>{o.title}</Button>)}
        </ActionBar>
      )}
    >
      <Heading level={2}>{build.title}</Heading>
      <p className="quiet">{build.state}</p>
      {build.to_try && words(build.to_try)}
      {build.trying && failed == null && <p className="now"><Mark state="run" />{build.trying.text}</p>}
      {failed != null && (
        <section>
          <Problem title={build.trying!.text} text="This is what it said last." />
          <CodeBlock name="What it said" lines={failed.split("\n").map((text) => ({ change: null, text }))} copy={failed} onCopy={copy} />
        </section>
      )}
      {build.built && <section><Heading level={3}>What was built</Heading>{words(build.built)}</section>}
      {build.facts.length > 0 && (
        <section>
          <Facts facts={build.facts} />
          {build.area && <p><TextLink onPress={() => openWorker(build.area!)}>Show the area</TextLink></p>}
        </section>
      )}
      <section><Heading level={3}>The plan</Heading>{words(build.plan)}</section>
    </Sheet>
  );
}

/** What an idea's chat has written down. Only the user sends it on. */
export const IdeaPage = ({ idea }: { idea: Idea }) => (
  <Sheet
    board={`idea ${idea.id}`}
    tab="Idea"
    name={idea.title}
    footer={(
      <ActionBar question="">
        {idea.offers.map((o, i) => <Button key={o.title} main={i === 0 && idea.main} onPress={() => void act(o.act)}>{o.title}</Button>)}
      </ActionBar>
    )}
  >
    <Heading level={2}>{idea.title}</Heading>
    <p className="quiet">{idea.state}</p>
    {idea.page
      ? <div onClick={(e) => pressWords(e.nativeEvent, idea.agent)}><Words html={idea.page} /></div>
      : <p>The chat writes down here what you two settle, as you talk.</p>}
    {idea.cut && <p className="quiet">The rest is in the file.</p>}
    {idea.page && <p className="quiet">In {idea.file}</p>}
  </Sheet>
);

const MARK: Record<Stand, State> = { open: "plan", claimed: "need", met: "done" };

/** The goals, and what must be true for each. */
export function GoalsPage({ goals: { goals }, project }: { goals: Goals; project: string }) {
  const find = use(OpenFinder);
  return (
    <Sheet board="goals" tab="Goals" name="Goals">
      {goals.length === 0 && <p className="quiet">There are none yet. Tell the coordinator what you want to reach.</p>}
      {goals.map((goal) => (
        <section key={goal.id}>
          <Heading level={3}>{goal.name}</Heading>
          {goal.about && <p className="quiet">{goal.about}</p>}
          <ul>{goal.criteria.map((c) => <OneCriterion key={c.id} criterion={c} project={project} />)}</ul>
          <p><TextLink onPress={() => find(addCriterion(project, goal.id, goal.name))}>Add what must be true</TextLink></p>
        </section>
      ))}
    </Sheet>
  );
}

function OneCriterion({ criterion: { id, text, state, evidence }, project }: { criterion: Criterion; project: string }) {
  const find = use(OpenFinder);
  return (
    <li>
      <Mark state={MARK[state]} />
      <div>
        <p>{text}</p>
        {evidence && <p className="quiet">{state === "claimed" ? "Said to be met: " : "Met: "}{evidence}</p>}
        {state === "claimed" && (
          <div className="ways">
            <Button onPress={() => doNow(project, { is: "approve_criterion", criterion: id })}>It is met</Button>
            <Button onPress={() => find(returnCriterion(project, id))}>Not yet</Button>
          </div>
        )}
        {state !== "met" && (
          <p className="links">
            <TextLink onPress={() => find(editCriterion(project, id, text))}>Say it differently</TextLink>
            <TextLink onPress={() => doNow(project, { is: "remove_criterion", criterion: id, sure: false })}>Remove it</TextLink>
          </p>
        )}
      </div>
    </li>
  );
}

const DAY = 24 * 60 * 60 * 1000;

/** "at 14:00" today, "on Friday" later. */
function resets(at: number) {
  const date = new Date(at);
  return at - Date.now() < DAY
    ? `at ${date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`
    : `on ${date.toLocaleDateString(undefined, { weekday: "long" })}`;
}

/** How much of each limit is used. */
export const UsagePage = ({ usage: { loading, pools } }: { usage: Usage }) => (
  <Sheet board="usage" tab="Usage" name="Usage limits">
    <Heading level={2}>Usage limits</Heading>
    {loading && <Loading text="Asking for them" />}
    {pools.map((pool) => (
      <section key={pool.name}>
        <Heading level={3}>{pool.name}</Heading>
        {pool.failed
          ? <Problem title="They could not be read" text={pool.notes.join(" ")} />
          : pool.notes.map((n) => <p key={n} className="quiet">{n}</p>)}
        {pool.limits.length > 0 && (
          <table className="Table">
            <tbody>
              {pool.limits.map((l) => (
                <tr key={l.name}>
                  <th scope="row">{l.name}</th>
                  <td>{l.used}% used{l.resets_ms !== null && <span className="quiet">, starts again {resets(l.resets_ms)}</span>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    ))}
  </Sheet>
);

/** The settings that are changed here, and where the others are. */
export function SettingsPage({ settings, project }: { settings: Settings; project: string }) {
  const find = use(OpenFinder);
  return (
    <Sheet board="settings" tab="Settings" name="Settings">
      <Heading level={2}>Settings</Heading>
      {settings.loading && <Loading text="Reading them" />}
      {settings.groups.map((group) => (
        <section key={group.title}>
          <Heading level={3}>{group.title}</Heading>
          {group.settings.map((s) => <SideRow key={s.name} title={s.name} note={s.note} right={s.value} onPress={() => find(setTo(s))} />)}
        </section>
      ))}
      {settings.adds_repos && (
        <section>
          <Heading level={3}>Its repos</Heading>
          {settings.repos.length > 0 && <Facts facts={settings.repos} />}
          <p><TextLink onPress={() => find(addRepo(project))}>Add a repo</TextLink></p>
        </section>
      )}
      {settings.file && <p className="quiet">Everything else is in {settings.file}. What you change there counts at once, or says what it waits for.</p>}
    </Sheet>
  );
}
