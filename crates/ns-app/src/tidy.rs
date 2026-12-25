//! Places the nodes in columns, following the signal from left to right.

use std::collections::{HashMap, HashSet};

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use ns_core::{Graph, NodeKind, PortKind};

const COLUMN_GAP: f32 = 80.0;
const NODE_GAP: f32 = 30.0;
/// Between chains, and between the lines of a folded chain.
const LINE_GAP: f32 = 80.0;
/// Around the nodes when they are all shown.
const MARGIN: f32 = 40.0;
/// Room left for a wire that skips a column.
const WIRE_HEIGHT: f32 = 10.0;
/// A graph shown at this zoom or more is not folded.
const READABLE: f32 = 0.7;
/// For a node not drawn yet.
const DEFAULT_SIZE: Vec2 = vec2(200.0, 100.0);
/// How much what is beside the main path pulls on it: enough to follow it,
/// not to bend it.
const FAINT: f64 = 1e-6;
const SWEEPS: usize = 12;

/// Zoom, 1 at most, at which an area of `size` is wholly shown in `window`.
pub fn zoom(size: Vec2, window: Vec2) -> f32 {
    (window / (size + Vec2::splat(2.0 * MARGIN)))
        .min_elem()
        .clamp(0.0, 1.0)
}

/// Where the top left corner of each node goes. The positions in `graph` are
/// those of the corners now; `window` is the size of the editor.
pub fn tidy(graph: &Graph, sizes: &HashMap<u32, Vec2>, window: Vec2) -> HashMap<u32, Pos2> {
    let size = |id: u32| sizes.get(&id).copied().unwrap_or(DEFAULT_SIZE);
    let (chains, lone) = groups(graph);
    let chains: Vec<Chain> = chains
        .iter()
        .map(|nodes| Chain::new(graph, nodes, &size))
        .collect();
    let widest = chains.iter().map(Chain::width).fold(0.0, f32::max);

    // Every way to fold the chains, for windows seen from ever further.
    let mut foldings: Vec<Vec<Vec<usize>>> = vec![vec![vec![]; chains.len()]];
    for step in 0..=80 {
        let limit = window.x / (1.0 - 0.01 * step as f32) - 2.0 * MARGIN;
        if limit < widest {
            let folds = chains.iter().map(|chain| chain.folds(limit)).collect();
            if !foldings.contains(&folds) {
                foldings.push(folds);
            }
        }
    }
    foldings.sort_by_key(|folds| folds.iter().map(Vec::len).sum::<usize>());

    let mut best: Option<(f32, HashMap<u32, Pos2>)> = None;
    for folds in foldings {
        let (places, bounds) = place(&chains, &folds, &lone, &size, window);
        let zoom = zoom(bounds, window);
        if best.as_ref().is_none_or(|(least, _)| zoom > least + 1e-3) {
            best = Some((zoom, places));
        }
        // The first one is not folded.
        if folds.iter().all(Vec::is_empty) && zoom >= READABLE {
            break;
        }
    }
    best.map(|(_, places)| places).unwrap_or_default()
}

/// The chains of wired nodes from top to bottom, then the nodes without wires
/// in reading order.
fn groups(graph: &Graph) -> (Vec<Vec<u32>>, Vec<u32>) {
    let mut neighbours: HashMap<u32, Vec<u32>> = HashMap::new();
    for wire in &graph.connections {
        let (from, to) = (wire.from.node, wire.to.node);
        neighbours.entry(from).or_default().push(to);
        neighbours.entry(to).or_default().push(from);
    }
    let mut nodes: Vec<_> = graph.nodes.iter().collect();
    nodes.sort_by(|a, b| {
        let key = |node: &ns_core::Node| (node.pos[1], node.pos[0]);
        let ((ay, ax), (by, bx)) = (key(a), key(b));
        ay.total_cmp(&by)
            .then(ax.total_cmp(&bx))
            .then(a.id.cmp(&b.id))
    });
    let (mut chains, mut lone) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for node in nodes {
        if !neighbours.contains_key(&node.id) {
            lone.push(node.id);
        } else if seen.insert(node.id) {
            let mut chain = vec![node.id];
            let mut next = 0;
            while let Some(id) = chain.get(next) {
                let new = neighbours[id].iter().filter(|&&id| seen.insert(id));
                let new: Vec<u32> = new.copied().collect();
                chain.extend(new);
                next += 1;
            }
            // Where the nodes are now only orders the chains.
            chain.sort_unstable();
            chains.push(chain);
        }
    }
    (chains, lone)
}

