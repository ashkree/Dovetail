import type { Area } from "./area";
import { Box } from "./Box";
import { Icon } from "./Icon";
import { Mark } from "./Mark";
import "./AreaPicture.css";

export type AreaState = "run" | "need" | "done" | "bad" | "plan" | "off";
export type AreaPictureProps = { area: Area; state?: AreaState };

/** Who it is, and what they are doing. A light runs round it while they work; grey means it has not begun. */
export const AreaPicture = ({ area, state }: AreaPictureProps) => (
  <Box tone={area.tone} quiet={state === "plan" || state === "off"}>
    {area.picture ? <Icon name={area.picture} big /> : area.name.charAt(0).toUpperCase()}
    {state === "run" && <svg className="orbit" viewBox="0 0 34 34" aria-hidden="true"><rect x="1" y="1" width="32" height="32" rx="4" pathLength="1" /></svg>}
    {(state === "need" || state === "done" || state === "bad") && <Mark state={state} />}
  </Box>
);
