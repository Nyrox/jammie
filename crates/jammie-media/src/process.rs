//! Subprocess helpers.

use std::process::Stdio;

use jammie_core::{Error, Result};
use tokio::process::Command;

/// Build a command that never opens a console window on Windows and is killed on drop.
pub fn command(bin: &str) -> Command {
    let mut c = Command::new(bin);
    c.kill_on_drop(true).stdin(Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Run to completion, returning stdout; errors include a stderr excerpt.
pub async fn run(mut cmd: Command, what: &str) -> Result<(Vec<u8>, String)> {
    let out = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| Error::other(format!("failed to start {what}: {e}")))?;
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        let tail: String = stderr.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(Error::other(format!("{what} failed ({}): {tail}", out.status)));
    }
    Ok((out.stdout, stderr))
}

pub async fn version_line(bin: &str) -> Option<String> {
    let mut c = command(bin);
    c.arg("-version");
    let (out, _) = run(c, bin).await.ok()?;
    String::from_utf8_lossy(&out).lines().next().map(|l| l.trim().to_string())
}
