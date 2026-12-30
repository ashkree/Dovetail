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
import { fieldGone, keysGone, useDoes, usePlace } from "../useKeys";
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

  // A new question, a new answer on it, or one more or less in the round: no press at once.
  const shownAt = useRef(Date.now());
  const unread = () => Date.now() - shownAt.current < UNREAD;
  useLayoutEffect(() => {
    shownAt.current = Date.now();
  }, [open?.item, open?.options.length, round.questions.map((q) => q.item).join()]);
  /** What was typed for a question that went away from elsewhere, so that it is not lost. */
  const typedFor = round.gone_items.map((item) => ({ item, text: owns.get(`${round.project}/${item}`) })).filter((t) => t.text?.trim());

  /** The keys stay on the page when what they were on goes away. */
  const stay = () => {
    if (page.current!.contains(document.activeElement)) page.current!.focus();
  };
  const agree = () => {
    if (unread() || !round.send || round.item === null) return;
    stay();
    void act({ do: "agree", project: round.project, item: round.item });
  };
  // Dismissing takes two presses; the first one asks, at the foot of the page where it shows.
  const [asking, setAsking] = useState<number>();
  const askedAt = useRef(0);
  const dismissing = open !== undefined && asking === open.item;
  const keep = () => setAsking(undefined);
  const dismiss = () => {
    if (unread() || !open) return;
    if (!dismissing) {
      askedAt.current = Date.now();
      return setAsking(open.item);
    }
    // A double press is one press.
    if (Date.now() - askedAt.current < UNREAD) return;
    keep();
    owns.delete(`${round.project}/${open.item}`);
    stay();
    void act({ do: "dismiss", project: round.project, item: open.item });
  };
  useCancel(asking !== undefined, keep);

  useDoes({
    allow: round.send ? agree : undefined,
    unwhy: () => page.current!.focus(),
    dismiss: open ? dismiss : undefined,
    // Esc takes the question about dismissing back, and only that.
    out: dismissing ? keep : undefined,
  });

  const question = (asked: Asked) => (
    <OpenQuestion key={asked.item} asked={asked} round={round} unread={unread} stay={stay} page={page} onDismiss={dismiss} />
  );

  return (
    <>
      <div className="body" data-scrolls ref={body} onScroll={look}>
        <p className="who">{round.who}</p>
        {round.gone && <p className="caution">{round.gone}</p>}
        {typedFor.map((t) => <p className="typed" key={t.item}>You had typed: {t.text}</p>)}
        {round.questions.length === 0 ? (
          <Empty title="Nothing to answer" text="There is nothing left to do here." action={{ shortcut: "h", children: "Close", onPress: () => void act({ do: "close_page", talking: false }) }} />
        ) : (
          // One tree for one question and for many, so that a field being typed in stays.
          <Steps
            steps={round.questions.map((q, i) => ({
              id: q.item,
              row: !many
                ? undefined
                : q.item === round.item
                  ? { state: "wait" as const, title: `Question ${i + 1} of ${round.questions.length}` }
                  : {
                      state: q.picked === null ? ("plan" as const) : ("done" as const),
                      title: q.title,
                      now: q.picked ?? `Question ${i + 1}`,
                      onPress: () => openItem(q.item),
                    },
              under: q.item === round.item ? question(q) : undefined,
            }))}
          />
        )}
      </div>
      <footer>
        {dismissing ? (
          <div className="asking" data-dismiss>
            <ActionBar question="Dismiss without answering?">
              <Button shortcut="x" onPress={dismiss}>Dismiss</Button>
            </ActionBar>
          </div>
        ) : (
          round.send && (
            <ActionBar question={more ? "There is more below." : ""}>
              <Button main shortcut="y" onPress={agree}>{round.send}</Button>
            </ActionBar>
          )
        )}
        {typing && open && <p className="first">Esc first, then a number{round.send ? " or y" : ""}</p>}
      </footer>
    </>
  );
}

/** While something is asked about, doing anything else takes the question back. */
function useCancel(asking: boolean, cancel: () => void) {
  useEffect(() => {
    if (!asking) return;
    const moved = (event: Event) => {
      const onIt = (event.target as Element).closest?.("[data-dismiss]");
      if (event instanceof KeyboardEvent) {
        // `x` confirms, Esc has its own way (`out`), and a press on the button is that button's.
        if (["x", "Escape", "Shift"].includes(event.key) || (onIt && ["Enter", " ", "l", "ArrowRight"].includes(event.key))) return;
      } else if (onIt) return;
      cancel();
    };
    document.addEventListener("keydown", moved, true);
    document.addEventListener("pointerdown", moved, true);
    return () => {
      document.removeEventListener("keydown", moved, true);
      document.removeEventListener("pointerdown", moved, true);
    };
  }, [asking]);
}

type OpenProps = { asked: Asked; round: Round; unread(): boolean; stay(): void; onDismiss(): void } & Page;

/** The question that is open: its answers, your own, and the ways to talk about it. */
function OpenQuestion({ asked, round, unread, stay, page, onDismiss }: OpenProps) {
  const at = `${round.project}/${asked.item}`;
  const [own, setOwn] = useState(owns.get(at) ?? (asked.own ? asked.picked! : ""));
  const input = useRef<HTMLInputElement>(null);
  const said = useRef(0);
  // Taken away from elsewhere while being typed in: the keys that follow are still words.
  useLayoutEffect(() => {
    const field = input.current;
    return () => {
      if (document.activeElement !== field) return;
      fieldGone();
      keysGone();
    };
  }, []);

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
    // On the page it talks about the question; in the chat it only starts typing.
    type: () => (page.current!.contains(document.activeElement) ? talk() : toBox(round.agent)),
  });

  return (
    <Question
      title={asked.title}
      why={asked.why}
      options={asked.options}
      onPick={number}
      own={{ value: own, picked: asked.own && own.trim() === asked.picked, onChange: write, onSend: send, ref: input }}
    >
      <AskMore onExplain={explain} onIdeas={ideas} onTalk={talk} />
      <div className="dismiss" data-dismiss>
        <Pressable look="Tab" onPress={onDismiss}>Dismiss<Kbd>x</Kbd></Pressable>
      </div>
    </Question>
  );
}
