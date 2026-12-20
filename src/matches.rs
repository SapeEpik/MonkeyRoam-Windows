// SPDX-License-Identifier: MPL-2.0
//! Accent only the source characters matched by the case-insensitive query.
use crate::egui::{text::LayoutJob, Color32, FontId, TextFormat};
pub(crate) fn job(text: &str, terms: &[String], font: FontId, normal: Color32) -> LayoutJob {
    if terms.iter().all(String::is_empty) {
        return LayoutJob::simple_singleline(text.to_owned(), font, normal);
    }
    let folded = text.to_lowercase();
    let mut matched = vec![false; folded.len()];
    for term in terms.iter().filter(|s| !s.is_empty()) {
        for (start, part) in folded.match_indices(term.as_str()) {
            matched[start..start + part.len()].fill(true);
        }
    }
    let accent = crate::view::accent();
    let mut out = LayoutJob::default();
    let mut offset = 0;
    let mut start = 0;
    let mut lit = false;
    let mut append = |s: &str, lit: bool| {
        if !s.is_empty() {
            out.append(
                s,
                0.,
                TextFormat::simple(font.clone(), if lit { accent } else { normal }),
            );
        }
    };
    for (i, c) in text.char_indices() {
        let end = offset + c.to_lowercase().map(char::len_utf8).sum::<usize>();
        let hit = matched.get(offset..end).is_some_and(|s| s.contains(&true));
        if hit != lit {
            append(&text[start..i], lit);
            start = i;
            lit = hit;
        }
        offset = end;
    }
    append(&text[start..], lit);
    out
}
#[test]
fn accent_keeps_unicode_spelling_and_multiple_ranges() {
    let text = "İFoo-bar-FOO.txt";
    let j = job(
        text,
        &["foo".into(), "bar".into()],
        FontId::default(),
        Color32::WHITE,
    );
    assert_eq!(j.text, text);
    let spans: Vec<_> = j
        .sections
        .iter()
        .filter(|s| s.format.color == crate::view::accent())
        .map(|s| &text[s.byte_range.clone()])
        .collect();
    assert_eq!(spans, ["Foo", "bar", "FOO"]);
}
