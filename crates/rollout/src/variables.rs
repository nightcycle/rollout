//! The process's environment variables, looked up by their exact name.
//!
//! The lookup that [`crate::run`] is given must answer for the name it is asked, case included:
//! `${Map}` in an `$include` is not `${MAP}`. `std::env::var` does not, on Windows, where the
//! system ignores the case of a variable's name, so a project would read one variable there and
//! none on Linux or macOS. The binary passes [`process_variable`] instead.

use std::ffi::OsString;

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
}
