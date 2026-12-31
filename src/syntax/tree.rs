//! Code items from a tree-sitter syntax tree (#757, ADR 0024), for each
//! language recon has a grammar for. A language with no entry in
//! [`grammar`] keeps the syntect scan.

use super::{
    CodeItems, Docstring, Extent, Kind, KindSet, Lead, MAX_LINE_BYTES, METHOD_HOLDERS, Name,
};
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
    /// Whether the last line of a code item closes it, as a brace does: see
    /// [`CodeItems::keeps_end_lines`].
    keeps_end_lines: bool,
    /// Whether a def or class can have a docstring in its lead (#788).
    docstrings: bool,
    /// What the language puts between a parent and a name in it (#796).
    separator: &'static str,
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
            keeps_end_lines: true,
            docstrings: false,
            separator: ".",
        }
    }
}

static RUST: LazyLock<Grammar> = LazyLock::new(|| Grammar {
    separator: "::",
    ..Grammar::new(
        tree_sitter_rust::LANGUAGE.into(),
        include_str!("queries/rust.scm"),
    )
});

static C: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_c::LANGUAGE.into(),
        include_str!("queries/c.scm"),
    )
});

/// C++ has each C code item, so its query is the C query and then its own.
static CPP: LazyLock<Grammar> = LazyLock::new(|| Grammar {
    separator: "::",
    ..Grammar::new(
        tree_sitter_cpp::LANGUAGE.into(),
        concat!(
            include_str!("queries/c.scm"),
            include_str!("queries/cpp.scm")
        ),
    )
});

static PYTHON: LazyLock<Grammar> = LazyLock::new(|| Grammar {
    // No line closes a Python code item.
    keeps_end_lines: false,
    docstrings: true,
    ..Grammar::new(
        tree_sitter_python::LANGUAGE.into(),
        include_str!("queries/python.scm"),
    )
});

static GO: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_go::LANGUAGE.into(),
        include_str!("queries/go.scm"),
    )
});

static JAVA: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_java::LANGUAGE.into(),
        include_str!("queries/java.scm"),
    )
});

/// JavaScript and TypeScript share most code items, so each query is the
/// shared query and then its own.
static JAVASCRIPT: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_javascript::LANGUAGE.into(),
        concat!(
            include_str!("queries/ecma.scm"),
            include_str!("queries/javascript.scm")
        ),
    )
});

const TYPESCRIPT_QUERY: &str = concat!(
    include_str!("queries/ecma.scm"),
    include_str!("queries/typescript.scm")
);

static TYPESCRIPT: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        TYPESCRIPT_QUERY,
    )
});

/// TSX is TypeScript that reads JSX too, with the same code items.
static TSX: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_typescript::LANGUAGE_TSX.into(),
        TYPESCRIPT_QUERY,
    )
});

static SWIFT: LazyLock<Grammar> = LazyLock::new(|| {
    Grammar::new(
        tree_sitter_swift::LANGUAGE.into(),
        include_str!("queries/swift.scm"),
    )
});

