//! Semantic comparison of a decoded value's JSON against an expected JSON
//! value, for `decode-json-equals` fixtures.
//!
//! The comparison is exact structural equality on parsed JSON, not on text:
//! object key order and whitespace do not matter, while every value, every
//! array element and its position, every key, and every JSON type does. A
//! missing key, an extra key, a different array length, an integer written
//! as a float (`1` vs `1.0`), or a number written as a string (`"1"` vs
//! `1`) is a difference. Nothing is normalized away.
//!
//! Each difference names its location as a JSON Pointer (RFC 6901), so keys
//! containing `/` or `~` stay unambiguous: `/` is written `~1` and `~` is
//! written `~0`. The empty pointer `""` is the whole document.

use std::fmt;

use serde_json::Value;

/// Most differences [`format_differences`] lists before summarizing the rest.
pub const MAX_LISTED_DIFFERENCES: usize = 20;

/// Longest rendering of a single value in a diagnostic, in characters.
const MAX_VALUE_CHARS: usize = 120;

/// One way the actual JSON differs from the expected JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonDifference {
    /// JSON Pointer (RFC 6901) to the differing location.
    pub path: String,
    pub kind: JsonDifferenceKind,
}

/// What differs at a [`JsonDifference::path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonDifferenceKind {
    /// Both sides have a value of the same JSON type, but not the same value.
    ValueMismatch { expected: Value, actual: Value },
    /// The two sides have different JSON types.
    TypeMismatch { expected: Value, actual: Value },
    /// The expected object has a key the actual object lacks.
    MissingField { expected: Value },
    /// The actual object has a key the expected object lacks.
    UnexpectedField { actual: Value },
    /// The arrays differ in length. Elements up to the shorter length are
    /// compared as well; each surplus element is reported on its own as
    /// [`JsonDifferenceKind::MissingElement`] or
    /// [`JsonDifferenceKind::UnexpectedElement`].
    LengthMismatch { expected: usize, actual: usize },
    /// The expected array has an element at this index; the actual one
    /// ends before it.
    MissingElement { expected: Value },
    /// The actual array has an element at this index; the expected one
    /// ends before it.
    UnexpectedElement { actual: Value },
}

impl fmt::Display for JsonDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = if self.path.is_empty() {
            "(root)"
        } else {
            &self.path
        };
        match &self.kind {
            JsonDifferenceKind::ValueMismatch { expected, actual } => write!(
                f,
                "{path}: expected {}, found {}",
                render(expected),
                render(actual)
            ),
            JsonDifferenceKind::TypeMismatch { expected, actual } => write!(
                f,
                "{path}: expected {} {}, found {} {}",
                type_name(expected),
                render(expected),
                type_name(actual),
                render(actual)
            ),
            JsonDifferenceKind::MissingField { expected } => {
                write!(f, "{path}: missing field (expected {})", render(expected))
            }
            JsonDifferenceKind::UnexpectedField { actual } => {
                write!(f, "{path}: unexpected field (found {})", render(actual))
            }
            JsonDifferenceKind::LengthMismatch { expected, actual } => write!(
                f,
                "{path}: expected an array of {expected} element(s), found {actual}"
            ),
            JsonDifferenceKind::MissingElement { expected } => {
                write!(f, "{path}: missing element (expected {})", render(expected))
            }
            JsonDifferenceKind::UnexpectedElement { actual } => {
                write!(f, "{path}: unexpected element (found {})", render(actual))
            }
        }
    }
}

/// Every difference between `expected` and `actual`, in a deterministic
/// order: depth first, object keys in sorted order, array elements by
/// index. An empty result means the two values are equal.
pub fn compare_json(expected: &Value, actual: &Value) -> Vec<JsonDifference> {
    let mut differences = Vec::new();
    let mut path = String::new();
    compare_at(&mut path, expected, actual, &mut differences);
    differences
}

