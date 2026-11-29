//! Launch TortoiseSVN GUI commands via `TortoiseProc.exe`.
//!
//! TortoiseSVN registers `TortoiseProc.exe` on the system PATH after install.
//! Each command opens the corresponding TortoiseSVN dialog for `path`.

use std::path::Path;
#[cfg(target_os = "windows")]
use std::process::Command;

/// TortoiseSVN commands exposed through `TortoiseProc.exe /command:...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TortoiseSvnCommand {
    Cleanup,
    Update,
    Commit,
    ShowLog,
}

impl TortoiseSvnCommand {
    pub fn id(self) -> &'static str {
        match self {
            Self::Cleanup => "svn_cleanup",
            Self::Update => "svn_update",
            Self::Commit => "svn_commit",
            Self::ShowLog => "svn_show_log",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "svn_cleanup" => Some(Self::Cleanup),
            "svn_update" => Some(Self::Update),
            "svn_commit" => Some(Self::Commit),
            "svn_show_log" => Some(Self::ShowLog),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cleanup => "Clean Up",
            Self::Update => "Update",
            Self::Commit => "Commit",
            Self::ShowLog => "Show Log",
        }
    }

    #[cfg(target_os = "windows")]
    fn command_name(self) -> &'static str {
        match self {
            Self::Cleanup => "cleanup",
            Self::Update => "update",
            Self::Commit => "commit",
            Self::ShowLog => "log",
        }
    }

    #[cfg(target_os = "windows")]
    fn extra_args(self) -> &'static [&'static str] {
        match self {
            // Keep the update dialog open so the user can review results.
            Self::Update => &["/closeonend:0"],
            _ => &[],
        }
    }
}

/// All TortoiseSVN submenu entries in display order.
pub const TORTOISE_SVN_COMMANDS: [TortoiseSvnCommand; 4] = [
    TortoiseSvnCommand::Cleanup,
    TortoiseSvnCommand::Update,
    TortoiseSvnCommand::Commit,
    TortoiseSvnCommand::ShowLog,
];

/// Returns `true` when `path` lies inside a Subversion working copy.
///
/// Walks parent directories looking for a `.svn` metadata folder.
pub fn is_svn_working_copy_path(path: &Path) -> bool {
    let mut current = if path.is_file() {
        path.parent()
    } else {
        Some(path)
    };

    while let Some(dir) = current {
        if dir.join(".svn").is_dir() {
            return true;
        }
        current = dir.parent();
    }

    false
}

/// Spawn `TortoiseProc.exe` for `path`. Windows only; returns an error on
/// other platforms or when the process fails to start.
#[cfg(target_os = "windows")]
pub fn spawn_tortoise_svn(path: &str, command: TortoiseSvnCommand) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Path is empty".into());
    }

    let mut args = vec![
        format!("/command:{}", command.command_name()),
        format!("/path:{path}"),
    ];
    for arg in command.extra_args() {
        args.push((*arg).to_string());
    }

    Command::new("TortoiseProc.exe")
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Failed to start TortoiseProc.exe: {err}"))
}

#[cfg(not(target_os = "windows"))]
pub fn spawn_tortoise_svn(_path: &str, _command: TortoiseSvnCommand) -> Result<(), String> {
    Err("TortoiseSVN is only available on Windows".into())
}
