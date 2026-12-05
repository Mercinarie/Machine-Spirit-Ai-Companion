// The app's commands, so each window can be given only its own (capabilities/*.json:
// default.json for the body, chat.json for the chat panel).
const COMMANDS: &[&str] = &[
    // The body (contract 2.3, ms_protocol::body_commands).
    "body_ready",
    "dismiss",
    "cancel_send",
    "open_history",
    "context_menu",
    "hit_regions",
    "hidden",
    "move_start",
    "resize_start",
    // The chat panel (src/chat.rs).
    "chat_ready",
    "chat_send",
    "chat_stop",
    "chat_close",
    "chat_move_start",
    "chat_dock",
    "chat_speak",
];

fn main() {
    // The data folder's name (settings::DATA_NAME): set only for an installer test build.
    println!("cargo:rerun-if-env-changed=MACHINE_SPIRIT_DATA_NAME");
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri-build");
}
