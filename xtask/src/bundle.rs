//! `cargo xtask bundle [--install]`: a local, unsigned `Kubetaro.app` for this Mac.
//!
//! - Builds `kd-dioxus` in release (`crates/ui-dioxus` is its own workspace).
//! - Writes `target/bundle/Kubetaro.app`: the binary as `Contents/MacOS/kubetaro`,
//!   a launcher as the main executable that starts it with the arguments it is given
//!   (the launch rule of kd-shell `launch`: the context picker on the first launch, then
//!   the current context of the kubeconfig; the context switcher opens the others), the
//!   `Info.plist`, and the icon made from `crates/ui-dioxus/assets/macos/icon.svg` with
//!   the tools of macOS (`qlmanage`, `sips`, `iconutil`; without them the app keeps the
//!   generic icon), and the licences of what the binary holds in
//!   `Contents/Resources/licenses`: `LICENSE`, `NOTICE`, the text of the icons and the one
//!   of each font, which their licences want beside every copy.
//! - `--install` copies it to `~/Applications` (an older copy of this app is replaced;
//!   anything else at that path is left alone).
//!
//! Not the release build: no signature, no notarization. A build of your own has no
//! quarantine attribute, so Gatekeeper lets it open. Started from the Finder or the Dock,
//! the app reads `KUBECONFIG` and the `PATH` of exec plugins from the login shell
//! (kd-shell `login_env`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The name of the app in the Finder, the Dock and the menu bar (`Kubetaro.app`).
pub const APP_NAME: &str = "Kubetaro";

/// The app binary in `Contents/MacOS`.
const EXECUTABLE: &str = "kubetaro";

/// The bundle identifier of a local build.
pub const BUNDLE_ID: &str = "local.kubetaro";

/// The main executable: the launcher script.
const LAUNCHER: &str = "kubetaro-launcher";

/// The launcher. LaunchServices may add a `-psn_…` argument on old systems: it is
/// dropped; other arguments go to the app.
pub const LAUNCHER_SCRIPT: &str = "#!/bin/sh
# The main executable of Kubetaro.app (written by `cargo xtask bundle`): starts the
# app with its arguments. The app opens the context picker on the first launch, then the
# current context of the kubeconfig; the context switcher at the top of the sidebar opens
# the others. Started from the Finder or the Dock, the app reads KUBECONFIG and the PATH
# of exec plugins from the login shell.
for arg do
    shift
    case $arg in
        -psn_*) ;;
        *) set -- \"$@\" \"$arg\" ;;
    esac
done
exec \"$(dirname \"$0\")/kubetaro\" \"$@\"
";

/// Options of `cargo xtask bundle`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleOptions {
    /// Copy the app to `~/Applications`.
    pub install: bool,
}

/// The languages of the app, the codes of the locale files of kd-catalog
/// (`crates/catalog/locales/<code>.json`), English first: the `CFBundleLocalizations` of
/// the `Info.plist`, so that macOS knows the app speaks them (English is also its
/// `CFBundleDevelopmentRegion`).
pub const LOCALIZATIONS: [&str; 5] = ["en", "fr", "es", "de", "pt"];

