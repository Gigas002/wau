use wau_core::lockfile::{Pkg, PkgDep, PkgFolder, PkgOptions};

use super::*;

fn sample_pkg(source: &str, id: &str, slug: &str, name: &str) -> Pkg {
    Pkg {
        source: source.to_owned(),
        id: id.to_owned(),
        slug: slug.to_owned(),
        name: name.to_owned(),
        description: "desc".to_owned(),
        url: "https://example.com".to_owned(),
        download_url: "https://example.com/dl".to_owned(),
        date_published: "2026-01-01T00:00:00Z".parse::<jiff::Timestamp>().unwrap(),
        version: "1.0.0".to_owned(),
        changelog_url: "https://example.com/changelog".to_owned(),
        options: PkgOptions {
            any_flavour: false,
            any_release_type: false,
            version_eq: false,
        },
        folders: vec![PkgFolder {
            name: "Foo".to_owned(),
        }],
        deps: Vec::<PkgDep>::new(),
    }
}

#[test]
fn filter_pkgs_by_addons_returns_everything_when_empty() {
    let all = vec![
        sample_pkg("curse", "1", "foo", "Foo"),
        sample_pkg("github", "2", "bar", "Bar"),
    ];
    let filtered = filter_pkgs_by_addons(&all, &[]);
    assert_eq!(filtered.len(), 2);
}

#[test]
fn filter_pkgs_by_addons_matches_source_qualified_slug() {
    let all = vec![
        sample_pkg("curse", "1", "foo", "Foo"),
        sample_pkg("github", "2", "bar", "Bar"),
    ];
    let filtered = filter_pkgs_by_addons(&all, &["curse:foo".to_owned()]);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].slug, "foo");
}

#[test]
fn filter_pkgs_by_addons_matches_bare_slug_substring_case_insensitively() {
    let all = vec![sample_pkg("curse", "1", "foo-bar", "Foo Bar")];
    let filtered = filter_pkgs_by_addons(&all, &["FOO".to_owned()]);
    assert_eq!(filtered.len(), 1);
}

#[test]
fn filter_pkgs_by_addons_deduplicates_across_overlapping_args() {
    let all = vec![sample_pkg("curse", "1", "foo", "Foo")];
    let filtered = filter_pkgs_by_addons(&all, &["foo".to_owned(), "curse:foo".to_owned()]);
    assert_eq!(filtered.len(), 1);
}

#[test]
fn parse_defn_defers_an_unresolvable_but_colon_bearing_alias() {
    // With no sources registered, "curse" isn't a known scheme, so the whole
    // string becomes the alias with an empty source — but since it still
    // contains a ':', the "unknown source" failure is deferred to
    // resolution time rather than erroring out immediately.
    let defn = parse_defn("curse:foo", &[], false).unwrap();
    assert_eq!(defn.source, "");
    assert_eq!(defn.alias, "curse:foo");
}

#[test]
fn parse_defn_errors_on_a_bare_alias_with_no_colon_and_no_matching_source() {
    let err = parse_defn("just-a-name", &[], false).unwrap_err();
    assert!(matches!(err, AppError::Other(_)));
}

#[test]
fn parse_selection_accepts_space_and_comma_separated_numbers() {
    assert_eq!(parse_selection("1 3", 5), vec![0, 2]);
    assert_eq!(parse_selection("1,3", 5), vec![0, 2]);
    assert_eq!(parse_selection("1, 3 5", 5), vec![0, 2, 4]);
}

#[test]
fn parse_selection_expands_ranges_in_either_order() {
    // A "reversed" range (`3-1`) still normalizes to ascending bounds, not a
    // reversed iteration order.
    assert_eq!(parse_selection("1-3", 5), vec![0, 1, 2]);
    assert_eq!(parse_selection("3-1", 5), vec![0, 1, 2]);
}

#[test]
fn parse_selection_clamps_huge_ranges_to_the_list() {
    // An unclamped `1-99999999999999999999`-style range looped once per number (24.8 s for
    // `1-100000000000`); usize::MAX would never finish.
    assert_eq!(
        parse_selection(&format!("1-{}", usize::MAX), 3),
        vec![0, 1, 2]
    );
    assert_eq!(parse_selection(&format!("{}-2", usize::MAX), 3), vec![1, 2]);
    assert_eq!(parse_selection("0-0", 3), Vec::<usize>::new());
}

#[test]
fn parse_selection_drops_out_of_range_and_unparsable_tokens() {
    assert_eq!(parse_selection("0 6 2", 5), vec![1]);
    assert_eq!(parse_selection("abc 2 1-abc", 5), vec![1]);
}

#[test]
fn parse_selection_deduplicates_preserving_first_seen_order() {
    assert_eq!(parse_selection("2 1-3 2", 5), vec![1, 0, 2]);
}

#[test]
fn parse_selection_of_blank_input_is_empty() {
    assert!(parse_selection("", 5).is_empty());
    assert!(parse_selection("   ", 5).is_empty());
}

// ---------------------------------------------------------------------------
// What the commands ask
// ---------------------------------------------------------------------------

mod asking {
    use wau_core::{
        catalogue::CatalogueEntry,
        matchers::{AddonFolder, MatcherGroup},
        model::Defn,
        sources::PkgCandidate,
        toc::TocFile,
    };

    use super::super::{pick_for_group, pick_search_results, proceed};
    use crate::{
        app::AppError,
        testing::{Answer, ScriptedPrompter},
    };

    fn folder(name: &str, version: Option<&str>) -> AddonFolder {
        AddonFolder {
            path: format!("/addons/{name}").into(),
            toc: TocFile {
                version: version.map(str::to_owned),
                ..TocFile::default()
            },
            name: name.to_owned(),
        }
    }

