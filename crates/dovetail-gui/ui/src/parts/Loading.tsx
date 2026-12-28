import { Mark } from "./Mark";
import "./Loading.css";

export type LoadingProps = { text: string };

/** Not here yet. It shows only when that takes longer than half a second. */
export const Loading = ({ text }: LoadingProps) => (
  <div className="Loading" role="status"><p><Mark state="run" />{text}</p><i /><i /><i /></div>
);