/// The `Info.plist` of the app at `version`.
pub fn info_plist(version: &str) -> String {
    let localizations: String = LOCALIZATIONS
        .iter()
        .map(|code| format!("\t\t<string>{code}</string>\n"))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{APP_NAME}</string>
	<key>CFBundleExecutable</key>
	<string>{LAUNCHER}</string>
	<key>CFBundleIconFile</key>
	<string>{APP_NAME}</string>
	<key>CFBundleIdentifier</key>
	<string>{BUNDLE_ID}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleLocalizations</key>
	<array>
{localizations}	</array>
	<key>CFBundleName</key>
	<string>{APP_NAME}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.developer-tools</string>
	<key>LSMinimumSystemVersion</key>
	<string>12.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSRequiresAquaSystemAppearance</key>
	<false/>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// Runs `cargo xtask bundle`.
pub fn run_cli(options: &BundleOptions) -> ExitCode {
    if !cfg!(target_os = "macos") {
        eprintln!("error: `cargo xtask bundle` builds a macOS app: run it on a Mac");
        return ExitCode::FAILURE;
    }
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &BundleOptions) -> Result<(), String> {
    let root = repo_root()?;
    let ui = root.join("crates/ui-dioxus");
    println!("building kd-dioxus (release)…");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--locked"])
        .current_dir(&ui)
        .status()
        .map_err(|error| format!("cargo could not start: {error}"))?;
    if !status.success() {
        return Err("the release build of kd-dioxus failed".to_string());
    }
    let binary = ui.join("target/release/kd-dioxus");
    let out = root.join("target/bundle");
    let app = out.join(format!("{APP_NAME}.app"));
    write_bundle(&app, &binary, &ui.join("assets/macos/icon.svg"), &out)?;
    println!("built {}", app.display());
    if options.install {
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let target = Path::new(&home).join("Applications");
        let running = is_running(&target.join(format!("{APP_NAME}.app")));
        let installed = install(&app, &target)?;
        println!("installed {}", installed.display());
        if running {
            println!(
                "note: the app is running and keeps its old version until you quit and open it again"
            );
            println!(
                "note: quit it now: after a crash, the old version restarts the new binary with \
                 its own flags, and the new binary opens no window for a flag it no longer knows"
            );
        }
        println!(
            "open it from the Finder, Launchpad or Spotlight, or: open {}",
            shell_quote(&installed)
        );
    } else {
        println!("open it with: open {}", shell_quote(&app));
    }
    Ok(())
}

/// The repository root: the parent of this crate.
pub fn repo_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "no repository root".to_string())
}