    fn candidate(version: &str) -> PkgCandidate {
        PkgCandidate {
            id: "1".into(),
            slug: "foo".into(),
            name: "Foo".into(),
            description: String::new(),
            url: String::new(),
            download_url: String::new(),
            date_published: jiff::Timestamp::UNIX_EPOCH,
            version: version.into(),
            changelog_url: String::new(),
            deps: Vec::new(),
        }
    }

    /// Two folders matched to two sources, best first.
    fn group() -> (MatcherGroup, Vec<Defn>, Vec<PkgCandidate>) {
        let defns = vec![Defn::new("curse", "foo"), Defn::new("wowi", "123")];
        let group = MatcherGroup {
            folders: vec![folder("Foo", Some("1.2")), folder("Foo_Options", None)],
            defns: defns.clone(),
        };
        (group, defns, vec![candidate("1.2"), candidate("1.3")])
    }

    fn shortlist<'a>(
        defns: &'a [Defn],
        candidates: &'a [PkgCandidate],
    ) -> Vec<(&'a Defn, &'a PkgCandidate)> {
        defns.iter().zip(candidates).collect()
    }

    #[test]
    fn auto_proceeds_without_asking() {
        let mut prompter = ScriptedPrompter::default();
        assert!(proceed(&mut prompter, "Install selected add-ons?", true).unwrap());
        assert!(prompter.asked.is_empty());
    }

    #[test]
    fn otherwise_proceeding_is_the_answer_and_esc_stops() {
        for (answer, expected) in [
            (Answer::Confirm(true), true),
            (Answer::Confirm(false), false),
        ] {
            let mut prompter = ScriptedPrompter::new([answer]);
            assert_eq!(
                proceed(&mut prompter, "Proceed with sync?", false).unwrap(),
                expected
            );
            assert_eq!(prompter.asked, ["confirm: Proceed with sync?"]);
        }
        let mut prompter = ScriptedPrompter::new([Answer::Cancel]);
        assert!(matches!(
            proceed(&mut prompter, "Proceed with sync?", false),
            Err(AppError::Prompt(inquire::InquireError::OperationCanceled))
        ));
    }

    #[test]
    fn auto_takes_the_best_candidate_without_asking() {
        let (group, defns, candidates) = group();
        let mut prompter = ScriptedPrompter::default();
        let pick = pick_for_group(&mut prompter, &group, &shortlist(&defns, &candidates), true);
        assert_eq!(pick.unwrap(), Some(defns[0].clone()));
        assert!(prompter.asked.is_empty());
    }

    #[test]
    fn the_picker_names_the_folders_and_offers_each_candidate_and_skip() {
        let (group, defns, candidates) = group();
        let mut prompter = ScriptedPrompter::new([Answer::Select(1)]);
        let pick = pick_for_group(
            &mut prompter,
            &group,
            &shortlist(&defns, &candidates),
            false,
        );
        assert_eq!(pick.unwrap(), Some(defns[1].clone()));
        assert_eq!(
            prompter.asked,
            [format!(
                "select: Foo, Foo_Options [1.2] [{} (1.2) | {} (1.3) | Skip (leave unreconciled)]",
                defns[0].as_uri(false, false),
                defns[1].as_uri(false, false)
            )]
        );
    }

    #[test]
    fn skip_and_esc_leave_the_group_unreconciled() {
        let (group, defns, candidates) = group();
        let list = shortlist(&defns, &candidates);
        for answer in [Answer::Select(2), Answer::Cancel] {
            let mut prompter = ScriptedPrompter::new([answer]);
            assert_eq!(
                pick_for_group(&mut prompter, &group, &list, false).unwrap(),
                None
            );
        }
    }

    #[test]
    fn ctrl_c_in_the_picker_is_an_error() {
        let (group, defns, candidates) = group();
        let mut prompter = ScriptedPrompter::new([Answer::Interrupt]);
        let pick = pick_for_group(
            &mut prompter,
            &group,
            &shortlist(&defns, &candidates),
            false,
        );
        assert!(matches!(
            pick,
            Err(AppError::Prompt(
                inquire::InquireError::OperationInterrupted
            ))
        ));
    }

    fn entry(source: &str, id: &str, slug: &str) -> CatalogueEntry {
        CatalogueEntry {
            source: source.into(),
            id: id.into(),
            slug: slug.into(),
            name: String::new(),
            url: String::new(),
            game_flavours: Vec::new(),
            download_count: 0,
            last_updated: jiff::Timestamp::UNIX_EPOCH,
            folders: Vec::new(),
            same_as: Vec::new(),
            normalised_name: String::new(),
            derived_download_score: 0.0,
        }
    }

    #[test]
    fn search_installs_the_typed_numbers_by_slug_or_id() {
        let entries = [
            entry("curse", "1", "foo"),
            entry("wowi", "22", ""),
            entry("github", "3", "a/bar"),
        ];
        let refs: Vec<&CatalogueEntry> = entries.iter().collect();
        let mut prompter = ScriptedPrompter::new([Answer::Line(" 2-3 ")]);
        let picked = pick_search_results(&mut prompter, &refs, false).unwrap();
        assert_eq!(
            picked,
            [Defn::new("wowi", "22"), Defn::new("github", "a/bar")]
        );
        assert_eq!(prompter.asked.len(), 1);
        assert!(prompter.asked[0].starts_with("line: "));
    }

    #[test]
    fn search_with_nothing_typed_installs_nothing() {
        let entries = [entry("curse", "1", "foo")];
        let refs: Vec<&CatalogueEntry> = entries.iter().collect();
        let mut prompter = ScriptedPrompter::new([Answer::Line("")]);
        assert!(
            pick_search_results(&mut prompter, &refs, false)
                .unwrap()
                .is_empty()
        );
    }
}
