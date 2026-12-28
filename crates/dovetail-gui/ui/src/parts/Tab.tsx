import { Pressable, type PressableProps } from "./Pressable";
import "./Tab.css";

export type TabProps = PressableProps & { children: string };

/** One of a few views of the same thing. */
export const Tab = (tab: TabProps) => <Pressable {...tab} look="Tab" />;
