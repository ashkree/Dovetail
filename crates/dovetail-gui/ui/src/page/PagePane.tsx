import { type RefObject, useRef, useState } from "react";
import { act } from "../bridge";
import type { Decision } from "../gen/Decision";
import type { Page as Shown } from "../gen/Page";
import type { Request } from "../gen/Request";
import { ActionBar } from "../parts/ActionBar";
import { Button } from "../parts/Button";
import { CodeBlock } from "../parts/CodeBlock";
import { Heading } from "../parts/Heading";
import { OwnAnswer } from "../parts/OwnAnswer";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { ToEnd } from "../parts/ToEnd";
import { Words } from "../parts/Words";
import { useDoes, usePlace } from "../useKeys";
import { Questions } from "./Questions";
import { pressWords } from "./open";
import { close, copy, UNREAD, useKeysOn, useMore } from "./shared";
import "./PagePane.css";

/** The page beside the chat: a permission request, or questions. */
export function PagePane({ shown }: { shown: Extract<Shown, { kind: "request" | "round" }> }) {
  const page = useRef<HTMLElement>(null);
  const item = shown.item;
  useKeysOn(page, item);

  const questions = shown.kind === "round" ? shown.questions : [];
  const tab = shown.kind === "request" ? (shown.plan ? "Plan" : "Request") : questions.length > 1 ? "Questions" : "Question";
  const name = shown.kind === "request" ? shown.title : (questions.find((q) => q.item === item)?.title ?? tab);

  return (
    <aside className="Page Depth" ref={page} tabIndex={-1} aria-label={name} data-item={item ?? undefined}>
      <Tabs tabs={[tab]} shown={0} onShow={() => {}} onClose={close} />
      {shown.kind === "request"
        ? <Asked key={shown.item} request={shown} page={page} />
        : <Questions round={shown} page={page} />}
    </aside>
  );
}

/** One request and its answers. Made anew for each, so nothing typed for one goes to the next. */
function Asked({ request, page }: { request: Request; page: RefObject<HTMLElement | null> }) {
  const [why, setWhy] = useState("");
  const [shownAt] = useState(Date.now);
  const { body, more, look, toEnd } = useMore();
  const reason = useRef<HTMLInputElement>(null);
  const typing = usePlace() === "typing";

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
        {request.plan && <div onClick={(e) => pressWords(e.nativeEvent, "coordinator")}><Words html={request.plan} /></div>}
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
        {request.offers.map((o) => <p key={o.title}><TextLink onPress={() => void act(o.act)}>{o.title}</TextLink></p>)}
      </div>
      {more && <ToEnd onPress={toEnd} />}
      <footer>
        {request.always.length > 0 && (
          <div className="always">
            <p>“Always allow” also adds this, until this session ends:</p>
            <ul>{request.always.map((rule, i) => <li key={i}><code>{rule}</code></li>)}</ul>
          </div>
        )}
        {request.blocked && <p className="blocked">{request.blocked}</p>}
        {request.reason && <OwnAnswer ref={reason} value={why} placeholder={request.plan ? "What should be different" : "If not, say why (optional)"} onChange={setWhy} />}
        <ActionBar question="">
          <Button shortcut="d" onPress={deny}>{request.no}</Button>
          {request.always.length > 0 && <Button shortcut="A" onPress={always}>Always allow</Button>}
          <Button main={request.main && can} off={!can} shortcut="y" onPress={allow}>{request.yes}</Button>
        </ActionBar>
        {typing && <p className="first">Esc first, then y, A or d</p>}
      </footer>
    </>
  );
}
