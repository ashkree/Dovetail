import { act } from "../bridge";
import type { Waiting } from "../gen/Waiting";
import { Mark } from "../parts/Mark";
import { ChatRow } from "../parts/ChatRow";
import "./Waits.css";

/** What waits for you in your projects. A row opens its project. */
export const Waits = ({ waits }: { waits: Waiting[] }) => (
  <section className="Waits">
    <small>Waits for you</small>
    {waits.map((w, i) => (
      <ChatRow key={i} lead={<Mark state="need" />} title={w.what} note={w.name} onPress={() => void act({ do: "open_project", id: w.project })} />
    ))}
  </section>
);
