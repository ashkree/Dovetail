import { useEffect, useRef } from "react";
import { act } from "../bridge";
import type { Home } from "../gen/Home";
import type { HostView } from "../gen/HostView";
import { Box } from "../parts/Box";
import { Icon } from "../parts/Icon";
import { Kbd } from "../parts/Kbd";
import { SideRow } from "../parts/SideRow";
import { SideSection } from "../parts/SideSection";
import { Frame } from "../side/Sidebar";
import { place, useDoes } from "../useKeys";

type ProjectsProps = {
  home: Home;
  host: HostView;
  /** The project that was just added. */
  added?: string;
  onFind(): void;
  onAdd(): void;
};

const open = (id: string) => void act({ do: "open_project", id });

/** Home's sidebar: the projects. */
export function Projects({ home, host, added, onFind, onAdd }: ProjectsProps) {
  const news = useRef<HTMLDivElement>(null);
  useDoes({
    add: onAdd,
    project: (key) => {
      const row = home.projects[Number(key) - 1];
      if (row) open(row.id);
    },
  });
  // The keys go to the new one, so that Enter opens it; never away from what is being typed.
  useEffect(() => {
    if (added && place() !== "typing") news.current?.querySelector<HTMLElement>(".Pressable")?.focus();
  }, [added]);

  return (
    <Frame label="Projects" host={host} title="Home" lead={<Icon name="home" big />} onFind={onFind}>
      <SideSection title="Projects" short="Projects">
        {home.projects.length === 0 && <p>None yet. Add the folder of your first one.</p>}
        {home.projects.map((p, i) => (
          <div key={p.id} ref={p.id === added ? news : undefined}>
            <SideRow
              lead={<Box>{p.name.charAt(0).toUpperCase()}</Box>}
              title={p.name}
              note={p.waits ? `${p.waits} ${p.waits === 1 ? "thing waits" : "things wait"} for you` : p.place}
              right={i < 9 && <Kbd>{String(i + 1)}</Kbd>}
              waits={p.waits > 0}
              onPress={() => open(p.id)}
            />
          </div>
        ))}
        <SideRow lead={<Box quiet>+</Box>} title="Add a project" right={<Kbd>a</Kbd>} onPress={onAdd} />
      </SideSection>
    </Frame>
  );
}