/// Renders `differences` one per line, listing at most
/// [`MAX_LISTED_DIFFERENCES`] and summarizing the rest.
pub fn format_differences(differences: &[JsonDifference]) -> String {
    let mut lines: Vec<String> = differences
        .iter()
        .take(MAX_LISTED_DIFFERENCES)
        .map(ToString::to_string)
        .collect();
    if differences.len() > MAX_LISTED_DIFFERENCES {
        lines.push(format!(
            "... and {} more difference(s)",
            differences.len() - MAX_LISTED_DIFFERENCES
        ));
    }
    lines.join("\n")
}

fn compare_at(path: &mut String, expected: &Value, actual: &Value, out: &mut Vec<JsonDifference>) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            let mut keys: Vec<&String> = expected.keys().chain(actual.keys()).collect();
            keys.sort_unstable();
            keys.dedup();
            for key in keys {
                with_segment(path, key, |path| {
                    match (expected.get(key.as_str()), actual.get(key.as_str())) {
                        (Some(e), Some(a)) => compare_at(path, e, a, out),
                        (Some(e), None) => out.push(difference(
                            path,
                            JsonDifferenceKind::MissingField {
                                expected: e.clone(),
                            },
                        )),
                        (None, Some(a)) => out.push(difference(
                            path,
                            JsonDifferenceKind::UnexpectedField { actual: a.clone() },
                        )),
                        (None, None) => {}
                    }
                });
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            if expected.len() != actual.len() {
                out.push(difference(
                    path,
                    JsonDifferenceKind::LengthMismatch {
                        expected: expected.len(),
                        actual: actual.len(),
                    },
                ));
            }
            for index in 0..expected.len().max(actual.len()) {
                with_segment(path, &index.to_string(), |path| {
                    match (expected.get(index), actual.get(index)) {
                        (Some(e), Some(a)) => compare_at(path, e, a, out),
                        (Some(e), None) => out.push(difference(
                            path,
                            JsonDifferenceKind::MissingElement {
                                expected: e.clone(),
                            },
                        )),
                        (None, Some(a)) => out.push(difference(
                            path,
                            JsonDifferenceKind::UnexpectedElement { actual: a.clone() },
                        )),
                        (None, None) => {}
                    }
                });
            }
        }
        _ if type_name(expected) != type_name(actual) => out.push(difference(
            path,
            JsonDifferenceKind::TypeMismatch {
                expected: expected.clone(),
                actual: actual.clone(),
            },
        )),
        _ if expected != actual => out.push(difference(
            path,
            JsonDifferenceKind::ValueMismatch {
                expected: expected.clone(),
                actual: actual.clone(),
            },
        )),
        _ => {}
    }
}

fn difference(path: &str, kind: JsonDifferenceKind) -> JsonDifference {
    JsonDifference {
        path: path.to_string(),
        kind,
    }
}

