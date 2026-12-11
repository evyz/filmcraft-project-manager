# FilmCraft Packager

FilmCraft Packager is a Windows and macOS desktop app for estimating and collecting FilmCraft projects. It uses the official FilmCraft headless CLI and can run with the FilmCraft desktop app closed.

[Download the latest release](https://github.com/evyz/filmcraft-project-manager/releases)

## Features

- Browse for a `.fcproj` with a native file picker and select one or more sequences from a searchable list.
- Estimate disk usage before copying. Choose whether to exclude unused items and include proxies or render previews.
- Collect into a fresh output folder while preserving the source project. Optionally create a ZIP and open the finished package folder.
- Discover the FilmCraft CLI or select it manually. Test its compatibility, view execution logs, and keep your settings between launches.

## Run the app

1. On Windows x64, open `FilmCraft-Packager-Windows-x64.exe`. On macOS, extract `FilmCraft-Packager-macOS-universal.zip` and open **FilmCraft Packager.app** in Finder. The universal app contains both Apple Silicon and Intel binaries.
2. Expand **FilmCraft CLI settings**. On Windows, discovery checks PATH and common FilmCraft installation folders. On macOS, it checks PATH, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin` and `~/bin`. The macOS CLI comes in a separate ZIP in the official FilmCraft release. Extract it first. Use **Browse for CLI…** to locate `filmcraft-cli.exe` on Windows or `filmcraft-cli` on macOS. [Official FilmCraft releases](https://github.com/storytold/filmcraft/releases)
3. Use **Test connection** to see the executable version and compatibility status. A manually selected path takes precedence until you choose **Use automatic discovery**.
4. Select a `.fcproj` file, check one or more root sequences, and select an output folder. Search narrows the visible list while preserving selections.
5. Choose the collection options. **Calculate size** reports the engine's estimate before ZIP compression. **Package project** runs collection and reports the resulting location. **Create ZIP** also writes a ZIP beside the collected folder. **Open output folder after packaging** opens the folder containing the packaged `.fcproj` in File Explorer or Finder.

Each package gets a fresh subfolder, such as `My Edit - package` or `My Edit - package (2)`. FilmCraft writes the packaged project and its media paths there. An interrupted or failed run can leave a partial folder, which is identified in the execution status or log. Settings live in `%LOCALAPPDATA%\FilmCraft Packager\settings.json` on Windows and `~/Library/Application Support/FilmCraft Packager/settings.json` on macOS.

## Build on Windows

Install stable Rust for `x86_64-pc-windows-msvc` and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. In PowerShell at the repository root, run:

```powershell
cargo build --release --locked
New-Item -ItemType Directory -Force release
Copy-Item target\release\filmcraft-packager.exe 'release\FilmCraft Packager.exe'
```

The GNU target also works with a compatible x86-64 MinGW toolchain on PATH. The release build uses the Windows GUI subsystem and requires an OpenGL-capable graphics driver. FilmCraft CLI is an external runtime dependency.

## Build on macOS

Install stable Rust and the Xcode Command Line Tools. From the repository root, run:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash scripts/build-macos.sh
```

The script produces a universal `.app` and a ZIP in `dist/`. It applies an ad-hoc signature. For Developer ID signing and Apple notarization, a distribution pipeline needs Apple credentials. If Gatekeeper blocks a downloaded build you trust, see Apple's instructions for **Privacy & Security → Open Anyway**. [Apple Support](https://support.apple.com/en-us/102445)

## Publish a GitHub release

1. In **Settings → Actions → General**, enable GitHub Actions and allow official GitHub actions (`actions/*`). The workflow uses the built-in GitHub token for draft releases.
2. To preview the builds, choose **Actions → Build and release → Run workflow**. Download the Windows and macOS builds under **Artifacts** after the workflow completes.
3. To prepare a release, tag the commit that contains the matching version in `Cargo.toml` and push the tag:

   ```powershell
   git tag -a v0.1.0 -m "FilmCraft Packager 0.1.0"
   git push origin v0.1.0
   ```

4. When the builds finish, open the draft under **Releases**. Check that it contains `FilmCraft-Packager-Windows-x64.exe` and `FilmCraft-Packager-macOS-universal.zip`, review the notes, and select **Publish release**. [GitHub release documentation](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository)

## FilmCraft integration

The app checks capabilities through `--version`, `describe file.projectManager`, `describe jobs.list` and `inspect project`. It reads sequence IDs and names from the inspection tree. Both calculation and packaging send JSON Lines to a headless `run -` process with the source supplied via `--project`. Calculation sets `dryRun=true`. Collection sets `mode=collect`, `wait=true` and `overwrite=false`, and checks the result through `jobs.list` in the same process. The CLI receives no save flags. FilmCraft owns dependency traversal, media collection and project serialization.

The integration follows the official source at revision `1c1eead451632ee6c9c1a590702da1ab4816868a`. [CLI implementation](https://github.com/storytold/filmcraft/blob/1c1eead451632ee6c9c1a590702da1ab4816868a/apps/filmcraft-cli/src/main.rs) · [Project Manager schema and implementation](https://github.com/storytold/filmcraft/blob/1c1eead451632ee6c9c1a590702da1ab4816868a/crates/engine/src/project_manager.rs) · [Inspection and job commands](https://github.com/storytold/filmcraft/blob/1c1eead451632ee6c9c1a590702da1ab4816868a/crates/engine/src/commands.rs)
