//! The command line: what each command takes, and the requests it makes.
//!
//! The doc comments on the command-line types are `shoji --help`'s text, so they're
//! written for the terminal: no Markdown.
#![allow(
    clippy::doc_markdown,
    reason = "doc comments on the command line are help text, where backticks would show"
)]

use std::collections::HashMap;
use std::io::Read as _;
use std::path::PathBuf;
use std::str::FromStr;

use clap::{Args, Parser, Subcommand};
use shoji_protocol::{
    CapturePane, Channel, CreateSession, DEFAULT_CHANNEL, GetStats, GridSize, KeyEvent, KillPane,
    KillSession, ListSessions, Modifiers, PaneSpec, ResizePane, SendInput, request, send_input,
};
use tracing::level_filters::LevelFilter;

use crate::error::Error;

/// Drive shoji sessions from the command line.
///
/// Every command talks to the shoji daemon, starting it if it isn't running. With
/// --json, a command prints its result as JSON (the protocol's JSON form) on standard
/// output, and an error as JSON on standard error.
#[derive(Debug, Parser)]
#[command(name = "shoji", version)]
pub struct Cli {
    /// Print the result as JSON.
    #[arg(long, global = true)]
    json: bool,

    /// Which installation's daemon to use: dev or release.
    #[arg(long, global = true, value_name = "CHANNEL", default_value = DEFAULT_CHANNEL)]
    channel: Channel,

    /// The least severe diagnostics to print on standard error: off, error, warn,
    /// info, debug or trace.
    #[arg(long, global = true, value_name = "LEVEL", default_value = "warn")]
    log_level: LevelFilter,

    #[command(subcommand)]
    command: Command,
}

impl Cli {
    /// The least severe diagnostics to print on standard error.
    pub fn log_level(&self) -> LevelFilter {
        self.log_level
    }

    /// Whether to print results as JSON.
    pub(crate) fn json(&self) -> bool {
        self.json
    }

    /// The installation whose daemon to use.
    pub(crate) fn channel(&self) -> Channel {
        self.channel
    }

    /// The requests that carry out the command, in order. The last one's result is
    /// the command's result.
    ///
    /// # Errors
    ///
    /// Fails if something the request needs can't be read: the current directory, or
    /// the text to send from standard input.
    pub(crate) fn requests(&self) -> Result<Vec<request::Body>, Error> {
        let body = match &self.command {
            Command::Ls => request::Body::ListSessions(ListSessions {}),
            Command::NewSession(new_session) => {
                request::Body::CreateSession(new_session.request()?)
            }
            Command::KillSession { session } => request::Body::KillSession(KillSession {
                session_id: *session,
            }),
            Command::KillPane { pane } => request::Body::KillPane(KillPane { pane_id: *pane }),
            Command::ResizePane { pane, size } => request::Body::ResizePane(ResizePane {
                pane_id: *pane,
                size: Some(size.0),
            }),
            Command::Send(send) => return send.requests(),
            Command::Capture { pane, scrollback } => request::Body::CapturePane(CapturePane {
                pane_id: *pane,
                scrollback_lines: scrollback.0,
            }),
            Command::Debug(DebugCommand::Stats) => request::Body::GetStats(GetStats {}),
        };
        Ok(vec![body])
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the sessions and their panes.
    #[command(visible_alias = "list-sessions")]
    Ls,

    /// Start a session with one pane.
    NewSession(NewSession),

    /// End a session, terminating its panes' programs.
    KillSession {
        /// The session's id, as shoji ls shows it.
        session: u64,
    },

    /// End a pane, terminating its program.
    KillPane {
        /// The pane's id, as shoji ls shows it.
        pane: u64,
    },

    /// Change a pane's size.
    ResizePane {
        /// The pane's id, as shoji ls shows it.
        pane: u64,
        /// The new size, as COLUMNSxROWS.
        #[arg(value_name = "COLUMNSxROWS")]
        size: Size,
    },

    /// Type into a pane, as if at its keyboard.
    Send(Send),

    /// Print a pane's text: the screen, and optionally its scrollback.
    ///
    /// Lines come out as a user copying them would get them: wrapped lines joined,
    /// trailing spaces removed. Scrollback is counted in rows, so a wrapped line counts
    /// once for each row it fills.
    Capture {
        /// The pane's id, as shoji ls shows it.
        pane: u64,
        /// How many rows of scrollback above the screen to include, or "all".
        #[arg(long, value_name = "ROWS", default_value = "0")]
        scrollback: Scrollback,
    },

    /// Look inside the daemon, to diagnose it.
    #[command(subcommand)]
    Debug(DebugCommand),
}

#[derive(Debug, Subcommand)]
enum DebugCommand {
    /// Print the daemon's counters: how many bytes each pane's program wrote and was
    /// sent, and how long the daemon took to pass input and output along.
    ///
    /// Input latency runs from input reaching the pane to the program being able to
    /// read it; output latency, from the program's output being read to the screen
    /// update showing it being sent to a client. Latencies are as p50, p99 and the
    /// maximum, rounded up by at most an eighth. A pane counts from when it started, a
    /// client from when it connected.
    Stats,
}

/// What `shoji new-session` takes.
#[derive(Debug, Args)]
struct NewSession {
    /// The session's name. Without one, the daemon picks one.
    #[arg(short = 'n', long)]
    name: Option<String>,