/// Runs `f` with `segment` appended to `path` as one escaped JSON Pointer
/// reference token, then restores `path`.
fn with_segment(path: &mut String, segment: &str, f: impl FnOnce(&mut String)) {
    let len = path.len();
    path.push('/');
    for c in segment.chars() {
        match c {
            '~' => path.push_str("~0"),
            '/' => path.push_str("~1"),
            c => path.push(c),
        }
    }
    f(path);
    path.truncate(len);
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Compact JSON for `value`, shortened to [`MAX_VALUE_CHARS`] characters.
fn render(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() <= MAX_VALUE_CHARS {
        return text;
    }
    let mut short: String = text.chars().take(MAX_VALUE_CHARS).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pointer_segments_escape_tilde_before_slash() {
        let differences = compare_json(&json!({ "a/b~c": 1 }), &json!({ "a/b~c": 2 }));
        assert_eq!(differences[0].path, "/a~1b~0c");
    }

    #[test]
    fn root_difference_is_labelled() {
        let differences = compare_json(&json!(1), &json!(2));
        assert_eq!(differences[0].path, "");
        assert_eq!(differences[0].to_string(), "(root): expected 1, found 2");
    }

    #[test]
    fn long_values_are_shortened_in_messages() {
        let long = "x".repeat(500);
        let differences = compare_json(&json!(long), &json!("y"));
        let message = differences[0].to_string();
        assert!(message.contains('…'), "{message}");
        assert!(message.len() < 300, "{message}");
    }

    fn kinds(differences: &[JsonDifference]) -> Vec<(&str, &JsonDifferenceKind)> {
        differences
            .iter()
            .map(|d| (d.path.as_str(), &d.kind))
            .collect()
    }

    #[test]
    fn equal_documents_have_no_differences() {
        let value = json!({ "a": [1, 2.5, "x", null, true], "b": { "c": {} } });
        assert!(compare_json(&value, &value.clone()).is_empty());
    }

    #[test]
    fn a_value_mismatch_names_both_values() {
        let differences = compare_json(&json!({ "a": 1 }), &json!({ "a": 2 }));
        assert_eq!(differences.len(), 1);
        assert_eq!(differences[0].path, "/a");
        assert_eq!(
            differences[0].kind,
            JsonDifferenceKind::ValueMismatch {
                expected: json!(1),
                actual: json!(2)
            }
        );
        assert_eq!(differences[0].to_string(), "/a: expected 1, found 2");
    }

    #[test]
    fn a_number_written_as_a_string_is_a_type_mismatch() {
        let differences = compare_json(&json!(1), &json!("1"));
        assert_eq!(differences.len(), 1);
        assert_eq!(
            differences[0].kind,
            JsonDifferenceKind::TypeMismatch {
                expected: json!(1),
                actual: json!("1")
            }
        );
        assert_eq!(
            differences[0].to_string(),
            "(root): expected number 1, found string \"1\""
        );
    }

    #[test]
    fn every_pair_of_distinct_json_types_is_a_type_mismatch() {
        let samples = [
            json!(null),
            json!(true),
            json!(1),
            json!("s"),
            json!([1]),
            json!({ "k": 1 }),
        ];
        for (i, expected) in samples.iter().enumerate() {
            for (j, actual) in samples.iter().enumerate() {
                let differences = compare_json(expected, actual);
                if i == j {
                    assert!(differences.is_empty(), "{expected} vs {actual}");
                } else {
                    assert_eq!(differences.len(), 1, "{expected} vs {actual}");
                    assert!(
                        matches!(differences[0].kind, JsonDifferenceKind::TypeMismatch { .. }),
                        "{expected} vs {actual}: {:?}",
                        differences[0].kind
                    );
                }
            }
        }
    }

    #[test]
    fn an_integer_and_the_same_number_written_as_a_float_differ() {
        for (expected, actual) in [(json!(1), json!(1.0)), (json!(1.0), json!(1))] {
            let differences = compare_json(&expected, &actual);
            assert_eq!(differences.len(), 1, "{expected} vs {actual}");
            // Both are JSON numbers, so this is a value difference, not a type difference.
            assert_eq!(
                differences[0].kind,
                JsonDifferenceKind::ValueMismatch {
                    expected: expected.clone(),
                    actual: actual.clone()
                }
            );
        }
        let differences = compare_json(&json!(1), &json!(1.0));
        assert_eq!(differences[0].to_string(), "(root): expected 1, found 1.0");
        // The same float on both sides is equal.
        assert!(compare_json(&json!(1.0), &json!(1.0)).is_empty());
    }

    #[test]
    fn a_key_only_in_the_expected_object_is_a_missing_field() {
        let differences = compare_json(&json!({ "a": 1, "b": 2 }), &json!({ "a": 1 }));
        assert_eq!(differences.len(), 1);
        assert_eq!(differences[0].path, "/b");
        assert_eq!(
            differences[0].kind,
            JsonDifferenceKind::MissingField { expected: json!(2) }
        );
        assert_eq!(differences[0].to_string(), "/b: missing field (expected 2)");
    }

    #[test]
    fn a_key_only_in_the_actual_object_is_an_unexpected_field() {
        let differences = compare_json(&json!({ "a": 1 }), &json!({ "a": 1, "b": "x" }));
        assert_eq!(differences.len(), 1);
        assert_eq!(differences[0].path, "/b");
        assert_eq!(
            differences[0].kind,
            JsonDifferenceKind::UnexpectedField { actual: json!("x") }
        );
        assert_eq!(
            differences[0].to_string(),
            "/b: unexpected field (found \"x\")"
        );
    }

    #[test]
    fn a_shorter_actual_array_reports_the_length_and_each_missing_element() {
        let differences = compare_json(&json!([1, 2, 3]), &json!([1]));
        assert_eq!(
            kinds(&differences),
            vec![
                (
                    "",
                    &JsonDifferenceKind::LengthMismatch {
                        expected: 3,
                        actual: 1
                    }
                ),
                (
                    "/1",
                    &JsonDifferenceKind::MissingElement { expected: json!(2) }
                ),
                (
                    "/2",
                    &JsonDifferenceKind::MissingElement { expected: json!(3) }
                ),
            ]
        );
        assert_eq!(
            differences[0].to_string(),
            "(root): expected an array of 3 element(s), found 1"
        );
        assert_eq!(
            differences[1].to_string(),
            "/1: missing element (expected 2)"
        );
    }

    #[test]
    fn a_longer_actual_array_reports_the_length_and_each_unexpected_element() {
        let differences = compare_json(&json!([1]), &json!([1, "x", null]));
        assert_eq!(
            kinds(&differences),
            vec![
                (
                    "",
                    &JsonDifferenceKind::LengthMismatch {
                        expected: 1,
                        actual: 3
                    }
                ),
                (
                    "/1",
                    &JsonDifferenceKind::UnexpectedElement { actual: json!("x") }
                ),
                (
                    "/2",
                    &JsonDifferenceKind::UnexpectedElement {
                        actual: json!(null)
                    }
                ),
            ]
        );
        assert_eq!(
            differences[0].to_string(),
            "(root): expected an array of 1 element(s), found 3"
        );
        assert_eq!(
            differences[1].to_string(),
            "/1: unexpected element (found \"x\")"
        );
    }

    #[test]
    fn elements_up_to_the_shorter_length_are_still_compared() {
        let differences = compare_json(&json!([1, 2]), &json!([9]));
        assert_eq!(differences.len(), 3);
        assert!(matches!(
            differences[0].kind,
            JsonDifferenceKind::LengthMismatch { .. }
        ));
        assert_eq!(differences[1].path, "/0");
        assert!(matches!(
            differences[1].kind,
            JsonDifferenceKind::ValueMismatch { .. }
        ));
        assert!(matches!(
            differences[2].kind,
            JsonDifferenceKind::MissingElement { .. }
        ));
    }

    #[test]
    fn differences_in_nested_arrays_and_objects_carry_the_full_pointer() {
        let expected = json!({ "list": [{ "id": 1 }, { "id": 2 }] });
        let actual = json!({ "list": [{ "id": 1 }, { "id": "2" }] });
        let differences = compare_json(&expected, &actual);
        assert_eq!(differences.len(), 1);
        assert_eq!(differences[0].path, "/list/1/id");
        assert!(matches!(
            differences[0].kind,
            JsonDifferenceKind::TypeMismatch { .. }
        ));
    }

    #[test]
    fn display_uses_root_for_the_empty_pointer_for_every_kind() {
        let missing_root_element = compare_json(&json!([1]), &json!([]));
        assert!(missing_root_element
            .iter()
            .any(|d| d.to_string().starts_with("(root): expected an array")));
        // Pointers below the root keep their own text rather than "(root)".
        assert!(missing_root_element
            .iter()
            .any(|d| d.to_string().starts_with("/0: missing element")));
    }

    #[test]
    fn format_differences_caps_the_list() {
        let expected: Vec<u32> = (0..30).collect();
        let actual: Vec<u32> = (100..130).collect();
        let differences = compare_json(&json!(expected), &json!(actual));
        assert_eq!(differences.len(), 30);
        let text = format_differences(&differences);
        assert_eq!(text.lines().count(), MAX_LISTED_DIFFERENCES + 1);
        assert!(text.ends_with("... and 10 more difference(s)"), "{text}");
    }

    fn numbered(count: usize) -> Vec<JsonDifference> {
        let expected: Vec<usize> = (0..count).collect();
        let actual: Vec<usize> = (1000..1000 + count).collect();
        compare_json(&json!(expected), &json!(actual))
    }

    #[test]
    fn no_differences_format_to_an_empty_string() {
        assert_eq!(format_differences(&[]), "");
        assert_eq!(
            format_differences(&compare_json(&json!({ "a": 1 }), &json!({ "a": 1 }))),
            ""
        );
    }

    #[test]
    fn exactly_the_listing_cap_is_listed_in_full_without_a_summary() {
        let differences = numbered(MAX_LISTED_DIFFERENCES);
        assert_eq!(differences.len(), 20);
        let text = format_differences(&differences);
        assert_eq!(text.lines().count(), MAX_LISTED_DIFFERENCES);
        assert!(!text.contains("more difference"), "{text}");
        assert!(text.lines().last().unwrap().starts_with("/19:"), "{text}");
    }

    #[test]
    fn one_past_the_listing_cap_lists_twenty_and_summarizes_one() {
        let differences = numbered(MAX_LISTED_DIFFERENCES + 1);
        assert_eq!(differences.len(), 21);
        let text = format_differences(&differences);
        assert_eq!(text.lines().count(), MAX_LISTED_DIFFERENCES + 1);
        assert!(text.ends_with("... and 1 more difference(s)"), "{text}");
        // The first twenty are listed, the twenty-first (/20) is only counted.
        assert!(text.contains("/19:"), "{text}");
        assert!(!text.contains("/20:"), "{text}");
    }

    #[test]
    fn one_below_the_listing_cap_has_no_summary() {
        let text = format_differences(&numbered(MAX_LISTED_DIFFERENCES - 1));
        assert_eq!(text.lines().count(), MAX_LISTED_DIFFERENCES - 1);
        assert!(!text.contains("more difference"), "{text}");
    }

    #[test]
    fn object_keys_are_traversed_in_sorted_order_whatever_the_insertion_order() {
        let build = |keys: &[&str], value: i64| {
            let mut map = serde_json::Map::new();
            for key in keys {
                map.insert((*key).to_string(), json!(value));
            }
            Value::Object(map)
        };
        let orders: [&[&str]; 3] = [&["a", "b", "c"], &["c", "b", "a"], &["b", "c", "a"]];
        let mut results = Vec::new();
        for expected_order in orders {
            for actual_order in orders {
                let differences = compare_json(&build(expected_order, 1), &build(actual_order, 2));
                let paths: Vec<&str> = differences.iter().map(|d| d.path.as_str()).collect();
                assert_eq!(paths, ["/a", "/b", "/c"]);
                results.push(differences);
            }
        }
        // Every combination of insertion orders yields the same list.
        assert!(results.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn missing_and_unexpected_keys_interleave_in_sorted_key_order() {
        let expected = json!({ "b": 1, "d": 1 });
        let actual = json!({ "a": 1, "c": 1 });
        let differences = compare_json(&expected, &actual);
        let summary: Vec<(&str, &str)> = differences
            .iter()
            .map(|d| {
                let kind = match d.kind {
                    JsonDifferenceKind::MissingField { .. } => "missing",
                    JsonDifferenceKind::UnexpectedField { .. } => "unexpected",
                    _ => "other",
                };
                (d.path.as_str(), kind)
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("/a", "unexpected"),
                ("/b", "missing"),
                ("/c", "unexpected"),
                ("/d", "missing")
            ]
        );
    }

    #[test]
    fn traversal_is_depth_first_before_the_next_sorted_key() {
        let expected = json!({ "a": { "y": 1, "x": 1 }, "b": 1 });
        let actual = json!({ "a": { "y": 2, "x": 2 }, "b": 2 });
        let paths: Vec<String> = compare_json(&expected, &actual)
            .into_iter()
            .map(|d| d.path)
            .collect();
        assert_eq!(paths, ["/a/x", "/a/y", "/b"]);
    }

    #[test]
    fn comparing_the_same_inputs_twice_gives_identical_output() {
        let expected = json!({ "k": [1, { "z": 1, "a": 2 }], "m": "x" });
        let actual = json!({ "k": [2, { "z": 3 }], "n": null });
        let first = compare_json(&expected, &actual);
        let second = compare_json(&expected, &actual);
        assert_eq!(first, second);
        assert_eq!(format_differences(&first), format_differences(&second));
    }
}
