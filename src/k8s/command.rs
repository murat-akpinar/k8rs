use std::fmt;
use std::ops::Range;

// --- START FEATURE: shell-command ---
// A command for the `$` line, which people paste into a shell: a CSR may be called `a; rm b`.
// Its text is either fixed in the source or quoted by `word`; never add a way in from a `String`.
#[derive(Clone, Debug, Default, Eq)]
pub struct ShellCommand {
    text: String,
    // Where each `kubectl` of the fixed text ends. The finished text is never searched for them: a
    // name or a filter may hold the word too.
    programs: Vec<usize>,
    // Where each part of `word` stands: a name that others chose.
    names: Vec<Range<usize>>,
}

const PROGRAM: &str = "kubectl";

impl ShellCommand {
    pub fn then(mut self, fixed: &'static str) -> Self {
        let start = self.text.len();
        let ends = fixed.match_indices(PROGRAM).filter_map(|(at, found)| {
            let end = at + found.len();
            let alone = (at == 0 || fixed[..at].ends_with(' '))
                && (end == fixed.len() || fixed[end..].starts_with(' '));
            alone.then_some(start + end)
        });
        self.programs.extend(ends);
        self.text.push_str(fixed);
        self
    }

    pub fn word(mut self, text: &str) -> Self {
        self.text.push(' ');
        let start = self.text.len();
        self.text.push_str(&shell_word(text));
        self.names.push(start..self.text.len());
        self
    }

    pub fn join(mut self, flags: &Self) -> Self {
        let start = self.text.len();
        self.programs
            .extend(flags.programs.iter().map(|end| start + end));
        let names = flags.names.iter();
        self.names
            .extend(names.map(|at| start + at.start..start + at.end));
        self.text.push_str(&flags.text);
        self
    }

    // The flags that name the cluster, after every `kubectl` of the command. Not at its end, which
    // may belong to another program (`--`, `|`, `&&`).
    pub fn to_cluster(&self, flags: &Self) -> Self {
        let mut aimed = Self::default();
        let mut from = 0;
        for &end in &self.programs {
            aimed = aimed.join(&self.part(from..end)).join(flags);
            from = end;
        }
        aimed.join(&self.part(from..self.text.len()))
    }

    // Only the names and programs that lie in it; a program ends a part, so none is split.
    fn part(&self, range: Range<usize>) -> Self {
        let from = range.start;
        let inside = |at: &&Range<usize>| range.contains(&at.start);
        let names = self.names.iter().filter(inside);
        let ends = self.programs.iter();
        Self {
            text: self.text[range.clone()].to_owned(),
            programs: ends
                .filter(|&&end| from < end && end <= range.end)
                .map(|end| end - from)
                .collect(),
            names: names.map(|at| at.start - from..at.end - from).collect(),
        }
    }

    // Each fixed word with the names that follow it: a row on the screen may start with any of these.
    pub fn units(&self) -> Vec<(&str, Vec<&str>)> {
        let mut units: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut from = 0;
        for at in &self.names {
            let fixed = self.text[from..at.start].split_whitespace();
            units.extend(fixed.map(|word| (word, Vec::new())));
            if let Some((_, names)) = units.last_mut() {
                names.push(&self.text[at.clone()]);
            }
            from = at.end;
        }
        let fixed = self.text[from..].split_whitespace();
        units.extend(fixed.map(|word| (word, Vec::new())));
        units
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
        &self.text
    }
}

impl fmt::Display for ShellCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl<T: AsRef<str> + ?Sized> PartialEq<T> for ShellCommand {
    fn eq(&self, other: &T) -> bool {
        self.text == other.as_ref()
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
    fn the_flags_of_the_cluster_follow_every_kubectl_that_is_a_command() {
        let flags = ShellCommand::from(" --context").word("dev");
        let aimed = |c: ShellCommand| c.to_cluster(&flags).to_string();
        assert_eq!(aimed("kubectl".into()), "kubectl --context dev");
        assert_eq!(
            aimed("kubectl version && kubectl get nodes".into()),
            "kubectl --context dev version && kubectl --context dev get nodes"
        );
        assert_eq!(
            aimed(ShellCommand::from("kubectl get pod").word("kubectl")),
            "kubectl --context dev get pod kubectl"
        );
        let list = filtered_command("kubectl get pods".into(), "x kubectl $(y)");
        assert_eq!(
            aimed(list),
            "kubectl --context dev get pods | grep -iF 'x kubectl $(y)'"
        );
        let joined = ShellCommand::from("a")
            .word("ş")
            .join(&"; kubectl get ns".into());
        assert_eq!(aimed(joined), "a 'ş'; kubectl --context dev get ns");
        assert_eq!(
            aimed(" kubectl.kubernetes.io/x my-kubectl".into()),
            " kubectl.kubernetes.io/x my-kubectl"
        );
        let plain = ShellCommand::from("kubectl get ns");
        assert_eq!(plain.to_cluster(&ShellCommand::default()), plain);
        let twice = ShellCommand::from("kubectl get ns")
            .to_cluster(&" -a".into())
            .to_cluster(&" -b".into());
        assert_eq!(twice, "kubectl -b -a get ns");
    }

    #[test]
    fn a_word_that_fish_expands_is_quoted() {
        let word = |w| ShellCommand::from("grep").word(w);
        assert_eq!(word("%self"), "grep '%self'");
        assert_eq!(word("50%"), "grep 50%");
    }
}
