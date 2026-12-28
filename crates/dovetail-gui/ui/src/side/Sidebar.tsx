import { act } from "../bridge";
import type { HostView } from "../gen/HostView";
import type { Side } from "../gen/Side";
import { SideRow } from "../parts/SideRow";
import "./Sidebar.css";

type SidebarProps = { side: Side; host: HostView; chat?: string };

export const Sidebar = ({ side, chat }: SidebarProps) => (
  <nav className="Sidebar Depth">
    {side.agents.map((a) => (
      <SideRow key={a.id} lead={null} title={a.name} open={a.id === chat} onPress={() => void act({ do: "open_chat", agent: a.id })} />
    ))}
  </nav>
);
