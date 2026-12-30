import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Asked } from "../gen/Asked";
import type { Pick } from "../gen/Pick";
import type { Round } from "../gen/Round";
import { ActionBar } from "../parts/ActionBar";
import { AskMore } from "../parts/AskMore";
import { Button } from "../parts/Button";
import { Empty } from "../parts/Empty";
import { Kbd } from "../parts/Kbd";
import { Pressable } from "../parts/Pressable";
import { Question } from "../parts/Question";
import { Steps } from "../parts/Steps";
import { useDoes, usePlace } from "../useKeys";
import { openItem, toBox } from "./open";
import { UNREAD, useMore } from "./shared";

/** What is typed as your own answer and not sent, so that closing the page loses nothing. */
const owns = new Map<string, string>();

/** Whether the page lies over the chat, so talking has to make way for it. */
const covers = () => matchMedia("(max-width: 800px)").matches;

type Page = { page: RefObject<HTMLElement | null> };

/** A question, or a round of them with one open at a time. */
export function Questions({ round, page }: { round: Round } & Page) {
  const { body, more, look } = useMore();
  const typing = usePlace() === "typing";
  const open = round.questions.find((q) => q.item === round.item);
  const many = round.questions.length > 1;

  // A new question, or a new answer on it, takes no press at once.
  const shownAt = useRef(Date.now());
  const unread = () => Date.now() - shownAt.current < UNREAD;
  useLayoutEffect(() => {
    shownAt.current = Date.now();
  }, [open?.item, open?.options.length]);

  /** The keys stay on the page when what they were on goes away. */
  const stay = () => {
    if (page.current!.contains(document.activeElement)) page.current!.focus();
  };
  const agree = () => {
    if (unread() || !round.send || round.item === null) return;
    stay();
    void act({ do: "agree", project: round.project, item: round.item });
  };
  useDoes({ allow: round.send ? agree : undefined, unwhy: () => page.current!.focus() });

  const question = (asked: Asked) => (
    <OpenQuestion key={asked.item} asked={asked} round={round} unread={unread} stay={stay} page={page} />
  );

  return (
    <>
      <div className="body" data-scrolls ref={body} onScroll={look}>
        <p className="who">{round.who}</p>
        {round.gone && <p className="caution">{round.gone}</p>}
        {round.questions.length === 0 ? (
          <Empty title="Nothing to answer" text="There is nothing left to do here." action={{ shortcut: "h", children: "Close", onPress: () => void act({ do: "close_page", talking: false }) }} />
        ) : many ? (
          <Steps
            steps={round.questions.map((q, i) => ({
              id: q.item,
              ...(q.item === round.item
                ? { state: "wait" as const, title: `Question ${i + 1} of ${round.questions.length}`, under: question(q) }
                : {
                    state: q.picked === null ? ("plan" as const) : ("done" as const),
                    title: q.title,
                    now: q.picked ?? `Question ${i + 1}`,
                    onPress: () => openItem(q.item),
                  }),
            }))}
          />
        ) : (
          open && question(open)
        )}
      </div>
      <footer>
        {round.send && (
          <ActionBar question={more ? "There is more below." : ""}>
            <Button main shortcut="y" onPress={agree}>{round.send}</Button>
          </ActionBar>
        )}
        {typing && open && <p className="first">Esc first, then a number{round.send ? " or y" : ""}</p>}
      </footer>
    </>
  );
}

/** Whether dismissing is being asked about. Doing anything else takes the question back. */
function useDismissing(button: RefObject<HTMLElement | null>) {
  const [asking, ask] = useState(false);
  useEffect(() => {
    if (!asking) return;
    const moved = (event: Event) => {
      // `x` confirms, and Esc has its own way (`out`).
      if (event instanceof KeyboardEvent && (event.key === "x" || event.key === "Escape" || event.key === "Shift")) return;
      if (button.current!.contains(event.target as Node)) return;
      ask(false);
    };
    document.addEventListener("keydown", moved, true);
    document.addEventListener("pointerdown", moved, true);
    return () => {
      document.removeEventListener("keydown", moved, true);
      document.removeEventListener("pointerdown", moved, true);
    };
  }, [asking]);
  return [asking, ask] as const;
}

type OpenProps = { asked: Asked; round: Round; unread(): boolean; stay(): void } & Page;

/** The question that is open: its answers, your own, and the ways to talk about it. */
function OpenQuestion({ asked, round, unread, stay, page }: OpenProps) {
  const at = `${round.project}/${asked.item}`;
  const [own, setOwn] = useState(owns.get(at) ?? (asked.own ? asked.picked! : ""));
  const input = useRef<HTMLInputElement>(null);
  const said = useRef(0);
  const dismissing = useRef<HTMLDivElement>(null);
  const [asking, keep] = useDismissing(dismissing);

  const write = (text: string) => {
    owns.set(at, text);
    setOwn(text);
  };
  const pick = (pick: Pick) => {
    if (unread()) return;
    stay();
    void act({ do: "pick", project: round.project, item: asked.item, pick });
  };
  const number = (n: number) => pick({ is: "option", number: n });
  const send = () => {
    if (own.trim() === "" || unread()) return;
    owns.delete(at);
    pick({ is: "own", text: own });
  };

  /** Puts the message box on the question, and the keys in it. */
  const talk = () => {
    toBox(round.agent);
    void act({ do: "subject", item: asked.item, on: true });
    if (covers()) void act({ do: "close_page", talking: true });
  };
  /** A press that sends the agent a message: one press, one message. */
  const say = (text: string) => {
    if (unread() || Date.now() - said.current < UNREAD) return;
    said.current = Date.now();
    void act({ do: "talk_about", project: round.project, item: asked.item, text });
    if (covers()) void act({ do: "close_page", talking: true });
  };
  /** Takes the question away, on the second press: the first one asks. */
  const dismiss = () => {
    if (unread()) return;
    if (!asking) return keep(true);
    keep(false);
    owns.delete(at);
    stay();
    void act({ do: "dismiss", project: round.project, item: asked.item });
  };
  const explain = () => say("Explain this one to me.");
  const ideas = () => say("Any other ideas?");

  useDoes({
    number: (key) => {
      const n = Number(key);
      if (n <= asked.options.length) number(n);
      else if (n === asked.options.length + 1) input.current!.focus();
    },
    answer: send,
    explain,
    ideas,
    dismiss,
    // Esc takes the question about dismissing back, and only that.
    out: asking ? () => keep(false) : undefined,
    // On the page it talks about the question; in the chat it only starts typing.
    type: () => (page.current!.contains(document.activeElement) ? talk() : toBox(round.agent)),
  });

  return (
    <Question
      title={asked.title}
      why={asked.why}
      options={asked.options}
      onPick={number}
      own={{ value: own, picked: asked.own && own === asked.picked, onChange: write, onSend: send, ref: input }}
    >
      <AskMore onExplain={explain} onIdeas={ideas} onTalk={talk} />
      <div className={asking ? "dismiss asking" : "dismiss"} ref={dismissing}>
        <Pressable look="Tab" onPress={dismiss}>{asking ? "Dismiss without answering?" : "Dismiss"}<Kbd>x</Kbd></Pressable>
      </div>
    </Question>
  );
}
