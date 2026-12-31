import "./Icon.css";

/** One drawing, one meaning. */
const DRAWINGS = {
  /** Coordinator. Whoever you talk to in the chat */
  compass: <><circle cx="12" cy="12" r="9"/><path d="m15.8 8.2-2.1 5.5-5.5 2.1 2.1-5.5z"/></>,
  /** Data. An area that saves and finds things */
  db: <><ellipse cx="12" cy="5.5" rx="8" ry="3"/><path d="M4 5.5v13c0 1.7 3.6 3 8 3s8-1.3 8-3v-13M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/></>,
  /** Screens. An area that draws what you see */
  win: <><rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M3 9h18M9 9v11"/></>,
  /** Computers. An area for installing, or for one kind of computer */
  lap: <><rect x="4" y="4.5" width="16" height="11" rx="2"/><path d="M2 19.5h20"/></>,
  /** Connections. An area that other programs talk to */
  api: <><path d="M4 8h15M15.5 4.5 19 8l-3.5 3.5M20 16H5M8.5 12.5 5 16l3.5 3.5"/></>,
  /** Rules. An area that decides what happens */
  logic: <><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8.5 12c4 0 3-6 7-6M8.5 12c4 0 3 6 7 6"/></>,
  /** Reviewer. Checks a build against its plan */
  eye: <><path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/></>,
  /** Research. A question being looked into, and its report */
  book: <><path d="M12 7C10 5.5 7 5 3.5 5v13.5C7 18.5 10 19 12 20.5c2-1.5 5-2 8.5-2V5C17 5 14 5.5 12 7zM12 7v13"/></>,
  /** Idea. Being worked out in a chat of its own */
  bulb: <><path d="M9 17.5h6M10 21h4M8.5 14.5a6 6 0 1 1 7 0c-.5.5-.5 1.5-.5 3H9c0-1.5 0-2.5-.5-3z"/></>,
  /** Project. In the finder */
  fold: <><path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></>,
  /** All projects. The first screen */
  home: <><path d="m3.5 10.5 8.5-7 8.5 7V19a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/><path d="M9.5 21v-7h5v7"/></>,
  /** Builds and the queue. In the finder, and on a phone */
  list: <><path d="M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01"/></>,
  /** Find. Opens the finder */
  find: <><circle cx="11" cy="11" r="7"/><path d="m20.5 20.5-4.5-4.5"/></>,
  /** Send. Only on the message box */
  up: <><path d="M12 19V5M6 11l6-6 6 6"/></>,
  /** Move up in the queue. It was the send arrow, so one drawing meant two things */
  raise: <><path d="M6 19.5h12M12 15.5V4.5M7.5 9 12 4.5 16.5 9"/></>,
  /** To the end. Only on the arrow that floats over what goes on below */
  down: <path d="M12 5v14M6 13l6 6 6-6"/>,
  /** Unfold. Turns down when it is open */
  next: <><path d="m9 6 6 6-6 6"/></>,
  /** Back. On a phone only */
  back: <><path d="m15 6-6 6 6 6"/></>,
  /** Close. Always with h, the key that does the same */
  x: <><path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/></>,
};
export type IconName = keyof typeof DRAWINGS;
export type IconProps = { name: IconName; big?: boolean };

/** 16 px beside text, 20 px (`big`) on its own. */
export const Icon = ({ name, big }: IconProps) => (
  <svg className={big ? "Icon big" : "Icon"} viewBox="0 0 24 24" aria-hidden="true">{DRAWINGS[name]}</svg>
);
