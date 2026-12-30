import { Kbd } from "./Kbd";
import { Pressable } from "./Pressable";
import "./Tab.css";
import "./AskMore.css";

export type AskMoreProps = { onExplain(): void; onIdeas(): void; onTalk(): void };

/** Three ways to talk about a question before you pick. */
export const AskMore = ({ onExplain, onIdeas, onTalk }: AskMoreProps) => (
  <div className="AskMore">
    <span>Not sure?</span>
    <Pressable look="Tab" onPress={onExplain}>Explain it<Kbd>e</Kbd></Pressable>
    <Pressable look="Tab" onPress={onIdeas}>More ideas<Kbd>m</Kbd></Pressable>
    <Pressable look="Tab" onPress={onTalk}>Talk about it<Kbd>i</Kbd></Pressable>
  </div>
);
