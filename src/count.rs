//! `cordel count` — count tokens of a file or stdin.

use std::io::Read;

use crate::cli::CountArgs;
use crate::config;
use crate::err::CordelError;
use crate::tokens::Counter;

/// Run the count command.
pub fn run(args: &CountArgs) -> Result<(), CordelError> {
    let text = read_input(&args.file)?;
    let counter = resolve_counter(args)?;
    let count = counter.count(&text);
    println!("{}{}", counter.prefix(), count);
    if counter.is_heuristic() {
        eprintln!("warning: using heuristic (no model configured)");
    }
    Ok(())
}

fn read_input(file: &Option<String>) -> Result<String, CordelError> {
    match file.as_deref() {
        None | Some("-") => {
            let mut buffer = String::new();
            std::io::stdin().read_to_string(&mut buffer)?;
            Ok(buffer)
        }
        Some(path) => std::fs::read_to_string(path).map_err(|e| {
            CordelError::Io(std::io::Error::new(
                e.kind(),
                format!("cannot read {path}: {e}"),
            ))
        }),
    }
}

/// Model resolution: --model > CORDEL_MODEL > config default.
fn resolve_counter(args: &CountArgs) -> Result<Counter, CordelError> {
    if let Some(model) = &args.model {
        return Ok(Counter::for_model(model));
    }
    if let Ok(model) = std::env::var("CORDEL_MODEL") {
        return Ok(Counter::for_model(&model));
    }
    match config::load() {
        Ok(config) => Ok(Counter::for_model(&config.default_model)),
        Err(CordelError::NotInitialized) => Ok(Counter::heuristic()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_flag_beats_everything() {
        let args = CountArgs {
            file: None,
            model: Some("claude-3".to_string()),
        };
        let counter = resolve_counter(&args).expect("counter");
        assert!(counter.is_heuristic());
    }
}
