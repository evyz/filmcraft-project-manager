use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MANAGER: &str = "file.projectManager";
#[cfg(windows)]
const CLI_NAME: &str = "filmcraft-cli.exe";
#[cfg(not(windows))]
const CLI_NAME: &str = "filmcraft-cli";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub cli: Option<PathBuf>,
    pub project_dir: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub exclude_unused: bool,
    pub proxies: bool,
    pub previews: bool,
    pub zip: bool,
    pub open_folder_after_packaging: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cli: None,
            project_dir: None,
            output: None,
            exclude_unused: true,
            proxies: false,
            previews: false,
            zip: false,
            open_folder_after_packaging: false,
        }
    }
}

impl Settings {
    fn path() -> Result<PathBuf> {
        #[cfg(windows)]
        let base = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?);
        #[cfg(not(windows))]
        let base = PathBuf::from(env::var_os("HOME").ok_or("Home directory is unavailable")?)
            .join("Library/Application Support");
        Ok(base.join("FilmCraft Packager").join("settings.json"))
    }

    pub fn load() -> Result<Self> {
        match fs::read(Self::path()?) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        let dir = path.parent().ok_or("Invalid settings path")?;
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.persist(path)?;
        Ok(())
    }
}

pub fn cli_path(manual: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = manual {
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "Configured CLI is missing: {}. Browse for it or switch to automatic discovery.",
                path.display()
            )
            .into())
        };
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .chain(common_cli_dirs())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(CLI_NAME))
        .find(|path| path.is_file())
        .ok_or_else(|| format!("FilmCraft CLI was not found. Get the official CLI for this platform or browse for {CLI_NAME} in CLI settings.").into())
}

#[cfg(windows)]
fn common_cli_dirs() -> impl Iterator<Item = PathBuf> {
    [
        ("ProgramFiles", "FilmCraft"),
        ("ProgramFiles(x86)", "FilmCraft"),
        ("LOCALAPPDATA", "Programs/FilmCraft"),
        ("LOCALAPPDATA", "Programs/ArtCraft/FilmCraft"),
        ("ProgramFiles", "ArtCraft/FilmCraft"),
    ]
    .into_iter()
    .filter_map(|(key, sub)| env::var_os(key).map(|base| PathBuf::from(base).join(sub)))
}

#[cfg(not(windows))]
fn common_cli_dirs() -> impl Iterator<Item = PathBuf> {
    ["/opt/homebrew/bin", "/usr/local/bin"]
        .into_iter()
        .map(PathBuf::from)
        .chain(env::var_os("HOME").into_iter().flat_map(|home| {
            let home = PathBuf::from(home);
            [home.join(".local/bin"), home.join("bin")]
        }))
}

pub struct Sequence {
    pub id: u64,
    pub name: String,
}

pub struct Cli<'a> {
    pub path: &'a Path,
    pub log: &'a (dyn Fn(String) + Sync),
}