/// The detection map: the tree-sitter grammar for the syntect grammar
/// named `syntax`, if recon has one.
fn grammar(syntax: &str) -> Option<&'static Grammar> {
    match syntax {
        "Rust" => Some(&RUST),
        "C" => Some(&C),
        "C++" => Some(&CPP),
        "Python" => Some(&PYTHON),
        "Go" => Some(&GO),
        "Java" => Some(&JAVA),
        // A `.js` file gets JavaScript (Babel), and a `bun` script plain
        // JavaScript.
        "JavaScript" | "JavaScript (Babel)" => Some(&JAVASCRIPT),
        "TypeScript" => Some(&TYPESCRIPT),
        "TypeScriptReact" => Some(&TSX),
        "Swift" => Some(&SWIFT),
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
    // A pattern can match one node more than one time, as the C constant
    // pattern does once for each qualifier of `constexpr const`; the first
    // match makes the item. Two patterns can match one node too: a
    // JavaScript `const` with a function value is only a function.
    let mut items: Vec<Item<'_>> = Vec::new();
    let mut by_node = HashMap::<usize, usize>::new();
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
        if (kind == Kind::Constant && in_body(node)) || dead(node, text) {
            continue;
        }
        let item = Item { kind, node, name };
        match by_node.get(&node.id()) {
            Some(&at) if items[at].kind == Kind::Constant && kind != Kind::Constant => {
                items[at] = item;
            }
            Some(_) => {}
            None => {
                by_node.insert(node.id(), items.len());
                items.push(item);
            }
        }
    }

    let lead_rows = LeadRows::of(tree.root_node(), text, lines.len());
    let mut leads = Vec::new();
    let holders = KindSet::of(&METHOD_HOLDERS);
    let mut kinds = vec![KindSet::EMPTY; lines.len()];
    let mut names = Vec::new();
    let mut extents = Vec::new();
    for item in &items {
        if is_value(item, &items, &by_node) {
            continue;
        }
        let start = item.name.unwrap_or(item.node).start_position();
        if lines.line(start.row).len() > MAX_LINE_BYTES {
            continue;
        }
        let name = item.name.and_then(head);
        // A function is a method when the code item nearest around it is
        // one of `METHOD_HOLDERS` (#769), or when it is defined out of its
        // class, as `Db::open` is. A function in a C++ namespace has the
        // same form, `store::open`, and is a method too: the tree does not
        // tell a class from a namespace.
        let qualified = name.and_then(qualified).is_some();
        let kind = if item.kind == Kind::Function
            && (qualified
                || holder(item.node, &by_node).is_some_and(|at| holders.contains(items[at].kind)))
        {
            Kind::Method
        } else {
            item.kind
        };
        kinds[start.row].insert(kind);
        let docstring = if grammar.docstrings {
            docstring(item.node, lines, start.row)
        } else {
            None
        };
        leads.extend(lead_rows.lead(
            item.node.start_position().row.min(start.row),
            start.row,
            docstring,
        ));
        // A node that ends at the start of a row, as a C `#define` takes its
        // newline, ends on the row before.
        let end = item.node.end_position();
        let end = if end.column == 0 && end.row > start.row {
            end.row - 1
        } else {
            end.row
        };
        if end > start.row {
            extents.push(Extent {
                start: start.row,
                end,
            });
        }
        if let Some(name) = name {
            names.push((
                start,
                Name {
                    row: start.row,
                    end,
                    kind,
                    text: name_text(name, text).to_owned(),
                    parent: parent(item, &items, &by_node, text)
                        .map(|parent| parent + grammar.separator)
                        .unwrap_or_default(),
                },
            ));
        }
    }
    names.sort_by_key(|&(start, _)| start);
    // An inner extent ends before the one that holds it, or on the same
    // line and starts after it.
    extents.sort_by_key(|extent| (extent.end, std::cmp::Reverse(extent.start)));
    // Two code items on one line, as a Swift `extension` and its first
    // member can be, share one lead.
    leads.sort_by_key(|lead: &Lead| lead.row);
    leads.dedup_by_key(|lead| lead.row);
    Some(CodeItems {
        kinds,
        extents,
        keeps_end_lines: grammar.keeps_end_lines,
        names: names.into_iter().map(|(_, name)| name).collect(),
        leads,
    })
}

/// Which lines hold only a comment, and which hold only an attribute, an
/// annotation or a decorator: the lines a lead comment (#783) is made of.
struct LeadRows {
    comment: Vec<bool>,
    attribute: Vec<bool>,
}

impl LeadRows {
    /// The node kinds that make an attribute line. A comment is any named
    /// node whose kind ends in `comment`, as each grammar's `extras` name it.
    const ATTRIBUTES: [&'static str; 5] = [
        "attribute_item",
        "inner_attribute_item",
        "decorator",
        "marker_annotation",
        "annotation",
    ];

    fn of(root: Node<'_>, text: &str, rows: usize) -> Self {
        let mut found = Self {
            comment: vec![false; rows],
            attribute: vec![false; rows],
        };
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            let is_comment = node.is_named() && node.kind().ends_with("comment");
            if !is_comment && !Self::ATTRIBUTES.contains(&node.kind()) {
                let mut cursor = node.walk();
                stack.extend(node.children(&mut cursor));
                continue;
            }
            if !alone_on_its_lines(node, text) {
                continue;
            }
            let marks = if is_comment {
                &mut found.comment
            } else {
                &mut found.attribute
            };
            let end = last_row(node).min(rows.saturating_sub(1));
            if let Some(span) = marks.get_mut(node.start_position().row..=end) {
                span.fill(true);
            }
        }
        found
    }

    /// The lead of the code item whose name is on `row` and whose node
    /// starts on `top`: the comment and attribute lines directly above
    /// `top`, the lines from `top` to `row`, and its `docstring`. `None`
    /// when it has no comment line and no docstring.
    fn lead(&self, top: usize, row: usize, docstring: Option<Docstring>) -> Option<Lead> {
        let mut first = top;
        while first > 0 && (self.comment[first - 1] || self.attribute[first - 1]) {
            first -= 1;
        }
        let comments: Vec<usize> = (first..row).filter(|&at| self.comment[at]).collect();
        (!comments.is_empty() || docstring.is_some()).then_some(Lead {
            row,
            first,
            comments,
            docstring,
        })
    }
}

