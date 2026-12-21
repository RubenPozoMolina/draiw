use crate::error::{DraiwError, Result};

const INSTRUCTIONS: &str = "\
You are an SVG illustrator. Draw the image described by the user as a single, \
self-contained SVG document.

Rules:
- Reply with the complete SVG inside one ```svg code block and nothing else.
- The root element must be <svg> with an xmlns attribute and a viewBox.
- Do not use tools, external files, scripts, or external resources.
- Use only valid XML.";

/// Builds the instruction sent to the LLM agent from the user's drawing request.
pub struct PromptBuilder;

impl PromptBuilder {
    pub fn build(user_request: &str) -> Result<String> {
        let request = user_request.trim();
        if request.is_empty() {
            return Err(DraiwError::EmptyPrompt);
        }
        Ok(format!("{INSTRUCTIONS}\n\nImage description:\n{request}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_user_request_and_instructions() {
        let prompt = PromptBuilder::build("  a red fox  ").unwrap();
        assert!(prompt.contains("a red fox"));
        assert!(prompt.contains("```svg"));
    }

    #[test]
    fn rejects_blank_request() {
        assert!(matches!(
            PromptBuilder::build("   "),
            Err(DraiwError::EmptyPrompt)
        ));
    }
}
