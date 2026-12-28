// The page's three calls into Rust (`src/bridge.rs`). In the window they go through Tauri; in a
// browser, to `dovetail-gui --mock --serve`.
import type { Act } from "./gen/Act";
import type { Slice } from "./gen/Slice";
import type { ViewMsg } from "./gen/ViewMsg";

type Tauri = {
  core: {
    invoke<T>(call: string, args: object): Promise<T>;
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
  if (tauri) return tauri.invoke("subscribe", { channel: new tauri.Channel(onMessage) });
  const events = new EventSource("/bridge/subscribe");
  events.onmessage = (event) => onMessage(JSON.parse(event.data));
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
