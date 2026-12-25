//! What a project says about its result: a title, an author, chapters...

use serde::{Deserialize, Serialize};

/// Chapters nearer than this are the same one, in seconds.
const SAME: f64 = 0.1;

/// Written in the exported files. Empty texts are left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub year: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub genre: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// The path of an image, empty if there is none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cover: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    /// Where it starts in the result, in seconds. It ends where the next one
    /// starts.
    pub time: f64,
    pub title: String,
}

impl Info {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Puts the chapters in the order of their times.
    pub fn sort(&mut self) {
        self.chapters.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Adds a chapter, unless one already starts there. Returns whether it did.
    pub fn add_chapter(&mut self, time: f64, title: String) -> bool {
        let taken = |chapter: &Chapter| (chapter.time - time).abs() < SAME;
        if self.chapters.iter().any(taken) {
            return false;
        }
        self.chapters.push(Chapter { time, title });
        self.sort();
        true
    }

    /// The chapters of a result that lasts `seconds`, in order. Those that
    /// start after its end are left out.
    pub fn chapters_within(&self, seconds: f64) -> Vec<Chapter> {
        let mut info = self.clone();
        info.chapters.retain(|chapter| chapter.time < seconds);
        for chapter in &mut info.chapters {
            chapter.time = chapter.time.max(0.0);
        }
        info.sort();
        info.chapters
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Graph;

    #[test]
    fn chapters_stay_in_order_and_apart() {
        let mut info = Info::default();
        assert!(info.add_chapter(5.0, "b".into()));
        assert!(info.add_chapter(1.0, "a".into()));
        assert!(!info.add_chapter(5.05, "c".into()));
        info.chapters.push(Chapter {
            time: 0.5,
            title: "first".into(),
        });
        let titles = |chapters: &[Chapter]| -> Vec<String> {
            chapters.iter().map(|c| c.title.clone()).collect()
        };
        assert_eq!(titles(&info.chapters_within(10.0)), ["first", "a", "b"]);
        assert_eq!(titles(&info.chapters_within(5.0)), ["first", "a"]);
    }

    #[test]
    fn projects_only_have_information_if_there_is_some() {
        let mut graph = Graph::default();
        let json = serde_json::to_string(&graph).unwrap();
        assert_eq!(json, r#"{"nodes":[],"connections":[]}"#);
        assert_eq!(serde_json::from_str::<Graph>(&json).unwrap(), graph);
        graph.info.title = "Un été".into();
        graph.info.add_chapter(1.5, "Début".into());
        let json = serde_json::to_string(&graph).unwrap();
        assert!(!json.contains("album"), "{json}");
        assert_eq!(serde_json::from_str::<Graph>(&json).unwrap(), graph);
        // It is that of the project, whatever is disabled.
        assert_eq!(graph.active().info, graph.info);
    }
}
