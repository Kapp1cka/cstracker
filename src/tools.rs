//! Programs that Windows ships, so the app needs no libraries for them.

use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, bail, ensure};

/// Returns whether the server had the file. An unfinished file never ends up
/// at `to`.
pub fn download(url: &str, to: &Path) -> Result<bool> {
    let temp = to.with_added_extension("tmp");
    let output = system("curl.exe")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=http,https", "--connect-timeout", "20"])
        // Give up on a connection that stopped moving, not on a slow one.
        .args(["--speed-limit", "1000", "--speed-time", "30"])
        .arg("--output")
        .arg(&temp)
        .args(["--url", url])
        .output()?;
    if output.status.success() {
        fs::rename(temp, to).context("cannot save the download")?;
        return Ok(true);
    }
    let _ = fs::remove_file(temp);
    let error = String::from_utf8_lossy(&output.stderr);
    // curl ends with the same exit code when the server is only overloaded.
    if error.contains("error: 404") {
        return Ok(false);
    }
    bail!("download failed, are you online? {}", error.trim())
}

/// Unpack one file or folder of a zip archive.
pub fn extract(archive: &Path, name: &str, to: &Path) -> Result<bool> {
    let tar = system("tar.exe")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(to)
        .arg(name)
        .output()?;
    Ok(tar.status.success() && to.join(name).exists())
}

/// Unpack a whole zip archive.
pub fn unzip(archive: &Path, to: &Path) -> Result<bool> {
    let tar = system("tar.exe")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(to)
        .output()?;
    Ok(tar.status.success())
}

pub fn is_running(program: &str) -> Result<bool> {
    let Output { stdout, .. } = system("tasklist.exe")
        .args(["/NH", "/FO", "CSV", "/FI"])
        .arg(format!("IMAGENAME eq {program}"))
        .output()
        .context("cannot list running programs")?;
    let list = String::from_utf8_lossy(&stdout).to_lowercase();
    Ok(list.contains(&program.to_lowercase()))
}

/// End every running copy of a program.
pub fn kill(program: &str) -> Result<()> {
    let end = system("taskkill.exe")
        .args(["/F", "/IM", program])
        .output()?;
    ensure!(end.status.success(), "cannot close {program}");
    Ok(())
}

/// Open a file or a folder like a double click does.
pub fn open(path: &Path) -> Result<()> {
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(Path::new(&root).join("explorer.exe"))
        .arg(path)
        .spawn()?;
    Ok(())
}

/// The `game` folder of the installed CS2.
pub fn cs2_folder() -> Result<PathBuf> {
    let Output { stdout, .. } = system("reg.exe")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .output()?;
    let answer = String::from_utf8_lossy(&stdout);
    let (_, steam) = answer
        .split_once("REG_SZ")
        .context("Steam is not installed")?;
    let list = Path::new(steam.trim()).join("steamapps/libraryfolders.vdf");
    let list = fs::read_to_string(list).context("cannot read the list of Steam libraries")?;
    libraries(&list)
        .map(|l| l.join(r"steamapps\common\Counter-Strike Global Offensive\game"))
        .find(|game| game.join(r"bin\win64\cs2.exe").is_file())
        .context("CS2 is not installed")
}

fn libraries(list: &str) -> impl Iterator<Item = PathBuf> {
    list.lines().filter_map(|line| {
        let path = line
            .trim()
            .strip_prefix("\"path\"")?
            .trim()
            .trim_matches('"');
        Some(path.replace(r"\\", r"\").into())
    })
}

/// Text without the letters that Windows does not allow in file names.
pub fn file_name(text: &str) -> String {
    let safe = |c: char| match c {
        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
        c if c.is_control() => '_',
        c => c,
    };
    let name: String = text.chars().take(120).map(safe).collect();
    name.trim_matches([' ', '.']).to_owned()
}

/// The full path avoids other versions in PATH.
fn system(name: &str) -> Command {
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    hidden(&Path::new(&root).join("System32").join(name))
}

/// Without a console window popping up.
pub fn hidden(program: &Path) -> Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_steam_libraries() {
        let list = "\"0\"\n{\n\t\"path\"\t\t\"D:\\\\my games\"\n\t\"label\"\t\"\"\n}";
        let found: Vec<PathBuf> = libraries(list).collect();
        assert_eq!(found, [Path::new(r"D:\my games")]);
    }

    #[test]
    fn names_are_safe_for_windows() {
        assert_eq!(file_name("a/b: \"c\"?.."), "a_b_ _c__");
    }
}