impl Cli<'_> {
    fn call(&self, project: Option<&Path>, args: &[&str], script: Option<&[u8]>) -> Result<String> {
        let mut command = Command::new(self.path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if let Some(project) = project {
            command.arg("--project").arg(project);
        }
        (self.log)(format!("{} {}", self.path.display(), args.join(" ")));
        let mut child = command
            .args(args)
            .stdin(if script.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot start {}: {e}", self.path.display()))?;
        let stderr = child.stderr.take().ok_or("Missing CLI stderr pipe")?;
        let stdout = child.stdout.take().ok_or("Missing CLI stdout pipe")?;
        thread::scope(|scope| -> Result<String> {
            let stderr = scope.spawn(|| {
                for line in BufReader::new(stderr)
                    .split(b'\n')
                    .map_while(std::result::Result::ok)
                {
                    (self.log)(format!(
                        "stderr  {}",
                        String::from_utf8_lossy(&line).trim_end()
                    ));
                }
            });
            let stdout = scope.spawn(|| -> Result<String> {
                let mut output = String::new();
                for line in BufReader::new(stdout).lines() {
                    let line = line?;
                    let mut preview: String = line.chars().take(2400).collect();
                    if preview.len() < line.len() {
                        preview.push('…');
                    }
                    (self.log)(format!("stdout  {preview}"));
                    output.push_str(&line);
                    output.push('\n');
                }
                Ok(output)
            });
            let written = script.map(|data| {
                child
                    .stdin
                    .take()
                    .ok_or("Missing CLI stdin pipe")?
                    .write_all(data)?;
                Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
            });
            let status = child.wait()?;
            stderr.join().map_err(|_| "CLI log reader failed")?;
            let output = stdout.join().map_err(|_| "CLI output reader failed")??;
            if !status.success() {
                return Err(
                    format!("FilmCraft CLI exited with {status}. See the execution log.").into(),
                );
            }
            written.transpose()?;
            Ok(output)
        })
    }

    pub fn version(&self) -> Result<String> {
        let output = self.call(None, &["--version"], None)?;
        let version = output.trim();
        if !version.starts_with("filmcraft-cli ") {
            return Err("Unexpected FilmCraft CLI version response".into());
        }
        Ok(version.into())
    }

    pub fn check(&self) -> Result<()> {
        let manager: Value =
            serde_json::from_str(&self.call(None, &["describe", MANAGER], None)?)?;
        let schema = manager["params"].as_str().unwrap_or_default();
        let required = [
            "destination",
            "sequences",
            "excludeUnused",
            "includeProxies",
            "includePreviews",
            "projectName",
            "dryRun",
            "overwrite",
            "wait",
        ];
        if manager["id"] != MANAGER
            || !schema.contains("collect")
            || required
                .iter()
                .any(|key| !schema.contains(&format!("\"{key}\"")))
        {
            return Err("Project Manager schema is missing required packaging options".into());
        }
        let jobs: Value =
            serde_json::from_str(&self.call(None, &["describe", "jobs.list"], None)?)?;
        if jobs["id"] != "jobs.list" {
            return Err("CLI cannot report packaging job results".into());
        }
        let _ = self.inspect_command(None)?;
        Ok(())
    }

    fn inspect_command(&self, project: Option<&Path>) -> Result<Vec<Sequence>> {
        let tree: Value =
            serde_json::from_str(&self.call(project, &["inspect", "project"], None)?)?;
        let mut pending: Vec<_> = tree["root"]["children"]
            .as_array()
            .ok_or("CLI did not return a project bin tree")?
            .iter()
            .rev()
            .collect();
        let mut sequences = Vec::new();
        while let Some(node) = pending.pop() {
            if let Some(children) = node["children"].as_array() {
                pending.extend(children.iter().rev());
            } else if node["type"] == "Sequence" {
                sequences.push(Sequence {
                    id: node["item"].as_u64().ok_or("Sequence has no numeric ID")?,
                    name: node["name"].as_str().ok_or("Sequence has no name")?.into(),
                });
            }
        }
        Ok(sequences)
    }

    pub fn inspect(&self, project: &Path) -> Result<Vec<Sequence>> {
        self.inspect_command(Some(project))
    }

    pub fn manage(
        &self,
        project: &Path,
        settings: &Settings,
        ids: &[u64],
        dry: bool,
    ) -> Result<Outcome> {
        let parent = settings.output.as_ref().ok_or("Select an output folder")?;
        let stem = project
            .file_stem()
            .and_then(OsStr::to_str)
            .ok_or("Invalid project filename")?;
        let prefix = format!("{stem} - package");
        let mut folder_name = prefix.clone();
        let mut suffix = 2;
        let (destination, zip_path) = loop {
            let destination = parent.join(&folder_name);
            let zip_path = parent.join(format!("{folder_name}.zip"));
            if !occupied(&destination)? && (!settings.zip || !occupied(&zip_path)?) {
                if dry {
                    break (destination, zip_path);
                }
                match fs::create_dir(&destination) {
                    Ok(()) => break (destination, zip_path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            folder_name = format!("{prefix} ({suffix})");
            suffix += 1;
        };
        let result = self.collect(project, settings, ids, dry, stem, &destination);
        let project_copy = match result {
            Ok(summary) if dry => {
                return Ok(Outcome::Estimate(
                    summary["resultBytes"]
                        .as_u64()
                        .ok_or("CLI returned no size estimate")?,
                ));
            }
            Ok(_) => destination.join(format!("{stem}.fcproj")),
            Err(e) if dry => return Err(e),
            Err(e) => {
                // Only remove an empty folder reserved by this run.
                let _ = fs::remove_dir(&destination);
                return Err(format!(
                    "Packaging failed: {e}\nOutput location: {}",
                    destination.display()
                )
                .into());
            }
        };
        if !project_copy.is_file() {
            return Err(format!("Packaged project is missing: {}", project_copy.display()).into());
        }
        let archive = if settings.zip {
            (self.log)(format!("Creating ZIP  {}", zip_path.display()));
            archive(&destination, &zip_path).map_err(|e| {
                format!(
                    "Package saved at {}. ZIP creation failed: {e}",
                    project_copy.display()
                )
            })?;
            Some(zip_path)
        } else {
            None
        };
        Ok(Outcome::Package(project_copy, archive))
    }

    fn collect(
        &self,
        project: &Path,
        settings: &Settings,
        ids: &[u64],
        dry: bool,
        stem: &str,
        destination: &Path,
    ) -> Result<Value> {
        let destination = destination
            .to_str()
            .ok_or("Output path cannot be represented in UTF-8")?;
        let params = json!({
            "destination": destination, "projectName": stem, "mode": "collect",
            "sequences": ids, "excludeUnused": settings.exclude_unused,
            "includeProxies": settings.proxies, "includePreviews": settings.previews,
            "dryRun": dry, "overwrite": false, "wait": true
        });
        let step = json!({"id": MANAGER, "params": params});
        let mut script = format!("{step}\n");
        if !dry {
            script.push_str("{\"id\":\"jobs.list\",\"params\":{}}\n");
        }
        let output = self.call(Some(project), &["run", "-"], Some(script.as_bytes()))?;
        manager_result(&output, dry)
    }
}

fn manager_result(output: &str, dry: bool) -> Result<Value> {
    let mut lines = output.lines().map(serde_json::from_str::<Value>);
    let collect = lines.next().ok_or("Missing Project Manager response")??;
    if collect["ok"] != true || collect["id"] != MANAGER {
        return Err("FilmCraft did not confirm the Project Manager command".into());
    }
    if dry {
        return Ok(collect["result"].clone());
    }
    let jobs = lines.next().ok_or("Missing packaging job list")??;
    if jobs["ok"] != true || jobs["id"] != "jobs.list" {
        return Err("FilmCraft reported a failed script step".into());
    }
    let id = collect["result"]["job"]
        .as_u64()
        .ok_or("Missing packaging job ID")?;
    let job = jobs["result"]
        .as_array()
        .and_then(|jobs| jobs.iter().find(|job| job["id"] == id))
        .ok_or("Packaging job was not found")?;
    if let Some(error) = job["result"]["error"].as_str() {
        return Err(error.to_owned().into());
    }
    if job["finished"] != true || !job["result"]["path"].is_string() {
        return Err("FilmCraft did not confirm a successful packaging job".into());
    }
    Ok(collect["result"].clone())
}

pub enum Outcome {
    Estimate(u64),
    Package(PathBuf, Option<PathBuf>),
}

fn occupied(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn archive(directory: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().ok_or("Invalid ZIP path")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut zip = zip::ZipWriter::new(temp.as_file_mut());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut pending = vec![directory.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path.strip_prefix(parent)?;
            let name = relative
                .to_str()
                .ok_or("ZIP entry cannot be represented in UTF-8")?
                .replace('\\', "/");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                zip.add_directory(format!("{name}/"), options)?;
                pending.push(path);
            } else if kind.is_file() {
                let mut source = File::open(path)?;
                zip.start_file(
                    name,
                    options.large_file(source.metadata()?.len() >= u64::from(u32::MAX) - 65_536),
                )?;
                std::io::copy(&mut source, &mut zip)?;
            } else {
                return Err(format!("Unsupported ZIP entry: {}", path.display()).into());
            }
        }
    }
    zip.finish()?;
    temp.persist_noclobber(destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_script_steps_can_contain_a_failed_copy_job() {
        let collect = json!({"id": MANAGER, "ok": true, "result": {"job": 4}});
        let jobs = json!({"id": "jobs.list", "ok": true, "result": [
            {"id": 3, "finished": true, "result": {"path": "unrelated.fcproj"}},
            {"id": 4, "finished": true, "result": {"error": "disk full"}}
        ]});
        let result = manager_result(&format!("{collect}\n{jobs}\n"), false);
        assert_eq!(result.unwrap_err().to_string(), "disk full");
    }

    #[test]
    fn zip_preserves_cyrillic_names_and_existing_archives() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let package = workspace.path().join("Мой проект");
        let output = workspace.path().join("Мой проект.zip");
        fs::create_dir(&package)?;
        fs::write(package.join("Монтаж.fcproj"), b"package fixture")?;
        archive(&package, &output)?;
        let original = fs::read(&output)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&original))?;
        assert_eq!(zip.by_name("Мой проект/Монтаж.fcproj")?.size(), 15);
        assert!(archive(&package, &output).is_err());
        assert_eq!(fs::read(output)?, original);
        Ok(())
    }
}
