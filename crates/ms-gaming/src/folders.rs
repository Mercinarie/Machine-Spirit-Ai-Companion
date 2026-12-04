//! Where games live on the PC: Steam libraries, Xbox folders, Epic's install list, Battle.net
//! and EA defaults, plus the settings' extra folders. Only small text files are read, and only
//! when the list is rebuilt (every few minutes), never per tick.

use std::path::{Path, PathBuf};

use crate::GamingSettings;
use crate::rules::{GameFolder, norm_folder};

const STEAM_DEFAULT: &str = "C:\\Program Files (x86)\\Steam";
const EPIC_MANIFESTS: &str = "C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests";
const BNET_PRODUCT_DB: &str = "C:\\ProgramData\\Battle.net\\Agent\\product.db";

/// Default game folders of launchers that keep no readable list.
const DEFAULT_FOLDERS: &[(&str, &str)] = &[
    ("C:\\XboxGames", "xbox"),
    ("C:\\Program Files\\Epic Games", "epic"),
    ("C:\\Program Files\\EA Games", "ea"),
    ("C:\\Program Files (x86)\\Origin Games", "ea"),
];

/// Everything the detector needs to find on disk; built by [`discover`].
#[derive(Debug, Clone, Default)]
pub struct Discovered {
    pub folders: Vec<GameFolder>,
    /// Steam library roots (each has a `steamapps` folder), for app-id lookups.
    pub steam_libraries: Vec<PathBuf>,
}

/// Builds the game-folder list from what exists right now.
pub fn discover(settings: &GamingSettings) -> Discovered {
    let mut d = Discovered::default();

    // Steam: the install folder from the registry (fallback: the default), then its libraries.
    let steam_root = crate::platform::steam_path().unwrap_or_else(|| STEAM_DEFAULT.to_string());
    let mut libs = vec![PathBuf::from(&steam_root)];
    if let Ok(text) = std::fs::read_to_string(
        Path::new(&steam_root)
            .join("steamapps")
            .join("libraryfolders.vdf"),
    ) {
        libs.extend(vdf_values(&text, "path").into_iter().map(PathBuf::from));
    }
    for lib in libs {
        if d.steam_libraries
            .iter()
            .any(|l| norm_folder(&l.to_string_lossy()) == norm_folder(&lib.to_string_lossy()))
        {
            continue;
        }
        let common = lib.join("steamapps").join("common");
        if common.is_dir() {
            push(&mut d.folders, &common, "steam");
        }
        d.steam_libraries.push(lib);
    }

    // Xbox: each fixed drive's `.GamingRoot` names its Xbox games folder.
    for drive in crate::platform::fixed_drives() {
        if let Ok(bytes) = std::fs::read(format!("{drive}:\\.GamingRoot")) {
            for name in gaming_root_folders(&bytes) {
                push_if_dir(&mut d.folders, &format!("{drive}:\\{name}"), "xbox");
            }
        }
    }

    // Epic: one JSON `.item` per installed game.
    if let Ok(entries) = std::fs::read_dir(EPIC_MANIFESTS) {
        for e in entries.flatten() {
            if e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
                && let Ok(text) = std::fs::read_to_string(e.path())
                && let Some(loc) = epic_install_location(&text)
            {
                push_if_dir(&mut d.folders, &loc, "epic");
            }
        }
    }

    // Battle.net: install paths recorded by its agent, and the default install folder.
    if let Ok(bytes) = std::fs::read(BNET_PRODUCT_DB) {
        for p in drive_paths_in(&bytes) {
            if !p.to_lowercase().contains("battle.net") {
                push_if_dir(&mut d.folders, &p, "battle.net");
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA")
        && let Ok(text) = std::fs::read_to_string(
            Path::new(&appdata)
                .join("Battle.net")
                .join("Battle.net.config"),
        )
        && let Some(root) = bnet_default_install(&text)
    {
        // A whole drive (`E:/`) is never taken as a game folder: each game's own install
        // path is already in product.db above.
        push_if_dir(&mut d.folders, &root, "battle.net");
    }

    for (path, source) in DEFAULT_FOLDERS {
        push_if_dir(&mut d.folders, path, source);
    }
    for path in &settings.extra_game_folders {
        // Settings folders count even if they do not exist yet (a drive may be offline).
        let s = path.to_string_lossy();
        if !s.trim().is_empty() && !is_drive_root(&s) {
            push_str(&mut d.folders, &s, "settings");
        }
    }
    d
}

/// The `installdir` of a Steam app, looked up in each library's `appmanifest_<id>.acf`.
pub fn steam_app_folder(libraries: &[PathBuf], app_id: u32) -> Option<PathBuf> {
    for lib in libraries {
        let steamapps = lib.join("steamapps");
        if let Ok(text) =
            std::fs::read_to_string(steamapps.join(format!("appmanifest_{app_id}.acf")))
            && let Some(dir) = vdf_values(&text, "installdir").into_iter().next()
        {
            return Some(steamapps.join("common").join(dir));
        }
    }
    None
}

fn is_drive_root(p: &str) -> bool {
    let t = p.trim().trim_end_matches(['\\', '/']);
    t.len() <= 2 && t.ends_with(':') || t.is_empty()
}

fn push_if_dir(out: &mut Vec<GameFolder>, path: &str, source: &'static str) {
    if !is_drive_root(path) && Path::new(path).is_dir() {
        push_str(out, path, source);
    }
}

fn push(out: &mut Vec<GameFolder>, path: &Path, source: &'static str) {
    push_str(out, &path.to_string_lossy(), source);
}

fn push_str(out: &mut Vec<GameFolder>, path: &str, source: &'static str) {
    let path = norm_folder(path);
    if !out.iter().any(|f| f.path == path) {
        out.push(GameFolder { path, source });
    }
}

/// Values of a key in Valve's KeyValues text (`"path"  "C:\\Program Files (x86)\\Steam"`).
pub fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens = quoted_tokens(line);
        if tokens.len() == 2 && tokens[0].eq_ignore_ascii_case(key) {
            out.push(tokens[1].clone());
        }
    }
    out
}

fn quoted_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut tok = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => tok.push('\n'),
                    Some('t') => tok.push('\t'),
                    Some(o) => tok.push(o),
                    None => break,
                },
                '"' => break,
                o => tok.push(o),
            }
        }
        out.push(tok);
    }
    out
}

