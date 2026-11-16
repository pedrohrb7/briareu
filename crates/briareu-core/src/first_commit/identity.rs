//! The identity of the first commit (rule 70): the defaults the preview offers and the checks
//! the typed values pass. The values reach git only through the commit's environment; they are
//! never stored or logged.

/// The defaults shown in the preview. A part nobody configured is `None`: git's guessed
/// `user@host` is never used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct IdentityDefaults {
    pub(crate) name: Option<String>,
    pub(crate) email: Option<String>,
}

/// The raw values the defaults come from, each `None` when not set.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sources {
    pub(crate) env_name: Option<String>,
    pub(crate) author_name: Option<String>,
    pub(crate) user_name: Option<String>,
    pub(crate) env_email: Option<String>,
    pub(crate) author_email: Option<String>,
    pub(crate) user_email: Option<String>,
    /// The `EMAIL` environment variable, last.
    pub(crate) email_variable: Option<String>,
}

/// The first set value of each part, in order: the environment over `author.*` over `user.*`,
/// `EMAIL` last for the email. Blank values count as not set.
pub(crate) fn defaults(sources: Sources) -> IdentityDefaults {
    IdentityDefaults {
        name: first_set([sources.env_name, sources.author_name, sources.user_name]),
        email: first_set([
            sources.env_email,
            sources.author_email,
            sources.user_email,
            sources.email_variable,
        ]),
    }
}

fn first_set<const N: usize>(values: [Option<String>; N]) -> Option<String> {
    values
        .into_iter()
        .flatten()
        .map(|value| value.trim().to_owned())
        .find(|value| !value.is_empty())
}

/// Which field a check failed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Email,
}

/// What is wrong with a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    Empty,
    /// A control character, line breaks included.
    ControlCharacter,
    /// `<` or `>`, which git's identity format cannot carry.
    AngleBracket,
    /// A space or other white space in the email.
    Whitespace,
}

/// One failed check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FieldError {
    pub(crate) field: Field,
    pub(crate) problem: Problem,
}

/// Checks the typed identity. Returns the trimmed values git gets, or every error found.
pub(crate) fn check(name: &str, email: &str) -> Result<(String, String), Vec<FieldError>> {
    let mut errors = Vec::new();
    let name = name.trim();
    let email = email.trim();
    if let Some(problem) = problem_of(name, false) {
        errors.push(FieldError {
            field: Field::Name,
            problem,
        });
    }
    if let Some(problem) = problem_of(email, true) {
        errors.push(FieldError {
            field: Field::Email,
            problem,
        });
    }
    if errors.is_empty() {
        Ok((name.to_owned(), email.to_owned()))
    } else {
        Err(errors)
    }
}

fn problem_of(value: &str, no_white_space: bool) -> Option<Problem> {
    if value.is_empty() {
        return Some(Problem::Empty);
    }
    if value.chars().any(char::is_control) {
        return Some(Problem::ControlCharacter);
    }
    if value.contains(['<', '>']) {
        return Some(Problem::AngleBracket);
    }
    if no_white_space && value.chars().any(char::is_whitespace) {
        return Some(Problem::Whitespace);
    }
    None
}
