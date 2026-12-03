//! The environment variables rollout reads, looked up by their exact name: the process's, and then
//! `.env`'s.
//!
//! The lookup that [`crate::run`] is given must answer for the name it is asked, case included:
//! `${Map}` in an `$include` is not `${MAP}`. `std::env::var` does not, on Windows, where the
//! system ignores the case of a variable's name, so a project would read one variable there and
//! none on Linux or macOS. The binary passes [`DotEnv::variable`] instead, which looks the name up
//! exactly in the process's environment ([`process_variable`]) and then exactly in `.env`.
//!
//! `.env` is read into a map of its own ([`DotEnv`]) and never into the process's environment.
//! `dotenvy::dotenv()` sets a name from `.env` only if `std::env::var` does not find it, and on
//! Windows that check ignores case: a stale `rollout_api_key` in the shell then kept
//! `ROLLOUT_API_KEY` out of the environment, and the exact lookup found neither.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The value of the variable called exactly `name` among `variables`: `None` when there is none, or
/// when its value is not text.
pub fn exact_variable(
    variables: impl IntoIterator<Item = (OsString, OsString)>,
    name: &str,
) -> Option<String> {
    variables
        .into_iter()
        .find(|(known, _)| known == name)
        .and_then(|(_, value)| value.into_string().ok())
}

/// The value of this process's variable called exactly `name`, on every system.
pub fn process_variable(name: &str) -> Option<String> {
    exact_variable(std::env::vars_os(), name)
}

/// The variables a `.env` file sets, each by its exact name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DotEnv {
    variables: BTreeMap<String, String>,
}

impl DotEnv {
    /// The `.env` found from the folder the command runs in, or from the nearest folder above it
    /// that has one: where `dotenvy::dotenv()` looked. Nothing when there is none, or it cannot be
    /// read, and no word about it: a project need not have one.
    pub fn read() -> Self {
        std::env::current_dir().map_or_else(|_| Self::default(), |dir| Self::read_from(&dir))
    }

    /// The `.env` found from `start`, as [`DotEnv::read`] finds it from the current folder.
    pub fn read_from(start: &Path) -> Self {
        find_dot_env(start)
            .and_then(|path| std::fs::read(path).ok())
            .map_or_else(Self::default, |bytes| Self::parse(&bytes))
    }

    /// The variables the text of a `.env` file sets, read with dotenvy's own reader and kept in a map
    /// of their own. As `dotenvy::dotenv()` did, the first declaration of a name is the one that
    /// counts, and a line that cannot be read ends the reading: what came before it is kept, and
    /// nothing after it. A byte order mark at the start of the file is not part of the first name.
    pub fn parse(bytes: &[u8]) -> Self {
        // `dotenvy` removes the mark itself only when it sets the environment, which this does not.
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        let mut variables = BTreeMap::new();
        for item in dotenvy::from_read_iter(bytes) {
            let Ok((name, value)) = item else {
                break;
            };
            variables.entry(name).or_insert(value);
        }
        Self { variables }
    }

    /// The value `.env` gives the variable called exactly `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.variables.get(name).map(String::as_str)
    }

    /// What rollout reads for `name`: the process's variable of that exact name, or else `.env`'s of
    /// that exact name. A variable set in the shell wins over `.env` by exact name on every system,
    /// for the credentials and for an include's variables alike.
    pub fn variable(&self, name: &str) -> Option<String> {
        self.variable_over(std::env::vars_os(), name)
    }

    /// As [`DotEnv::variable`], over these variables as the process's. A variable the process has
    /// is its own even when it is empty, as it was; one whose value is not text is no value, and
    /// `.env` is then looked in.
    pub fn variable_over(
        &self,
        process: impl IntoIterator<Item = (OsString, OsString)>,
        name: &str,
    ) -> Option<String> {
        exact_variable(process, name).or_else(|| self.get(name).map(str::to_owned))
    }
}

/// The `.env` that is found from `start`: in `start` or the nearest folder above it that has a file
/// of that name. A folder that is called `.env` is not one.
pub fn find_dot_env(start: &Path) -> Option<PathBuf> {
    find_in(start.ancestors())
}

