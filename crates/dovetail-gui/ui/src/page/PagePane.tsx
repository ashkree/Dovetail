import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { act } from "../bridge";
import type { Decision } from "../gen/Decision";
import type { Request } from "../gen/Request";
import { ActionBar } from "../parts/ActionBar";
import { Button } from "../parts/Button";
import { CodeBlock } from "../parts/CodeBlock";
import { Heading } from "../parts/Heading";
import { OwnAnswer } from "../parts/OwnAnswer";
import { Tabs } from "../parts/Tabs";
import { keysGone, useDoes, usePlace } from "../useKeys";
import { takeKeys } from "./open";
import "./PagePane.css";

/** A request takes no answer for this long (ms), so a second press never answers one unread. */
const UNREAD = 500;

const close = () => void act({ do: "close_page" });
const copy = (text: string) => void act({ do: "copy", text });

/** The page beside the chat: a permission request. */
export function PagePane({ request }: { request: Request }) {
  const page = useRef<HTMLElement>(null);
  useEffect(() => {
    if (takeKeys()) page.current!.focus();
  }, [request.item]);
  useLayoutEffect(() => keysGone, []);

  return (
    <aside className="Page Depth" ref={page} tabIndex={-1} aria-label={request.title} data-item={request.item}>
      <Tabs tabs={["Request"]} shown={0} onShow={() => {}} onClose={close} />
      <Asked key={request.item} request={request} page={page} />
    </aside>
  );
}

/** One request and its answers. Made anew for each, so nothing typed for one goes to the next. */
function Asked({ request, page }: { request: Request; page: React.RefObject<HTMLElement | null> }) {
  const [why, setWhy] = useState("");
  const [shownAt] = useState(Date.now);
  const [more, setMore] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const reason = useRef<HTMLInputElement>(null);
  const typing = usePlace() === "typing";

  const look = () => {
    const el = body.current!;
    setMore(el.scrollHeight - el.scrollTop - el.clientHeight > 4);
  };
  useEffect(() => {
    const seen = new ResizeObserver(look);
    seen.observe(body.current!);
    return () => seen.disconnect();
  }, []);

  const answer = (decision: Decision) => {
    if (Date.now() - shownAt < UNREAD) return;
    // The keys stay on the page for the next one.
    if (page.current!.contains(document.activeElement)) page.current!.focus();
    void act({ do: "decide", project: request.project, item: request.item, decision });
  };
  const can = !request.blocked;
  const allow = () => can && answer({ is: "allow" });
  const always = () => answer({ is: "always" });
  const deny = () => answer({ is: "deny", why: why.trim() || null });
  useDoes({
    allow,
    always: request.always.length > 0 ? always : undefined,
    deny,
    why: request.reason ? () => reason.current!.focus() : undefined,
    unwhy: () => page.current!.focus(),
  });

  return (
    <>
      <div className="body" data-scrolls ref={body} onScroll={look}>
        <p className="who">
          {request.who}
          {request.more > 0 && ` · ${request.more} more after this one`}
        </p>
        <Heading level={2}>{request.title}</Heading>
        {request.cautions.map((c) => <p key={c} className="caution">{c}</p>)}
        {request.why.map((w, i) => <p key={i} className="why">{w}</p>)}
        {request.blocks.map((b, i) => <CodeBlock key={i} {...b} onCopy={copy} />)}
        {request.facts.length > 0 && (
          <table className="Table">
            <tbody>
              {request.facts.map((f, i) => (
                <tr key={i}>
                  <th scope="row">{f.name}</th>
                  <td>{f.value}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
      <footer>
        {request.always.length > 0 && (
          <div className="always">
            <p>“Always allow” also adds this, until this session ends:</p>
            <ul>{request.always.map((rule, i) => <li key={i}><code>{rule}</code></li>)}</ul>
          </div>
        )}
        {request.blocked && <p className="blocked">{request.blocked}</p>}
        {request.reason && <OwnAnswer ref={reason} value={why} placeholder="If not, say why (optional)" onChange={setWhy} />}
        <ActionBar question={more ? "There is more below." : ""}>
          <Button shortcut="d" onPress={deny}>{request.no}</Button>
          {request.always.length > 0 && <Button shortcut="A" onPress={always}>Always allow</Button>}
          <Button main={request.main && can} off={!can} shortcut="y" onPress={allow}>{request.yes}</Button>
        </ActionBar>
        {typing && <p className="first">Esc first, then y, A or d</p>}
      </footer>
    </>
  );
}
