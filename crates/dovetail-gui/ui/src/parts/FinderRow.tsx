import { Row, type RowProps } from "./Row";

export type FinderRowProps = RowProps;

/** One result in the finder. */
export const FinderRow = (row: FinderRowProps) => <Row {...row} look="FinderRow" />;
