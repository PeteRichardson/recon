//! The tours are documented where a reader looks for them (#676).
//!
//! The same doc-consistency shape `readme_usage_block_matches_the_real_help`
//! uses: the documents travel with the repo, so the test reads them with
//! `include_str!` and cannot pass by finding a stale copy elsewhere. Each
//! test names one acceptance criterion from #676.

use std::path::Path;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join(relative))
        .unwrap_or_else(|e| panic!("read {}: {e}", repo_root().join(relative).display()))
}

const README: &str = include_str!("../README.md");

/// The body of the README section under `## {heading}`, up to the next
/// `## ` heading or the end of the file.
fn readme_section(heading: &str) -> &'static str {
    let rest = README
        .split_once(&format!("\n## {heading}\n"))
        .unwrap_or_else(|| panic!("README has no `## {heading}` heading"))
        .1;
    rest.split_once("\n## ")
        .map_or(rest, |(section, _)| section)
}

/// A reader following the README alone can find and run the first tour:
/// the Quick Start names `recon --demo filter-stack` as a way to see recon
/// work without a log of their own.
#[test]
fn the_readme_quick_start_leads_to_a_tour() {
    let quick_start = readme_section("Quick Start");
    assert!(
        quick_start.contains("recon --demo filter-stack"),
        "the Quick Start does not show `recon --demo filter-stack`"
    );
}

/// The feature list teaches the tours exist: a bullet in `## Features`
/// names `--demo` and `--list-demos`, so a reader scanning features meets
/// them the way they meet every other feature.
#[test]
fn the_readme_features_list_the_tours() {
    let features = readme_section("Features");
    assert!(
        features.contains("--demo"),
        "the Features list does not name `--demo`"
    );
    assert!(
        features.contains("--list-demos"),
        "the Features list does not name `--list-demos`"
    );
}

/// The book carries one page for tours, and the summary links it, so mdBook
/// builds it as part of the guide rather than leaving it an orphan (#676).
#[test]
fn the_book_summary_lists_the_tours_page() {
    let summary = read("docs/book/src/SUMMARY.md");
    assert!(
        summary.contains("(tours.md)"),
        "SUMMARY.md does not link a tours page"
    );
}

/// The tours page teaches the three things #676 scopes: what a tour is and
/// how to start one, the controls, and the list of tours this build ships —
/// every tour `--list-demos` names appears by name.
#[test]
fn the_tours_page_teaches_starting_controls_and_the_tour_list() {
    let page = read("docs/book/src/tours.md");
    for needle in [
        "--list-demos",
        "--demo",
        "filter-stack",
        "hide-mode",
        "search-promote",
        "`Enter`, `space`, `l`, `Right`",
        "`h`, `Left`",
        "`q`",
    ] {
        assert!(
            page.contains(needle),
            "the tours page does not mention {needle}"
        );
    }
}

/// A feature page whose GIF a tour also covers links that tour beside the
/// GIF, and keeps the GIF (#676). Pages no tour covers — browsing, the
/// filter editor, batch mode, views — carry no link; that is a scope call
/// the PR states, not a gap this test hides.
#[test]
fn the_gif_pages_link_the_tours_that_cover_their_ground() {
    let covered: &[(&str, &[&str])] = &[
        (
            "docs/book/src/introduction.md",
            &["images/filter-stack.gif", "--demo filter-stack"],
        ),
        (
            "docs/book/src/filters.md",
            &[
                "images/filter-stack.gif",
                "--demo filter-stack",
                "--demo hide-mode",
            ],
        ),
    ];
    for (page, needles) in covered {
        let text = read(page);
        for needle in *needles {
            assert!(
                text.contains(needle),
                "{page} does not carry {needle}: the tour link must sit beside the GIF, not replace it"
            );
        }
    }
}
