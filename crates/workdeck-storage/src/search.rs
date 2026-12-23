//! Lightweight CJK + English full-text search and deterministic ranking helper.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const SNIPPET_RADIUS_CHARS: usize = 48;
const FALLBACK_EXCERPT_CHARS: usize = 120;
const MAX_TITLE_BIGRAM_BONUS: u32 = 120;
const MAX_BODY_BIGRAM_BONUS: u32 = 50;

/// Input document indexed for full-text workspace search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchDocument {
    /// Document category or entity type (e.g. `"doc"`, `"sop"`, `"task"`, `"panel"`).
    pub kind: String,
    /// Stable unique identifier within `kind`.
    pub id: String,
    /// Canonical URI or deep link for opening the document.
    pub uri: String,
    /// Human-readable document title.
    pub title: String,
    /// Full searchable text body.
    pub body: String,
    /// Last modification timestamp used as deterministic recency tie-breaker.
    pub updated_at: DateTime<Utc>,
}

/// Ranked search hit returned by [`search_documents`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// Document category or entity type.
    pub kind: String,
    /// Stable unique identifier.
    pub id: String,
    /// Canonical URI or deep link.
    pub uri: String,
    /// Document title.
    pub title: String,
    /// UTF-8-safe context excerpt centered around the highest-priority match.
    pub snippet: String,
    /// Positive relevance score (exact title > title substring > body substring).
    pub score: u32,
    /// Document last modification timestamp.
    pub updated_at: DateTime<Utc>,
}

struct IndexedText {
    chars: Vec<char>,
    /// `(byte_start, byte_end)` in the original UTF-8 `&str` for every entry in `chars`.
    spans: Vec<(usize, usize)>,
}

impl IndexedText {
    fn from_str(text: &str) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut spans = Vec::with_capacity(text.len());
        for (byte_start, ch) in text.char_indices() {
            let byte_end = byte_start + ch.len_utf8();
            for lower in ch.to_lowercase() {
                chars.push(lower);
                spans.push((byte_start, byte_end));
            }
        }
        Self { chars, spans }
    }

    fn slice_window<'a>(&self, original: &'a str, start_idx: usize, end_idx: usize) -> &'a str {
        if self.spans.is_empty() || start_idx >= end_idx || start_idx >= self.spans.len() {
            return "";
        }
        let clamped_end = end_idx.min(self.spans.len());
        let byte_start = self.spans.get(start_idx).map_or(0, |&(start, _)| start);
        let byte_end = self
            .spans
            .get(clamped_end.saturating_sub(1))
            .map_or(original.len(), |&(_, end)| end);
        original.get(byte_start..byte_end).unwrap_or("")
    }
}

