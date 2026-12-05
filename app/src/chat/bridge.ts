// The panel's only link to the core. In the Tauri window it is the real event and command
// API; in chat-dev.html it is a fake.
import { CHAT_EVENT, type ChatCommand, type ChatCommands } from "./protocol";

export interface ChatBridge {
  /** Calls `cb` for every core-to-panel event. */
  onEvent(cb: (e: unknown) => void): Promise<void>;
  /** Panel-to-core command. Failures are logged, never thrown. */
  invoke<C extends ChatCommand>(cmd: C, ...args: ChatCommands[C] extends undefined ? [] : [ChatCommands[C]]): void;
}

export async function tauriChatBridge(): Promise<ChatBridge> {
  const [{ listen }, { invoke }] = await Promise.all([import("@tauri-apps/api/event"), import("@tauri-apps/api/core")]);
  return {
    async onEvent(cb) {
      await listen(CHAT_EVENT, (e) => cb(e.payload));
    },
    invoke(cmd, ...args) {
      invoke(cmd, args[0] as Record<string, unknown> | undefined).catch((err: unknown) => console.warn(`chat: ${cmd} failed`, err));
    },
  };
}
