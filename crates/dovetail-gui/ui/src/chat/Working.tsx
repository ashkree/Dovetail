import { useEffect, useState } from "react";
import type { Now } from "../gen/Now";
import { Kbd } from "../parts/Kbd";
import { Mark } from "../parts/Mark";
import { TextLink } from "../parts/TextLink";

/** `12s`, `1m 05s`, `1h 02m`, as the terminal app writes it. */
function elapsed(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const two = (n: number) => String(n).padStart(2, "0");
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${two(s % 60)}s`;
  return `${Math.floor(s / 3600)}h ${two(Math.floor(s / 60) % 60)}m`;
}

/** How long it has been since `since` (Unix ms). Only this ticks, and it is not read out. */
function Since({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(tick);
  }, []);
  return <span className="time">{elapsed(now - since)}</span>;
}

type WorkingProps = {
  now: Now | null;
  /** Shows what it waits for, when that is a request. */
  onOpen?(): void;
  /** Questions that are not on the page, and the way to them. */
  questions?: { count: number; onOpen(): void };
  onStop(): void;
};

/** The line above the message box: whether the agent works, or waits for you. Empty while it is
    idle and has asked nothing that is out of sight. */
export function Working({ now, onOpen, questions, onStop }: WorkingProps) {
  const since = now?.since_ms ?? null;
  const unseen = questions && (
    <TextLink onPress={questions.onOpen}>{questions.count === 1 ? "1 question for you" : `${questions.count} questions for you`}</TextLink>
  );
  return (
    <div className={questions ? "now asks" : "now"}>
      {/* always there: a screen reader only reads out changes to what it already knows */}
      <p role="status">
        {now && <><Mark state={since === null ? "need" : "run"} />{since === null && onOpen
          ? <TextLink onPress={onOpen}>{now.what}</TextLink>
          : <span className={since === null ? "what waits" : "what"}>{now.what}</span>}</>}
        {!now && unseen && <><Mark state="need" />{unseen}</>}
      </p>
      {since !== null && <Since key={since} since={since} />}
      {now && unseen}
      {now && <span className="stop"><TextLink onPress={onStop}>Stop <Kbd>Ctrl+C</Kbd></TextLink></span>}
    </div>
  );
}