/// All chains and lone nodes with the chosen folds, and their overall size.
fn place(
    chains: &[Chain],
    folds: &[Vec<usize>],
    lone: &[u32],
    size: &impl Fn(u32) -> Vec2,
    window: Vec2,
) -> (HashMap<u32, Pos2>, Vec2) {
    let mut places = HashMap::new();
    let mut bounds = Vec2::ZERO;
    let mut top = 0.0;
    for (chain, folds) in chains.iter().zip(folds) {
        let mut start = 0;
        for end in folds.iter().copied().chain([chain.columns.len()]) {
            let line = chain.line(start, end);
            for (id, corner) in line {
                let corner = pos2(corner.x, corner.y + top);
                bounds = bounds.max(corner.to_vec2() + size(id));
                places.insert(id, corner);
            }
            top = (bounds.y + LINE_GAP).round();
            start = end;
        }
    }
    let limit = bounds.x.max(window.x - 2.0 * MARGIN);
    let mut left = 0.0;
    for &id in lone {
        let size = size(id);
        if left > 0.0 && left + size.x > limit {
            left = 0.0;
            top = (bounds.y + NODE_GAP).round();
        }
        places.insert(id, pos2(left, top));
        bounds = bounds.max(vec2(left, top) + size);
        left = (left + size.x + NODE_GAP).ceil();
    }
    (places, bounds)
}

/// A node, or the passage of a wire through a column.
struct Item {
    node: Option<u32>,
    size: Vec2,
    /// On the way of the sound or pictures to an output.
    main: bool,
}

/// A wire, or a part of one, between two neighbouring columns.
struct Link {
    from: usize,
    from_port: usize,
    to: usize,
    to_port: usize,
}

struct Chain {
    items: Vec<Item>,
    links: Vec<Link>,
    /// Links arriving at and leaving each item.
    before: Vec<Vec<usize>>,
    after: Vec<Vec<usize>>,
    /// Items from top to bottom.
    columns: Vec<Vec<usize>>,
}

impl Chain {
    fn new(graph: &Graph, nodes: &[u32], size: &impl Fn(u32) -> Vec2) -> Self {
        let wires = Wires::new(graph, nodes);
        let anchored = wires.anchored();
        let column = wires.columns(&anchored);
        let count = column.iter().max().map_or(0, |last| last + 1);
        let mut chain = Self {
            items: (0..nodes.len())
                .map(|index| Item {
                    node: Some(nodes[index]),
                    size: size(nodes[index]),
                    main: anchored[index] && !wires.control[index],
                })
                .collect(),
            links: vec![],
            before: vec![],
            after: vec![],
            columns: vec![vec![]; count],
        };

        // From the outputs back to the sources, then what hangs beside. The
        // inputs of a node are followed in order, so they end up in order.
        let mut placed = vec![false; nodes.len()];
        for beside in [false, true] {
            for (end, &anchored) in anchored.iter().enumerate() {
                if wires.after[end].is_empty() && anchored != beside {
                    chain.follow(&wires, &column, end, &mut placed);
                }
            }
        }
        // Everything is reached above, unless the graph has a loop, which the
        // editor refuses.
        for index in 0..nodes.len() {
            chain.follow(&wires, &column, index, &mut placed);
        }

        chain.before = vec![vec![]; chain.items.len()];
        chain.after = vec![vec![]; chain.items.len()];
        for (index, link) in chain.links.iter().enumerate() {
            chain.after[link.from].push(index);
            chain.before[link.to].push(index);
        }
        chain.uncross();
        chain
    }

