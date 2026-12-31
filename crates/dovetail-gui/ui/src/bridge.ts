// The page's four calls into Rust (`src/bridge.rs`). In the window they go through Tauri; in a
// browser, to `dovetail-gui --mock --serve`.
import type { Act } from "./gen/Act";
import type { Slice } from "./gen/Slice";
import type { ViewMsg } from "./gen/ViewMsg";

type Tauri = {
  core: {
    invoke<T>(call: string, args: object): Promise<T>;
    /** The address of something Rust serves by itself, on this system. */
    convertFileSrc(name: string, scheme: string): string;
    Channel: new <T>(onMessage: (msg: T) => void) => object;
  };
};
const tauri = (window as { __TAURI__?: Tauri }).__TAURI__?.core;

async function post(call: string, args: object): Promise<Response> {
  const response = await fetch(`/bridge/${call}`, { method: "POST", body: JSON.stringify(args) });
  if (!response.ok) throw new Error(`${call}: ${await response.text()}`);
  return response;
}

/** Every view once, then each one again whenever it changes. The last caller gets them. */
export async function subscribe(onMessage: (msg: ViewMsg) => void): Promise<void> {
  if (tauri) {
    const channel = new tauri.Channel<ViewMsg>((msg) => {
      onMessage(msg);
      if (msg.view === "answer" && msg.data.kind === "ask") askShown();
    });
    return tauri.invoke("subscribe", { channel });
  }
  const events = new EventSource("/bridge/subscribe");
  events.onmessage = (event) => onMessage(JSON.parse(event.data));
}

/** Says that the question before leaving is on the screen, if it is. Without this, closing the window again closes it. */
function askShown(tries = 10) {
  if (document.querySelector("[role=alertdialog]")) void tauri!.invoke("ask_shown", {});
  else if (tries) setTimeout(askShown, 100, tries - 1);
}

/** Up to `count` rows of an agent's chat, from row `from` on. */
export async function chatSlice(agent: string, from: number, count: number): Promise<Slice> {
  const args = { agent, from, count };
  return tauri ? tauri.invoke("chat_slice", args) : (await post("chat_slice", args)).json();
}

/** Does what the user asked. Returns at once: what comes of it arrives as a `ViewMsg`. */
export async function act(act: Act): Promise<void> {
  await (tauri ? tauri.invoke("act", { act }) : post("act", { act }));
}

/** The address of a pasted picture (`src/picture.rs`), for `<img>` only; `small` is its preview. */
export const pictureUrl = (name: string, small = false) =>
  (tauri ? tauri.convertFileSrc(name, "picture") : `/bridge/picture/${encodeURIComponent(name)}`) + (small ? "?small" : "");