/// The docstring of the Python def or class `node`, whose name is on
/// `row` (#788): a string that is the first statement of its body, on a
/// line after `row`.
fn docstring(node: Node<'_>, lines: &Lines, row: usize) -> Option<Docstring> {
    if !matches!(node.kind(), "function_definition" | "class_definition") {
        return None;
    }
    let body = node.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let statement = body
        .named_children(&mut cursor)
        .find(|child| !child.kind().ends_with("comment"))?;
    let string = statement.named_child(0)?;
    if statement.kind() != "expression_statement"
        || statement.named_child_count() != 1
        || string.kind() != "string"
    {
        return None;
    }
    let first = string.start_position().row;
    let last = last_row(string);
    if first <= row {
        return None;
    }
    // A line with only the quotes, and a prefix such as `r`, says nothing.
    let quotes_only = |at: usize| {
        let line = lines.line(at);
        let text = line
            .trim()
            .trim_start_matches(|c: char| c.is_ascii_alphabetic());
        text == "\"\"\"" || text == "'''"
    };
    let counted = (first..=last)
        .filter(|&at| !((at == first || at == last) && first < last && quotes_only(at)))
        .collect();
    Some(Docstring {
        first,
        last,
        counted,
    })
}

/// Whether nothing but white space is on the lines of `node` before it
/// and after it.
fn alone_on_its_lines(node: Node<'_>, text: &str) -> bool {
    let line_start = node.start_byte() - node.start_position().column;
    let before = &text[line_start..node.start_byte()];
    // A Rust doc comment takes its newline.
    let after = if text[..node.end_byte()].ends_with('\n') {
        ""
    } else {
        text[node.end_byte()..].split('\n').next().unwrap_or("")
    };
    before.trim().is_empty() && after.trim().is_empty()
}

/// The last line of `node`. A node that ends at the start of a line, as a
/// C `#define` or a Rust doc comment takes its newline, ends on the line
/// before.
fn last_row(node: Node<'_>) -> usize {
    let start = node.start_position().row;
    let end = node.end_position();
    if end.column == 0 && end.row > start {
        end.row - 1
    } else {
        end.row
    }
}

/// The identifier that names a type: `App` for `&mut App<'_>`, `Rc` for
/// `std::rc::Rc<T>`. A C declarator is named by the identifier in it:
/// `handler` for `(*handler)(int)`. A C++ name is its last part: `open`
/// for `Db<T>::open`, `b` for `namespace a::b`; `~Db` and `operator==` are
/// names. A TypeScript `namespace a.b` is `b`. A name in quotes, a
/// JavaScript key or a TypeScript `declare module "store"`, is its text
/// with no quotes. A Swift type is its last part, with no arguments: `Row`
/// for `extension Grid.Row`, `Dictionary` for `Dictionary<String, Int>`. A
/// keyword or an operator, a Swift `init` or `+`, is its own name. Other
/// names are their own identifier. `None` for a type with no one name, such
/// as a tuple.
fn head(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        node = match node.kind() {
            _ if !node.is_named() => return Some(node),
            "reference_type" | "generic_type" => node.child_by_field_name("type")?,
            // A Go pointer type gives its type no field.
            "pointer_type" => node
                .child_by_field_name("type")
                .or_else(|| node.named_child(0))?,
            "scoped_type_identifier" | "scoped_identifier" => node.child_by_field_name("name")?,
            "pointer_declarator"
            | "function_declarator"
            | "array_declarator"
            | "init_declarator" => node.child_by_field_name("declarator")?,
            "parenthesized_declarator" | "reference_declarator" => node.named_child(0)?,
            "qualified_identifier" | "template_type" | "template_function" => {
                node.child_by_field_name("name")?
            }
            "nested_namespace_specifier" => node.named_children(&mut node.walk()).last()?,
            "nested_identifier" => node.child_by_field_name("property")?,
            "string" => node.named_child(0)?,
            "user_type" => node
                .named_children(&mut node.walk())
                .filter(|child| child.kind() == "type_identifier")
                .last()?,
            "identifier"
            | "type_identifier"
            | "primitive_type"
            | "metavariable"
            | "field_identifier"
            | "namespace_identifier"
            | "package_identifier"
            | "destructor_name"
            | "operator_name"
            | "operator_cast"
            | "property_identifier"
            | "private_property_identifier"
            | "string_fragment"
            | "simple_identifier"
            | "custom_operator"
            | "bang" => {
                return Some(node);
            }
            _ => return None,
        };
    }
}

