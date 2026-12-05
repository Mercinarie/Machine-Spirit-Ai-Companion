// The body window's entry point (index.html), loaded by the core in the Tauri window
// labelled "body". It listens on `ms://body` and calls the core's commands.
//
// Build-time switches for testing in the real window (never set in a normal build):
//   VITE_MS_OVERLAY=1  frame counter overlay
//   VITE_MS_DEMO=1     feed itself sample announcements and speech, with no core events
import "./theme.css";
import "./style.css";
import { Body } from "./body/body";
import { tauriBridge } from "./bridge";

async function main(): Promise<void> {
  const root = document.getElementById("app")!;
  const bridge = await tauriBridge();
  const body = new Body(root, bridge, { overlay: import.meta.env.VITE_MS_OVERLAY === "1" });
  await body.start();
  // Test builds only: lets a debugger read the frame counter (body.stats()).
  if (import.meta.env.VITE_MS_OVERLAY === "1") Object.assign(window, { __msBody: body });
  if (import.meta.env.VITE_MS_DEMO === "1") {
    const { runDemo } = await import("./dev/samples");
    runDemo((e) => body.handle(e));
  }
}

main().catch((e) => console.error("body: could not start", e));
