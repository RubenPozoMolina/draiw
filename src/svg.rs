use crate::error::{DraiwError, Result};

const OPEN_TAG: &str = "<svg";
const CLOSE_TAG: &str = "</svg>";

/// Extracts and validates a standalone SVG document from free-form LLM output.
pub struct SvgExtractor;

impl SvgExtractor {
    pub fn extract(text: &str) -> Result<String> {
        let document = Self::slice_document(text)?;
        Self::ensure_well_formed(document)?;
        Ok(document.to_string())
    }

    fn slice_document(text: &str) -> Result<&str> {
        let lowercase = text.to_ascii_lowercase();
        let start = lowercase.find(OPEN_TAG).ok_or(DraiwError::SvgNotFound)?;
        let end = lowercase
            .rfind(CLOSE_TAG)
            .map(|index| index + CLOSE_TAG.len())
            .filter(|end| *end > start)
            .ok_or(DraiwError::SvgNotFound)?;
        Ok(&text[start..end])
    }

    fn ensure_well_formed(document: &str) -> Result<()> {
        let parsed = roxmltree::Document::parse(document)
            .map_err(|error| DraiwError::InvalidSvg(error.to_string()))?;
        if parsed.root_element().tag_name().name() != "svg" {
            return Err(DraiwError::InvalidSvg("root element is not <svg>".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>"#;

    #[test]
    fn extracts_plain_svg() {
        assert_eq!(SvgExtractor::extract(SVG).unwrap(), SVG);
    }

    #[test]
    fn extracts_svg_from_markdown_fence_with_chatter() {
        let text = format!("Here you go:\n```svg\n{SVG}\n```\nEnjoy!");
        assert_eq!(SvgExtractor::extract(&text).unwrap(), SVG);
    }

    #[test]
    fn extracts_svg_with_xml_prolog_stripped() {
        let text = format!("<?xml version=\"1.0\"?>\n{SVG}");
        assert_eq!(SvgExtractor::extract(&text).unwrap(), SVG);
    }

    #[test]
    fn fails_when_no_svg_present() {
        assert!(matches!(
            SvgExtractor::extract("I cannot draw that."),
            Err(DraiwError::SvgNotFound)
        ));
    }

    #[test]
    fn fails_when_svg_is_not_closed() {
        assert!(matches!(
            SvgExtractor::extract("<svg><circle/>"),
            Err(DraiwError::SvgNotFound)
        ));
    }

    #[test]
    fn fails_when_svg_is_malformed() {
        assert!(matches!(
            SvgExtractor::extract("<svg><circle></svg>"),
            Err(DraiwError::InvalidSvg(_))
        ));
    }
}
