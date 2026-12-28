import "./Line.css";

export type LineProps = { strong?: boolean };

/** What divides one thing from the next. There are no cards. */
export const Line = ({ strong }: LineProps) => <hr className={strong ? "Line strong" : "Line"} />;
