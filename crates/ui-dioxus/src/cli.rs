//! Command line options of the `kd-dioxus` binary.
//!
//! The options follow rule R7 of `docs/behaviour.md`. Messages here are English: they
//! are developer output, not UI text.
//!
//! The shell flags (`--kubeconfig`, `--context`, `--log-level`, ...) are read first by
//! [`kd_shell::cli::early_startup`]; the arguments it does not know are the UI options
//! of [`Options`]. [`Launch`] joins both. Every launch opens the live host: the app
//! applies the launch rule (rule L1, [`kd_shell::launch`]): the live host on the context
//! of `--context`, else on the kubeconfig's current-context once a context was opened in
//! the app; on the first launch (or with no usable current-context) a `NoContextHost`
//! and the picker, which connect to nothing until a pick.

use std::fmt;

use kd_catalog::Locale;
use kd_shell::cli::CliArgs;
use kd_tokens::layout;

/// The usage text printed by `--help`.
pub const USAGE: &str = "\
kd-dioxus — the Kubetaro desktop app

USAGE:
    kd-dioxus [--kubeconfig <FILE>]... [--context <NAME>] [OPTIONS]

The app opens the current-context of your kubeconfig (exec plugins ask for an
approval first), once a context was opened in the app. Viewing changes nothing;
delete, shell and key reveal each ask you to type a name. On the first launch, or
with no usable current-context, it opens the context picker and connects to
nothing until you pick one.

    --kubeconfig <FILE> kubeconfig file to read (repeatable; default: KUBECONFIG,
                        then ~/.kube/config)
    --context <NAME>    context to open (default: the rule above)
    --log-level <LEVEL> error, warn, info (default), debug or trace

OPTIONS:
    --window <W>x<H>    window content size in points (default: 1440x900,
                        minimum 1100x700); --size is the same option
    --window-bounds <X>,<Y>,<W>,<H>
                        pin the window: origin and content size in whole points
    --open-picker       open the context picker at start
    --lang <LANG>       UI language of this run: en, fr, es, de or pt (fr-FR,
                        pt_BR... too); default: the language picked in the app,
                        else English
    -h, --help          print this help
";

/// The parsed options.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Options {
    /// `--window` (or `--size`), width and height in points.
    pub size: Option<(f64, f64)>,
    /// `--window-bounds`: the window origin and content size, in points.
    pub bounds: Option<WindowBounds>,
    /// `--open-picker`: the context picker is open at start.
    pub open_picker: bool,
    /// `--lang`: the language of the UI for this run (it wins over the language picked
    /// in the app, and is not saved).
    pub lang: Option<Locale>,
    /// `--help`.
    pub help: bool,
}

/// Where the window opens and how big its content is (`--window-bounds x,y,w,h`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowBounds {
    /// Left edge of the window, in points from the left of the main display.
    pub x: f64,
    /// Top edge of the window, in points from the top of the main display.
    pub y: f64,
    /// Content width, in points.
    pub width: f64,
    /// Content height, in points.
    pub height: f64,
}

/// A command line that could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// An option this binary does not know.
    UnknownOption(String),
    /// An option that needs a value was the last argument.
    MissingValue(&'static str),
    /// The value of an option could not be read.
    InvalidValue {
        /// The option.
        option: &'static str,
        /// The value given.
        value: String,
    },
    /// An argument is not valid UTF-8.
    NotUtf8,
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::UnknownOption(option) => write!(formatter, "unknown option {option}"),
            CliError::MissingValue(option) => write!(formatter, "{option} needs a value"),
            CliError::InvalidValue { option, value } => {
                write!(formatter, "invalid value {value:?} for {option}")
            }
            CliError::NotUtf8 => write!(formatter, "an argument is not valid UTF-8"),
        }
    }
}

impl std::error::Error for CliError {}

impl Options {
    /// Parses the arguments, without the program name.
    pub fn parse<I, S>(args: I) -> Result<Options, CliError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut options = Options::default();
        let mut args = args.into_iter().map(Into::into);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                // `--window` is the documented name; `--size` is kept as an alias.
                "--window" | "--size" => options.size = Some(parse_size(args.next())?),
                "--window-bounds" => options.bounds = Some(parse_bounds(args.next())?),
                "--open-picker" => options.open_picker = true,
                "--lang" => options.lang = Some(parse_language(args.next())?),
                "-h" | "--help" => options.help = true,
                _ => return Err(CliError::UnknownOption(arg)),
            }
        }
        Ok(options)
    }

    /// Where and how big the window opens.
    pub fn window_placement(&self) -> crate::launch::WindowPlacement {
        crate::launch::WindowPlacement {
            size: self.window_size(),
            origin: self.bounds.map(|bounds| (bounds.x, bounds.y)),
        }
    }

    /// The window content size, never below the minimum (1100 x 700).
    /// `--window-bounds` wins over `--window`.
    pub fn window_size(&self) -> (f64, f64) {
        let pinned = self.bounds.map(|bounds| (bounds.width, bounds.height));
        let (width, height) = pinned.or(self.size).unwrap_or((
            f64::from(layout::DEFAULT_WINDOW_WIDTH),
            f64::from(layout::DEFAULT_WINDOW_HEIGHT),
        ));
        (
            width.max(f64::from(layout::WINDOW_MIN_WIDTH)),
            height.max(f64::from(layout::WINDOW_MIN_HEIGHT)),
        )
    }
}

