//! Token counting: tiktoken for OpenAI models, marked heuristic otherwise.

/// Counting mode of a counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Exact,
    Heuristic,
}

/// A configured token counter for one model.
pub struct Counter {
    model: String,
    mode: Mode,
    bpe: Option<tiktoken_rs::CoreBPE>,
}

impl Counter {
    /// Build a counter for a model name.
    ///
    /// OpenAI model families use the matching tiktoken encoding; everything
    /// else (Claude, unknown, offline) falls back to a heuristic that is
    /// always marked with `~` in output.
    pub fn for_model(model: &str) -> Counter {
        let model = model.trim().to_string();
        let lowered = model.to_ascii_lowercase();
        let bpe = if lowered.contains("gpt-4o")
            || lowered.starts_with("o1")
            || lowered.starts_with("o3")
            || lowered.contains("o200k")
        {
            tiktoken_rs::o200k_base().ok()
        } else if lowered.contains("gpt-4")
            || lowered.contains("gpt-3.5")
            || lowered.contains("cl100k")
        {
            tiktoken_rs::cl100k_base().ok()
        } else {
            None
        };
        let mode = if bpe.is_some() {
            Mode::Exact
        } else {
            Mode::Heuristic
        };
        Counter { model, mode, bpe }
    }

    /// Heuristic-only counter (no model configured).
    pub fn heuristic() -> Counter {
        Counter {
            model: "heuristic".to_string(),
            mode: Mode::Heuristic,
            bpe: None,
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn is_heuristic(&self) -> bool {
        self.mode == Mode::Heuristic
    }

    /// Count tokens of a text chunk.
    pub fn count(&self, text: &str) -> usize {
        match &self.bpe {
            Some(bpe) => bpe.encode_ordinary(text).len(),
            None => heuristic_count(text),
        }
    }

    /// Prefix for output: `~` marks heuristic counts (never char counts).
    pub fn prefix(&self) -> &'static str {
        if self.is_heuristic() {
            "~"
        } else {
            ""
        }
    }
}

/// Heuristic fallback: chars/4 for ASCII, chars/3 for accented text.
pub fn heuristic_count(text: &str) -> usize {
    if text.is_ascii() {
        text.chars().count().div_ceil(4)
    } else {
        text.chars().count().div_ceil(3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_heuristic_is_chars_over_four() {
        assert_eq!(heuristic_count(""), 0);
        assert_eq!(heuristic_count("abcd"), 1);
        assert_eq!(heuristic_count("abcde"), 2);
    }

    #[test]
    fn accented_heuristic_is_chars_over_three() {
        // "ação" is 4 chars, non-ascii -> (4+2)/3 = 2
        assert_eq!(heuristic_count("ação"), 2);
    }

    #[test]
    fn gpt4o_uses_exact_tokenizer() {
        let counter = Counter::for_model("gpt-4o");
        assert_eq!(counter.mode(), Mode::Exact);
        assert_eq!(counter.prefix(), "");
        assert!(counter.count("hello world") > 0);
    }

    #[test]
    fn gpt35_uses_cl100k() {
        let counter = Counter::for_model("gpt-3.5-turbo");
        assert_eq!(counter.mode(), Mode::Exact);
    }

    #[test]
    fn claude_falls_back_to_heuristic() {
        let counter = Counter::for_model("claude-3-5-sonnet");
        assert!(counter.is_heuristic());
        assert_eq!(counter.prefix(), "~");
    }

    #[test]
    fn unknown_model_falls_back_to_heuristic() {
        let counter = Counter::for_model("mystery-model");
        assert!(counter.is_heuristic());
    }

    #[test]
    fn exact_count_is_reasonable_for_english() {
        let counter = Counter::for_model("gpt-4o");
        // "hello world" is 2 tokens in cl100k/o200k family
        assert_eq!(counter.count("hello world"), 2);
    }
}
