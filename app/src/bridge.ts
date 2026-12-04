// The body's only link to the core. In the Tauri window it is the real event and
// command API; in dev.html it is a fake that logs what the body sends.
import { BODY_EVENT, type BodyCommand, type BodyCommands, type BodyEvent } from "./protocol";

export interface CoreBridge {
  /** Calls `cb` for every core-to-body event. */
  onEvent(cb: (e: unknown) => void): Promise<void>;
  /** Body-to-core command (contract 2.3). Failures are logged, never thrown. */
  invoke<C extends BodyCommand>(cmd: C, ...args: BodyCommands[C] extends undefined ? [] : [BodyCommands[C]]): void;
}

export async function tauriBridge(): Promise<CoreBridge> {
  const [{ listen }, { invoke }] = await Promise.all([import("@tauri-apps/api/event"), import("@tauri-apps/api/core")]);
  const warn = (what: string) => (err: unknown) => console.warn(`body: ${what} failed`, err);
  return {
    async onEvent(cb) {
      await listen<BodyEvent>(BODY_EVENT, (e) => cb(e.payload));
    },
    invoke(cmd, ...args) {
      invoke(cmd, args[0] as Record<string, unknown> | undefined).catch(warn(cmd));
    },
  };
}
