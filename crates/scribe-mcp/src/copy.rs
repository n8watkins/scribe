//! Which copy of Scribe this program belongs to.

use std::ffi::OsString;

use scribe_assistant_wire::INSTALLED_COPY;

/// The copy's name, the first part of its pipe's name.
///
/// The installed Scribe needs no setting. Any other copy (a test copy with a
/// data folder of its own, Scribe Dev) has a name this program can't work
/// out, because it depends on that folder. So such a copy puts its
/// `ThisCopy::single_copy_name` in the setup text it gives out, as
/// `variable` ([`scribe_assistant_wire::COPY_VARIABLE`]).
///
/// `None` when the variable holds something that is no copy's name. It never
/// falls back to the installed Scribe then: what was meant for a test copy
/// must not reach the user's own dictations.
pub fn copy_name(variable: Option<OsString>) -> Option<String> {
    let Some(name) = variable.filter(|name| !name.is_empty()) else {
        return Some(INSTALLED_COPY.into());
    };
    let name = name.into_string().ok()?;
    name.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        .then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_variable_it_is_the_installed_scribe() {
        assert_eq!(copy_name(None).as_deref(), Some("com.natkins.scribe"));
        assert_eq!(
            copy_name(Some("".into())).as_deref(),
            Some("com.natkins.scribe")
        );
    }

    #[test]
    fn the_variable_names_another_copy() {
        for name in [
            "com.natkins.scribe.dev",
            "com.natkins.scribe.native.n0123456789abcdef",
        ] {
            assert_eq!(copy_name(Some(name.into())).as_deref(), Some(name));
        }
    }

    #[test]
    fn a_name_that_could_leave_the_pipe_folder_is_refused() {
        for name in [r"..\..\C:\file", "a/b", "a b", "é"] {
            assert_eq!(copy_name(Some(name.into())), None, "{name}");
        }
    }
}
