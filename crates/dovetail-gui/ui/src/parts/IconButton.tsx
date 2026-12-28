import { Icon, type IconName } from "./Icon";
import { Pressable, type PressableProps } from "./Pressable";
import "./IconButton.css";

export type IconButtonProps = PressableProps & { icon: IconName; label: string };

/** A button that is only a picture everybody knows. Never the only way to do something. */
export const IconButton = ({ icon, ...press }: IconButtonProps) => (
  <Pressable {...press} look="IconButton"><Icon name={icon} big /></Pressable>
);
