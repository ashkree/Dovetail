import { createContext } from "react";
import { act } from "../bridge";
import { toNewIdea } from "../page/open";
import { covers } from "../page/shared";
import type { Act } from "../gen/Act";
import type { Chat } from "../gen/Chat";
import type { Direct } from "../gen/Direct";
import type { Offer } from "../gen/Offer";
import type { SettingRow } from "../gen/SettingRow";
import type { Side } from "../gen/Side";

/** A list to pick one thing from. */
export type Pick = { name: string; placeholder: string; offers: Offer[]; empty?: string };

/** Something to type. `say`: what Enter does with it, in words. */
export type Write = {
  name: string;
  placeholder: string;
  /** What stands in the field already. */
  text?: string;
  /** Shown while there is nothing to do with what is typed. */
  empty: string;
  say(text: string): { title: string; note?: string };
  what(text: string): Act;
  /** It can be done without a word. */
  bare?: boolean;
};

/** Looking for something, adding a project, or one step further. */
export type FinderMode = "find" | "add" | Pick | Write;

/** Opens the finder, from anywhere in the window. */
export const OpenFinder = createContext<(mode: FinderMode) => void>(() => {});

export const direct = (project: string, what: Direct): Act => ({ do: "direct", project, what });
/** Whether `chat` is somebody else's than the one you usually talk to. */
export const isAside = (chat?: Chat) => !!chat && (chat.tone !== null || chat.idea !== null);
/** Whether `act` just happens: it opens nothing, and nothing is asked first. */
export const justHappens = (act: Act) => act.do === "direct" && !("sure" in act.what && !act.what.sure);
export const doNow = (project: string, what: Direct) => void act(direct(project, what));

/** A text without a second thing to know about it. */
const write = (name: string, placeholder: string, empty: string, title: (text: string) => string, what: (text: string) => Act, more?: Partial<Write>): Write =>
  ({ name, placeholder, empty, say: (text) => ({ title: title(text) }), what, ...more });

export const newTask = (project: string) => write(
  "New task", "What is to be done", "Type it in one line and press Enter. Nobody starts on it before you or the coordinator says so.",
  (title) => `Write down “${title}”`, (title) => direct(project, { is: "new_task", title }),
);

/** Starts a chat about an idea, which opens. */
export const newIdea = (project: string) => write(
  "Work out an idea", "What is it about?", "Say it in a few words and press Enter. A chat opens that does not see the code and writes down what you two settle. Nobody else reads it before you send it.",
  (text) => `Talk about “${text}”`,
  (text) => {
    toNewIdea();
    return direct(project, { is: "start_idea", text, page: !covers() });
  },
);

export const renameTask = (project: string, task: number, title: string) => write(
  "Another title", "What is to be done", "Type the new title.",
  (title) => `Call it “${title}”`, (title) => direct(project, { is: "rename_task", task, title }), { text: title },
);

export const changeBuild = (project: string, build: number) => write(
  "Change this", "What should be different", "Type it as you would say it. The area that built it does this and nothing else, and it comes back to you after a review.",
  (words) => `Have changed: “${words}”`, (words) => direct(project, { is: "change_build", build, words }),
);

export const addCriterion = (project: string, goal: number, name: string) => write(
  `For ${name}`, "What must be true", "Type one thing that must be true before this is reached.",
  (text) => `Add “${text}”`, (text) => direct(project, { is: "add_criterion", goal, text }),
);

export const editCriterion = (project: string, criterion: number, text: string) => write(
  "In other words", "What must be true", "Type what must be true.",
  (text) => `Say “${text}”`, (text) => direct(project, { is: "edit_criterion", criterion, text }), { text },
);

export const returnCriterion = (project: string, criterion: number) => write(
  "Not yet", "What is missing (optional)", "",
  (why) => (why ? `Say that “${why}”` : "Say only that it is not met"),
  (why) => direct(project, { is: "return_criterion", criterion, why: why || null }), { bare: true },
);

export const addRepo = (project: string) => write(
  "Add a repo", "A folder in the repo, such as ~/code/garden", "Type its folder. The coordinator knows about it from its next start on.",
  (path) => `Add ${path}`, (path) => direct(project, { is: "add_repo", path }),
);

/** The tasks nobody works on: picking one starts a worker on it. */
export const startWorker = (project: string, side: Side): Pick => ({
  name: "Start a worker",
  placeholder: "On which task?",
  empty: "Every task has a worker or is finished. Write down a new one first.",
  offers: [...side.started, ...side.planned].filter((t) => !t.planned).map((t) => ({
    group: "Start a worker on",
    title: t.title,
    note: null,
    on: false,
    act: direct(project, { is: "start_worker", task: t.id, repo: null }),
  })),
});

export const closeWorker = (project: string, side: Side): Pick => ({
  name: "Close a worker",
  placeholder: "Which one?",
  offers: side.workers.map((w) => ({
    group: "Close",
    title: w.name,
    note: w.job || null,
    on: false,
    act: direct(project, { is: "close_worker", agent: w.id, sure: false }),
  })),
});

/** The model, the effort and the permission mode of whoever's chat it is. */
export const howItRuns = (chat: Chat): Pick => ({
  name: `How ${chat.tone ? chat.name : chat.idea ? "this chat" : "it"} runs`,
  placeholder: `${chat.name}: another model, effort or permission`,
  offers: chat.runs?.offers ?? [],
});

export const setTo = ({ name, note, offers }: SettingRow): Pick => ({ name, placeholder: note, offers });