    /// The directory to start in. The default is the current directory.
    #[arg(short = 'c', long, value_name = "DIR")]
    cwd: Option<PathBuf>,

    /// The pane's size, as COLUMNSxROWS. The default is 80x24.
    #[arg(long, value_name = "COLUMNSxROWS")]
    size: Option<Size>,

    /// Set an environment variable for the program. Repeat it for more.
    ///
    /// The program starts with a clean environment: your account's basics (HOME, USER,
    /// SHELL), PATH and locale variables from here, and the variables given with -e.
    #[arg(short = 'e', long = "env", value_name = "NAME=VALUE")]
    environment: Vec<Variable>,

    /// The program to run and its arguments, after --. The default is your login shell.
    #[arg(last = true, value_name = "COMMAND")]
    command: Vec<String>,
}

impl NewSession {
    fn request(&self) -> Result<CreateSession, Error> {
        let here = std::env::current_dir().map_err(Error::CurrentDir)?;
        let working_directory = match &self.cwd {
            Some(dir) => here.join(dir),
            None => here,
        };
        let mut environment: HashMap<String, String> = std::env::vars()
            .filter(|(name, _)| is_forwarded(name))
            .collect();
        environment.extend(
            self.environment
                .iter()
                .map(|variable| (variable.name.clone(), variable.value.clone())),
        );
        Ok(CreateSession {
            name: self.name.clone().unwrap_or_default(),
            pane: Some(PaneSpec {
                command: self.command.clone(),
                working_directory: working_directory.to_string_lossy().into_owned(),
                environment,
            }),
            size: self.size.map(|size| size.0),
        })
    }
}

/// Whether a variable of the CLI's environment goes on to a new pane's program: the
/// ones that find programs and choose their language, never ones that describe this
/// terminal, which would be wrong in the pane's.
fn is_forwarded(name: &str) -> bool {
    name == "PATH" || name == "LANG" || name.starts_with("LC_")
}

/// What `shoji send` takes.
#[derive(Debug, Args)]
struct Send {
    /// The pane's id, as shoji ls shows it.
    pane: u64,

    /// The text to type, exactly as given; follow it with --key Enter to press Return.
    /// Without TEXT or --key, the text is read from standard input.
    text: Option<String>,

    /// Paste the text instead of typing it. A program that asked to know about pastes
    /// (bracketed paste) gets it marked as one, so it doesn't run it line by line.
    #[arg(long)]
    paste: bool,

    /// Press a key after typing the text: a W3C key code such as Enter, Escape, ArrowUp,
    /// Tab or KeyC, after any of the modifiers shift+, ctrl+, option+ and cmd+. Repeat it
    /// for more keys.
    #[arg(long = "key", value_name = "KEY")]
    keys: Vec<KeyPress>,
}

impl Send {
    fn requests(&self) -> Result<Vec<request::Body>, Error> {
        let input = |input| {
            request::Body::SendInput(SendInput {
                pane_id: self.pane,
                input: Some(input),
            })
        };
        let text = match &self.text {
            Some(text) => Some(text.clone()),
            None if self.keys.is_empty() => {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .map_err(Error::Stdin)?;
                Some(text)
            }
            None => None,
        };
        let text = text.map(|text| {
            input(if self.paste {
                send_input::Input::Paste(text)
            } else {
                send_input::Input::Text(text)
            })
        });
        let keys = self
            .keys
            .iter()
            .map(|key| input(send_input::Input::Key(key.0.clone())));
        Ok(text.into_iter().chain(keys).collect())
    }
}

/// A pane size given as COLUMNSxROWS, such as `80x24`.
#[derive(Debug, Clone, Copy)]
struct Size(GridSize);

impl FromStr for Size {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("expected COLUMNSxROWS, such as 80x24, not '{text}'");
        let (columns, rows) = text.split_once('x').ok_or_else(invalid)?;
        let columns: u32 = columns.parse().map_err(|_| invalid())?;
        let rows: u32 = rows.parse().map_err(|_| invalid())?;
        if columns == 0 || rows == 0 {
            return Err("a pane has at least one column and one row".to_owned());
        }
        Ok(Self(GridSize { rows, columns }))
    }
}

