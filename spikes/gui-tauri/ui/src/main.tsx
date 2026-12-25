import "@fontsource-variable/atkinson-hyperlegible-next";
import "@fontsource-variable/jetbrains-mono";
import "@fontsource/zilla-slab/latin-600.css";
import "./style.css";
import { lazy, memo, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";

type Props = { total: number; full: boolean; quick: boolean };
type Entry = { id: number; who: string; time: string; text: string; html: string | null };
const invoke = (window as any).__TAURI__.core.invoke as <T>(name: string, args?: object) => Promise<T>;
const frame = () => new Promise<number>((done) => requestAnimationFrame(done));
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const mark = (name: string) => invoke("mark", { name });

/** How long to sit still while `measure.py` reads the memory. */
let settle = 5000;
/** Messages in the page at once, and how far the window moves at an edge. */
const SIZE = 16;
const STEP = 5;

// Loaded only for the comparison with formatting in the page.
const Markdown = lazy(async () => {
  const [{ default: Md }, { default: gfm }] = await Promise.all([import("react-markdown"), import("remark-gfm")]);
  return { default: ({ text }: { text: string }) => <Md remarkPlugins={[gfm]}>{text}</Md> };
});

const Message = memo(({ entry }: { entry: Entry }) => (
  <div className={entry.who === "You" ? "you" : "msg"} data-id={entry.id}>
    <b>{entry.who}<small>{entry.time}</small></b>
    {entry.html === null ? <Suspense><Markdown text={entry.text} /></Suspense> : <div dangerouslySetInnerHTML={{ __html: entry.html }} />}
  </div>
));

function Chat({ total, full, quick }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [items, setItems] = useState<Entry[]>([]);
  const anchor = useRef<{ id: string; top: number } | null>(null);
  const busy = useRef(false);

  const load = async (start: number, count: number) => {
    busy.current = true;
    const next = await invoke<Entry[]>("page", { start, count });
    const edge = box.current!.getBoundingClientRect().top;
    const seen = [...box.current!.querySelectorAll<HTMLElement>("[data-id]")].find(
      (e) => e.getBoundingClientRect().bottom > edge && next.some((n) => String(n.id) === e.dataset.id),
    );
    anchor.current = seen ? { id: seen.dataset.id!, top: seen.getBoundingClientRect().top } : null;
    // Keep the objects already shown, so their messages do not render again.
    setItems((old) => next.map((n) => old.find((o) => o.id === n.id) ?? n));
  };
  useEffect(() => void load(full ? 0 : Math.max(0, total - SIZE), full ? total : SIZE), []);

  useLayoutEffect(() => {
    if (!items.length) return;
    const el = box.current!;
    const seen = anchor.current && el.querySelector(`[data-id="${anchor.current.id}"]`);
    if (seen) el.scrollTop += seen.getBoundingClientRect().top - anchor.current!.top;
    else el.scrollTop = el.scrollHeight;
    busy.current = false;
  }, [items]);

  const onScroll = () => {
    if (busy.current || full || !items.length) return;
    const el = box.current!;
    const first = items[0].id;
    if (el.scrollTop < 800 && first > 0) load(Math.max(0, first - STEP), SIZE);
    else if (el.scrollHeight - el.scrollTop - el.clientHeight < 800 && first + SIZE < total)
      load(Math.min(total - SIZE, first + STEP), SIZE);
  };

  const ready = items.length > 0;
  useEffect(() => {
    if (!ready) return;
    (async () => {
      const el = box.current!;
      const edges = () => [...el.querySelectorAll<HTMLElement>("[data-id]")].map((e) => Number(e.dataset.id));
      await frame();
      await frame();
      await mark("ready");
      await wait(settle);
      if (quick) return mark("end");
      // Read the whole chat to its start and back.
      for (const [step, last] of [[-600, 0], [600, total - 1]]) {
        const from = performance.now();
        let frames = 0;
        for (;;) {
          el.scrollTop += step;
          await frame();
          frames++;
          const ids = edges();
          const end = step < 0 ? el.scrollTop <= 0 : el.scrollTop + el.clientHeight >= el.scrollHeight - 1;
          if (end && !busy.current && (step < 0 ? ids[0] : ids.at(-1)) === last) break;
          if (performance.now() - from > 90000) { await mark("scroll-gave-up"); break; }
        }
        await mark(`scrolled ${step < 0 ? "up" : "down"} ${Math.round((frames * 1000) / (performance.now() - from))}fps`);
      }
      await mark("scrolled");
      await wait(settle);
      // A reply arriving at 30 pieces a second.
      const last = total - 1;
      await mark("streaming");
      let worst = 0, frames = 0, before = performance.now(), sent = 0;
      const from = before;
      while (before - from < 5000) {
        if ((before - from) / 33 > sent) {
          sent++;
          setItems((old) => old.map((e) => (e.id === last ? { ...e, text: e.text + " and more", html: e.html && e.html.replace(/<\/p>\s*$/, " and more</p>") } : e)));
          anchor.current = null;
        }
        const now = await frame().then(() => performance.now());
        worst = Math.max(worst, now - before);
        before = now;
        frames++;
      }
      await mark(`streamed ${Math.round(frames / 5)}fps worst ${Math.round(worst)}ms`);
      await mark("end");
    })();
  }, [ready]);

  return (
    <section>
      <div className="scroll" ref={box} onScroll={onScroll}>
        <div className="col">{items.map((e) => <Message key={e.id} entry={e} />)}</div>
      </div>
      <div className="box"><form><textarea rows={1} placeholder="Message the coordinator" /><button className="send">Send</button></form></div>
    </section>
  );
}

const Area = ({ name, state, job, dot }: { name: string; state: string; job?: string; dot: string }) => (
  <button className="row"><span><i className={`dot ${dot}`} />{name}<i className="sp" /><small>{state}</small></span>{job && <small>{job}</small>}</button>
);

const App = ({ total, full, quick }: Props) => (
  <>
    <header><span>Home</span><b>Dovetail</b><span>Coordinator</span><span className="sp" /><span>Find <kbd>Ctrl K</kbd></span></header>
    <main>
      <Chat total={total} full={full} quick={quick} />
      <aside>
        <button className="strip"><span>1 thing needs you</span><kbd>Space n</kbd></button>
        <div className="goal"><h2>Filter chats by tag</h2><div className="bar"><i /></div></div>
        {["Messages keep their tag", "You can show one tag at a time", "Search finds tags", "A fresh reviewer has checked it"].map((t, i) => (
          <div className="tick" key={t}><i>{"✓▸▸·"[i]}</i>{t}</div>
        ))}
        <div className="sec">Areas</div>
        <Area name="Core" state="Working 1m" job="Making search find tags" dot="" />
        <Area name="Screens" state="Needs you" job="Waits for you to pick a key" dot="need" />
        <Area name="1 more, off" state="" dot="off" />
      </aside>
    </main>
    <footer><span><kbd>i</kbd> type &nbsp;<kbd>Space</kbd> shortcuts</span><span className="sp" /><span>Sample data</span></footer>
  </>
);

const { mode, total, quick, settle: seconds } = await invoke<{ mode: string; total: number; quick: boolean; settle: number }>("info");
settle = seconds * 1000;
if (mode === "empty") {
  await frame();
  await mark("ready");
  await wait(settle);
  await mark("end");
} else {
  // The old GUI kept seven more chats in the page.
  if (mode === "full")
    (window as any).others = await Promise.all(Array.from({ length: 7 }, () => invoke<Entry[]>("page", { start: 0, count: total })));
  createRoot(document.getElementById("app")!).render(<App total={total} full={mode === "full"} quick={quick} />);
}
