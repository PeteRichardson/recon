//! Code items from a tree-sitter syntax tree (#757, ADR 0024), for each
//! language recon has a grammar for. A language with no entry in
//! [`grammar`] keeps the syntect scan.

use super::{CodeItems, Extent, Kind, KindSet, MAX_LINE_BYTES, METHOD_HOLDERS, Name};
use crate::lines::Lines;
use crate::views::read::MAX_PREVIEW_BYTES;
use std::collections::HashMap;
use std::sync::LazyLock;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

/// A tree-sitter grammar and recon's query for its code items.
struct Grammar {
    language: Language,
    query: Query,
    /// The kind of each capture of `query`, by its index. `@name` has none.
    kinds: Vec<Option<Kind>>,
    /// The index of `@name`.
    name: u32,
}

impl Grammar {
    fn new(language: Language, source: &str) -> Self {
        let query = Query::new(&language, source).expect("recon's query compiles");
        let kinds = query
            .capture_names()
            .iter()
            .map(|capture| {
                Kind::ALL
                    .into_iter()
                    .find(|kind| kind.singular() == *capture)
            })
            .collect();
        let name = query
            .capture_index_for_name("name")
            .expect("recon's query captures names");
        Self {
            language,
            query,
            kinds,
            name,
        }
    }
}

static RUST: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_rust::LANGUAGE.into(),
        include_str!("queries/rust.scm"),
    )
});

/// The detection map: the tree-sitter grammar for the syntect grammar
/// named `syntax`, if recon has one.
fn grammar(syntax: &str) -> Option<&'static Grammar> {
    match syntax {
        "Rust" => Some(&RUST),
        _ => None,
    }
}

/// One code item the query found.
struct Item<'tree> {
    kind: Kind,
    node: Node<'tree>,
    name: Option<Node<'tree>>,
}

/// The code items of `lines`, read as the language of the syntect grammar
/// named `syntax`. `None` when recon has no tree-sitter grammar for it, or
/// when the text is over the 10 MiB a preview reads: a parse holds the
/// whole tree in memory at once, as the syntect scan does not.
pub(super) fn code_items(syntax: &str, lines: &Lines) -> Option<CodeItems> {
    let grammar = grammar(syntax)?;
    let text = lines
        .text()
        .filter(|text| text.len() as u64 <= MAX_PREVIEW_BYTES)?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.language)
        .expect("a bundled grammar has an ABI the runtime reads");
    // No tree only when a parse is cancelled, which recon never asks for.
    let tree = parser.parse(text, None)?;
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&grammar.query, tree.root_node(), text.as_bytes());
    // Each pattern captures a different type of node, at most one time, so
    // no node is two items.
    let mut items = Vec::new();
    let mut by_node = HashMap::new();
    while let Some(found) = matches.next() {
        let mut item = None;
        let mut name = None;
        for capture in found.captures() {
            if capture.index == grammar.name {
                name = Some(capture.node);
            } else if let Some(kind) = grammar.kinds[capture.index as usize] {
                item = Some((kind, capture.node));
            }
        }
        let Some((kind, node)) = item else { continue };
        by_node.insert(node.id(), items.len());
        items.push(Item { kind, node, name });
    }

    let holders = KindSet::of(&METHOD_HOLDERS);
    let mut kinds = vec![KindSet::EMPTY; lines.len()];
    let mut names = Vec::new();
    let mut extents = Vec::new();
    for item in &items {
        let start = item.name.unwrap_or(item.node).start_position();
        if lines.line(start.row).len() > MAX_LINE_BYTES {
            continue;
        }
        // A function is a method when the code item nearest around it is
        // one of `METHOD_HOLDERS` (#769).
        let kind = if item.kind == Kind::Function
            && holder(item.node, &by_node).is_some_and(|at| holders.contains(items[at].kind))
        {
            Kind::Method
        } else {
            item.kind
        };
        kinds[start.row].insert(kind);
        let end = item.node.end_position().row;
        if end > start.row {
            extents.push(Extent {
                start: start.row,
                end,
            });
        }
        if let Some(name) = item.name.and_then(head) {
            names.push((
                start,
                Name {
                    row: start.row,
                    kind,
                    text: name
                        .utf8_text(text.as_bytes())
                        .unwrap_or_default()
                        .to_owned(),
                },
            ));
        }
    }
    names.sort_by_key(|&(start, _)| start);
    // An inner extent ends before the one that holds it, or on the same
    // line and starts after it.
    extents.sort_by_key(|extent| (extent.end, std::cmp::Reverse(extent.start)));
    Some(CodeItems {
        kinds,
        extents,
        keeps_end_lines: true,
        names: names.into_iter().map(|(_, name)| name).collect(),
    })
}

/// The identifier that names a type: `App` for `&mut App<'_>`, `Rc` for
/// `std::rc::Rc<T>`. Other names are their own identifier. `None` for a
/// type with no one name, such as a tuple.
fn head(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        node = match node.kind() {
            "reference_type" | "pointer_type" | "generic_type" => {
                node.child_by_field_name("type")?
            }
            "scoped_type_identifier" | "scoped_identifier" => node.child_by_field_name("name")?,
            "identifier" | "type_identifier" | "primitive_type" | "metavariable" => {
                return Some(node);
            }
            _ => return None,
        };
    }
}

/// The index in `by_node` of the code item nearest around `node`.
fn holder(node: Node<'_>, by_node: &HashMap<usize, usize>) -> Option<usize> {
    std::iter::successors(node.parent(), Node::parent)
        .find_map(|node| by_node.get(&node.id()).copied())
}
