use super::*;

fn commands(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn zone(provides: &[(&str, &[&str])], installed: &[&str]) -> ZoneExtPackages {
    ZoneExtPackages {
        provides: provides.iter().map(|(id, c)| (id.to_string(), c.iter().map(|c| c.to_string()).collect())).collect(),
        installed: installed.iter().map(|i| i.to_string()).collect(),
    }
}

#[test]
fn each_command_says_its_package_and_whether_the_zone_has_it() {
    let z = zone(&[("ext-core", &["ffmpeg", "agent-browser"]), ("ext-blender", &["blender"])], &["ext-core"]);
    let sources = command_sources(&commands(&["ffmpeg", "blender", "my-own-tool"]), &z);
    assert_eq!(
        sources,
        vec![
            SkillCommandSource { command: "ffmpeg".into(), package: Some("ext-core".into()), installed: true },
            SkillCommandSource { command: "blender".into(), package: Some("ext-blender".into()), installed: false },
            SkillCommandSource { command: "my-own-tool".into(), package: None, installed: false },
        ]
    );
}

#[test]
fn standard_commands_are_not_listed() {
    let standard = crate::baseline::STANDARD_TOOLS[0].name;
    let sources = command_sources(&commands(&[standard, "ffmpeg"]), &ZoneExtPackages::default());
    assert_eq!(sources.iter().map(|s| s.command.as_str()).collect::<Vec<_>>(), vec!["ffmpeg"]);
}

#[test]
fn a_command_of_several_packages_goes_to_the_installed_one() {
    let z = zone(&[("a-media", &["ffmpeg"]), ("ext-core", &["ffmpeg"])], &["ext-core"]);
    assert_eq!(command_sources(&commands(&["ffmpeg"]), &z)[0].package.as_deref(), Some("ext-core"));
    let none_installed = zone(&[("a-media", &["ffmpeg"]), ("ext-core", &["ffmpeg"])], &[]);
    assert_eq!(command_sources(&commands(&["ffmpeg"]), &none_installed)[0].package.as_deref(), Some("a-media"));
}
