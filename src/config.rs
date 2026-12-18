use serde::Deserialize;

pub static CONFIG_FILE: &str = "zplint.toml";

#[derive(Deserialize, Clone)]
pub struct Config {
    #[serde(default = "default_paths")]
    pub paths: Vec<String>,
    #[serde(default = "default_exclude")]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub rules: RulesConfig,
    #[serde(default)]
    pub output: OutputConfig,
    #[serde(default)]
    pub update: UpdateConfig,
}

#[derive(Deserialize, Clone)]
pub struct RulesConfig {
    // Existing 17 rules
    #[serde(default = "true_val")] pub client_disconnect_guard: bool,
    #[serde(default = "true_val")] pub dangerous_forward_guard: bool,
    #[serde(default = "true_val")] pub message_begin_guard: bool,
    #[serde(default = "true_val")] pub touch_spam: bool,
    #[serde(default = "true_val")] pub precache_sound: bool,
    #[serde(default = "true_val")] pub find_entity_in_sphere: bool,
    #[serde(default = "true_val")] pub loop_player_guard: bool,
    #[serde(default = "true_val")] pub set_task_public: bool,
    #[serde(default = "true_val")] pub read_data_multi_context: bool,
    #[serde(default = "true_val")] pub zp_infect_cure_guard: bool,
    #[serde(default = "true_val")] pub zp_gamemode_if: bool,
    #[serde(default = "true_val")] pub zp_class_if: bool,
    #[serde(default = "true_val")] pub pev_oldbuttons: bool,
    #[serde(default = "true_val")] pub precache_sound_sprite: bool,
    #[serde(default = "true_val")] pub create_entity_guard: bool,
    #[serde(default = "true_val")] pub buffer_size: bool,
    #[serde(default = "true_val")] pub client_cmd_spk: bool,
    #[serde(default = "true_val")] pub zp_items_register_check: bool,
    // New rules
    #[serde(default = "true_val")] pub attacker_not_validated: bool,
    // ham_attacker_entity, remove_entity_in_callback, remove_in_ent_loop and
    // damage_in_sphere_loop have no field here on purpose: like every rule added since, they
    // are toggled through `disable` below. A per-rule field that nothing reads would promise
    // a switch that does nothing (serde ignores unknown keys, so old configs still load).
    #[serde(default = "true_val")] pub get_user_origin: bool,
    #[serde(default = "true_val")] pub task_interval_zero: bool,
    #[serde(default = "true_val")] pub set_task_flags: bool,
    #[serde(default = "true_val")] pub abort_call: bool,
    #[serde(default = "true_val")] pub nested_message: bool,
    #[serde(default = "true_val")] pub message_write_outside: bool,
    #[serde(default = "true_val")] pub message_end_without_begin: bool,
    #[serde(default = "true_val")] pub message_hook_scope: bool,
    #[serde(default = "true_val")] pub hardcoded_message_id: bool,
    #[serde(default = "true_val")] pub array_random_empty: bool,
    #[serde(default = "true_val")] pub hardcoded_maxplayers: bool,
    #[serde(default = "true_val")] pub precache_outside_precache: bool,
    #[serde(default = "true_val")] pub zp_force_no_guard: bool,
    #[serde(default = "true_val")] pub library_exists_hotpath: bool,
    #[serde(default = "true_val")] pub registered_callback_public: bool,
    #[serde(default = "true_val")] pub percent_n_player_name: bool,
    #[serde(default = "true_val")] pub menu_handler_destroy: bool,
    #[serde(default = "true_val")] pub fopen_close: bool,
    #[serde(default = "true_val")] pub zp_infect_lasthuman_survivor: bool,
    /// Rule ids from detectors.rs to turn off (they are on by default).
    #[serde(default)] pub disable: Vec<String>,
    /// Runtime allow-list from `--only`. Empty means "all rules".
    #[serde(default)] pub only: Vec<String>,
    /// Runtime deny-list from `--skip`. Takes precedence over `only`.
    #[serde(default)] pub skip: Vec<String>,
    /// Route `ast_lint::MIGRATED_RULES` through the zpc parser when the file
    /// parses cleanly. Files that do not parse always fall back to the regex
    /// engine, so turning this off only costs precision, never coverage.
    #[serde(default = "true_val")] pub ast: bool,
}

impl RulesConfig {
    pub fn enabled(&self, rule_id: &str) -> bool {
        // Fast path for the default config: detectors call this per rule per line.
        if self.disable.is_empty() && self.only.is_empty() && self.skip.is_empty() {
            return true;
        }
        self.selected(rule_id) && !self.disable.iter().any(|d| d == rule_id)
    }

