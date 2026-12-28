import { IconButton } from "./IconButton";
import { Tab } from "./Tab";
import "./Tabs.css";

export type TabsProps = { tabs: string[]; shown: number; onShow(i: number): void; onClose(): void };

/** The views of a page, and the way out. */
export const Tabs = ({ tabs, shown, onShow, onClose }: TabsProps) => (
  <div className="Tabs">
    {tabs.map((t, i) => <Tab key={t} open={i === shown} onPress={() => onShow(i)}>{t}</Tab>)}
    <IconButton icon="x" label="Close" onPress={onClose} />
  </div>
);