/// The whole command line: the shell flags and the UI options.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Launch {
    /// The shell flags (`--kubeconfig`, `--context`, `--log-level`).
    pub shell: CliArgs,
    /// The UI options.
    pub options: Options,
}

impl Launch {
    /// Reads the UI options left by the shell (each must be valid UTF-8).
    pub fn from_shell(mut shell: CliArgs) -> Result<Launch, CliError> {
        let ui_args = std::mem::take(&mut shell.ui_args)
            .into_iter()
            .map(|argument| argument.into_string().map_err(|_| CliError::NotUtf8))
            .collect::<Result<Vec<String>, CliError>>()?;
        let options = Options::parse(ui_args)?;
        Ok(Launch { shell, options })
    }
}

/// Reads a language code: `en`, `fr`, `es`, `de`, `pt`, or a region form (`fr-FR`,
/// `pt_BR`) of one of them ([`Locale::from_code`]).
fn parse_language(value: Option<String>) -> Result<Locale, CliError> {
    const OPTION: &str = "--lang";
    let value = value.ok_or(CliError::MissingValue(OPTION))?;
    Locale::from_code(&value).ok_or(CliError::InvalidValue {
        option: OPTION,
        value,
    })
}

/// Parses `80,60,1440,900` (origin, then content size; the size must be positive).
fn parse_bounds(value: Option<String>) -> Result<WindowBounds, CliError> {
    const OPTION: &str = "--window-bounds";
    let value = value.ok_or(CliError::MissingValue(OPTION))?;
    let invalid = || CliError::InvalidValue {
        option: OPTION,
        value: value.clone(),
    };
    // Whole points only: "80,60,1440,900".
    let numbers: Vec<i32> = value
        .split(',')
        .map(|part| part.trim().parse::<i32>())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid())?;
    let [x, y, width, height] = numbers.as_slice() else {
        return Err(invalid());
    };
    if *width <= 0 || *height <= 0 {
        return Err(invalid());
    }
    Ok(WindowBounds {
        x: f64::from(*x),
        y: f64::from(*y),
        width: f64::from(*width),
        height: f64::from(*height),
    })
}

