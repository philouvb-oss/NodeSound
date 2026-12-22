//! The searchable list of nodes opened by typing "a" over an empty part of the
//! editor.

use eframe::egui::{self, Key, Modifiers, Pos2};
use ns_core::NodeKind;
use rust_i18n::t;

use crate::viewer::{default_kinds, name};

pub struct QuickAdd {
    /// Where the list opens, on screen.
    screen: Pos2,
    /// Where the chosen node goes, in the graph.
    graph: Pos2,
    search: String,
    /// Index among the matching nodes.
    selected: usize,
}

/// What the list asks for after a frame.
pub enum Outcome {
    Stay,
    Close,
    Add(NodeKind, Pos2),
}

impl QuickAdd {
    pub fn new(screen: Pos2, graph: Pos2) -> Self {
        Self {
            screen,
            graph,
            search: String::new(),
            selected: 0,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        // Taken before the text field, which would use them.
        let (up, down, enter, escape) = ctx.input_mut(|input| {
            let mut pressed = |key| input.consume_key(Modifiers::NONE, key);
            (
                pressed(Key::ArrowUp),
                pressed(Key::ArrowDown),
                pressed(Key::Enter),
                pressed(Key::Escape),
            )
        });
        if escape {
            return Outcome::Close;
        }
        let mut outcome = Outcome::Stay;
        let area = egui::Area::new(egui::Id::unique("quick_add"))
            .order(egui::Order::Foreground)
            .fixed_pos(self.screen)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(220.0);
                    let field = egui::TextEdit::singleline(&mut self.search)
                        .hint_text(t!("quick_add.search"))
                        .desired_width(f32::INFINITY);
                    let field = ui.add(field);
                    field.request_focus();
                    if field.changed() {
                        self.selected = 0;
                    }

                    let mut kinds = matching(&self.search);
                    let last = kinds.len().saturating_sub(1);
                    if down {
                        self.selected += 1;
                    }
                    if up {
                        self.selected = self.selected.saturating_sub(1);
                    }
                    self.selected = self.selected.min(last);
                    if enter && !kinds.is_empty() {
                        outcome = Outcome::Add(kinds.swap_remove(self.selected), self.graph);
                        return;
                    }
                    if kinds.is_empty() {
                        ui.weak(t!("quick_add.none"));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (index, kind) in kinds.into_iter().enumerate() {
                                let selected = index == self.selected;
                                let item = ui.selectable_label(selected, name(&kind));
                                if selected && (up || down) {
                                    item.scroll_to_me(None);
                                }
                                if item.clicked() {
                                    outcome = Outcome::Add(kind, self.graph);
                                }
                            }
                        });
                });
            });
        if matches!(outcome, Outcome::Stay) && area.response.clicked_elsewhere() {
            return Outcome::Close;
        }
        outcome
    }
}

/// The nodes whose name contains `search`, those starting with it first.
fn matching(search: &str) -> Vec<NodeKind> {
    let search = fold(search.trim());
    let mut kinds: Vec<(bool, NodeKind)> = default_kinds()
        .into_iter()
        .filter_map(|kind| {
            let name = fold(&name(&kind));
            name.contains(&search)
                .then(|| (!name.starts_with(&search), kind))
        })
        .collect();
    // Stable: the menu order is kept otherwise.
    kinds.sort_by_key(|&(inside, _)| inside);
    kinds.into_iter().map(|(_, kind)| kind).collect()
}

/// Lowercase without accents, so that "rever" finds "Réverbération".
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|letter| match letter {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_case_and_accents() {
        assert_eq!(fold("Réverbération"), "reverberation");
        assert_eq!(fold("Égaliseur"), "egaliseur");
    }

    #[test]
    fn an_empty_search_lists_every_node() {
        assert_eq!(matching("  "), default_kinds());
        assert!(matching("no such node").is_empty());
    }
}
