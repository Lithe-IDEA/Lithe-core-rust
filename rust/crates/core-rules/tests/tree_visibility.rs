//! Verifies that project-tree visibility hides only metadata folders while marking worktree
//! containers and plugin-declared generated directories as auto-excluded.
//!
//! Kept in its own integration test binary so mutating the process-wide plugin visibility
//! table cannot race with `visibility_fixture`.

use lithe_core_rules::visibility::{
    is_tree_auto_excluded_name, set_plugin_hidden_directories, tree_hidden_directories,
    PluginHiddenDirectories, VisibilityRules,
};

#[test]
fn tree_visibility_separates_metadata_from_worktree_and_generated_exclusions() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            set_plugin_hidden_directories(PluginHiddenDirectories::default());
        }
    }
    let _reset = Reset;
    set_plugin_hidden_directories(PluginHiddenDirectories {
        generated: vec!["target".into(), "node_modules".into()],
        metadata: vec![".svn".into()],
    });

    let tree_hidden = tree_hidden_directories();
    assert!(tree_hidden.iter().any(|name| name == ".git"));
    assert!(tree_hidden.iter().any(|name| name == ".svn"));
    assert!(!tree_hidden.iter().any(|name| name == ".worktrees"));
    assert!(!tree_hidden.iter().any(|name| name == "target"));

    assert!(is_tree_auto_excluded_name(".worktree"));
    assert!(is_tree_auto_excluded_name(".worktrees"));
    assert!(is_tree_auto_excluded_name("TARGET"));
    assert!(is_tree_auto_excluded_name("node_modules"));
    assert!(!is_tree_auto_excluded_name(".git"));
    assert!(!is_tree_auto_excluded_name(".svn"));

    let tree_rules = VisibilityRules::for_tree(Vec::new(), Vec::new());
    assert!(tree_rules.is_hidden(".git", true));
    assert!(tree_rules.is_hidden(".claude/worktrees/agent/.git", false));
    assert!(tree_rules.is_hidden(".lithe", true));
    assert!(tree_rules.is_hidden(".DS_Store", false));
    assert!(tree_rules.is_hidden("legacy/.svn", true));
    assert!(!tree_rules.is_hidden(".worktrees", true));
    assert!(!tree_rules.is_hidden("target", true));
}
