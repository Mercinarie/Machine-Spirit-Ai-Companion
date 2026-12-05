// The chat panel's entry point (chat.html), loaded by the core in the Tauri window
// labelled "chat". It listens on `ms://chat` and calls the panel's commands.
import "../theme.css";
import "./chat.css";
import { tauriChatBridge } from "./bridge";
import { Panel } from "./panel";

async function main(): Promise<void> {
  const panel = new Panel(document.getElementById("chat")!, await tauriChatBridge());
  await panel.start();
}

main().catch((e) => console.error("chat: could not start", e));
