use anyhow::{bail, Result};
use dialoguer::Confirm;
use std::io::{self, IsTerminal};

/// Ask before an action that is hard to undo; an error means it must not run.
pub fn confirm(prompt: &str, skip_confirmation: bool) -> Result<()> {
    // The answer is read from stdin and the prompt is drawn on stderr.
    let can_ask = io::stdin().is_terminal() && io::stderr().is_terminal();
    decide(skip_confirmation, can_ask, || {
        Ok(Confirm::new()
            .with_prompt(prompt)
            .default(false)
            .interact()?)
    })
}

fn decide(
    skip_confirmation: bool,
    can_ask: bool,
    ask: impl FnOnce() -> Result<bool>,
) -> Result<()> {
    if skip_confirmation {
        return Ok(());
    }
    if !can_ask {
        bail!("this needs a confirmation; pass --yes to run it without a terminal");
    }
    if !ask()? {
        bail!("aborted");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never_asked() -> Result<bool> {
        panic!("the prompt must not be shown")
    }

    #[test]
    fn yes_skips_the_prompt_with_or_without_a_terminal() {
        assert!(decide(true, true, never_asked).is_ok());
        assert!(decide(true, false, never_asked).is_ok());
    }

    #[test]
    fn without_a_terminal_the_error_names_the_flag() {
        let error = decide(false, false, never_asked).unwrap_err();
        assert!(error.to_string().contains("--yes"));
    }

    #[test]
    fn the_answer_decides_in_a_terminal() {
        assert!(decide(false, true, || Ok(true)).is_ok());
        let refused = decide(false, true, || Ok(false)).unwrap_err();
        assert_eq!(refused.to_string(), "aborted");
    }
}