/// How much scrollback to capture: a number of rows, or `all`.
#[derive(Debug, Clone, Copy)]
struct Scrollback(u32);

impl FromStr for Scrollback {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text == "all" {
            return Ok(Self(u32::MAX));
        }
        text.parse()
            .map(Self)
            .map_err(|_| format!("expected a number of rows or 'all', not '{text}'"))
    }
}

/// An environment variable given as NAME=VALUE.
#[derive(Debug, Clone)]
struct Variable {
    name: String,
    value: String,
}

impl FromStr for Variable {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once('=') {
            Some((name, value)) if !name.is_empty() => Ok(Self {
                name: name.to_owned(),
                value: value.to_owned(),
            }),
            _ => Err(format!("expected NAME=VALUE, not '{text}'")),
        }
    }
}

/// A key press given as modifiers and a W3C key code, such as `ctrl+KeyC` or `Enter`.
///
/// The daemon checks the key code; this only splits off the modifiers and works out
/// the character the key types on a US keyboard, which the daemon needs to encode
/// combinations such as Ctrl-C.
#[derive(Debug, Clone)]
struct KeyPress(KeyEvent);

impl FromStr for KeyPress {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let code = parts.pop().unwrap_or_default();
        if code.is_empty() {
            return Err(format!(
                "expected a key code such as Enter or ctrl+KeyC, not '{text}'"
            ));
        }
        let mut modifiers = Modifiers::default();
        for modifier in parts {
            let held = match modifier {
                "shift" => &mut modifiers.shift,
                "ctrl" | "control" => &mut modifiers.control,
                "option" | "alt" => &mut modifiers.option,
                "cmd" | "command" => &mut modifiers.command,
                other => {
                    return Err(format!(
                        "unknown modifier '{other}': expected shift, ctrl, option or cmd"
                    ));
                }
            };
            *held = true;
        }
        let unshifted = us_character(code);
        let (text, consumed_modifiers) = match unshifted {
            Some(character) if modifiers == Modifiers::default() => {
                (character.to_string(), Modifiers::default())
            }
            Some(character) if modifiers == shift_only() => {
                (us_shifted(character).to_string(), shift_only())
            }
            _ => (String::new(), Modifiers::default()),
        };
        Ok(Self(KeyEvent {
            code: code.to_owned(),
            modifiers: Some(modifiers),
            consumed_modifiers: Some(consumed_modifiers),
            text,
            unshifted: unshifted.map_or_else(String::new, String::from),
            ..KeyEvent::default()
        }))
    }
}

fn shift_only() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

/// The character a key that types `character` types with shift on a US keyboard.
fn us_shifted(character: char) -> char {
    const SHIFTED_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
    match character.to_digit(10) {
        Some(digit) => SHIFTED_DIGITS[digit as usize],
        None => character.to_ascii_uppercase(),
    }
}

