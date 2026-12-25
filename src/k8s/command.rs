use std::fmt;

// --- START FEATURE: shell-command ---
// A command for the `$` line, which people paste into a shell: a CSR may be called `a; rm b`.
// Its text is either fixed in the source or quoted by `word`; never add a way in from a `String`.
#[derive(Clone, Debug, Default, Eq)]
pub struct ShellCommand(String);

impl ShellCommand {
    pub fn then(mut self, fixed: &'static str) -> Self {
        self.0.push_str(fixed);
        self
    }

    pub fn word(mut self, text: &str) -> Self {
        self.0.push(' ');
        self.0.push_str(&shell_word(text));
        self
    }

    pub fn join(mut self, flags: &Self) -> Self {
        self.0.push_str(&flags.0);
        self
    }

    pub fn namespace(self, namespace: Option<&str>) -> Self {
        match namespace {
            Some(ns) => self.then(" -n").word(ns),
            None => self,
        }
    }
}

impl From<&'static str> for ShellCommand {
    fn from(fixed: &'static str) -> Self {
        Self::default().then(fixed)
    }
}

impl AsRef<str> for ShellCommand {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ShellCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<T: AsRef<str> + ?Sized> PartialEq<T> for ShellCommand {
    fn eq(&self, other: &T) -> bool {
        self.0 == other.as_ref()
    }
}

// zsh expands a leading `=` and fish `%self`, so both are quoted.
// Backslashes stay outside the single quotes: fish reads `\'` and `\\` inside them as escapes.
fn shell_word(name: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.:/@%+=".contains(c);
    if !name.is_empty() && !name.starts_with(['=', '%']) && name.chars().all(plain) {
        return name.to_owned();
    }
    let quoted: String = name
        .chars()
        .map(|c| match c {
            '\'' => r"'\''".into(),
            '\\' => r"'\\'".into(),
            _ => c.to_string(),
        })
        .collect();
    format!("'{quoted}'")
}

// `kubectl <verb> <kind>` with names and flags, each flag with a leading space. Without `--`
// kubectl reads a name like `--server=x` as an option, and after it nothing is one.
pub fn named_command<S: AsRef<str>>(
    base: impl Into<ShellCommand>,
    names: &[S],
    flags: ShellCommand,
) -> ShellCommand {
    let named = |c: ShellCommand| names.iter().fold(c, |c, n| c.word(n.as_ref()));
    if names.iter().any(|n| n.as_ref().starts_with('-')) {
        named(base.into().join(&flags).then(" --"))
    } else {
        named(base.into()).join(&flags)
    }
}

// `base` through grep for the `/` filter, which is plain text: `-F` when grep would read a pattern.
pub fn filtered_command(base: ShellCommand, filter: &str) -> ShellCommand {
    if filter.is_empty() {
        return base;
    }
    let fixed = if filter.contains(['.', '*', '[', ']', '^', '$', '\\']) {
        "F"
    } else {
        ""
    };
    let end = if filter.starts_with('-') { " --" } else { "" };
    base.then(" | grep -i").then(fixed).then(end).word(filter)
}
// --- END FEATURE: shell-command ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_that_is_not_fixed_text_is_quoted() {
        let flags = ShellCommand::default()
            .namespace(Some("a; rm b"))
            .then(" -c")
            .word("$(c)");
        assert_eq!(
            named_command("kubectl logs", &["web"], flags.clone()),
            "kubectl logs web -n 'a; rm b' -c '$(c)'"
        );
        assert_eq!(
            named_command("kubectl logs", &["-f"], flags),
            "kubectl logs -n 'a; rm b' -c '$(c)' -- -f"
        );
        assert_eq!(ShellCommand::from("kubectl").namespace(None), "kubectl");
    }

    #[test]
    fn a_word_that_fish_expands_is_quoted() {
        let word = |w| ShellCommand::from("grep").word(w);
        assert_eq!(word("%self"), "grep '%self'");
        assert_eq!(word("50%"), "grep 50%");
    }
}
