//! The same structured query language for the switcher and txt-mcp.
use crate::notes::{KeywordHit, Store};
use chrono::{DateTime, Local, NaiveDate};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Default)]
pub struct Query {
    words: Vec<String>,
    titles: Vec<String>,
    kind: Option<String>,
    before: Option<NaiveDate>,
    after: Option<NaiveDate>,
    pub structured: bool,
}

impl Query {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut q = Query::default();
        let mut quoted = false;
        let mut literal = false;
        let mut token = String::new();
        for c in input.trim().chars().chain([' ']) {
            if c == '"' {
                if !quoted && token.is_empty() {
                    literal = true;
                }
                quoted = !quoted;
                q.structured = true;
            } else if c.is_whitespace() && !quoted {
                if token.is_empty() {
                    literal = false;
                    continue;
                }
                let value = std::mem::take(&mut token).to_lowercase();
                if std::mem::take(&mut literal) {
                    q.words.push(value);
                    continue;
                }
                let (key, arg) = value.split_once(':').unwrap_or(("", ""));
                match key {
                    "title" | "type" | "before" | "after" if arg.trim().is_empty() => {
                        return Err(format!("Add a value after {key}:"))
                    }
                    "title" => q.titles.push(arg.into()),
                    "type" => {
                        let kind = match arg {
                            "md" | "markdown" => "md",
                            "txt" | "text" => "txt",
                            _ => return Err("Use type:md or type:txt".into()),
                        };
                        if q.kind.as_deref().is_some_and(|k| k != kind) {
                            return Err("Choose just one file type, md or txt.".into());
                        }
                        q.kind = Some(kind.into());
                    }
                    "before" | "after" => {
                        let day = NaiveDate::parse_from_str(arg, "%Y-%m-%d")
                            .map_err(|_| format!("Use {key}:YYYY-MM-DD with a valid date"))?;
                        if key == "after" {
                            q.after = Some(q.after.map_or(day, |d| d.max(day)));
                        } else {
                            q.before = Some(q.before.map_or(day, |d| d.min(day)));
                        }
                    }
                    _ => {
                        q.words.push(value);
                        continue;
                    }
                }
                q.structured = true;
            } else {
                token.push(c);
            }
        }
        if quoted {
            return Err("Close the quotation mark to search for a phrase.".into());
        }
        Ok(q)
    }

    pub fn search(&self, store: &Store, limit: usize) -> Result<Vec<KeywordHit>, String> {
        if self.words.is_empty()
            && self.titles.is_empty()
            && self.kind.is_none()
            && self.before.is_none()
            && self.after.is_none()
        {
            return Ok(Vec::new());
        }
        let phrase = self
            .titles
            .iter()
            .chain(&self.words)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let mut hits = Vec::new();
        for (note, body) in store.all()? {
            if self.kind.as_ref().is_some_and(|k| k != &note.kind) {
                continue;
            }
            if self.before.is_some() || self.after.is_some() {
                let Some(date) = DateTime::from_timestamp_millis(note.modified as i64) else {
                    continue;
                };
                let day = date.with_timezone(&Local).date_naive();
                if self.before.is_some_and(|d| day >= d) || self.after.is_some_and(|d| day <= d) {
                    continue;
                }
            }
            let title = note.title.to_lowercase();
            if !self.titles.iter().all(|t| title.contains(t)) {
                continue;
            }
            let file = note.file.to_lowercase();
            let text = body.to_lowercase();
            if !self
                .words
                .iter()
                .all(|w| title.contains(w) || text.contains(w) || file.contains(w))
            {
                continue;
            }
            let score = (
                title == phrase,
                title.starts_with(&phrase),
                self.words.iter().filter(|w| title.contains(*w)).count(),
            );
            let snippet = self
                .words
                .iter()
                .filter_map(|w| text.find(w))
                .min()
                .map(|at| crate::notes::around(&body, at))
                .unwrap_or_default();
            hits.push((score, KeywordHit { note, snippet }));
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        Ok(hits.into_iter().take(limit).map(|h| h.1).collect())
    }
}

pub fn backlinks(store: &Store, id: &str) -> Result<Vec<KeywordHit>, String> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\btxt://note/([a-z0-9_-]+)").unwrap());
    let mut links = Vec::new();
    for (note, body) in store.all()? {
        if note.id == id {
            continue;
        }
        if let Some(hit) = LINK
            .captures_iter(&body)
            .find(|c| c[1].eq_ignore_ascii_case(id))
        {
            links.push(KeywordHit {
                note,
                snippet: crate::notes::around(&body, hit.get(0).unwrap().start()),
            });
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_compose_with_phrases_and_dates() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("notes"), dir.path().join("support"));
        store
            .create(Some("Project A".into()), "red blue", "md")
            .unwrap();
        store
            .create(Some("Project A".into()), "red blue", "txt")
            .unwrap();
        store
            .create(Some("Project B".into()), "red and blue", "md")
            .unwrap();
        let hits = |query: &str| store.keyword_search(query, 50).unwrap().len();
        assert_eq!(
            hits(r#"title:"project a" type:md "red blue" after:2000-01-01 before:2100-01-01"#),
            1
        );
        assert_eq!(hits(r#""red blue""#), 2);
        assert_eq!(hits("title:red"), 0);
        assert_eq!(hits(r#""type:md""#), 0);
        assert_eq!(hits("\"\""), 0);
        assert_eq!(hits("type:txt"), 1);
        assert_eq!(hits("before:2000-01-01"), 0);
        assert!(Query::parse("after:2025-02-30").is_err());
        assert!(Query::parse("type:pdf").is_err());
    }

    #[test]
    fn references_are_unique_and_exact() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("n"), dir.path().join("s"));
        let note = s.create(None, "", "md").unwrap();
        let link = format!("txt://note/{}", note.meta.id);
        s.save(&note.meta.id, &link, None, &note.meta.revision)
            .unwrap();
        s.create(None, &format!("[Here]({link}) {link}"), "md")
            .unwrap();
        s.create(None, &format!("{link}extra"), "txt").unwrap();
        assert_eq!(backlinks(&s, &note.meta.id).unwrap().len(), 1);
    }

    #[test]
    fn repeated_filters_intersect_regardless_of_order() {
        let a =
            Query::parse("after:2026-06-01 after:2026-01-01 before:2026-07-01 before:2027-01-01")
                .unwrap();
        let b =
            Query::parse("before:2027-01-01 before:2026-07-01 after:2026-01-01 after:2026-06-01")
                .unwrap();
        assert_eq!(a.before, b.before);
        assert_eq!(a.after, b.after);
        assert_eq!(a.before.unwrap().to_string(), "2026-07-01");
        assert_eq!(a.after.unwrap().to_string(), "2026-06-01");
        assert_eq!(
            Query::parse("type:text type:txt").unwrap().kind.as_deref(),
            Some("txt")
        );
        assert!(Query::parse("type:markdown type:txt").is_err());
        assert!(Query::parse(r#""incomplete"#).is_err());
    }
}
