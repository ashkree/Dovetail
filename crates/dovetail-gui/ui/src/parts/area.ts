import type { IconName } from "./Icon";

/** The six colours of areas and running workers, and the grey of whoever belongs to none. */
export type Tone = "teal" | "rose" | "lime" | "sand" | "sky" | "clay" | "grey";

/** Who it is: an area, a worker, the coordinator. Without a picture that fits, its first letter stands in. */
export type Area = { name: string; tone: Tone; picture?: IconName };
