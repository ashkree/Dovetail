import type { Area } from "./area";
import { Row, type RowProps } from "./Row";
import "./SideRow.css";

export type SideRowProps = RowProps & { area?: Area };

/** In the sidebar: a worker, a place in the queue, a task, something finished. */
export const SideRow = ({ area, ...row }: SideRowProps) => <Row {...row} look={`SideRow${area ? ` area ${area.tone}` : ""}`} />;