    /// `--only` / `--skip` selection, independent of the config-file `disable`
    /// list. Kept separate so `enabled()` can be used by detectors that also
    /// have a legacy boolean field, while the final pass in `lint_file` filters
    /// every rule id through both.
    pub fn selected(&self, rule_id: &str) -> bool {
        let skip = self.skip.iter().any(|s| selector_matches(s, rule_id));
        if skip {
            return false;
        }
        self.only.is_empty() || self.only.iter().any(|o| selector_matches(o, rule_id))
    }
}

#[derive(Deserialize, Clone, Default)]
pub struct OutputConfig {
    #[serde(default = "true_val")]
    pub color: bool,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    #[default]
    Apply,
    Notify,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdateConfig {
    /// Automatically check GitHub Releases for newer versions on interactive CLI runs.
    #[serde(default = "true_val")]
    pub auto: bool,
    /// Minimum hours between automatic update checks (cached on disk).
    #[serde(default = "default_check_interval_hours")]
    pub check_interval_hours: u64,
    /// Action when an update is found: `"apply"` (download + verify SHA-256 + swap) or `"notify"`.
    #[serde(default)]
    pub mode: UpdateMode,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto: true,
            check_interval_hours: default_check_interval_hours(),
            mode: UpdateMode::Apply,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paths: default_paths(),
            exclude: default_exclude(),
            rules: RulesConfig::default(),
            output: OutputConfig { color: true },
            update: UpdateConfig::default(),
        }
    }
}

impl Default for RulesConfig {
    fn default() -> Self {
        Self {
            client_disconnect_guard: true, dangerous_forward_guard: true,
            message_begin_guard: true, touch_spam: true,
            precache_sound: true, find_entity_in_sphere: true,
            loop_player_guard: true, set_task_public: true,
            read_data_multi_context: true, zp_infect_cure_guard: true,
            zp_gamemode_if: true, zp_class_if: true,
            pev_oldbuttons: true, precache_sound_sprite: true,
            create_entity_guard: true, buffer_size: true,
            client_cmd_spk: true, zp_items_register_check: true,
            attacker_not_validated: true, get_user_origin: true,
            task_interval_zero: true, set_task_flags: true, abort_call: true,
            nested_message: true, message_write_outside: true,
            message_end_without_begin: true, message_hook_scope: true,
            hardcoded_message_id: true,
            array_random_empty: true,
            hardcoded_maxplayers: true,
            precache_outside_precache: true, zp_force_no_guard: true,
            library_exists_hotpath: true,
            registered_callback_public: true,
            percent_n_player_name: true,
            menu_handler_destroy: true,
            fopen_close: true,
            zp_infect_lasthuman_survivor: true,
            disable: Vec::new(),
            only: Vec::new(),
            skip: Vec::new(),
            ast: true,
        }
    }
}

/// `--only`/`--skip` selector: exact id, `all`, a category (`correctness`,
/// `suspicious`, `performance`, `security`, `style`) or `recommended`.
fn selector_matches(sel: &str, rule_id: &str) -> bool {
    sel == "all"
        || sel == rule_id
        || (sel == "recommended" && crate::rule_meta::recommended(rule_id))
        || crate::rule_meta::Category::from_str(sel)
            .is_some_and(|c| c == crate::rule_meta::category(rule_id))
}

fn default_paths() -> Vec<String> { vec!["meus_plugins_organizados".to_string()] }
fn default_exclude() -> Vec<String> { vec!["00-Old_Archive".to_string()] }
fn default_check_interval_hours() -> u64 { 24 }
fn true_val() -> bool { true }

impl Config {
    pub fn load(root: &std::path::Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = root.join(CONFIG_FILE);
        if path.exists() {
            let content = std::fs::read_to_string(&path)?;
            Ok(toml::from_str(&content)?)
        } else {
            Ok(Self::default())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_config_defaults_to_auto_apply() {
        let cfg = Config::default();
        assert!(cfg.update.auto);
        assert_eq!(cfg.update.check_interval_hours, 24);
        assert_eq!(cfg.update.mode, UpdateMode::Apply);
    }

    #[test]
    fn enabled_fast_path_matches_selector_semantics() {
        let cfg = RulesConfig::default();
        assert!(cfg.enabled("abort_call"));

        let mut disabled = cfg.clone();
        disabled.disable.push("abort_call".into());
        assert!(!disabled.enabled("abort_call"));

        let mut only = cfg.clone();
        only.only.push("abort_call".into());
        assert!(only.enabled("abort_call"));
        assert!(!only.enabled("other_rule"));

        let mut skip = cfg.clone();
        skip.skip.push("abort_call".into());
        assert!(!skip.enabled("abort_call"));
    }

    #[test]
    fn update_config_parses_overrides() {
        let cfg: Config = toml::from_str(
            r#"
[update]
auto = false
check_interval_hours = 6
mode = "notify"
"#,
        )
        .unwrap();
        assert!(!cfg.update.auto);
        assert_eq!(cfg.update.check_interval_hours, 6);
        assert_eq!(cfg.update.mode, UpdateMode::Notify);
    }
}
