use super::*;

#[test]
fn a_manifest_lists_the_module_file_and_then_its_parts_in_order() {
    let manifest = "# module app.a no.ccx\ntarget t.target\nmodule-part app.a src/a/one.ccx\n  module\tapp.a  src/a.ccx \r\nmodule-part app.a \t src/a/two.ccx\nmodule app.ab src/ab.ccx\nmodule-part app.ab src/ab/x.ccx\ntest-source app.a tests/a.ccx\nentry app.a\n";
    assert_eq!(files_of(manifest, "app.a"), ["src/a.ccx", "src/a/one.ccx", "src/a/two.ccx"]);
    assert_eq!(files_of(manifest, "app.ab"), ["src/ab.ccx", "src/ab/x.ccx"]);
    assert!(files_of(manifest, "app").is_empty());
}

#[test]
fn a_part_of_an_unregistered_module_and_a_module_source_list_nothing() {
    assert!(files_of("module-part app.a src/a/one.ccx\n", "app.a").is_empty());
    assert!(files_of("module app.a;\nimport app.b as b;\n", "app.a").is_empty());
}

#[test]
fn only_manifests_at_the_root_are_read_and_each_answers_for_itself() {
    let mock = openidea_plugin::mock::MockHost::install();
    mock.add_file("linux.ccx", "module app.a ./src/a.ccx\n");
    mock.add_file("macos.ccx", "module app.a src/a_darwin.ccx\nmodule-part app.a src/a/one.ccx\n");
    mock.add_file("tools/other.ccx", "module app.a src/wrong.ccx\n");
    let project = host::project_of("/project/linux.ccx").unwrap();
    assert_eq!(
        registered(&project, "app.a"),
        [vec!["/project/src/a.ccx"], vec!["/project/src/a_darwin.ccx", "/project/src/a/one.ccx"]]
    );
    assert!(registered(&project, "app.b").is_empty());
}
