import { useState } from "react";
import type { Block } from "../gen/Block";
import { Tab } from "./Tab";
import "./CodeBlock.css";

export type CodeBlockProps = Block & { onCopy(text: string): void };

const SIGN = { add: "+ ", del: "- " };

/** A piece of a file, or a command: whole, and as written. */
export function CodeBlock({ name, lines, copy, onCopy }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);
  // In a change, every line has a sign's room in front, so that they stand in one column.
  const changes = lines.some((l) => l.change);
  return (
    <div className="CodeBlock">
      <header>
        <span className="name">{name}</span>
        <Tab
          onPress={() => {
            onCopy(copy);
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          }}
        >
          {copied ? "Copied" : "Copy"}
        </Tab>
      </header>
      <pre>
        <code>
          {lines.map((l, i) => (
            <span key={i} className={`line${changes ? " signed" : ""} ${l.change ?? ""}`}>
              {changes && (l.change ? SIGN[l.change] : "  ")}
              {l.text}
              {"\n"}
            </span>
          ))}
        </code>
      </pre>
    </div>
  );
}