/// The text of the name `node`. A cast operator, `operator bool() const`,
/// is named `operator bool`: the text before its declarator.
fn name_text<'text>(node: Node<'_>, text: &'text str) -> &'text str {
    let end = match node.kind() {
        "operator_cast" => node
            .child_by_field_name("declarator")
            .map_or(node.end_byte(), |declarator| declarator.start_byte()),
        _ => node.end_byte(),
    };
    text.get(node.start_byte()..end)
        .unwrap_or_default()
        .trim_end()
}

/// Whether `node` is in a C or C++ function body. A constant there is
/// local, not a code item: C and C++ constants are at file or namespace
/// level (#757). No other grammar has the node.
fn in_body(node: Node<'_>) -> bool {
    std::iter::successors(node.parent(), Node::parent)
        .any(|node| node.kind() == "compound_statement")
}

/// Whether `node` is in a branch of an `#if 0` or `#if 1` that the C
/// preprocessor drops: the `#if 0` branch, or the `#elif` and `#else`
/// after `#if 1` (#757). Only a bare `0` or `1` is read, so `#if (0)` is
/// live. No grammar but C and C++ has the node.
fn dead(node: Node<'_>, text: &str) -> bool {
    let mut child = node;
    while let Some(parent) = child.parent() {
        if parent.kind() == "preproc_if"
            && let Some(condition) = parent.child_by_field_name("condition")
            && condition.kind() == "number_literal"
        {
            let in_alternative = parent
                .child_by_field_name("alternative")
                .is_some_and(|alternative| alternative.id() == child.id());
            match condition.utf8_text(text.as_bytes()) {
                Ok("0") if !in_alternative => return true,
                Ok("1") if in_alternative => return true,
                _ => {}
            }
        }
        child = parent;
    }
    false
}

/// The index in `by_node` of the code item nearest around `node`.
fn holder(node: Node<'_>, by_node: &HashMap<usize, usize>) -> Option<usize> {
    std::iter::successors(node.parent(), Node::parent)
        .find_map(|node| by_node.get(&node.id()).copied())
}

/// Whether `item` is a function that is the value of a function or a
/// method, as in JavaScript `var f = function g() {}`: the two are one code
/// item, `f`.
fn is_value(item: &Item<'_>, items: &[Item<'_>], by_node: &HashMap<usize, usize>) -> bool {
    item.kind == Kind::Function
        && item
            .node
            .parent()
            .and_then(|parent| by_node.get(&parent.id()))
            .is_some_and(|&at| matches!(items[at].kind, Kind::Function | Kind::Method))
}

/// The C++ qualified name, `Db::open`, that ends in the identifier `name`.
fn qualified(name: Node<'_>) -> Option<Node<'_>> {
    name.parent()
        .filter(|parent| parent.kind() == "qualified_identifier")
}

/// The parent of `item` in its qualified name (#796): the nearest code item
/// around it that has a name. In a Rust `impl Widget for App` that is
/// `<App as Widget>`. A C++ name can give its parent itself, as `Db::open`
/// does, and a Go method gives it as the type of its receiver.
fn parent(
    item: &Item<'_>,
    items: &[Item<'_>],
    by_node: &HashMap<usize, usize>,
    text: &str,
) -> Option<String> {
    let scope = item
        .name
        .and_then(head)
        .and_then(qualified)
        .and_then(|qualified| qualified.child_by_field_name("scope"));
    if let Some(scope) = scope {
        return Some(name_text(head(scope)?, text).to_owned());
    }
    if let Some(receiver) = item.node.child_by_field_name("receiver") {
        let of_type = receiver
            .named_children(&mut receiver.walk())
            .find_map(|parameter| parameter.child_by_field_name("type"))?;
        return Some(name_text(head(of_type)?, text).to_owned());
    }
    let mut around = holder(item.node, by_node)?;
    while items[around].name.is_none() || is_value(&items[around], items, by_node) {
        around = holder(items[around].node, by_node)?;
    }
    let around = &items[around];
    let name = name_text(head(around.name?)?, text);
    let of_trait = (around.node.kind() == "impl_item")
        .then(|| around.node.child_by_field_name("trait"))
        .flatten()
        .and_then(head);
    Some(match of_trait {
        Some(of_trait) => format!("<{name} as {}>", name_text(of_trait, text)),
        None => name.to_owned(),
    })
}