/// The licence texts that go with the binary, sorted by path: the licence of the app, the
/// notices, the one of the icons (Lucide), and `OFL-<font>.txt` of each font in the fonts
/// folder of kd-tokens.
pub fn licence_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let fonts = root.join("crates/tokens/assets/fonts");
    let folder = |error: std::io::Error| format!("{}: {error}", fonts.display());
    let mut files = vec![
        root.join("LICENSE"),
        root.join("NOTICE"),
        root.join("crates/ui-dioxus/src/ui/LICENSE-Lucide.txt"),
    ];
    for entry in fs::read_dir(&fonts).map_err(folder)? {
        let path = entry.map_err(folder)?.path();
        let is_licence = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("OFL-") && name.ends_with(".txt"));
        if is_licence {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Copies the licence texts into `folder` (created). A missing one stops the build: the
/// fonts and the icons may not be shipped without it.
fn copy_licences(root: &Path, folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    for file in licence_files(root)? {
        let name = file.file_name().ok_or("a licence without a name")?;
        fs::copy(&file, folder.join(name))
            .map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(())
}

/// Writes the app at `app` (an older one is removed first) from `binary` and the icon
/// source `icon_svg`; `work` holds the icon files while they are made.
pub fn write_bundle(app: &Path, binary: &Path, icon_svg: &Path, work: &Path) -> Result<(), String> {
    if !binary.is_file() {
        return Err(format!("{} is missing", binary.display()));
    }
    remove_own_app(app)?;
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    for dir in [&macos, &resources] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    copy_executable(binary, &macos.join(EXECUTABLE))?;
    write_executable(&macos.join(LAUNCHER), LAUNCHER_SCRIPT)?;
    write(
        &contents.join("Info.plist"),
        &info_plist(env!("CARGO_PKG_VERSION")),
    )?;
    write(&contents.join("PkgInfo"), "APPL????")?;
    copy_licences(&repo_root()?, &resources.join("licenses"))?;
    if let Err(message) = make_icon(icon_svg, &resources.join(format!("{APP_NAME}.icns")), work) {
        println!("warning: no icon ({message}): the app keeps the generic one");
    }
    Ok(())
}

/// Copies `app` into `applications` (created if needed), replacing an older copy of
/// this app. Returns where it is.
fn install(app: &Path, applications: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(applications)
        .map_err(|error| format!("{}: {error}", applications.display()))?;
    let target = applications.join(format!("{APP_NAME}.app"));
    remove_own_app(&target)?;
    let status = Command::new("/usr/bin/ditto")
        .arg(app)
        .arg(&target)
        .status()
        .map_err(|error| format!("ditto could not start: {error}"))?;
    if !status.success() {
        return Err(format!("could not copy the app to {}", target.display()));
    }
    // Lets the Finder and the Dock see the new icon and version at once (best effort).
    let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/\
                      LaunchServices.framework/Support/lsregister";
    let _ = Command::new(lsregister).arg("-f").arg(&target).status();
    Ok(target)
}

/// Whether a process runs the binary of the app installed at `app` (`pgrep -f`).
fn is_running(app: &Path) -> bool {
    let binary = app.join("Contents/MacOS").join(EXECUTABLE);
    Command::new("/usr/bin/pgrep")
        .arg("-f")
        .arg(binary)
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Removes `app` when it is a copy of this app (its `Info.plist` names
/// [`BUNDLE_ID`]); refuses to touch anything else at that path.
fn remove_own_app(app: &Path) -> Result<(), String> {
    if !app.exists() {
        return Ok(());
    }
    let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
    if !is_own_info_plist(&plist) {
        return Err(format!(
            "{} exists and is not a build of this app: move it away first",
            app.display()
        ));
    }
    fs::remove_dir_all(app).map_err(|error| format!("{}: {error}", app.display()))
}

/// Whether an `Info.plist` is the one of this app.
pub fn is_own_info_plist(plist: &str) -> bool {
    plist.contains(&format!("<string>{BUNDLE_ID}</string>"))
}

/// Makes the `.icns` at `icns` from the SVG: Quick Look renders it at 1024 px, `sips`
/// scales it to the ten sizes of an icon set, `iconutil` packs them.
fn make_icon(svg: &Path, icns: &Path, work: &Path) -> Result<(), String> {
    let render = work.join("icon-render");
    let iconset = work.join(format!("{APP_NAME}.iconset"));
    for dir in [&render, &iconset] {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    run_tool(
        Command::new("/usr/bin/qlmanage")
            .args(["-t", "-s", "1024", "-o"])
            .arg(&render)
            .arg(svg),
        "qlmanage",
    )?;
    let file_name = svg
        .file_name()
        .ok_or("no icon file name")?
        .to_string_lossy()
        .into_owned();
    let large = render.join(format!("{file_name}.png"));
    if !large.is_file() {
        return Err("Quick Look rendered nothing".to_string());
    }
    for (name, size) in iconset_entries() {
        run_tool(
            Command::new("/usr/bin/sips")
                .args(["-z", &size.to_string(), &size.to_string()])
                .arg(&large)
                .arg("--out")
                .arg(iconset.join(name)),
            "sips",
        )?;
    }
    run_tool(
        Command::new("/usr/bin/iconutil")
            .args(["-c", "icns"])
            .arg(&iconset)
            .arg("-o")
            .arg(icns),
        "iconutil",
    )?;
    let _ = fs::remove_dir_all(&render);
    let _ = fs::remove_dir_all(&iconset);
    Ok(())
}

/// The files of an icon set and their size in pixels.
pub fn iconset_entries() -> Vec<(String, u32)> {
    [16_u32, 32, 128, 256, 512]
        .into_iter()
        .flat_map(|size| {
            [
                (format!("icon_{size}x{size}.png"), size),
                (format!("icon_{size}x{size}@2x.png"), size * 2),
            ]
        })
        .collect()
}

fn run_tool(command: &mut Command, name: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("{name} could not start: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("{name} failed"))
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

fn write_executable(path: &Path, text: &str) -> Result<(), String> {
    write(path, text)?;
    make_executable(path)
}

fn copy_executable(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to).map_err(|error| format!("{}: {error}", to.display()))?;
    make_executable(to)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// `path` quoted for a POSIX shell when it holds anything but plain characters.
fn shell_quote(path: &Path) -> String {
    let text = path.display().to_string();
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+@".contains(c))
    {
        text
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_info_plist_names_the_launcher_and_the_identifier() {
        let plist = info_plist("0.0.1");
        assert!(
            plist.contains("<key>CFBundleExecutable</key>\n\t<string>kubetaro-launcher</string>")
        );
        assert!(plist.contains("<key>CFBundleName</key>\n\t<string>Kubetaro</string>"));
        assert!(plist.contains("<key>CFBundleIdentifier</key>\n\t<string>local.kubetaro</string>"));
        assert!(plist.contains("<string>0.0.1</string>"));
        assert!(is_own_info_plist(&plist));
        assert!(!is_own_info_plist("<string>com.example.other</string>"));
    }

    #[test]
    fn the_info_plist_lists_every_locale_of_the_catalog() {
        let plist = info_plist("0.0.1");
        assert!(plist.contains("<key>CFBundleDevelopmentRegion</key>\n\t<string>en</string>"));
        assert!(plist.contains(
            "<key>CFBundleLocalizations</key>\n\t<array>\n\
             \t\t<string>en</string>\n\t\t<string>fr</string>\n\t\t<string>es</string>\n\
             \t\t<string>de</string>\n\t\t<string>pt</string>\n\t</array>\n"
        ));
        // The same languages as the locale files of kd-catalog.
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/catalog/locales");
        let mut files: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                name.strip_suffix(".json").map(str::to_string)
            })
            .collect();
        files.sort();
        let mut codes: Vec<String> = LOCALIZATIONS.iter().map(|code| code.to_string()).collect();
        codes.sort();
        assert_eq!(files, codes);
    }

    #[test]
    fn the_licences_of_the_fonts_and_of_the_icons_are_in_the_bundle() {
        let root = repo_root().unwrap();
        let folder = std::env::temp_dir().join(format!("xtask-licences-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        copy_licences(&root, &folder).unwrap();
        let mut names: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            names,
            [
                "LICENSE",
                "LICENSE-Lucide.txt",
                "NOTICE",
                "OFL-InterTight.txt",
                "OFL-JetBrainsMono.txt",
                "OFL-MonaSans.txt",
                "OFL-SplineSansMono.txt",
            ]
        );
        // Every font of the folder has its text in that list, and its credit in NOTICE.
        let notice = fs::read_to_string(root.join("NOTICE")).unwrap();
        for entry in fs::read_dir(root.join("crates/tokens/assets/fonts")).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(font) = name.strip_suffix("-Variable.ttf") {
                assert!(names.contains(&format!("OFL-{font}.txt")), "{name}");
                assert!(notice.contains(&format!("({name})")), "{name}");
            }
        }
    }

    #[test]
    fn the_icon_set_has_the_ten_sizes() {
        let entries = iconset_entries();
        assert_eq!(entries.len(), 10);
        assert!(entries.contains(&("icon_512x512@2x.png".to_string(), 1024)));
        assert!(entries.contains(&("icon_16x16.png".to_string(), 16)));
    }

    #[cfg(unix)]
    #[test]
    fn the_launcher_passes_its_arguments_and_drops_the_process_serial_number() {
        let dir = std::env::temp_dir().join(format!("xtask-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // A fake app that prints its arguments, one per line.
        write_executable(
            &dir.join(EXECUTABLE),
            "#!/bin/sh\nfor arg do printf '%s\\n' \"$arg\"; done\n",
        )
        .unwrap();
        write_executable(&dir.join(LAUNCHER), LAUNCHER_SCRIPT).unwrap();
        let output = Command::new(dir.join(LAUNCHER))
            .args(["-psn_0_12345", "--window", "1200x800", "two words"])
            .output()
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "--window\n1200x800\ntwo words\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_a_copy_of_this_app_is_replaced() {
        let dir = std::env::temp_dir().join(format!("xtask-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let other = dir.join("Other.app");
        fs::create_dir_all(other.join("Contents")).unwrap();
        write(
            &other.join("Contents/Info.plist"),
            "<string>com.example.other</string>",
        )
        .unwrap();
        assert!(remove_own_app(&other).is_err());
        assert!(other.exists());
        let own = dir.join("Kubetaro.app");
        fs::create_dir_all(own.join("Contents")).unwrap();
        write(&own.join("Contents/Info.plist"), &info_plist("0.0.1")).unwrap();
        assert!(remove_own_app(&own).is_ok());
        assert!(!own.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