/// The first `.env` among these folders, in order, as `dotenvy` finds one: a file of that name
/// (not a folder), and a folder that is not there is passed over. Any other error ends the search.
fn find_in<'a>(folders: impl Iterator<Item = &'a Path>) -> Option<PathBuf> {
    for folder in folders {
        let candidate = folder.join(".env");
        match std::fs::metadata(&candidate) {
            Ok(metadata) if metadata.is_file() => return Some(candidate),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn a_variable_is_found_by_its_exact_name_and_by_no_other_case() {
        let variables = set(&[("MAP", "forest"), ("Season", "winter")]);
        assert_eq!(
            exact_variable(variables.clone(), "MAP"),
            Some("forest".to_owned())
        );
        assert_eq!(exact_variable(variables.clone(), "Map"), None);
        assert_eq!(exact_variable(variables.clone(), "map"), None);
        assert_eq!(
            exact_variable(variables.clone(), "Season"),
            Some("winter".to_owned())
        );
        assert_eq!(exact_variable(variables.clone(), "SEASON"), None);
        assert_eq!(exact_variable(variables, "MISSING"), None);
    }

    /// A value that is not text, which `std::env::var` reports as an error and a lookup as nothing.
    #[cfg(any(windows, unix))]
    fn not_text() -> OsString {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0x61, 0xD800])
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![0x61, 0xFF])
        }
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn a_value_that_is_not_text_is_no_value() {
        let variables = vec![
            (OsString::from("BAD"), not_text()),
            (OsString::from("GOOD"), OsString::from("x")),
        ];
        assert_eq!(exact_variable(variables.clone(), "BAD"), None);
        assert_eq!(exact_variable(variables, "GOOD"), Some("x".to_owned()));
    }

    #[test]
    fn two_variables_that_differ_only_in_case_are_two_variables() {
        let variables = set(&[("Map", "desert"), ("MAP", "forest")]);
        assert_eq!(
            exact_variable(variables.clone(), "MAP"),
            Some("forest".to_owned())
        );
        assert_eq!(exact_variable(variables, "Map"), Some("desert".to_owned()));
    }

    /// What the binary reads `${NAME}` from. On Windows the system itself ignores the case of a
    /// name, so `${Map}` would read `MAP`: this is the test that says it does not.
    #[test]
    fn the_process_environment_is_looked_up_by_exact_name_on_every_system() {
        // Any variable of this process with a letter in its name will do.
        let (name, value) = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .find(|(name, _)| name.chars().any(|c| c.is_ascii_alphabetic()))
            .expect("a process has a variable with a letter in its name");
        // Neither assertion prints a value: it is whatever the machine's environment holds.
        assert!(
            process_variable(&name).is_some_and(|found| found == value),
            "`{name}` is not found by its own name"
        );
        let swapped: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c.to_ascii_uppercase()
                }
            })
            .collect();
        if std::env::vars_os().any(|(known, _)| known == swapped.as_str()) {
            // Another variable really is called that.
            return;
        }
        assert!(
            process_variable(&swapped).is_none(),
            "`{swapped}` was found, and is not `{name}`"
        );
    }

    // ----------------------------------------------------------------------------- .env

    #[test]
    fn dot_env_is_read_into_a_map_of_its_own_and_never_into_the_process_environment() {
        let dot_env = DotEnv::parse(b"ROLLOUT_TEST_R21_MAP_ONLY=one\nOTHER_R21=two\n");
        assert_eq!(dot_env.get("ROLLOUT_TEST_R21_MAP_ONLY"), Some("one"));
        assert_eq!(dot_env.get("OTHER_R21"), Some("two"));
        // By exact name, and a name it does not set is not there.
        assert_eq!(dot_env.get("rollout_test_r21_map_only"), None);
        assert_eq!(dot_env.get("MISSING_R21"), None);
        // The process's environment is not touched: the name is nowhere in it, however asked.
        assert!(std::env::var_os("ROLLOUT_TEST_R21_MAP_ONLY").is_none());
        assert_eq!(process_variable("ROLLOUT_TEST_R21_MAP_ONLY"), None);
        assert!(std::env::var_os("OTHER_R21").is_none());
    }

    #[test]
    fn dot_env_is_read_as_dotenvy_reads_it_with_the_first_declaration_of_a_name_winning() {
        let dot_env = DotEnv::parse(
            b"# a comment\n\nFIRST=1\nexport EXPORTED=2\nQUOTED=\"a b\"\nSINGLE='c d'\nEMPTY=\nFIRST=9\nSPACED = 3\n",
        );
        assert_eq!(dot_env.get("FIRST"), Some("1"));
        assert_eq!(dot_env.get("EXPORTED"), Some("2"));
        assert_eq!(dot_env.get("QUOTED"), Some("a b"));
        assert_eq!(dot_env.get("SINGLE"), Some("c d"));
        // A name set to nothing is set, to nothing.
        assert_eq!(dot_env.get("EMPTY"), Some(""));
        assert_eq!(dot_env.get("SPACED"), Some("3"));
        // Two names that differ only in case are two names.
        let dot_env = DotEnv::parse(b"Map=desert\nMAP=forest\n");
        assert_eq!(dot_env.get("Map"), Some("desert"));
        assert_eq!(dot_env.get("MAP"), Some("forest"));
    }

    #[test]
    fn dot_env_with_a_byte_order_mark_is_read_as_one_without() {
        // What an editor that writes UTF-8 with a mark makes: the first name must not carry it.
        let dot_env = DotEnv::parse(b"\xEF\xBB\xBFROLLOUT_API_KEY=abc\nSEASON=winter\n");
        assert_eq!(dot_env.get("ROLLOUT_API_KEY"), Some("abc"));
        assert_eq!(dot_env.get("SEASON"), Some("winter"));
    }

    #[test]
    fn dot_env_that_has_a_line_that_cannot_be_read_keeps_what_came_before_it() {
        // `dotenvy::dotenv()` set the variables before such a line and none after it; so does this.
        let dot_env = DotEnv::parse(b"BEFORE=1\nthis is not a variable\nAFTER=2\n");
        assert_eq!(dot_env.get("BEFORE"), Some("1"));
        assert_eq!(dot_env.get("AFTER"), None);
        // Nothing to read, or not text, is nothing.
        assert_eq!(DotEnv::parse(b""), DotEnv::default());
        assert_eq!(DotEnv::parse(b"\xFF\xFE\x00").get("ANY"), None);
    }

    #[test]
    fn a_name_is_looked_up_exactly_in_the_process_and_then_exactly_in_dot_env() {
        let dot_env =
            DotEnv::parse(b"ROLLOUT_API_KEY=from-dot-env\nSEASON=winter\nONLY_DOT_ENV=x\n");
        // A variable set in the shell wins over `.env`, by the name it is asked for.
        let process = set(&[("SEASON", "summer"), ("ROLLOUT_API_KEY", "from-the-shell")]);
        assert_eq!(
            dot_env.variable_over(process.clone(), "SEASON"),
            Some("summer".to_owned())
        );
        assert_eq!(
            dot_env.variable_over(process.clone(), "ROLLOUT_API_KEY"),
            Some("from-the-shell".to_owned())
        );
        // A name only `.env` has is `.env`'s, and a name neither has is nothing.
        assert_eq!(
            dot_env.variable_over(process.clone(), "ONLY_DOT_ENV"),
            Some("x".to_owned())
        );
        assert_eq!(dot_env.variable_over(process, "MISSING"), None);
        // A variable the shell has is the shell's even when it is empty: it is set, as it was.
        let empty = set(&[("SEASON", "")]);
        assert_eq!(dot_env.variable_over(empty, "SEASON"), Some(String::new()));
    }

    /// The eighteenth reading's fifth case. On Windows `std::env::var` ignores the case of a name,
    /// so with a stale `rollout_api_key` in the shell `dotenvy::dotenv()` did not set `.env`'s
    /// `ROLLOUT_API_KEY`, and the exact lookup found neither: the credential and an include's
    /// variable were lost on Windows alone. The shell's variable is another name; `.env`'s is read.
    #[test]
    fn a_variable_of_the_shell_in_another_case_is_another_name_and_does_not_hide_dot_env() {
        let dot_env = DotEnv::parse(b"ROLLOUT_API_KEY=from-dot-env\nSEASON=winter\n");
        let stale = set(&[("rollout_api_key", "stale"), ("Season", "summer")]);
        assert_eq!(
            dot_env.variable_over(stale.clone(), "ROLLOUT_API_KEY"),
            Some("from-dot-env".to_owned())
        );
        assert_eq!(
            dot_env.variable_over(stale.clone(), "SEASON"),
            Some("winter".to_owned())
        );
        // The shell's own names are still its own, found by the name they have, and by no other.
        assert_eq!(
            dot_env.variable_over(stale.clone(), "rollout_api_key"),
            Some("stale".to_owned())
        );
        assert_eq!(
            dot_env.variable_over(stale.clone(), "Season"),
            Some("summer".to_owned())
        );
        assert_eq!(dot_env.variable_over(stale, "season"), None);
        // The credentials are read through the same lookup.
        let credentials = rollout_client::Credentials::from_lookup(|name| {
            dot_env.variable_over(set(&[("rollout_api_key", "stale")]), name)
        });
        assert!(credentials.api_key.is_some());
        assert!(credentials.cookie.is_none());
        let without = DotEnv::default();
        let credentials = rollout_client::Credentials::from_lookup(|name| {
            without.variable_over(set(&[("rollout_api_key", "stale")]), name)
        });
        assert!(credentials.api_key.is_none());
    }

    /// A value the shell has that is not text is not a value, as `std::env::var` said, and `.env`
    /// is then read, as `dotenvy::dotenv()` did.
    #[cfg(any(windows, unix))]
    #[test]
    fn a_value_of_the_shell_that_is_not_text_does_not_hide_dot_env() {
        let dot_env = DotEnv::parse(b"BAD=from-dot-env\n");
        let process = vec![(OsString::from("BAD"), not_text())];
        assert_eq!(
            dot_env.variable_over(process, "BAD"),
            Some("from-dot-env".to_owned())
        );
    }

    #[test]
    fn the_variable_of_the_process_is_found_through_the_lookup_the_binary_uses() {
        // `variable` reads this process's own environment: a variable whose name `.env` could
        // also set (letters, digits and underscores, not starting with a digit).
        let (name, value) = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .find(|(name, _)| {
                name.chars().any(|c| c.is_ascii_alphabetic())
                    && !name.starts_with(|c: char| c.is_ascii_digit())
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .expect("a process has a variable whose name `.env` could set");
        // `.env` has the name too, with another value: the process wins. (Neither is printed.)
        let dot_env = DotEnv::parse(format!("{name}=from-dot-env-not-the-process\n").as_bytes());
        assert!(
            dot_env.variable(&name).is_some_and(|found| found == value),
            "`{name}` is not the process's"
        );
        // A name only `.env` has comes from `.env`.
        let dot_env = DotEnv::parse(b"ROLLOUT_TEST_R21_ONLY_IN_DOT_ENV=yes\n");
        assert_eq!(
            dot_env.variable("ROLLOUT_TEST_R21_ONLY_IN_DOT_ENV"),
            Some("yes".to_owned())
        );
    }

    // ----------------------------------------------------------------- where `.env` is found

    /// A folder under the system's temporary folder, removed on drop. Nothing here looks above it
    /// but through `find_in`, with the folders it is given: no test reads a `.env` it did not make.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "rollout-variables-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dot_env_is_found_in_the_folder_or_the_nearest_one_above_it_that_has_one() {
        let dir = Scratch::new("found");
        let inner = dir.0.join("a").join("b");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(dir.0.join(".env"), "SEASON=outer\n").unwrap();
        // Nothing nearer: the one above is found, from any depth.
        assert_eq!(find_dot_env(&inner), Some(dir.0.join(".env")));
        assert_eq!(find_dot_env(&dir.0), Some(dir.0.join(".env")));
        // One nearer wins.
        std::fs::write(dir.0.join("a").join(".env"), "SEASON=nearer\n").unwrap();
        assert_eq!(find_dot_env(&inner), Some(dir.0.join("a").join(".env")));
        assert_eq!(
            DotEnv::read_from(&inner).get("SEASON"),
            Some("nearer"),
            "the nearest file is the one read"
        );
        assert_eq!(DotEnv::read_from(&dir.0).get("SEASON"), Some("outer"));
    }

    #[test]
    fn a_folder_called_dot_env_is_not_a_dot_env_and_the_search_goes_on() {
        let dir = Scratch::new("folder");
        let inner = dir.0.join("a");
        std::fs::create_dir_all(inner.join(".env")).unwrap();
        std::fs::write(dir.0.join(".env"), "SEASON=outer\n").unwrap();
        assert_eq!(find_dot_env(&inner), Some(dir.0.join(".env")));
    }

    #[test]
    fn no_dot_env_among_the_folders_is_nothing_and_not_an_error() {
        let dir = Scratch::new("none");
        let inner = dir.0.join("a");
        std::fs::create_dir_all(&inner).unwrap();
        // Only the folders this test made are looked in: `inner` and `dir`.
        assert_eq!(find_in(inner.ancestors().take(2)), None);
        assert_eq!(find_in(std::iter::empty()), None);
        // A `.env` that is found is read.
        std::fs::write(dir.0.join(".env"), "SEASON=outer\n").unwrap();
        assert_eq!(find_in(inner.ancestors().take(2)), Some(dir.0.join(".env")));
    }
}