/// Parses `1440x900`.
fn parse_size(value: Option<String>) -> Result<(f64, f64), CliError> {
    const OPTION: &str = "--window";
    let value = value.ok_or(CliError::MissingValue(OPTION))?;
    let invalid = || CliError::InvalidValue {
        option: OPTION,
        value: value.clone(),
    };
    let (width, height) = value.split_once('x').ok_or_else(invalid)?;
    let width: f64 = width.trim().parse().map_err(|_| invalid())?;
    let height: f64 = height.trim().parse().map_err(|_| invalid())?;
    if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
        Ok((width, height))
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn no_argument_gives_the_defaults() {
        let options = Options::parse(Vec::<String>::new()).unwrap();
        assert_eq!(options, Options::default());
        assert_eq!(options.window_size(), (1440.0, 900.0));
    }

    #[test]
    fn every_option_is_read() {
        let options = Options::parse([
            "--window",
            "1100x700",
            "--window-bounds",
            "10,20,1200,800",
            "--open-picker",
            "--lang",
            "fr",
        ])
        .unwrap();
        assert_eq!(options.size, Some((1100.0, 700.0)));
        assert_eq!(
            options.bounds,
            Some(WindowBounds {
                x: 10.0,
                y: 20.0,
                width: 1200.0,
                height: 800.0
            })
        );
        assert_eq!(options.window_size(), (1200.0, 800.0));
        assert!(options.open_picker);
        assert_eq!(options.lang, Some(Locale::Fr));
        assert!(!options.help);
    }

    #[test]
    fn window_bounds_pin_the_origin_and_the_size() {
        let options =
            Options::parse(["--window-bounds", "80,60,1440,900", "--window", "1200x800"]).unwrap();
        assert_eq!(
            options.bounds,
            Some(WindowBounds {
                x: 80.0,
                y: 60.0,
                width: 1440.0,
                height: 900.0
            })
        );
        assert_eq!(options.window_size(), (1440.0, 900.0), "the bounds win");
        // Below the minimum, the size is raised (the origin stays).
        let small = Options::parse(["--window-bounds", "0,25,800,600"]).unwrap();
        assert_eq!(small.window_size(), (1100.0, 700.0));
        for bad in [
            "80,60,1440",
            "80,60,1440,900,1",
            "a,b,c,d",
            "0,0,0,900",
            "0,0,1440,-1",
            "80.5,60,1440,900",
        ] {
            assert!(
                matches!(
                    Options::parse(["--window-bounds", bad]),
                    Err(CliError::InvalidValue { .. })
                ),
                "{bad} is refused"
            );
        }
    }

    #[test]
    fn lang_takes_a_language_code() {
        assert_eq!(Options::parse(Vec::<String>::new()).unwrap().lang, None);
        for (value, locale) in [
            ("en", Locale::En),
            ("fr", Locale::Fr),
            ("es", Locale::Es),
            ("de", Locale::De),
            ("pt", Locale::Pt),
            ("fr-FR", Locale::Fr),
            ("pt_BR", Locale::Pt),
            ("DE", Locale::De),
        ] {
            assert_eq!(
                Options::parse(["--lang", value]).unwrap().lang,
                Some(locale),
                "{value}"
            );
        }
        for bad in ["it", "", "C", "--open-picker"] {
            assert_eq!(
                Options::parse(["--lang", bad]),
                Err(CliError::InvalidValue {
                    option: "--lang",
                    value: bad.to_string()
                }),
                "{bad}"
            );
        }
        assert_eq!(
            Options::parse(["--lang"]),
            Err(CliError::MissingValue("--lang"))
        );
        assert!(USAGE.contains("--lang <LANG>"));
    }

    #[test]
    fn lang_goes_with_the_shell_flags() {
        let launch_de = launch(&["--context", "kind-s1", "--lang", "de"]).unwrap();
        assert_eq!(launch_de.shell.context.as_deref(), Some("kind-s1"));
        assert_eq!(launch_de.options.lang, Some(Locale::De));
        let plain = launch(&["--lang", "fr"]).unwrap();
        assert_eq!(plain.options.lang, Some(Locale::Fr));
    }

    #[test]
    fn the_window_never_goes_below_the_minimum() {
        let options = Options::parse(["--size", "800x600"]).unwrap();
        assert_eq!(options.window_size(), (1100.0, 700.0));
    }

    fn launch(args: &[&str]) -> Result<Launch, CliError> {
        let shell = match kd_shell::cli::parse(args.iter().map(std::ffi::OsString::from)) {
            Ok(kd_shell::cli::Startup::Run(shell)) => shell,
            other => panic!("not a run: {other:?}"),
        };
        Launch::from_shell(shell)
    }

    #[test]
    fn the_kubeconfig_flags_go_with_the_window_options() {
        let launch = launch(&[
            "--kubeconfig",
            "fixtures/a.yaml",
            "--context",
            "kind-s1",
            "--window",
            "1200x800",
            "--open-picker",
        ])
        .unwrap();
        assert_eq!(
            launch.shell.kubeconfig,
            vec![PathBuf::from("fixtures/a.yaml")]
        );
        assert_eq!(launch.shell.context.as_deref(), Some("kind-s1"));
        assert_eq!(launch.options.window_size(), (1200.0, 800.0));
        assert!(launch.options.open_picker);
    }

    fn launch_error(args: &[&str]) -> CliError {
        match launch(args) {
            Err(error) => error,
            Ok(launch) => panic!("accepted: {launch:?}"),
        }
    }

    #[test]
    fn the_launch_lines_parse_and_live_is_gone() {
        // Every launch is live: there is no mode to choose (the launch rule is
        // `kd_shell::launch`).
        for args in [
            vec![],
            vec!["--open-picker"],
            vec!["--context", "kind-s1"],
            vec!["--kubeconfig", "a.yaml"],
        ] {
            assert!(launch(&args).is_ok(), "{args:?}");
        }
        assert_eq!(
            launch_error(&["--live"]),
            CliError::UnknownOption("--live".to_string())
        );
        assert!(!USAGE.contains("--live"));
    }

    #[test]
    fn former_dataset_options_are_unknown() {
        for args in [
            vec!["--pods", "1"],
            vec!["--seed", "1"],
            vec!["--ingest-rate", "0"],
            vec!["--start-at", "0"],
            vec!["--store", "a"],
            vec!["--replay", "a"],
            vec!["--smoke"],
            vec!["--hold-ms", "1"],
            vec!["--eso"],
            vec!["--dump-html", "d"],
        ] {
            assert_eq!(
                launch_error(&args),
                CliError::UnknownOption(args[0].to_string()),
                "{args:?}"
            );
            assert!(!USAGE.contains(args[0]), "{} is not documented", args[0]);
        }
    }

    #[test]
    fn bad_arguments_are_reported() {
        assert_eq!(
            Options::parse(["--nope"]),
            Err(CliError::UnknownOption("--nope".to_string()))
        );
        assert_eq!(
            Options::parse(["--lang"]),
            Err(CliError::MissingValue("--lang"))
        );
        assert!(matches!(
            Options::parse(["--size", "big"]),
            Err(CliError::InvalidValue { .. })
        ));
    }
}
