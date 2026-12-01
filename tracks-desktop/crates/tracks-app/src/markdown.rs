//! Notes are Markdown. This turns one into HTML that is safe to put in the
//! page: the Markdown is rendered, then everything but harmless formatting is
//! stripped, so a note cannot carry a script.

use comrak::Options;

pub fn render(text: &str) -> String {
    let mut options = Options::default();
    options.extension.autolink = true;
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.tasklist = true;
    options.render.hardbreaks = true;
    ammonia::clean(&comrak::markdown_to_html(text, &options))
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn renders_formatting_lists_and_bare_links() {
        let html = render("# Title\n\n*one* and **two**\n\n- a\n- b\n\nsee https://example.org/x");
        assert!(html.contains("<h1>Title</h1>"));
        assert!(html.contains("<em>one</em>"));
        assert!(html.contains("<strong>two</strong>"));
        assert!(html.contains("<li>a</li>"));
        assert!(html.contains("href=\"https://example.org/x\""));
    }

    #[test]
    fn single_line_breaks_are_kept() {
        assert!(render("first\nsecond").contains("<br"));
    }

    #[test]
    fn scripts_and_handlers_are_removed() {
        let html = render(
            "<script>alert(1)</script><img src=x onerror=alert(2)> [x](javascript:alert(3)) <b>ok</b>",
        );
        assert!(!html.contains("script"));
        assert!(!html.contains("onerror"));
        assert!(!html.contains("javascript:"));
    }
}
