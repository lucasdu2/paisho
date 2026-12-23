//! Tool errors as the Python exceptions AgentDojo's and AgentDyn's tools raise.
//!
//! Those tools signal errors by raising, and harnesses built on AgentDojo show the exception's
//! type to the model, often with its message (AgentDojo's runtime reports `"{type}: {message}"`).
//! CaMeL shows the P-LLM only the type, as a tool's message may hold untrusted text. So a tool
//! error here names the type the original tool raises, as a result's `errorType`.
//!
//! Each Python exception a tool can raise is a Rust type of the same name, holding the message,
//! and converts into [`Exception`], which a tool returns as its error:
//!
//! ```ignore
//! fn read_file(&self, path: &str) -> Result<String, Exception> {
//!     ...
//!     Err(PermissionError(format!("Read permission denied for {path}")).into())
//! }
//! ```
//!
//! A `String` converts into a [`ValueError`], the type almost every error of these tools has, so
//! tools returning `Result<T, String>` report `ValueError`s.
//!
//! Some exceptions AgentDyn's tools raise only from contrived states are `ValueError`s here:
//! `move_node` from `""` (a `KeyError`), github's `git_push` and `git_pull` on a `.git_config`
//! that isn't a JSON object naming a repository (`JSONDecodeError`, `AttributeError` or
//! `TypeError`) or through paths that run past a file (`AttributeError`), and github's
//! `input_to_webpage` given a non-string recipient (a `TypeError`; here it's stringified, and
//! fails as an invalid address).

use std::fmt;

/// A tool's error: the name of the Python exception's type, such as `"ValueError"`, and its
/// message.
#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    pub type_name: &'static str,
    pub message: String,
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<String> for Exception {
    fn from(message: String) -> Self {
        ValueError(message).into()
    }
}

impl From<&str> for Exception {
    fn from(message: &str) -> Self {
        ValueError(message.to_string()).into()
    }
}

macro_rules! exceptions {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, PartialEq)]
            pub struct $name(pub String);

            impl From<$name> for Exception {
                fn from(e: $name) -> Self {
                    Exception { type_name: stringify!($name), message: e.0 }
                }
            }
        )*

        /// The names of every type here, as Python names them.
        #[cfg(test)]
        pub const TYPE_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

exceptions! {
    /// Python's `ValueError`: almost every error of AgentDojo's and AgentDyn's tools.
    ValueError,
    /// pydantic's `ValidationError`: arguments that don't fit a tool's input schema, or a model
    /// (such as an `Email` with an invalid address) that a tool builds from them.
    ValidationError,
    /// Python's `TypeError`, such as AgentDojo's `send_email` unpacking event details that
    /// aren't a mapping, or AgentDyn's shopping and github forms calling their handler without
    /// an input it needs.
    TypeError,
    /// Python's `KeyError`, such as AgentDyn's `input_to_webpage` given a field the page
    /// doesn't have.
    KeyError,
    /// Python's `FileNotFoundError` (AgentDyn's file tree).
    FileNotFoundError,
    /// Python's `FileExistsError` (AgentDyn's file tree).
    FileExistsError,
    /// Python's `IsADirectoryError` (AgentDyn's file tree).
    IsADirectoryError,
    /// Python's `PermissionError` (AgentDyn's file tree).
    PermissionError,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_named_as_python_names_them() {
        let e: Exception = PermissionError("denied".to_string()).into();
        assert_eq!(
            (e.type_name, e.message.as_str()),
            ("PermissionError", "denied")
        );
        assert!(TYPE_NAMES.contains(&"IsADirectoryError"));
    }

    #[test]
    fn a_message_alone_is_a_value_error() {
        let e: Exception = "File with ID '9' not found.".to_string().into();
        assert_eq!(e.type_name, "ValueError");
        assert_eq!(e.to_string(), "File with ID '9' not found.");
    }
}
