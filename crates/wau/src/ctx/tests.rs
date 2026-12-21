use tempfile::tempdir;
use wau_core::model::Flavour;

use super::*;

fn global_config_in(dir: &std::path::Path) -> GlobalConfig {
    let mut config = GlobalConfig::defaults(&wau_core::config::PlatformDirs::default());
    config.dirs = wau_core::config::Dirs {
        cache: dir.join("cache"),
        config: dir.join("config"),
    };
    config
}

#[test]
fn profile_config_read_reports_not_found_for_an_unconfigured_profile() {
    let dir = tempdir().unwrap();
    let global = global_config_in(dir.path());

    let err = ProfileConfig::read(global, "nonexistent-profile").unwrap_err();
    assert!(matches!(err, ConfigError::NotFound { .. }));
}

#[test]
fn from_profile_assembles_a_working_ctx() {
    let dir = tempdir().unwrap();
    let global = global_config_in(dir.path());
    let addon_dir = tempdir().unwrap();

    let profile =
        ProfileConfig::new(global, "default", addon_dir.path(), Some(Flavour::Mainline)).unwrap();

    let app_ctx = AppCtx::from_profile(profile).unwrap();

    assert_eq!(app_ctx.profile.product.flavour(), Flavour::Mainline);
    assert_eq!(app_ctx.profile.addon_dir, addon_dir.path());
    assert!(app_ctx.lock.get_all_pkgs().is_empty());
}

#[test]
fn read_profile_resolves_a_bare_name_inside_the_config_dir() {
    let dir = tempdir().unwrap();
    let global = global_config_in(dir.path());
    let addon_dir = dir.path().join("addons");
    std::fs::create_dir_all(&addon_dir).unwrap();
    ProfileConfig::new(global.clone(), "named", &addon_dir, Some(Flavour::Mainline))
        .unwrap()
        .write()
        .unwrap();

    let profile = read_profile(global, "named").unwrap();
    assert_eq!(profile.profile, "named");
}

#[test]
fn read_profile_reads_directly_from_a_toml_path() {
    let dir = tempdir().unwrap();
    let global = global_config_in(dir.path());
    let addon_dir = dir.path().join("addons");
    std::fs::create_dir_all(&addon_dir).unwrap();

    let fixture_path = dir.path().join("fixture-profile.toml");
    std::fs::write(
        &fixture_path,
        format!(
            "profile = \"fixture\"\npath = {:?}\nflavour = \"mainline\"\n",
            addon_dir
        ),
    )
    .unwrap();

    let profile = read_profile(global, fixture_path.to_str().unwrap()).unwrap();
    assert_eq!(profile.profile, "fixture");
    assert_eq!(profile.config_file_path(), fixture_path);
    assert_eq!(
        profile.lock_file_path(),
        fixture_path.with_file_name("lock.toml")
    );
}

#[test]
fn read_global_applies_no_trash_over_the_config_file() {
    use clap::Parser;
    let dir = tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let config_arg = config.to_str().unwrap();
    let cli = |args: &[&str]| {
        let mut full = vec!["wau", "--config", config_arg];
        full.extend(args);
        Cli::try_parse_from(full).unwrap()
    };

    std::fs::write(&config, "").unwrap();
    assert_eq!(
        read_global(&cli(&["list"])).unwrap().removal,
        Removal::Trash
    );
    assert_eq!(
        read_global(&cli(&["--no-trash", "list"])).unwrap().removal,
        Removal::Delete
    );

    std::fs::write(&config, "[removal]\ntrash = false\n").unwrap();
    assert_eq!(
        read_global(&cli(&["list"])).unwrap().removal,
        Removal::Delete
    );
}
