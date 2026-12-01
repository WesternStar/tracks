//! Tag names and tag lists. Port of `lib/is_taggable.rb` and
//! `app/models/tag.rb`.
//!
//! Starring is not a tag here: Rails marks a starred todo with a reserved
//! `starred` tag, the desktop app uses the `todos.starred` column.

/// Clean up one tag name: lower case, trimmed, runs of spaces collapsed.
pub fn normalize_tag_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_was_space = false;
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c == ' ' {
            if !last_was_space {
                out.push(c);
            }
            last_was_space = true;
        } else {
            out.push(c);
            last_was_space = false;
        }
    }
    out
}

/// Split a comma-separated list into clean, distinct tag names, in the order
/// given. Blank entries are dropped.
pub fn parse_tag_list(list: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in list.split(',').map(normalize_tag_name) {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The display form of a set of tags: sorted, joined with ", ".
pub fn format_tag_list<S: AsRef<str>>(names: &[S]) -> String {
    let mut sorted: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    sorted.sort_unstable();
    sorted.join(", ")
}

/// A tag name made safe for use as an identifier: spaces become hyphens.
pub fn tag_label(name: &str) -> String {
    name.replace(' ', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ports of test/models/tag_test.rb and is_taggable_test.rb.

    #[test]
    fn tag_name_always_lowercase() {
        assert_eq!(normalize_tag_name("UPPER"), "upper");
    }

    #[test]
    fn tag_name_stripped_of_spaces() {
        assert_eq!(normalize_tag_name("  strip spaces  "), "strip spaces");
        assert_eq!(
            normalize_tag_name("two   inner    spaces"),
            "two inner spaces"
        );
    }

    #[test]
    fn names_with_dots_and_digits_are_kept() {
        assert_eq!(
            parse_tag_list("a.b.c, 12343, 8.1.2"),
            ["a.b.c", "12343", "8.1.2"]
        );
    }

    #[test]
    fn tag_label_replaces_spaces() {
        assert_eq!(tag_label("one two three"), "one-two-three");
    }

    #[test]
    fn list_is_sorted_for_display() {
        let names = parse_tag_list("one, two, three");
        assert_eq!(names, ["one", "two", "three"]);
        assert_eq!(format_tag_list(&names), "one, three, two");
    }

    #[test]
    fn list_drops_blanks_and_duplicates() {
        assert_eq!(parse_tag_list("a, ,b,,A , b"), ["a", "b"]);
        assert!(parse_tag_list("").is_empty());
        assert!(parse_tag_list(" , ,").is_empty());
    }

    #[test]
    fn list_splits_with_or_without_space_after_comma() {
        assert_eq!(parse_tag_list("a,b, c"), ["a", "b", "c"]);
    }
}