/// Folder names in an Xbox `.GamingRoot` file: `RGBX`, a 32-bit count, then UTF-16 names each
/// ending in a zero.
pub fn gaming_root_folders(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < 8 || &bytes[..4] != b"RGBX" {
        return Vec::new();
    }
    let units: Vec<u16> = bytes[8..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    units
        .split(|&u| u == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .map(|s| s.trim_matches(['\\', '/']).to_string())
        .filter(|s| !s.is_empty() && !s.contains(".."))
        .collect()
}

/// `InstallLocation` from an Epic manifest.
pub fn epic_install_location(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("InstallLocation")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `Client.Install.DefaultInstallPath` from `%APPDATA%\Battle.net\Battle.net.config`.
pub fn bnet_default_install(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("Client")?
        .get("Install")?
        .get("DefaultInstallPath")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Windows paths (`X:/...` or `X:\...`) stored as plain text in a binary file such as
/// Battle.net's `product.db` (a protobuf whose path fields are UTF-8 strings).
pub fn drive_paths_in(bytes: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let (a, b, c) = (bytes[i], bytes[i + 1], bytes[i + 2]);
        let starts = a.is_ascii_alphabetic()
            && b == b':'
            && (c == b'/' || c == b'\\')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i + 3;
        while j < bytes.len() && (0x20..0x7f).contains(&bytes[j]) && bytes[j] != b'"' {
            j += 1;
        }
        let s = String::from_utf8_lossy(&bytes[i..j]).trim_end().to_string();
        if s.len() > 3 && !out.contains(&s) {
            out.push(s);
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const VDF: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"486250309"
		}
	}
	"2"
	{
		"path"		"E:\\Steam"
		"label"		""
	}
}"#;

    #[test]
    fn steam_library_paths() {
        assert_eq!(
            vdf_values(VDF, "path"),
            vec!["C:\\Program Files (x86)\\Steam", "E:\\Steam"]
        );
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"100000\"\n\t\"name\"\t\t\"Example Game\"\n\t\"installdir\"\t\t\"Example Game\"\n}";
        assert_eq!(vdf_values(acf, "installdir"), vec!["Example Game"]);
    }

    #[test]
    fn xbox_gaming_root() {
        // The bytes of a real E:\.GamingRoot file.
        let mut b = b"RGBX\x01\x00\x00\x00".to_vec();
        for u in "Xbox games".encode_utf16() {
            b.extend(u.to_le_bytes());
        }
        b.extend([0, 0]);
        assert_eq!(gaming_root_folders(&b), vec!["Xbox games"]);
        assert!(gaming_root_folders(b"nope").is_empty());
    }

    #[test]
    fn epic_and_battle_net() {
        assert_eq!(
            epic_install_location(r#"{"DisplayName":"X","InstallLocation":"D:\\Epic\\X"}"#)
                .as_deref(),
            Some("D:\\Epic\\X")
        );
        assert_eq!(epic_install_location("{}"), None);
        let cfg = r#"{"Client":{"Install":{"DefaultInstallPath":"E:/"}},"5a61":{"Path":"C:\\Program Files (x86)\\Battle.net"}}"#;
        assert_eq!(bnet_default_install(cfg).as_deref(), Some("E:/"));
        assert!(is_drive_root("E:/"));
        assert!(is_drive_root("E:"));
        assert!(!is_drive_root("E:/Games"));
        let db = b"\x0a\x1fC:/ProgramData/Battle.net/Agent\x12\x0eE:/Game One\x00\x22D:\\Games\\Game Two\"";
        assert_eq!(
            drive_paths_in(db),
            vec![
                "C:/ProgramData/Battle.net/Agent",
                "E:/Game One",
                "D:\\Games\\Game Two"
            ]
        );
    }

    #[test]
    fn extra_folders_from_settings() {
        let s = GamingSettings {
            extra_game_folders: vec![
                PathBuf::from("Z:\\Not\\Mounted\\Games"),
                PathBuf::from("Z:\\"),
            ],
            ignore_programs: vec![],
        };
        let d = discover(&s);
        assert!(
            d.folders
                .iter()
                .any(|f| f.path == "z:\\not\\mounted\\games\\" && f.source == "settings")
        );
        assert!(!d.folders.iter().any(|f| f.path == "z:\\"));
    }
}