/// The character a key types without modifiers on a US keyboard, for letter, digit and
/// space keys.
fn us_character(code: &str) -> Option<char> {
    let single = |rest: &str| {
        let mut characters = rest.chars();
        characters.next().filter(|_| characters.next().is_none())
    };
    if let Some(letter) = code.strip_prefix("Key").and_then(single) {
        return letter
            .is_ascii_uppercase()
            .then(|| letter.to_ascii_lowercase());
    }
    if let Some(digit) = code.strip_prefix("Digit").and_then(single) {
        return digit.is_ascii_digit().then_some(digit);
    }
    (code == "Space").then_some(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from([&["shoji"], args].concat()).expect("valid arguments")
    }

    fn only_request(args: &[&str]) -> request::Body {
        let mut requests = parse(args).requests().expect("builds the request");
        assert_eq!(requests.len(), 1);
        requests.remove(0)
    }

    #[test]
    fn sizes_are_columns_by_rows() {
        let size: Size = "120x40".parse().expect("valid");
        assert_eq!(
            size.0,
            GridSize {
                rows: 40,
                columns: 120
            }
        );
        assert!("120".parse::<Size>().is_err());
        assert!("0x40".parse::<Size>().is_err());
        assert!("x40".parse::<Size>().is_err());
    }

    #[test]
    fn scrollback_is_a_number_or_all() {
        assert_eq!("25".parse::<Scrollback>().expect("valid").0, 25);
        assert_eq!("all".parse::<Scrollback>().expect("valid").0, u32::MAX);
        assert!("-1".parse::<Scrollback>().is_err());
    }

    #[test]
    fn variables_need_a_name() {
        let variable: Variable = "A=b=c".parse().expect("valid");
        assert_eq!(
            (variable.name.as_str(), variable.value.as_str()),
            ("A", "b=c")
        );
        assert!("=x".parse::<Variable>().is_err());
        assert!("NAME".parse::<Variable>().is_err());
    }

    #[test]
    fn a_control_key_carries_its_unshifted_character() {
        let KeyPress(event) = "ctrl+KeyC".parse().expect("valid");
        assert_eq!(event.code, "KeyC");
        assert_eq!(event.unshifted, "c");
        assert_eq!(event.text, "");
        assert!(event.modifiers.expect("set").control);
    }

    #[test]
    fn a_plain_key_types_its_character() {
        let KeyPress(event) = "KeyA".parse().expect("valid");
        assert_eq!(event.text, "a");
        let KeyPress(event) = "shift+KeyA".parse().expect("valid");
        assert_eq!(event.text, "A");
        let KeyPress(event) = "Enter".parse().expect("valid");
        assert_eq!((event.text.as_str(), event.unshifted.as_str()), ("", ""));
    }

    #[test]
    fn shift_types_the_shifted_character_and_says_it_was_used() {
        let KeyPress(event) = "shift+Digit1".parse().expect("valid");
        assert_eq!((event.text.as_str(), event.unshifted.as_str()), ("!", "1"));
        let used = event.consumed_modifiers.expect("set");
        assert!(used.shift, "shift went into the text");
        let KeyPress(event) = "shift+KeyA".parse().expect("valid");
        assert_eq!(event.text, "A");
        assert!(event.consumed_modifiers.expect("set").shift);
        let KeyPress(event) = "KeyA".parse().expect("valid");
        assert!(!event.consumed_modifiers.unwrap_or_default().shift);
    }

    #[test]
    fn unknown_modifiers_and_empty_keys_are_refused() {
        assert!("hyper+KeyA".parse::<KeyPress>().is_err());
        assert!("ctrl+".parse::<KeyPress>().is_err());
    }

    #[test]
    fn new_session_starts_in_the_current_directory() {
        let request::Body::CreateSession(create) = only_request(&["new-session"]) else {
            panic!("expected CreateSession");
        };
        let here = std::env::current_dir().expect("a current directory");
        let pane = create.pane.expect("set");
        assert_eq!(pane.working_directory, here.to_string_lossy());
        assert!(pane.command.is_empty(), "the default is the login shell");
        assert_eq!(create.size, None);
    }

    #[test]
    fn new_session_takes_a_command_after_the_separator() {
        let request::Body::CreateSession(create) = only_request(&[
            "new-session",
            "-n",
            "work",
            "-e",
            "MODE=test",
            "--size",
            "100x30",
            "--",
            "make",
            "-j8",
        ]) else {
            panic!("expected CreateSession");
        };
        assert_eq!(create.name, "work");
        let pane = create.pane.expect("set");
        assert_eq!(pane.command, ["make", "-j8"]);
        assert_eq!(
            pane.environment.get("MODE").map(String::as_str),
            Some("test")
        );
        assert_eq!(
            create.size,
            Some(GridSize {
                rows: 30,
                columns: 100
            })
        );
    }

    #[test]
    fn only_path_and_locale_variables_are_forwarded() {
        assert!(is_forwarded("PATH"));
        assert!(is_forwarded("LANG"));
        assert!(is_forwarded("LC_ALL"));
        assert!(!is_forwarded("TERM_PROGRAM"));
        assert!(!is_forwarded("SECRET_TOKEN"));
    }

    #[test]
    fn send_presses_each_key_in_order() {
        let requests = parse(&["send", "3", "--key", "ctrl+KeyC", "--key", "Enter"])
            .requests()
            .expect("builds the requests");
        let codes: Vec<_> = requests
            .into_iter()
            .map(|body| match body {
                request::Body::SendInput(SendInput {
                    pane_id: 3,
                    input: Some(send_input::Input::Key(key)),
                }) => key.code,
                other => panic!("expected a key for pane 3, got {other:?}"),
            })
            .collect();
        assert_eq!(codes, ["KeyC", "Enter"]);
    }

    #[test]
    fn send_pastes_on_request() {
        let body = only_request(&["send", "3", "--paste", "echo hi\n"]);
        assert!(matches!(
            body,
            request::Body::SendInput(SendInput {
                input: Some(send_input::Input::Paste(ref text)),
                ..
            }) if text == "echo hi\n"
        ));
    }

    #[test]
    fn text_is_typed_before_the_keys() {
        let requests = parse(&["send", "3", "make", "--key", "Enter"])
            .requests()
            .expect("builds the requests");
        assert!(matches!(
            &requests[..],
            [
                request::Body::SendInput(SendInput {
                    input: Some(send_input::Input::Text(text)),
                    ..
                }),
                request::Body::SendInput(SendInput {
                    input: Some(send_input::Input::Key(key)),
                    ..
                }),
            ] if text == "make" && key.code == "Enter"
        ));
    }
}