/// Searches `docs` for `query` across both English/ASCII terms and CJK substrings,
/// returning up to `limit` hits sorted deterministically by `(score desc, updated_at desc, id asc)`.
///
/// Ranking strictly prioritizes:
/// 1. Exact title match
/// 2. Title prefix / substring match
/// 3. Body substring / multi-term / CJK bigram match
///
/// # Examples
///
/// ```rust
/// use chrono::Utc;
/// use workdeck_storage::{SearchDocument, search_documents};
///
/// let now = Utc::now();
/// let docs = vec![
///     SearchDocument {
///         kind: "doc".to_owned(),
///         id: "doc-1".to_owned(),
///         uri: "/docs/doc-1".to_owned(),
///         title: "无线投屏".to_owned(),
///         body: "会议室大屏无线投屏快速上手".to_owned(),
///         updated_at: now,
///     },
///     SearchDocument {
///         kind: "doc".to_owned(),
///         id: "doc-2".to_owned(),
///         uri: "/docs/doc-2".to_owned(),
///         title: "运维手册".to_owned(),
///         body: "支持低延迟无线投屏功能".to_owned(),
///         updated_at: now,
///     },
/// ];
///
/// let hits = search_documents(&docs, "无线投屏", 10);
/// assert_eq!(hits.len(), 2);
/// assert_eq!(hits[0].id, "doc-1");
/// assert!(hits[0].score > hits[1].score);
/// ```
#[must_use]
pub fn search_documents(docs: &[SearchDocument], query: &str, limit: usize) -> Vec<SearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let normalized_query = collapse_whitespace(query);
    if normalized_query.is_empty() {
        return Vec::new();
    }

    let phrase_chars: Vec<char> = normalized_query.to_lowercase().chars().collect();
    let terms = tokenize_query(&normalized_query);
    if terms.is_empty() {
        return Vec::new();
    }

    let mut hits = Vec::new();
    for doc in docs {
        if let Some((score, snippet)) = score_document(doc, &phrase_chars, &terms) {
            hits.push(SearchHit {
                kind: doc.kind.clone(),
                id: doc.id.clone(),
                uri: doc.uri.clone(),
                title: doc.title.clone(),
                snippet,
                score,
                updated_at: doc.updated_at,
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    hits.truncate(limit);
    hits
}

fn score_document(
    doc: &SearchDocument,
    phrase_chars: &[char],
    terms: &[Vec<char>],
) -> Option<(u32, String)> {
    let title_clean = collapse_whitespace(&doc.title);
    let title_idx = IndexedText::from_str(&title_clean);
    let body_idx = IndexedText::from_str(&doc.body);

    let mut score: u32 = 0;
    let mut best_body_match: Option<(usize, usize)> = None;

    // 1. Exact full title match and full phrase matches.
    if title_idx.chars == phrase_chars {
        score = score.saturating_add(1000);
    }
    if let Some(pos) = find_subslice(&title_idx.chars, phrase_chars) {
        if pos == 0 {
            score = score.saturating_add(450);
        } else {
            score = score.saturating_add(300);
        }
    }
    if let Some(pos) = find_subslice(&body_idx.chars, phrase_chars) {
        score = score.saturating_add(120);
        best_body_match = Some((pos, phrase_chars.len()));
    }

    // 2. Per-term scoring (whitespace-tokenized ASCII + CJK runs).
    let mut matched_terms_any = 0usize;
    let mut matched_terms_title = 0usize;

    for term in terms {
        let term_is_cjk = term.iter().copied().any(is_cjk);
        let mut matched_this_term = false;

        if let Some(pos) = find_best_match(&title_idx.chars, term, term_is_cjk) {
            matched_this_term = true;
            matched_terms_title += 1;
            let pts = if term_is_cjk {
                110
            } else if is_word_boundary(&title_idx.chars, pos, term.len()) {
                120
            } else {
                70
            };
            score = score.saturating_add(pts);
        }

        if let Some(pos) = find_best_match(&body_idx.chars, term, term_is_cjk) {
            matched_this_term = true;
            let pts = if term_is_cjk {
                35
            } else if is_word_boundary(&body_idx.chars, pos, term.len()) {
                40
            } else {
                20
            };
            score = score.saturating_add(pts);
            if best_body_match.is_none() {
                best_body_match = Some((pos, term.len()));
            }
        }

        // 3. CJK bigram fallback for multi-character compound queries (e.g. "会议室投屏"
        // matching "会议室无线投屏指南") when the contiguous run did not match.
        if !matched_this_term && term_is_cjk && term.len() >= 3 {
            let mut title_bigram_pts: u32 = 0;
            let mut body_bigram_pts: u32 = 0;
            for bigram in term.windows(2) {
                if find_subslice(&title_idx.chars, bigram).is_some() {
                    title_bigram_pts = title_bigram_pts
                        .saturating_add(25)
                        .min(MAX_TITLE_BIGRAM_BONUS);
                }
                if let Some(pos) = find_subslice(&body_idx.chars, bigram) {
                    body_bigram_pts = body_bigram_pts
                        .saturating_add(10)
                        .min(MAX_BODY_BIGRAM_BONUS);
                    if best_body_match.is_none() {
                        best_body_match = Some((pos, bigram.len()));
                    }
                }
            }
            if title_bigram_pts > 0 || body_bigram_pts > 0 {
                score = score
                    .saturating_add(title_bigram_pts)
                    .saturating_add(body_bigram_pts);
            }
        }

        if matched_this_term {
            matched_terms_any += 1;
        }
    }

    // 4. Multi-term coverage bonus when all query terms match.
    if terms.len() > 1 {
        if matched_terms_title == terms.len() {
            score = score.saturating_add(120);
        } else if matched_terms_any == terms.len() {
            score = score.saturating_add(60);
        }
    }

    if score == 0 {
        return None;
    }

    let snippet = build_snippet(&doc.body, &body_idx, best_body_match, &title_clean);
    Some((score, snippet))
}

fn build_snippet(
    body: &str,
    body_idx: &IndexedText,
    body_match: Option<(usize, usize)>,
    fallback_title: &str,
) -> String {
    if let Some((match_start, match_len)) = body_match {
        let total = body_idx.chars.len();
        let win_start = match_start.saturating_sub(SNIPPET_RADIUS_CHARS);
        let win_end = match_start
            .saturating_add(match_len)
            .saturating_add(SNIPPET_RADIUS_CHARS)
            .min(total);
        let raw_slice = body_idx.slice_window(body, win_start, win_end);
        let cleaned = collapse_whitespace(raw_slice);
        let prefix = if win_start > 0 { "..." } else { "" };
        let suffix = if win_end < total { "..." } else { "" };
        return format!("{prefix}{cleaned}{suffix}");
    }

    let body_trimmed = collapse_whitespace(body);
    if !body_trimmed.is_empty() {
        return truncate_excerpt(&body_trimmed, FALLBACK_EXCERPT_CHARS);
    }

    truncate_excerpt(fallback_title, FALLBACK_EXCERPT_CHARS)
}

fn truncate_excerpt(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let excerpt: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", excerpt.trim_end())
    } else {
        excerpt
    }
}

/// Tokenizes `query` by whitespace and splits mixed CJK/non-CJK boundaries
/// (e.g. `"会议室Conference"` -> `["会议室", "conference"]`), preserving order without duplicates.
fn tokenize_query(query: &str) -> Vec<Vec<char>> {
    let mut tokens: Vec<Vec<char>> = Vec::new();

    for raw_piece in query.split_whitespace() {
        let lowered = raw_piece.to_lowercase();
        let mut current = Vec::new();
        let mut current_is_cjk: Option<bool> = None;

        for ch in lowered.chars() {
            let ch_is_cjk = is_cjk(ch);
            match current_is_cjk {
                Some(prev) if prev != ch_is_cjk => {
                    if !current.is_empty() {
                        push_unique(&mut tokens, std::mem::take(&mut current));
                    }
                    current.push(ch);
                    current_is_cjk = Some(ch_is_cjk);
                }
                _ => {
                    current.push(ch);
                    current_is_cjk = Some(ch_is_cjk);
                }
            }
        }

        if !current.is_empty() {
            push_unique(&mut tokens, current);
        }
    }

    tokens
}

fn push_unique(list: &mut Vec<Vec<char>>, item: Vec<char>) {
    if !list.iter().any(|existing| existing == &item) {
        list.push(item);
    }
}

fn find_best_match(haystack: &[char], needle: &[char], is_cjk_term: bool) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    if is_cjk_term {
        return find_subslice(haystack, needle);
    }

    let mut first_substring: Option<usize> = None;
    for (idx, window) in haystack.windows(needle.len()).enumerate() {
        if window == needle {
            if is_word_boundary(haystack, idx, needle.len()) {
                return Some(idx);
            }
            if first_substring.is_none() {
                first_substring = Some(idx);
            }
        }
    }
    first_substring
}

fn find_subslice(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_word_boundary(haystack: &[char], start: usize, len: usize) -> bool {
    let left_ok = start == 0
        || haystack
            .get(start.saturating_sub(1))
            .is_none_or(|&ch| !ch.is_alphanumeric() || is_cjk(ch));
    let end = start.saturating_add(len);
    let right_ok = end >= haystack.len()
        || haystack
            .get(end)
            .is_none_or(|&ch| !ch.is_alphanumeric() || is_cjk(ch));
    left_ok && right_ok
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF // Hiragana & Katakana
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2A6DF // CJK Unified Ideographs Extension B
    )
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_ws = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn ts(secs: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(secs, 0).single().unwrap_or_else(Utc::now)
    }

    fn doc(id: &str, title: &str, body: &str, updated_secs: i64) -> SearchDocument {
        SearchDocument {
            kind: "doc".to_owned(),
            id: id.to_owned(),
            uri: format!("/docs/{id}"),
            title: title.to_owned(),
            body: body.to_owned(),
            updated_at: ts(updated_secs),
        }
    }

    #[test]
    fn search_english_ranking_hierarchy_and_recency_tiebreak() {
        let docs = vec![
            doc(
                "body-only",
                "Weekly Ops Digest",
                "We upgraded the conference panel firmware on floor 3.",
                1_700_000_500,
            ),
            doc(
                "title-sub-older",
                "Android Conference Panel Deployment",
                "Step-by-step rollout checklist.",
                1_700_000_100,
            ),
            doc(
                "title-sub-newer",
                "Android Conference Panel Deployment",
                "Step-by-step rollout checklist.",
                1_700_000_900,
            ),
            doc(
                "title-exact",
                "Conference Panel",
                "Overview page for room displays.",
                1_700_000_000,
            ),
            doc(
                "unrelated",
                "Cafeteria Menu",
                "Soup and sandwiches for Thursday.",
                1_700_001_000,
            ),
        ];

        let hits = search_documents(&docs, "conference panel", 10);
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "title-exact",
                "title-sub-newer",
                "title-sub-older",
                "body-only",
            ]
        );
        assert!(hits[0].score > hits[1].score);
        assert_eq!(hits[1].score, hits[2].score);
        assert!(hits[1].updated_at > hits[2].updated_at);
        assert!(hits[2].score > hits[3].score);
        assert!(hits[3].snippet.contains("conference panel"));

        // Limit & blank query boundaries.
        assert_eq!(search_documents(&docs, "conference panel", 2).len(), 2);
        assert!(search_documents(&docs, "conference panel", 0).is_empty());
        assert!(search_documents(&docs, "   \t\n ", 10).is_empty());
    }

    #[test]
    fn search_cjk_chinese_substring_and_bigram_ranking() {
        let docs = vec![
            doc(
                "cjk-bigram",
                "会议室无线高清投屏方案",
                "支持多端并发接入与低延迟传输。",
                1_700_000_400,
            ),
            doc(
                "cjk-body",
                "运维值班手册",
                "如遇屏幕黑屏，请重启无线投屏服务并检查网络连通性。",
                1_700_000_300,
            ),
            doc(
                "cjk-title-sub",
                "会议室无线投屏操作指南",
                "扫码连接即可开始演示。",
                1_700_000_200,
            ),
            doc(
                "cjk-exact",
                "无线投屏",
                "会议室大屏核心能力说明。",
                1_700_000_100,
            ),
        ];

        let exact_hits = search_documents(&docs, "无线投屏", 10);
        let exact_ids: Vec<&str> = exact_hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(
            exact_ids,
            vec!["cjk-exact", "cjk-title-sub", "cjk-body", "cjk-bigram"]
        );
        assert!(exact_hits[0].score > exact_hits[1].score);
        assert!(exact_hits[1].score > exact_hits[2].score);
        assert!(exact_hits[2].score > exact_hits[3].score);
        assert!(exact_hits[2].snippet.contains("无线投屏"));

        // Compound CJK query without spaces matches contiguous and bigram docs cleanly.
        let compound_hits = search_documents(&docs, "会议室投屏", 10);
        assert!(!compound_hits.is_empty());
        assert!(compound_hits.iter().any(|h| h.id == "cjk-title-sub"));
        assert!(compound_hits.iter().any(|h| h.id == "cjk-bigram"));

        // Single Chinese character search works cleanly.
        let single_char_hits = search_documents(&docs, "屏", 10);
        assert_eq!(single_char_hits.len(), 4);
    }

    #[test]
    fn search_mixed_cjk_english_and_multibyte_utf8_snippets() {
        let long_prefix = "会议室说明🚀".repeat(25);
        let long_suffix = "后续维护日志✅".repeat(25);
        let docs = vec![
            doc(
                "mixed-1",
                "会议室 Conference 投屏指南",
                &format!("{long_prefix}\n\tİSTANBUL 会议室Conference无线投屏验收\n{long_suffix}"),
                1_700_000_100,
            ),
            doc(
                "mixed-2",
                "Conference Overview",
                "English-only room schedule.",
                1_700_000_200,
            ),
        ];

        // Mixed unspaced CJK+ASCII query splits at script boundary and ranks mixed-1 first.
        let hits = search_documents(&docs, "会议室Conference", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, "mixed-1");
        assert!(hits[0].score > hits[1].score);
        assert!(hits[0].snippet.contains("Conference"));
        assert!(!hits[0].snippet.contains('\n'));
        assert!(hits[0].snippet.starts_with("..."));
        assert!(hits[0].snippet.ends_with("..."));

        // Turkish dotted capital İ casefold expands to 2 chars (`i` + `\u{0307}`);
        // verify case-insensitive matching and UTF-8 snippet slicing never panic.
        let turkish_hits = search_documents(&docs, "İstanbul", 10);
        assert_eq!(turkish_hits.len(), 1);
        assert!(turkish_hits[0].snippet.contains("İSTANBUL"));

        let suffix_hits = search_documents(&docs, "stanbul", 10);
        assert_eq!(suffix_hits.len(), 1);
        assert!(suffix_hits[0].snippet.contains("İSTANBUL"));
    }
}
