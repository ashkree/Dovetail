import { useLayoutEffect, useRef } from "react";
import { act } from "../bridge";
import type { ViewedFile } from "../gen/ViewedFile";
import { ActionBar } from "../parts/ActionBar";
import { Button } from "../parts/Button";
import { Heading } from "../parts/Heading";
import { Loading } from "../parts/Loading";
import { Problem } from "../parts/Problem";
import { Tabs } from "../parts/Tabs";
import { TextLink } from "../parts/TextLink";
import { close, copy, useKeysOn } from "./shared";
import "./PagePane.css";
import "./File.css";

/** A file that somebody named, as text to read. The text is untrusted: it goes in as text. */
export function FilePage({ file }: { file: ViewedFile }) {
  const page = useRef<HTMLElement>(null);
  const body = useRef<HTMLDivElement>(null);
  useKeysOn(page, file.path);

  const [first, last] = file.marked ?? [0, 0];
  const end = file.from + file.lines.length - 1;
  // When the file arrives, the named line comes into sight, a third down. Other parts of it
  // start at their top.
  const which = `${file.path} ${file.marked}`;
  const arrived = useRef("");
  useLayoutEffect(() => {
    const el = body.current!;
    el.scrollTop = 0;
    if (file.loading || arrived.current === which) return;
    arrived.current = which;
    const marked = el.querySelector<HTMLElement>(".hl");
    if (marked) el.scrollTop = marked.getBoundingClientRect().top - el.getBoundingClientRect().top - el.clientHeight / 3;
  }, [file.loading, file.from, which]);

  const show = (line: number) => {
    page.current!.focus();
    void act({ do: "file_from", line });
  };

  return (
    <aside className="Page Depth File" ref={page} tabIndex={-1} aria-label={file.name}>
      <Tabs tabs={["File"]} shown={0} onShow={() => {}} onClose={close} />
      <div className="body" data-scrolls ref={body}>
        <Heading level={2}>{file.name}</Heading>
        <p className="place">
          {file.place}
          {file.marked && !file.refused && ` · line ${first}${last > first ? ` to ${last}` : ""} is marked`}
        </p>
        {file.refused && <Problem title="It is not shown" text={file.refused} />}
        {file.loading && <Loading text="Reading the file" />}
        {!file.loading && !file.refused && (
          <>
            {file.from > 1 && <TextLink onPress={() => show(Math.max(1, file.from - 500))}>Show the lines before</TextLink>}
            <ol style={{ counterReset: `line ${file.from - 1}`, ["--wide" as string]: `${String(file.total).length}ch` }}>
              {file.lines.map((pieces, i) => (
                <li key={file.from + i} className={file.from + i >= first && file.from + i <= last ? "hl" : undefined}>
                  <span>{pieces.map((p, i) => (p.colour ? <span key={i} className={p.colour}>{p.text}</span> : p.text))}</span>
                </li>
              ))}
            </ol>
            {file.lines.length === 0 && <p className="place">The file is empty.</p>}
            {end < file.total && <TextLink onPress={() => show(end - 100)}>Show more lines ({file.total - end} more)</TextLink>}
          </>
        )}
      </div>
      <footer>
        <ActionBar question="">
          <Button onPress={() => copy(file.path)}>Copy its path</Button>
        </ActionBar>
      </footer>
    </aside>
  );
}