    /// Adds `node` and all that leads to it at the bottom of their columns.
    fn follow(&mut self, wires: &Wires, column: &[usize], node: usize, placed: &mut [bool]) {
        if std::mem::replace(&mut placed[node], true) {
            return;
        }
        self.columns[column[node]].push(node);
        for &(from, from_port, to_port) in &wires.before[node] {
            // The passages of the wire, from the node back to its source.
            let (mut to, mut port) = (node, to_port);
            for passed in (column[from] + 1..column[node]).rev() {
                let item = self.items.len();
                self.items.push(Item {
                    node: None,
                    size: vec2(0.0, WIRE_HEIGHT),
                    main: false,
                });
                self.columns[passed].push(item);
                self.links.push(Link {
                    from: item,
                    from_port: 0,
                    to,
                    to_port: port,
                });
                (to, port) = (item, 0);
            }
            self.links.push(Link {
                from,
                from_port,
                to,
                to_port: port,
            });
            self.follow(wires, column, from, placed);
        }
    }

    /// Swaps neighbours in a column as long as fewer wires cross.
    fn uncross(&mut self) {
        let mut rank = vec![0; self.items.len()];
        for column in &self.columns {
            for (place, &item) in column.iter().enumerate() {
                rank[item] = place;
            }
        }
        for _ in 0..SWEEPS {
            let mut changed = false;
            for column in 0..self.columns.len() {
                for place in 1..self.columns[column].len() {
                    let (a, b) = (self.columns[column][place - 1], self.columns[column][place]);
                    if self.crossings(a, b, &rank) > self.crossings(b, a, &rank) {
                        self.columns[column].swap(place - 1, place);
                        (rank[a], rank[b]) = (place, place - 1);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Crossings between the wires of two items when `above` is above `below`.
    fn crossings(&self, above: usize, below: usize, rank: &[usize]) -> usize {
        let source = |&link: &usize| {
            let link = &self.links[link];
            (rank[link.from], link.from_port)
        };
        let target = |&link: &usize| {
            let link = &self.links[link];
            (rank[link.to], link.to_port)
        };
        let count = |a: Vec<(usize, usize)>, b: Vec<(usize, usize)>| {
            a.iter()
                .map(|a| b.iter().filter(|b| a > b).count())
                .sum::<usize>()
        };
        count(
            self.before[above].iter().map(source).collect(),
            self.before[below].iter().map(source).collect(),
        ) + count(
            self.after[above].iter().map(target).collect(),
            self.after[below].iter().map(target).collect(),
        )
    }

    fn column_width(&self, column: usize) -> f32 {
        let items = self.columns[column].iter();
        items
            .map(|&item| self.items[item].size.x)
            .fold(0.0, f32::max)
    }

    fn span(&self, start: usize, end: usize) -> f32 {
        let nodes: f32 = (start..end).map(|column| self.column_width(column)).sum();
        nodes + COLUMN_GAP * (end - start).saturating_sub(1) as f32
    }

    fn width(&self) -> f32 {
        self.span(0, self.columns.len())
    }

    /// Whether a single wire goes from the previous column to `column`.
    fn can_fold(&self, column: usize) -> bool {
        let arriving = self.columns[column]
            .iter()
            .map(|&item| self.before[item].len());
        arriving.sum::<usize>() == 1
    }

    /// The columns that start a new line, so that lines are not wider than
    /// `limit`, where the chain allows it.
    fn folds(&self, limit: f32) -> Vec<usize> {
        let mut folds = vec![];
        let mut start = 0;
        let mut last = None;
        for column in 1..self.columns.len() {
            if self.can_fold(column) {
                last = Some(column);
            }
            if self.span(start, column + 1) > limit
                && let Some(fold) = last.take()
            {
                folds.push(fold);
                start = fold;
            }
        }
        folds
    }

    /// The corners of the nodes of these columns, from (0, 0).
    fn line(&self, start: usize, end: usize) -> Vec<(u32, Pos2)> {
        let columns = &self.columns[start..end];
        let inside: HashSet<usize> = columns.iter().flatten().copied().collect();
        let mut tops = vec![0.0f64; self.items.len()];
        for column in columns {
            self.settle(column, &mut tops, |_| None);
        }
        let above = |links: &[usize], other: fn(&Link) -> usize, tops: &[f64]| {
            let (mut sum, mut weights) = (0.0, 0.0);
            for &link in links {
                let other = other(&self.links[link]);
                if inside.contains(&other) {
                    let weight = if self.items[other].main { 1.0 } else { FAINT };
                    sum += weight * tops[other];
                    weights += weight;
                }
            }
            (weights > 0.0).then_some(sum / weights)
        };
        for _ in 0..SWEEPS {
            for column in columns {
                let old = tops.clone();
                self.settle(column, &mut tops, |item| {
                    above(&self.before[item], |link| link.from, &old)
                });
            }
            for column in columns.iter().rev() {
                let old = tops.clone();
                self.settle(column, &mut tops, |item| {
                    above(&self.after[item], |link| link.to, &old)
                });
            }
        }
        // What hangs beside has not followed the last moves of its source.
        for column in columns {
            let old = tops.clone();
            self.settle(column, &mut tops, |item| {
                let beside = !self.items[item].main && self.after[item].is_empty();
                beside
                    .then(|| above(&self.before[item], |link| link.from, &old))
                    .flatten()
            });
        }

        let highest = inside
            .iter()
            .filter(|&&item| self.items[item].node.is_some())
            .map(|&item| tops[item])
            .fold(f64::INFINITY, f64::min);
        let mut places = vec![];
        let mut left = 0.0;
        for column in start..end {
            for &item in &self.columns[column] {
                if let Some(node) = self.items[item].node {
                    let top = (tops[item] - highest).round() as f32;
                    places.push((node, pos2(left, top)));
                }
            }
            left = (left + self.column_width(column) + COLUMN_GAP).ceil();
        }
        places
    }

    /// Moves the items of a column as close as possible to where they are
    /// `wanted`, or else to where they are, keeping their order and gaps.
    fn settle(&self, column: &[usize], tops: &mut [f64], wanted: impl Fn(usize) -> Option<f64>) {
        /// Items that touch each other.
        struct Block {
            sum: f64,
            weight: f64,
            items: usize,
        }
        let mut blocks: Vec<Block> = vec![];
        let mut offsets = vec![];
        let mut offset = 0.0;
        for &item in column {
            let weight = if self.items[item].main { 1.0 } else { FAINT };
            let top = wanted(item).unwrap_or(tops[item]) - offset;
            offsets.push(offset);
            offset += f64::from(self.items[item].size.y.ceil() + NODE_GAP);
            let mut block = Block {
                sum: weight * top,
                weight,
                items: 1,
            };
            while let Some(previous) =
                blocks.pop_if(|previous| previous.sum / previous.weight >= block.sum / block.weight)
            {
                block.sum += previous.sum;
                block.weight += previous.weight;
                block.items += previous.items;
            }
            blocks.push(block);
        }
        let mut place = 0;
        for block in blocks {
            for _ in 0..block.items {
                tops[column[place]] = block.sum / block.weight + offsets[place];
                place += 1;
            }
        }
    }
}

/// The wires of a chain, its nodes being numbered from 0.
struct Wires {
    /// (source, output, input) of the wires into each node, by input.
    before: Vec<Vec<(usize, usize, usize)>>,
    after: Vec<Vec<usize>>,
    output: Vec<bool>,
    /// Gives a control, not sound or pictures.
    control: Vec<bool>,
    /// Sources first.
    order: Vec<usize>,
}

impl Wires {
    fn new(graph: &Graph, nodes: &[u32]) -> Self {
        let numbers: HashMap<u32, usize> = nodes.iter().copied().zip(0..).collect();
        let mut before = vec![vec![]; nodes.len()];
        let mut after = vec![vec![]; nodes.len()];
        for wire in &graph.connections {
            if let (Some(&from), Some(&to)) =
                (numbers.get(&wire.from.node), numbers.get(&wire.to.node))
            {
                before[to].push((from, wire.from.port, wire.to.port));
                after[from].push(to);
            }
        }
        for wires in &mut before {
            wires.sort_unstable_by_key(|&(_, _, input)| input);
        }
        let (mut output, mut control) = (vec![false; nodes.len()], vec![false; nodes.len()]);
        for node in &graph.nodes {
            if let Some(&index) = numbers.get(&node.id) {
                output[index] = matches!(node.kind, NodeKind::Output | NodeKind::VideoOutput);
                control[index] =
                    node.kind.outputs() > 0 && node.kind.output_kind(0) == PortKind::Control;
            }
        }
        let mut missing: Vec<usize> = before.iter().map(Vec::len).collect();
        let mut order: Vec<usize> = (0..nodes.len()).filter(|&n| missing[n] == 0).collect();
        let mut next = 0;
        while let Some(&node) = order.get(next) {
            for &to in &after[node] {
                missing[to] -= 1;
                if missing[to] == 0 {
                    order.push(to);
                }
            }
            next += 1;
        }
        Self {
            before,
            after,
            output,
            control,
            order,
        }
    }

    /// The nodes that lead to an output, or to any end if there is none.
    fn anchored(&self) -> Vec<bool> {
        let mut anchored = if self.output.contains(&true) {
            self.output.clone()
        } else {
            self.after.iter().map(Vec::is_empty).collect()
        };
        for &node in self.order.iter().rev() {
            anchored[node] |= self.after[node].iter().any(|&to| anchored[to]);
        }
        anchored
    }

    fn columns(&self, anchored: &[bool]) -> Vec<usize> {
        let mut columns = vec![0; self.before.len()];
        let after_sources = |node: usize, columns: &[usize]| {
            let sources = self.before[node].iter();
            sources.map(|&(from, ..)| columns[from] + 1).max()
        };
        for &node in &self.order {
            columns[node] = after_sources(node, &columns).unwrap_or(0);
        }
        // Next to what they feed.
        for &node in self.order.iter().rev().filter(|&&node| anchored[node]) {
            let targets = self.after[node].iter().filter(|&&to| anchored[to]);
            if let Some(nearest) = targets.map(|&to| columns[to]).min() {
                columns[node] = nearest.saturating_sub(1);
            }
        }
        // Next to what they show.
        for &node in self.order.iter().filter(|&&node| !anchored[node]) {
            columns[node] = after_sources(node, &columns).unwrap_or(0);
        }
        for &node in self.order.iter().rev() {
            if !anchored[node]
                && self.before[node].is_empty()
                && let Some(nearest) = self.after[node].iter().map(|&to| columns[to]).min()
            {
                columns[node] = nearest.saturating_sub(1);
            }
        }
        let first = columns.iter().copied().min().unwrap_or(0);
        columns.iter().map(|column| column - first).collect()
    }
}

/// The area that these nodes cover.
pub fn bounds(rects: impl IntoIterator<Item = Rect>) -> Rect {
    rects
        .into_iter()
        .fold(Rect::NOTHING, |bounds, rect| bounds.union(rect))
}

#[cfg(test)]
mod tests {
    use ns_core::{Connection, Node, Port};

    use super::*;
    use crate::viewer::default_kinds;

    const WINDOW: Vec2 = vec2(1200.0, 700.0);
    const SIZE: Vec2 = vec2(200.0, 100.0);

    fn kind(wanted: impl Fn(&NodeKind) -> bool) -> NodeKind {
        default_kinds().into_iter().find(wanted).expect("a kind")
    }

    fn file() -> NodeKind {
        kind(|kind| matches!(kind, NodeKind::File { .. }))
    }

    fn gain() -> NodeKind {
        kind(|kind| matches!(kind, NodeKind::Gain { .. }))
    }

    /// Wires are (source, target, input).
    fn graph(kinds: Vec<NodeKind>, wires: &[(u32, u32, usize)]) -> Graph {
        let nodes = kinds.into_iter().zip(0..).map(|(kind, id)| Node {
            id,
            kind,
            // From bottom to top, to have something to tidy.
            pos: [0.0, -(id as f32)],
            disabled: false,
        });
        let graph = Graph {
            nodes: nodes.collect(),
            connections: wires
                .iter()
                .map(|&(from, to, port)| Connection {
                    from: Port {
                        node: from,
                        port: 0,
                    },
                    to: Port { node: to, port },
                })
                .collect(),
            ..Graph::default()
        };
        graph.validate().expect("a valid graph");
        graph
    }

    fn run(graph: &Graph, window: Vec2) -> Vec<Pos2> {
        let sizes = graph.nodes.iter().map(|node| (node.id, SIZE)).collect();
        let places = tidy(graph, &sizes, window);
        graph.nodes.iter().map(|node| places[&node.id]).collect()
    }

    /// A file, `effects` gains and an output.
    fn chain(effects: u32) -> Graph {
        let mut kinds = vec![file()];
        kinds.extend((0..effects).map(|_| gain()));
        kinds.push(NodeKind::Output);
        let wires: Vec<_> = (0..=effects).map(|id| (id, id + 1, 0)).collect();
        graph(kinds, &wires)
    }

    #[test]
    fn a_chain_is_a_straight_line() {
        let places = run(&chain(2), WINDOW);
        let expected: Vec<_> = (0..4).map(|n| pos2(280.0 * n as f32, 0.0)).collect();
        assert_eq!(places, expected);
    }

    #[test]
    fn sources_are_next_to_what_they_feed_in_input_order() {
        // 0 > 1 > 2 > mixer 5, 3 into input 1, 4 into input 2.
        let mixer = NodeKind::Mixer { inputs: 3 };
        let kinds = vec![
            file(),
            gain(),
            gain(),
            file(),
            file(),
            mixer,
            NodeKind::Output,
        ];
        let wires = [
            (0, 1, 0),
            (1, 2, 0),
            (2, 5, 0),
            (4, 5, 1),
            (3, 5, 2),
            (5, 6, 0),
        ];
        let places = run(&graph(kinds, &wires), WINDOW);
        assert_eq!(places[2].x, places[3].x);
        assert_eq!(places[2].x, places[4].x);
        assert!(places[2].y < places[4].y && places[4].y < places[3].y);
        assert!(places[2].x < places[5].x);
    }

    #[test]
    fn controls_are_under_the_sound() {
        let lfo = kind(|kind| matches!(kind, NodeKind::Lfo { .. }));
        let kinds = vec![lfo, file(), gain(), gain(), NodeKind::Output];
        let wires = [(1, 2, 0), (2, 3, 0), (0, 3, 1), (3, 4, 0)];
        let places = run(&graph(kinds, &wires), WINDOW);
        assert_eq!(places[0].x, places[2].x);
        assert!(places[0].y > places[2].y);
        // The sound still goes straight.
        for id in 2..=4 {
            assert_eq!(places[id].y, places[1].y, "{id}");
        }
    }

    #[test]
    fn views_beside_stay_next_to_their_source() {
        let kinds = vec![NodeKind::Waveform, file(), gain(), gain(), NodeKind::Output];
        let wires = [(1, 0, 0), (1, 2, 0), (2, 3, 0), (3, 4, 0)];
        let places = run(&graph(kinds, &wires), WINDOW);
        assert_eq!(places[0].x, places[2].x);
        assert!(places[0].y > places[2].y);
        assert_eq!(places[1].y, places[4].y);
    }

    #[test]
    fn chains_are_stacked_above_lone_nodes() {
        let kinds = vec![
            NodeKind::Meter,
            file(),
            NodeKind::Output,
            file(),
            NodeKind::Output,
            gain(),
        ];
        let places = run(&graph(kinds, &[(1, 2, 0), (3, 4, 0)]), WINDOW);
        // The second chain was above the first.
        assert_eq!(places[3], pos2(0.0, 0.0));
        assert_eq!(places[1], pos2(0.0, 180.0));
        // In the order they had.
        assert_eq!(places[5], pos2(0.0, 360.0));
        assert_eq!(places[0], pos2(230.0, 360.0));
    }

    #[test]
    fn long_chains_are_folded_to_be_seen_larger() {
        let graph = chain(15);
        let places = run(&graph, WINDOW);
        let lines: HashSet<i32> = places.iter().map(|place| place.y as i32).collect();
        assert!(lines.len() > 1);
        let size = bounds(places.iter().map(|&p| Rect::from_min_size(p, SIZE))).size();
        assert!(zoom(size, WINDOW) > 2.0 * zoom(vec2(280.0 * 17.0 - 80.0, 100.0), WINDOW));
        // Not when it is readable on one line.
        let places = run(&graph, vec2(3500.0, 700.0));
        assert!(places.iter().all(|place| place.y == 0.0));
    }

    #[test]
    fn parallel_tracks_are_not_folded() {
        // Two files through six gains each into a mixer and an output.
        let mut kinds = vec![file(), file()];
        let mut wires = vec![];
        for id in 2..14 {
            kinds.push(gain());
            wires.push((id - 2, id, 0));
        }
        kinds.extend([NodeKind::Mixer { inputs: 2 }, NodeKind::Output]);
        wires.extend([(12, 14, 0), (13, 14, 1), (14, 15, 0)]);
        let places = run(&graph(kinds, &wires), vec2(600.0, 2000.0));
        for (from, to) in wires.iter().map(|&(from, to, _)| (from, to)) {
            if to < 15 {
                assert!(places[from as usize].x < places[to as usize].x);
            }
        }
    }

    #[test]
    fn any_graph_is_clear_and_stays_as_tidied() {
        let mut seed = 1u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        for round in 0..300 {
            let count = 1 + random(25);
            let mut kinds = vec![];
            let mut wires = vec![];
            for id in 0..count {
                let kind = match random(6) {
                    0 | 1 => file(),
                    2 => NodeKind::Mixer { inputs: 3 },
                    3 => NodeKind::Output,
                    _ => gain(),
                };
                // The control input of a gain takes no sound.
                let inputs = if matches!(kind, NodeKind::Gain { .. }) {
                    1
                } else {
                    kind.inputs()
                };
                for input in 0..inputs {
                    let from = random(count);
                    if from < id && !matches!(kinds[from as usize], NodeKind::Output) {
                        wires.push((from, id, input));
                    }
                }
                kinds.push(kind);
            }
            let mut graph = graph(kinds, &wires);
            let mut sizes = HashMap::new();
            for node in &mut graph.nodes {
                node.pos = [random(2000) as f32, random(2000) as f32];
                let size = vec2(100.5 + random(300) as f32, 40.25 + random(200) as f32);
                sizes.insert(node.id, size);
            }

            let places = tidy(&graph, &sizes, WINDOW);
            assert_eq!(places.len(), count as usize);
            let rect = |id: u32| Rect::from_min_size(places[&id], sizes[&id]);
            for a in 0..count {
                for b in 0..a {
                    let apart = rect(a).expand(NODE_GAP / 2.0 - 1.0);
                    assert!(!apart.intersects(rect(b)), "round {round}: {a} on {b}");
                }
            }
            for &(from, to, _) in &wires {
                let (from, to) = (rect(from), rect(to));
                // To the right, or down to the next line.
                assert!(
                    from.right() < to.left() || from.top() < to.top(),
                    "round {round}: {from} to {to}"
                );
            }
            for node in &mut graph.nodes {
                node.pos = places[&node.id].into();
            }
            assert_eq!(tidy(&graph, &sizes, WINDOW), places, "round {round}");
        }
    }
}
